//! The receiver of a member call that is itself a call, kept as the assignment that would bind
//! it (ADR-0109 §5). The forms are tabled on `lower_receiver`.

use steins_syntax::{CallExpr, Callee, RECEIVER_SLOT, SourceTree, Span, StmtKind};

fn tree(body: &str) -> SourceTree {
    let tree = SourceTree::parse(&format!("<?php\nfunction t($o, $f, $c) {{ {body} }}\n"));
    assert!(tree.parse_errors().is_empty(), "{body}: {:?}", tree.parse_errors());
    tree
}

/// The outermost member call `body` writes.
fn outermost(tree: &SourceTree) -> CallExpr {
    let calls = tree.scopes().iter().flat_map(|s| &s.method_calls);
    calls.max_by_key(|c| c.span.end - c.span.start).expect("a member call").clone()
}

/// The lowered call at `span`, in the file's list or in its scope's.
fn call_at(tree: &SourceTree, span: Span) -> Option<&CallExpr> {
    tree.call_at(span).or_else(|| tree.scopes().iter().find_map(|s| s.method_call_at(span)))
}

#[test]
fn a_call_receiver_is_kept_and_the_callee_stays_dynamic() {
    for body in [
        "f(1)->m();", "$f(1)->m();", "C::n()->m();", "self::n()->m();", "$o->n()->m();",
        "$this->n()->m();", "(new C)->n()->m();", "$o?->n()->m();", "f(1)?->m();",
        "(f(1))->m();", "(function () {})()->m();", "[$o, 'n']()->m();", "$o->n(...)()->m();",
    ] {
        let call = outermost(&tree(body));
        assert_eq!(call.receiver, Callee::Dynamic, "{body}");
        let kept = call.receiver_call.unwrap_or_else(|| panic!("{body}"));
        assert_eq!((kept.method.as_str(), kept.under), ("m", None), "{body}");
        let tree = tree(body);
        let bound = call_at(&tree, kept.span).unwrap_or_else(|| panic!("{body}")).clone();
        let StmtKind::Assign { var, .. } = kept.bind(bound).kind else { panic!("{body}") };
        assert_eq!(var, RECEIVER_SLOT, "{body}");
    }
}

#[test]
fn a_receiver_of_another_form_is_not_kept() {
    for body in [
        "$o->p->m();", "$o->p->n()->m();", "(new C)->m();",
        "$c::n()->m();", "$o->$f()->m();", "f(1)->$c();", "$o['a']->m();",
        "(f() ?? $o)->m();", "($c ? f() : g())->m();", "($v = f())->m();", "(clone f())->m();",
        "(1 |> f(...))->m();", "((f(1)))->m();", "$o->m();",
    ] {
        assert_eq!(outermost(&tree(body)).receiver_call, None, "{body}");
    }
}

/// One link per call: each record calls on the slot, and names the call whose record fills it.
#[test]
fn a_chain_is_one_link_a_call() {
    let tree = tree("f(1)->a(2)?->b(3)->c(4);");
    let mut call = outermost(&tree);
    let mut seen = Vec::new();
    while let Some(link) = call.receiver_call.take() {
        call = call_at(&tree, link.span).expect("the call below").clone();
        seen.push((link.method.clone(), link.nullsafe, call.args.len()));
        assert_eq!(link.under.is_some(), call.receiver_call.is_some());
    }
    assert_eq!(call.receiver, Callee::Function("f".into()));
    assert_eq!(seen, [("c".into(), false, 1), ("b".into(), true, 1), ("a".into(), false, 1)]);
}

/// The statement's own calls, less those its kind already spells.
#[test]
fn a_statement_owns_the_member_call_its_kind_would_spell() {
    for (body, own) in [
        ("f()->m();", 1), ("$x = f()->m();", 1), ("[$x] = f()->m();", 1), ("$o->p = f()->m();", 1),
        ("return f()->m();", 1), ("echo f()->m(), f()->n();", 2), ("print f()->m();", 1),
        ("$x .= f()->m();", 0), ("$x[] = f()->m();", 0), ("g(f()->m());", 0),
        ("if (f()->m()) {}", 0), ("@f()->m();", 0), ("$o->m();", 0),
    ] {
        let tree = tree(body);
        let owned: usize =
            tree.scopes().iter().flat_map(|s| &s.stmts).map(|s| s.own_member_calls().len()).sum();
        assert_eq!(owned, own, "{body}");
    }
}

