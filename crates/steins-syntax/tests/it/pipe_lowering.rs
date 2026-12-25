//! The pipe operator lowers to the call it is (issue #1178): `L |> R` is `R` invoked with
//! `L` as its only argument. The forms PHP accepts, and the rows where reading `R` before
//! `L` would read a binding in the wrong state, are tabled on `lower_pipe`.

use steins_syntax::{ArgValue, CallExpr, Callee, Receiver, SiteKind, SourceTree, StmtKind};

const PRELUDE: &str = "<?php\nfunction t($o, $f, $r) { ";

fn source(body: &str) -> String {
    format!("{PRELUDE}{body} }}\n")
}

fn parse(body: &str) -> SourceTree {
    let src = source(body);
    let tree = SourceTree::parse(&src);
    assert!(tree.parse_errors().is_empty(), "{body}: {:?}", tree.parse_errors());
    tree
}

/// The call the first statement of `t` is read as, with the source text of its span and of its
/// first argument's.
fn call(body: &str) -> (CallExpr, String, String) {
    let tree = parse(body);
    let scope = tree.scopes().iter().find(|s| s.function_name.as_deref() == Some("t")).unwrap();
    let stmt = &scope.stmts[0];
    // The statement itself is the one the lowering does not read.
    assert!(matches!(stmt.kind, StmtKind::Barrier), "{body}: {:?}", stmt.kind);
    let read = &stmt.piped.as_ref().expect("a pipe").read;
    let StmtKind::Call(call) = &read.kind else {
        panic!("{body}: not read as a call: {:?}", read.kind)
    };
    let src = source(body);
    let text = |span: steins_syntax::Span| src[span.start as usize..span.end as usize].to_owned();
    let arg = call.args.first().map(|a| text(a.span)).unwrap_or_default();
    (call.clone(), text(call.span), arg)
}

fn function(name: &str) -> Callee {
    Callee::Function(name.to_owned())
}

fn method(receiver: Receiver, method: &str) -> Callee {
    Callee::Method { receiver, method: method.to_owned(), nullsafe: false }
}

#[test]
fn each_right_operand_form_lowers_to_the_call_it_is() {
    let var = |v: &str| Callee::DynamicVar(v.to_owned());
    let rows: [(&str, Callee); 12] = [
        ("1 |> up(...)", function("up")),
        ("1 |> $o->m(...)", method(Receiver::Var("o".to_owned()), "m")),
        ("1 |> $this->m(...)", method(Receiver::This, "m")),
        (
            "1 |> C::m(...)",
            Callee::Static {
                class: steins_syntax::StaticClass::Named(match call("1 |> C::m(...);").0.receiver {
                    Callee::Static { class: steins_syntax::StaticClass::Named(n), .. } => n,
                    other => panic!("{other:?}"),
                }),
                method: "m".to_owned(),
            },
        ),
        ("1 |> $f", var("f")),
        ("1 |> $f(...)", var("f")),
        ("1 |> 'up'", Callee::Dynamic),
        ("1 |> [$o, 'm']", Callee::Dynamic),
        ("1 |> (fn ($x) => $x)", Callee::Dynamic),
        ("1 |> new C", Callee::Dynamic),
        ("1 |> up(?)", Callee::Dynamic),
        ("1 |> mk()", Callee::Dynamic),
    ];
    for (body, receiver) in rows {
        let (lowered, span, arg) = call(&format!("{body};"));
        assert_eq!(lowered.receiver, receiver, "{body}");
        assert_eq!(lowered.args.len(), 1, "{body}");
        assert_eq!(lowered.args[0].value, ArgValue::Int(1), "{body}");
        // The call is anchored at `R`, where the callee is named; the argument at `L`.
        assert_eq!((span.as_str(), arg.as_str()), (&body["1 |> ".len()..], "1"), "{body}");
        assert!(lowered.positional_only && !lowered.has_spread, "{body}");
    }
}

#[test]
fn an_in_place_closure_or_string_is_judged_as_the_callee_it_is() {
    for body in ["1 |> (fn ($x) => $x);", "1 |> (function ($x) { return $x; });", "1 |> 'up';"] {
        assert!(call(body).0.dynamic_callee.is_some(), "{body}");
    }
}

#[test]
fn a_chain_nests_and_the_grouping_is_phps() {
    let (outer, _, arg) = call("1 |> f(...) |> g(...);");
    assert_eq!(outer.receiver, function("g"));
    assert_eq!(arg, "1 |> f(...)");
    assert_eq!(outer.args[0].value, ArgValue::Call("f".to_owned(), vec![ArgValue::Int(1)]));
    // `.` and arithmetic bind tighter than `|>`; comparison and `??` looser.
    for (body, argument) in [
        ("'a' . 'b' |> f(...);", "'a' . 'b'"),
        ("1 + 2 |> f(...);", "1 + 2"),
        ("$o ?? 'd' |> f(...);", "'d'"),
        ("1 < 2 |> f(...);", "2"),
    ] {
        let tree = parse(body);
        let src = source(body);
        let arguments: Vec<&str> = tree
            .piped_calls()
            .iter()
            .map(|c| &src[c.args[0].span.start as usize..c.args[0].span.end as usize])
            .collect();
        assert_eq!(arguments, [argument], "{body}");
    }
}

/// `L` runs before `R` in PHP. Where `L` may rebind what `R` reads, the member call is not
/// lowered as written, so no walk reads the receiver in the wrong state.
#[test]
fn a_left_operand_that_rebinds_the_receiver_leaves_the_callee_unnamed() {
    let named = |body: &str| call(body).0.receiver != Callee::Dynamic;
    for body in [
        "($o = 2) |> $o->m(...);",
        "g($o) |> $o->m(...);",
        "($f = 2) |> $f;",
        "($x = 2) |> (fn ($y) => $x);",
        "g() |> $r->repo->m(...);",
        "($o = 2) |> $o::m(...);",
    ] {
        assert!(!named(body), "{body}");
    }
    for body in [
        "$o->a() |> $o->m(...);",
        "g(1) |> $o->m(...);",
        "g() |> $this->m(...);",
        "($o = 2) |> up(...);",
        "($o = 2) |> C::m(...);",
        "1 |> $r->repo->m(...);",
    ] {
        assert!(named(body), "{body}");
    }
}

/// The call stands beside the statement and in [`SourceTree::piped_calls`], not in the
/// tree's calls; its effect and throw sites are the call's.
#[test]
fn a_pipe_records_its_call_apart_and_its_sites() {
    let tree = parse("1 |> $o->m(...); 1 |> up(...);");
    assert!(tree.calls().is_empty(), "{:?}", tree.calls());
    assert_eq!(tree.piped_calls().len(), 1);
    let scope = tree.scopes().iter().find(|s| s.function_name.as_deref() == Some("t")).unwrap();
    let method = scope.stmts[0].piped.as_ref().expect("a pipe").read.read_calls();
    assert!(method.iter().any(|c| c.positional_only && c.args.len() == 1), "{method:?}");
    let sites = &tree.functions()[0].sites;
    assert!(sites.iter().any(|s| matches!(&s.kind, SiteKind::MethodCall { method, .. } if method == "m")));
    assert!(sites.iter().any(|s| matches!(&s.kind, SiteKind::Call { name, .. } if name.raw == "up")));
}