/// How many receivers `body` keeps.
fn kept(body: &str) -> usize {
    kept_in(&format!("<?php\nfunction t($o, $f, $c) {{ {body} }}\n"))
}

fn kept_in(source: &str) -> usize {
    let tree = SourceTree::parse(source);
    assert!(tree.parse_errors().is_empty(), "{source}: {:?}", tree.parse_errors());
    let calls = tree.scopes().iter().flat_map(|s| &s.method_calls);
    calls.filter(|c| c.receiver_call.is_some()).count()
}

/// Any other use of the receiver that is read declines it (`lower_tested`).
#[test]
fn a_receiver_another_use_reads_is_not_kept() {
    for (body, count) in [
        ("f(1)->m();", 1),
        ("f(1)->a(); f(1)->m();", 2),
        ("if (f(1)->a()) { f(1)->m(); }", 1),
        ("g(f(1)->m());", 1),
        ("f(1)->a(f(1)->m());", 1),
        ("f(2); f(1)->m();", 1),
        ("f(1); f(1)->m();", 0),
        ("f(1)->m(f(1));", 0),
        ("f(1)->p; f(1)->m();", 0),
        ("f(1)::X; f(1)->m();", 0),
        ("f(1)::n(); f(1)->m();", 0),
        ("f(1)->n(...); f(1)->m();", 0),
        ("1 |> f(1)->n(...); f(1)->m();", 1),
        ("$g = fn () => f(1); f(1)->m();", 0),
        ("if (f(1)) { $g = function () { f(1)->m(); }; }", 0),
        ("if (f(1)) { new class { function n() { f(1)->m(); } }; }", 0),
        // A `?->` tests its receiver for the other calls, not for its own.
        ("f(1)?->m();", 1),
        ("echo f(1); f(1)->m();", 0),
        ("echo 1 |> f(1)->n(...); f(1)->m();", 1),
        ("echo (f(1)); f(1)->m();", 0),
        ("print f(1); f(1)->m();", 0),
        ("echo f(1)->a(), f(1)->m();", 2),
        ("echo f(1)->a(), f(1);", 0),
        ("echo f(1)?->a(); f(1)->m();", 1),
        ("echo f(1)->a()?->b(); f(1)->m();", 2),
        ("print f(1)?->a(); f(1)->m();", 1),
        ("if (f(1)->a()) { echo f(1)->m(); }", 1),
        ("f(1)?->a(); f(1)->m();", 1),
        ("f(1)?->a(); f(1)?->m();", 0),
        // `b` keeps `f(1)->a()`, and `a` keeps `f(1)`, which `m` does not test.
        ("f(1)->a()?->b(); f(1)->m();", 2),
        // The first `f(1)`, and the slot call under `c`, which binds nothing without `b`'s.
        ("if (f(1)->a()) { f(1)->a()->b()->c(); }", 2),
        ("if (f(1)) { f(1)->a()->b(); }", 1),
    ] {
        assert_eq!(kept(body), count, "{body}");
    }
}

/// With `D` a chain whose value is dropped and `R` one whose value is read, a receiver is kept
/// where every other use is a `D`.
#[test]
fn a_receiver_is_kept_beside_dropped_chains_alone() {
    let dropped = [
        "f(1)->a();", "f(1)->a(2);", "(f(1))->a();", "{ f(1)->a(); }",
        "echo f(1)->a();", "echo (f(1)->a());", "echo 1, f(1)->a(), 2;", "print f(1)->a();",
        "print(f(1)->a());", "(print f(1)->a());", "?><?= f(1)->a() ?><?php ",
        "?><?= 1, f(1)->a(); ?><?php ", "if ($c) { echo f(1)->a(); }",
        "while (g()) { echo f(1)->a(); }", "$g = function () { echo f(1)->a(); };",
    ];
    let read = [
        "$q = f(1)->a();", "g(f(1)->a());", "if (f(1)->a()) {}", "@f(1)->a();",
        "echo 'a' . f(1)->a();", "echo \"a{$o->x(f(1)->a())}\";", "echo @f(1)->a();", "echo !f(1)->a();",
        "echo f(1)->a() ?: 1;", "echo f(1)->a() ? 1 : 2;", "echo f(1)->a()->p;", "echo g(f(1)->a());", "echo (string) f(1)->a();",
        "$q = print f(1)->a();", "echo print f(1)->a();", "print print f(1)->a();",
        "print f(1)->a() . 'a';", "@print f(1)->a();", "g() and print f(1)->a();", "if (print f(1)->a()) {}",
        "for (f(1)->a(); 0;) {}", "$g = fn () => f(1)->a();", "f(1)->a() or g();", "+f(1)->a();",
        "return f(1)->a();",
    ];
    for (order, count) in [
        ("D", 1), ("R", 1),
        ("DD", 2), ("DR", 1), ("RD", 1), ("RR", 0),
        ("DDD", 3), ("DDR", 1), ("DRD", 1), ("RDD", 1),
        ("DRR", 0), ("RDR", 0), ("RRD", 0), ("RRR", 0),
    ] {
        for d in dropped {
            for r in read {
                let body: String = order.chars().map(|o| if o == 'D' { d } else { r }).collect();
                assert_eq!(kept(&body), count, "{body}");
            }
        }
    }
}

/// `f(f(…)->m())->m()`: binding a receiver scans its arguments, so the nesting is bounded.
#[test]
fn a_receiver_deep_in_the_arguments_of_others_is_not_kept() {
    let nested = |n: usize| (0..n).fold("1".to_owned(), |inner, _| format!("f({inner})->m()"));
    assert_eq!(kept(&format!("g({});", nested(17))), 17);
    assert_eq!(kept(&format!("g({});", nested(24))), 17);
    assert_eq!(kept(&format!("f(1){};", "->m()".repeat(24))), 24);
}

#[test]
fn a_receiver_is_the_same_however_it_is_spaced() {
    for (test, receiver, same) in [
        ("$o->a(1, 2)", "$o -> a( 1,2 , )", true),
        ("$o->a(/* x */ 1) // y\n", "$o->a(1)", true),
        ("$o?->a()", "$o->a()", true),
        ("F('A')", "\\f(\"a\")", true),
        ("(f(1))", "(f(1))", true),
        ("f(1)", "f(2)", false),
        ("f(1)", "f(11)", false),
        ("f(1)", "f(1, 1)", false),
        ("$o->a()", "$o->b()", false),
        ("$o->a()", "$c->a()", false),
        ("N\\f(1)", "f(1)", false),
        ("(new C)->a()", "(new C())->a()", false),
        ("f([1,])", "f([1])", false),
        ("f(0x1)", "f(1)", false),
    ] {
        let count = kept(&format!("if ({test}) {{}} {receiver}->m();"));
        assert_eq!(count, usize::from(!same), "{test} | {receiver}");
    }
}

/// A body is the outermost function, method or hook, and the file is one outside any.
#[test]
fn a_test_reaches_the_body_it_is_in() {
    for (source, count) in [
        ("<?php f(1); function t() { f(1)->m(); }", 1),
        ("<?php function s() { f(1); } function t() { f(1)->m(); }", 1),
        ("<?php class C { function s() { f(1); } function t() { f(1)->m(); } }", 1),
        ("<?php f(1); f(1)->m();", 0),
        ("<?php f(1); $g = function () { f(1)->m(); };", 0),
        ("<?php function t() { f(1); function u() { f(1)->m(); } }", 0),
    ] {
        assert_eq!(kept_in(source), count, "{source}");
    }
}
