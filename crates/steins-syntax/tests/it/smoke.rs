use steins_syntax::{ArgValue, ClassRef, CommentKind, NativeType, ScalarType, SourceTree, TypeMember};

#[test]
fn lowers_functions_calls_and_strict() {
    let src = "<?php\ndeclare(strict_types=1);\nfunction width(int $w): int { return $w; }\nwidth(\"abc\");\nwidth(5);\n";
    let tree = SourceTree::parse(src);
    assert!(tree.has_strict_types());
    assert_eq!(tree.functions().len(), 1);
    let f = &tree.functions()[0];
    assert_eq!(f.name, "width");
    assert_eq!(f.params.len(), 1);
    assert_eq!(f.params[0].name, "w");
    assert_eq!(
        f.params[0].ty,
        Some(NativeType { members: vec![TypeMember::Scalar(ScalarType::Int)], nullable: false })
    );
    assert_eq!(
        f.ret,
        Some(NativeType { members: vec![TypeMember::Scalar(ScalarType::Int)], nullable: false })
    );
    assert_eq!(tree.calls().len(), 2);
    assert_eq!(tree.calls()[0].callee.as_deref(), Some("width"));
    assert_eq!(tree.calls()[0].args[0].value, ArgValue::Str("abc".into()));
    assert_eq!(tree.calls()[1].args[0].value, ArgValue::Int(5));
    let p = tree.position(tree.calls()[0].args[0].span.start);
    assert_eq!(p.line, 4);
}

#[test]
fn parse_error_no_panic() {
    let tree = SourceTree::parse("<?php function broken( { echo 1;");
    let _ = tree.parse_errors();
    let _ = tree.functions();
}

#[test]
fn whole_line_span_widens_only_lone_statements() {
    use steins_syntax::Span;

    // A lone statement's span widens to the line start, swallowing the newline.
    // A line sharing code with a trailing comment is unchanged; a line ending
    // the file with no newline widens to file end.
    let src = "<?php\n  foo();\nbar(); // t\n  baz();";
    let tree = SourceTree::parse(src);
    assert_eq!(tree.whole_line_span(Span { start: 8, end: 14 }), Span { start: 6, end: 15 });
    assert_eq!(tree.whole_line_span(Span { start: 15, end: 21 }), Span { start: 15, end: 21 });
    assert_eq!(tree.whole_line_span(Span { start: 29, end: 35 }), Span { start: 27, end: 35 });

    // CRLF: the CR is part of the line break and is swallowed with the LF.
    let crlf = SourceTree::parse("<?php\r\nfoo();\r\n");
    assert_eq!(crlf.whole_line_span(Span { start: 7, end: 13 }), Span { start: 7, end: 15 });

    // Code BEFORE the statement on its line is unchanged (would delete the sibling too).
    let two = SourceTree::parse("<?php\nfoo(); bar();\n");
    assert_eq!(two.whole_line_span(Span { start: 13, end: 19 }), Span { start: 13, end: 19 });
}

#[test]
fn lowers_scopes_trace_and_poison() {
    use steins_syntax::StmtKind;

    let src = "<?php\nfunction price(): string { return \"abc\"; }\n$w = \"abc\";\nwidth($w);\n";
    let tree = SourceTree::parse(src);
    assert_eq!(tree.scopes().len(), 2, "top-level + price()");

    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    assert!(!top.poisoned);
    let kinds: Vec<&StmtKind> = top.stmts.iter().map(|s| &s.kind).collect();
    assert!(matches!(kinds[0], StmtKind::Barrier), "nested fn decl → Barrier");
    assert!(matches!(kinds[1], StmtKind::Assign { var, .. } if var == "w"));
    assert!(matches!(kinds[2], StmtKind::Call(_)));
    // `width($w)` hands `$w` to a call → invalidated after the statement.
    assert_eq!(top.stmts[2].invalidated.len(), 1);
    assert_eq!(top.stmts[2].invalidated[0].name, "w");

    // price() is a constant function: body is exactly `[Return(literal)]`.
    let price = tree.scopes().iter().find(|s| s.function_name.as_deref() == Some("price")).unwrap();
    assert!(!price.poisoned);
    assert_eq!(price.stmts.len(), 1);
    assert!(matches!(&price.stmts[0].kind, StmtKind::Return { value, .. } if value.is_literal()));
}

/// One `InvalidatedVar` flattened to borrowed parts, so a whole entry list
/// compares against a literal in one `assert_eq!`.
type EntryView<'a> = (&'a str, bool, Vec<(&'a str, u32)>);

#[test]
fn each_invalidated_name_carries_its_call_sites() {
    // ADR-0070 (issue #135): syntax layer records WHERE each handed-over
    // variable went, on the name's own entry; decides nothing else.
    let tree = SourceTree::parse("<?php $s = 'a'; trim($s);");
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    let st = &top.stmts[1];
    assert_eq!(st.invalidated.len(), 1);
    let v = &st.invalidated[0];
    assert_eq!(v.name, "s");
    assert!(!v.opaque);
    assert_eq!(v.sites.len(), 1);
    assert_eq!(v.sites[0].0.raw, "trim");
    assert_eq!(v.sites[0].1, 0);

    // Positions are argument indices; a nested call is descended into as one walk.
    let tree = SourceTree::parse("<?php $a = 1; $b = 2; f($a, g($b));");
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    let st = &top.stmts[2];
    let entries: Vec<EntryView<'_>> = st
        .invalidated
        .iter()
        .map(|v| {
            (
                v.name.as_str(),
                v.opaque,
                v.sites.iter().map(|(c, p)| (c.raw.as_str(), *p)).collect(),
            )
        })
        .collect();
    assert_eq!(
        entries,
        vec![("a", false, vec![("f", 0)]), ("b", false, vec![("g", 0)])]
    );
}

#[test]
fn invalidated_names_are_the_bare_call_arguments_in_source_order() {
    // One entry per name, first-occurrence order, exactly the statement's bare
    // call arguments. `$b` occurs twice, keeps one entry with both sites; `$d`
    // (method-call arg) is opaque; receiver `$o` gets no entry.
    let tree = SourceTree::parse("<?php $x = f($b, $a, g($c), $b) . $o->m($d);");
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    let st = top.stmts.last().unwrap();
    let names: Vec<&str> = st.invalidated.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, vec!["b", "a", "c", "d"]);
    let b = &st.invalidated[0];
    assert!(!b.opaque);
    assert_eq!(
        b.sites.iter().map(|(c, p)| (c.raw.as_str(), *p)).collect::<Vec<_>>(),
        vec![("f", 0), ("f", 3)]
    );
    let d = &st.invalidated[3];
    assert!(d.opaque, "a method-call argument is unprovable");
    assert!(d.sites.is_empty(), "an opaque entry carries no sites");
}

#[test]
fn an_unprovable_occurrence_marks_the_entry_opaque_with_no_sites() {
    // ONE unprovable occurrence anywhere makes the entry opaque with no sites —
    // the provable `f($s)` site is discarded, not kept beside the verdict.
    for (src, why) in [
        ("<?php $s = 'a'; $o = new C(); $x = f($s) . $o->m($s);", "method call"),
        ("<?php $s = 'a'; $o = new C(); $x = f($s) . $o?->m($s);", "nullsafe method call"),
        ("<?php $s = 'a'; $x = f($s) . C::m($s);", "static method call"),
        ("<?php $s = 'a'; $x = [f($s), new C($s)];", "constructor call (issue #678)"),
        ("<?php $s = 'a'; $fn = 'trim'; $x = f($s) . $fn($s);", "dynamic callee"),
        ("<?php $s = 'a'; $x = f($s) . g(x: $s);", "named argument"),
        ("<?php $s = 'a'; $r = []; $x = f($s) . g($s, ...$r);", "spread"),
        (
            "<?php $s = 'a'; $c = function () use ($s) { return g($s); };",
            "closure-body occurrence",
        ),
        ("<?php $s = 'a'; $c = fn() => g($s);", "arrow-body occurrence"),
        ("<?php $s = 'a'; echo trim($s), $s = 'x';", "echo-embedded write"),
        // Issue #694: every expression-statement arm names its embedded writes.
        ("<?php $s = 'a'; $x = trim($s) . ($s = 'x');", "assignment-embedded write"),
        ("<?php $s = 'a'; $x = trim($s) . $s++;", "assignment-embedded increment"),
        ("<?php $s = 'a'; f(trim($s), $s = 'x');", "call-argument write"),
        ("<?php $s = 'a'; $o = new C(); $o->p = trim($s) . ($s = 'x');", "property-assignment write"),
    ] {
        let tree = SourceTree::parse(src);
        let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
        let st = top.stmts.last().unwrap();
        let v = st
            .invalidated
            .iter()
            .find(|v| v.name == "s")
            .unwrap_or_else(|| panic!("{why}: still blanket-invalidated"));
        assert!(v.opaque, "{why}: one unprovable occurrence marks the entry opaque");
        assert!(v.sites.is_empty(), "{why}: an opaque entry carries no sites");
    }
    // Statement-scoped: a write in the FIRST operand disqualifies a site in the second.
    let tree = SourceTree::parse("<?php $s = 'a'; echo $s = 'x', trim($s);");
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    let st = top.stmts.last().unwrap();
    let v = st.invalidated.iter().find(|v| v.name == "s").unwrap();
    assert!(v.opaque && v.sites.is_empty(), "a site after the write verdict is refused");
}

#[test]
fn poison_markers_are_detected() {
    for (src, why) in [
        ("<?php $r = &$w; width($w);", "reference assignment"),
        ("<?php extract($d); width($w);", "extract"),
        ("<?php compact('w'); width($w);", "compact"),
        ("<?php global $w; width($w);", "global"),
        ("<?php static $w = 1; width($w);", "static var"),
        ("<?php $$w = 1; width($w);", "variable-variable"),
        ("<?php $f = function () use (&$w) {}; width($w);", "by-ref closure capture"),
    ] {
        let tree = SourceTree::parse(src);
        let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
        assert!(top.poisoned, "{why} should poison the top-level scope");
    }
}

// ADR-0005/0006: `#[\Steins\Pure]` envelope recognition

use steins_syntax::{EffectOrigin, derive_effect_origins, derive_throw_origins};

/// Whether function `f` carries a recognized `Pure` envelope (empty label set).
fn is_pure(src: &str) -> bool {
    let tree = SourceTree::parse(src);
    tree.functions()
        .iter()
        .find(|f| f.name == "f")
        .and_then(|f| f.effect_envelope.as_ref())
        .is_some_and(|e| e.labels.is_empty())
}

#[test]
fn recognizes_fully_and_semi_qualified_pure() {
    assert!(is_pure("<?php #[\\Steins\\Pure] function f(): void {}"), "fully-qualified");
    assert!(is_pure("<?php #[Steins\\Pure] function f(): void {}"), "qualified");
    assert!(is_pure("<?php #[\\steins\\pure] function f(): void {}"), "case-insensitive");
}

#[test]
fn bare_pure_recognized_only_with_use() {
    assert!(
        is_pure("<?php\nuse Steins\\Pure;\n#[Pure] function f(): void {}"),
        "bare #[Pure] with `use Steins\\Pure` binds"
    );
    assert!(
        is_pure("<?php\nuse Steins\\Pure as P;\n#[P] function f(): void {}"),
        "aliased #[P] with `use Steins\\Pure as P` binds"
    );
    // The JetBrains collision guard: bare #[Pure] WITHOUT the use does not match.
    assert!(!is_pure("<?php #[Pure] function f(): void {}"), "bare #[Pure] without use");
    assert!(
        !is_pure("<?php\nuse Steins\\Pure as P;\n#[Pure] function f(): void {}"),
        "aliasing to P does not also bind Pure"
    );
}

#[test]
fn foreign_pure_attributes_do_not_match() {
    assert!(!is_pure("<?php #[JetBrains\\PhpStorm\\Pure] function f(): void {}"));
    assert!(!is_pure("<?php #[Some\\Other\\Pure] function f(): void {}"));
    assert!(!is_pure("<?php function f(): void {}"), "no attribute at all");
}

// ADR-0018: `#[\Steins\Effect(...)]` recognition + lowering

use steins_syntax::EffectEnvelope;

/// The recognized envelope on function `f`, if any.
fn envelope(src: &str) -> Option<EffectEnvelope> {
    SourceTree::parse(src)
        .functions()
        .iter()
        .find(|f| f.name == "f")
        .and_then(|f| f.effect_envelope.clone())
}

#[test]
fn recognizes_effect_with_string_literal_labels() {
    let e = envelope(
        "<?php #[\\Steins\\Effect('io', 'nondeterministic.time')] function f(): void {}",
    )
        .expect("recognized");
    assert_eq!(e.labels, vec!["io".to_owned(), "nondeterministic.time".to_owned()]);

    let e = envelope("<?php #[Steins\\Effect('io.files.read')] function f(): void {}").expect("qualified");
    assert_eq!(e.labels, vec!["io.files.read".to_owned()]);
}

#[test]
fn recognizes_effect_via_use_alias() {
    let e = envelope("<?php\nuse Steins\\Effect;\n#[Effect('io')] function f(): void {}")
        .expect("bare with use");
    assert_eq!(e.labels, vec!["io".to_owned()]);

    let e = envelope(
        "<?php\nuse Steins\\Effect as Fx;\n#[Fx('nondeterministic')] function f(): void {}",
    )
        .expect("aliased");
    assert_eq!(e.labels, vec!["nondeterministic".to_owned()]);

    assert!(envelope("<?php #[Effect('io')] function f(): void {}").is_none());
}

#[test]
fn effect_with_non_literal_args_is_unrecognized() {
    // Class-constant argument — not resolvable without constant resolution.
    assert!(
        envelope("<?php #[\\Steins\\Effect(Effects::IO)] function f(): void {}").is_none(),
        "class-constant arg → whole attribute ignored"
    );
    assert!(envelope("<?php #[\\Steins\\Effect('io' . '.fs')] function f(): void {}").is_none());
    assert!(envelope("<?php #[\\Steins\\Effect(label: 'io')] function f(): void {}").is_none());
    // A non-string literal (int) is also not a label.
    assert!(envelope("<?php #[\\Steins\\Effect(42)] function f(): void {}").is_none());
}

#[test]
fn pure_wins_over_effect_when_both_present() {
    let e = envelope("<?php #[\\Steins\\Pure]\n#[\\Steins\\Effect('io')] function f(): void {}")
        .expect("recognized");
    assert!(e.labels.is_empty(), "Pure (empty upper bound) wins the contradiction");
    let e = envelope("<?php #[\\Steins\\Effect('io')]\n#[\\Steins\\Pure] function f(): void {}")
        .expect("recognized");
    assert!(e.labels.is_empty());
}

#[test]
fn scans_effect_origins_across_control_flow() {
    let src = "<?php #[\\Steins\\Pure] function f(): void { if (true) { echo 1; } rand(); g(); }\nfunction g(): void {}";
    let tree = SourceTree::parse(src);
    let f = tree.functions().iter().find(|f| f.name == "f").unwrap();
    let mut echo = 0;
    let mut calls = Vec::new();
    for o in &derive_effect_origins(&f.sites) {
        match o {
            EffectOrigin::Output { keyword, .. } => {
                assert_eq!(keyword.spelling(), "echo");
                echo += 1;
            }
            EffectOrigin::Call { name, .. } => calls.push(name.simple().to_owned()),
            other => panic!("no such origin expected: {other:?}"),
        }
    }
    assert_eq!(echo, 1, "echo inside the if is found");
    assert!(calls.contains(&"rand".to_owned()));
    assert!(calls.contains(&"g".to_owned()));
}

#[test]
fn scans_exit_and_die() {
    let src = "<?php function f(): void { exit(); }\nfunction g(): void { die(1); }";
    let tree = SourceTree::parse(src);
    let exit_spelling = |name: &str| {
        let func = tree.functions().iter().find(|x| x.name == name).unwrap();
        match derive_effect_origins(&func.sites).first() {
            Some(EffectOrigin::Exit { keyword, .. }) => Some(keyword.spelling()),
            _ => None,
        }
    };
    assert_eq!(exit_spelling("f"), Some("exit"));
    assert_eq!(exit_spelling("g"), Some("die"));
}

/// ADR-0046 amendment: `eval` and the four inclusion constructs are effect
/// origins of the function-like that contains them — not of an enclosing one —
/// and the operand is still walked, so `eval(h())` also records the call.
#[test]
fn scans_eval_and_the_four_inclusions() {
    let src = "<?php function f(string $c): void { eval(h($c)); }\n\
               function g(string $p): void { include $p; include_once $p; require $p; require_once $p; }\n\
               function k(string $c): void { $x = function () use ($c) { eval($c); }; }\n\
               function h(string $c): string { return $c; }";
    let tree = SourceTree::parse(src);
    let func = |n: &str| tree.functions().iter().find(|x| x.name == n).unwrap();
    let f = func("f");
    assert!(matches!(derive_effect_origins(&f.sites).first(), Some(EffectOrigin::Eval { .. })));
    let calls_h = |o: &EffectOrigin| matches!(o, EffectOrigin::Call { name, .. } if name.simple() == "h");
    assert!(
        derive_effect_origins(&f.sites).iter().any(calls_h),
        "the operand's call is still an origin: {:?}",
        derive_effect_origins(&f.sites)
    );
    let keywords: Vec<&str> = derive_effect_origins(&func("g").sites)
        .iter()
        .filter_map(|o| match o {
            EffectOrigin::Include { keyword, .. } => Some(keyword.spelling()),
            _ => None,
        })
        .collect();
    assert_eq!(keywords, ["include", "include_once", "require", "require_once"]);
    let k = func("k");
    assert!(
        !derive_effect_origins(&k.sites).iter().any(|o| matches!(o, EffectOrigin::Eval { .. })),
        "a closure's eval is the closure's own: {:?}",
        derive_effect_origins(&k.sites)
    );
    let closure = tree.scopes().iter().find(|s| {
        derive_effect_origins(&s.sites).iter().any(|o| matches!(o, EffectOrigin::Eval { .. }))
    });
    assert!(closure.is_some(), "the closure scope carries the eval");
}

/// Issue #804: `new` records the class it constructs, spelled as a static call's
/// class is, and a computed class is opaque. An anonymous class records its
/// parent when it cannot hold a constructor of its own, is opaque when it can,
/// and its arguments are the enclosing frame's calls.
#[test]
fn scans_new_by_the_class_it_names() {
    let src = "<?php class P { public function f(string $c): void {\n\
               new Foo(h()); new self; new static(); new parent; new $c(); new (h())();\n\
               new class extends Foo {}; new class(h()) {}; new class { use T; };\n\
               new class { public function __construct() {} };\n\
               } }\nfunction h(): string { return ''; }";
    let tree = SourceTree::parse(src);
    let f = &tree.classes()[0].methods[0];
    let shapes: Vec<String> = derive_effect_origins(&f.sites)
        .iter()
        .filter_map(|o| match o {
            EffectOrigin::New { class, .. } => Some(class.render()),
            EffectOrigin::Opaque { .. } => Some("?".to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(shapes, ["Foo", "self", "static", "parent", "?", "?", "Foo", "?", "?"]);
    let calls = derive_effect_origins(&f.sites).iter().filter(|o| matches!(o, EffectOrigin::Call { .. })).count();
    assert_eq!(calls, 3, "the arguments and the computed class are walked: {:?}", derive_effect_origins(&f.sites));
}

/// Issue #849: the throw scan records the same constructor edge for every `new`
/// the effect scan does, a computed class or an anonymous class that may bring
/// its own constructor is a taint, and an anonymous class's arguments are the
/// enclosing frame's calls. A thrown `new` records the thrown class and the
/// constructor both, under the guards around it.
#[test]
fn scans_a_constructor_throw_edge_for_every_new() {
    use steins_syntax::ThrowKind;
    let src = "<?php class P { public function f(string $c): void {\n\
               new Foo(h()); new self; new static(); new parent; new $c(); new (h())();\n\
               new class extends Foo {}; new class(h()) {}; new class { use T; };\n\
               new class { public function __construct() {} };\n\
               try { throw new Bar(); } catch (Baz $e) {}\n\
               } }\nfunction h(): string { return ''; }";
    let tree = SourceTree::parse(src);
    let f = &tree.classes()[0].methods[0];
    let shapes: Vec<String> = derive_throw_origins(&f.sites)
        .iter()
        .filter_map(|o| match &o.kind {
            ThrowKind::Construct { class } => Some(class.render()),
            ThrowKind::New(class) => Some(format!("throw {}", class.simple())),
            ThrowKind::Taint => Some("?".to_owned()),
            _ => None,
        })
        .collect();
    let expected = ["Foo", "self", "static", "parent", "?", "?", "Foo", "?", "?", "throw Bar", "Bar"];
    assert_eq!(shapes, expected);
    let calls = derive_throw_origins(&f.sites).iter().filter(|o| matches!(o.kind, ThrowKind::Call(_))).count();
    assert_eq!(calls, 3, "the arguments and the computed class are walked: {:?}", derive_throw_origins(&f.sites));
    let try_at = u32::try_from(src.find("try").unwrap()).unwrap();
    let throw_origins = derive_throw_origins(&f.sites);
    let mut thrown = throw_origins.iter().filter(|o| o.span.start > try_at);
    assert!(thrown.all(|o| o.guards.len() == 1), "both sit inside the `try`");
}

/// Issue #318: the proven-constant leading args an effect origin carries. A
/// literal arg is also a resolvable callback ref, so most calls arrive as
/// `HigherOrder`, not `Call` — pinned on both arms here.
#[test]
fn scans_the_constant_leading_arguments_of_a_named_call() {
    use steins_syntax::{CallTarget, ConstArgs, ConstInt};

    fn const_args(body: &str) -> ConstArgs {
        let src = format!("<?php function f($h, string $p): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        let origin = derive_effect_origins(&f.sites).first().expect("one origin").clone();
        match origin {
            EffectOrigin::Call { const_args, .. }
            | EffectOrigin::HigherOrder { const_args, .. } => const_args,
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    let lit = |s: &str| Some(CallTarget::Literal(s.to_owned()));

    assert_eq!(
        const_args("fopen('/tmp/x', \"r\");"),
        ConstArgs { first: lit("/tmp/x"), second: lit("r"), ..ConstArgs::default() }
    );
    // A leading `\` is stripped from a constant fetch; a namespaced one is declined.
    assert_eq!(
        const_args("fwrite(\\STDOUT, 'x');"),
        ConstArgs {
            first: Some(CallTarget::ConstFetch("STDOUT".to_owned())),
            second: lit("x"),
            ..ConstArgs::default()
        }
    );
    assert_eq!(const_args("fwrite(App\\STDOUT, 'x');").first, None);
    // Unreadable structurally: a variable, interpolated string, concatenation, class constant.
    assert_eq!(const_args("file_get_contents($p);"), ConstArgs::default());
    assert_eq!(const_args("file_get_contents(\"pre{$p}post\");"), ConstArgs::default());
    assert_eq!(const_args("file_get_contents('/tmp/' . $p);"), ConstArgs::default());
    assert_eq!(const_args("file_get_contents(C::PATH);"), ConstArgs::default());
    // An integer literal at position 1 is an integer argument, not a target.
    assert_eq!(
        const_args("fread($h, 8);"),
        ConstArgs { ints: vec![(1, ConstInt::Int(8))], ..ConstArgs::default() }
    );
    // A literal boolean at position 2 to 4 is a flag the catalog reads (`in_array`'s strict
    // flag, `substr_compare`'s case-insensitivity switch at 4); anything else there, or at
    // position 1 or past 4, is not one.
    assert_eq!(
        const_args("in_array($p, $h, true);"),
        ConstArgs { bools: vec![(2, true)], ..ConstArgs::default() }
    );
    assert_eq!(const_args("in_array($p, $h, FALSE);").bools, [(2, false)]);
    assert_eq!(const_args("array_keys($h, $p, true);").bools, [(2, true)]);
    assert_eq!(const_args("f2($p, $h, $p, false);").bools, [(3, false)]);
    assert_eq!(const_args("substr_compare($a, $b, 0, null, true);").bools, [(4, true)]);
    assert_eq!(const_args("f2($p, $h, $p, $p, false, true);").bools, [(4, false)]);
    assert_eq!(const_args("f2($p, $h, $p, $p, $p, true);").bools, [], "position 5 is not read");
    assert_eq!(const_args("in_array($p, $h, $p);").bools, []);
    assert_eq!(const_args("in_array($p, $h, 1);").bools, []);
    assert_eq!(const_args("in_array($p, $h, \\true);").bools, [], "a namespaced fetch is not one");
    assert_eq!(const_args("in_array($p, true);").bools, [], "position 1 is `second`");
    assert_eq!(const_args("in_array(needle: $p, haystack: $h, strict: true);").bools, []);
    // A named or spread argument defeats positional mapping wholesale (like `arg_targets`).
    assert_eq!(const_args("file_get_contents(filename: '/tmp/x');"), ConstArgs::default());
    assert_eq!(const_args("file_get_contents(...$p);"), ConstArgs::default());
    assert_eq!(const_args("file_put_contents('/tmp/x', 'y', flags: 8);"), ConstArgs::default());
    // Nothing past position 1 is recorded.
    assert_eq!(const_args("file_put_contents('/a', 'b', 'c');").second, lit("b"));
    // The return-mode flag (issue #352): a keyword to the lexer, so it never
    // arrives as a constant fetch however it is spelled.
    for spelling in ["true", "TRUE", "True"] {
        assert_eq!(
            const_args(&format!("print_r($p, {spelling});")).second,
            Some(CallTarget::Bool(true)),
            "`{spelling}` is one keyword"
        );
    }
    assert_eq!(const_args("print_r($p, false);").second, Some(CallTarget::Bool(false)));
}

/// ADR-0099 §3.3: the integer-constant arguments at positions 1 to 3, which is
/// where a flag-gated builtin's flags argument sits.
#[test]
fn scans_the_constant_integer_arguments_a_flag_gate_reads() {
    use steins_syntax::ConstInt;

    fn ints(body: &str) -> Vec<(u8, ConstInt)> {
        let src = format!("<?php function f($v, $o): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. } | EffectOrigin::HigherOrder { const_args, .. } => {
                const_args.ints
            }
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    let c = |s: &str| ConstInt::Const(s.to_owned());

    assert_eq!(ints("json_encode($v, JSON_THROW_ON_ERROR);"), vec![(1, c("JSON_THROW_ON_ERROR"))]);
    // A fully qualified spelling is the global constant whatever the namespace declares.
    assert_eq!(
        ints("json_encode($v, \\JSON_THROW_ON_ERROR);"),
        vec![(1, ConstInt::Global("JSON_THROW_ON_ERROR".to_owned()))]
    );
    // A `|` chain flattens into one node, parentheses and all.
    assert_eq!(
        ints("json_decode($v, true, 512, (JSON_BIGINT_AS_STRING | JSON_THROW_ON_ERROR) | 0x10);"),
        vec![
            (2, ConstInt::Int(512)),
            (
                3,
                ConstInt::Or(vec![c("JSON_BIGINT_AS_STRING"), c("JSON_THROW_ON_ERROR"), ConstInt::Int(16)])
            ),
        ]
    );
    // Positions 1 to 3 are read; position 0 is, but for a `ctype_*` predicate, whose text is
    // there, and a fifth argument never is.
    assert_eq!(
        ints("json_decode(1, true, 512, 0);"),
        vec![(2, ConstInt::Int(512)), (3, ConstInt::Int(0))]
    );
    assert_eq!(ints("ctype_alpha(-65);"), vec![(0, ConstInt::Int(-65))]);
    assert!(ints("strlen(65);").is_empty());
    assert_eq!(ints("ctype_alpha(-(-65));"), vec![(0, ConstInt::Int(65))]);
    assert!(ints("ctype_alpha(-$v);").is_empty());
    // Whatever needs dataflow is declined: a variable, a class constant,
    // arithmetic other than `|`, a namespaced constant, an overflowing literal.
    assert!(ints("json_encode($v, $o);").is_empty());
    assert!(ints("json_encode($v, Flags::THROW);").is_empty());
    assert!(ints("json_encode($v, JSON_PRETTY_PRINT + JSON_THROW_ON_ERROR);").is_empty());
    assert!(ints("json_encode($v, JSON_PRETTY_PRINT | $o);").is_empty());
    assert!(ints("json_encode($v, App\\JSON_THROW_ON_ERROR);").is_empty());
    assert!(ints("json_encode($v, 99999999999999999999);").is_empty());
    // A named or spread list defeats positional mapping wholesale.
    assert!(ints("json_encode($v, flags: JSON_THROW_ON_ERROR);").is_empty());
    assert!(ints("json_decode(...$o);").is_empty());
}

/// ADR-0101 §3.9: what a `ctype_*` call's first argument is shown to be when it is neither a
/// string nor an integer, which is when the predicate reads no table.
#[test]
fn scans_a_ctype_argument_that_is_neither_a_string_nor_an_integer() {
    use steins_syntax::NotText;

    fn not_text(params: &str, body: &str) -> Vec<(u8, NotText)> {
        let src = format!("<?php function f({params}): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. } | EffectOrigin::HigherOrder { const_args, .. } => {
                const_args.not_text
            }
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    for arg in ["null", "true", "FALSE", "1.5", "[]", "[1, 'a']", "array()"] {
        assert_eq!(not_text("$v", &format!("ctype_alpha({arg});")), [(0, NotText::Literal)], "{arg}");
    }
    assert_eq!(not_text("bool $b", "ctype_alpha($b);"), [(0, NotText::Param("b".to_owned()))]);
    // A parameter the frame writes, a local, a string, an integer and any expression show nothing.
    assert!(not_text("bool $b", "$b = 'x'; ctype_alpha($b);").is_empty());
    assert!(not_text("bool $b", "$b++; ctype_alpha($b);").is_empty());
    assert!(not_text("$v", "$l = 1; ctype_alpha($l);").is_empty());
    assert!(not_text("$v", "ctype_alpha('a');").is_empty());
    assert!(not_text("$v", "ctype_alpha(65);").is_empty());
    assert!(not_text("$v", "ctype_alpha($v . 'x');").is_empty());
    assert!(not_text("array $a", "ctype_alpha(...$a);").is_empty());
    // Only a `ctype_*` call records it.
    assert!(not_text("bool $b", "strlen($b);").is_empty());
}

/// ADR-0101 §3.10: a `preg_*` call's array literal of patterns, as decoded string literals in
/// source order (values of a list, keys of `preg_replace_callback_array`'s map), and nothing for
/// any array a literal scan cannot read whole.
#[test]
fn scans_the_patterns_of_a_preg_array_literal() {
    fn patterns(body: &str) -> Option<Vec<String>> {
        let src = format!("<?php function f($p, $q): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. } | EffectOrigin::HigherOrder { const_args, .. } => {
                const_args.patterns
            }
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    let strings = |items: &[&str]| Some(items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    assert_eq!(patterns("preg_replace(['/a/', \"/\\\\s/\"], '', $q);"), strings(&["/a/", r"/\s/"]));
    assert_eq!(patterns("preg_replace(array('/a/'), '', $q);"), strings(&["/a/"]));
    assert_eq!(patterns("preg_replace(['x' => '/a/', 'y' => '/b/'], '', $q);"), strings(&["/a/", "/b/"]));
    assert_eq!(patterns("preg_filter([], '', $q);"), strings(&[]));
    assert_eq!(
        patterns("preg_replace_callback_array(['/a/' => 'f', '/b/i' => 'g'], $q);"),
        strings(&["/a/", "/b/i"])
    );
    // A single literal is `first`, not a list.
    assert_eq!(patterns("preg_match('/a/', $q);"), None);
    assert_eq!(patterns("preg_replace($p, '', $q);"), None);
    // An element that is no string literal, a spread, a hole or a nested array defeats it, and so
    // does a named or spread argument anywhere in the list.
    assert_eq!(patterns("preg_replace(['/a/', $p], '', $q);"), None);
    assert_eq!(patterns("preg_replace(['/a/', '/b/' . $p], '', $q);"), None);
    assert_eq!(patterns("preg_replace(['/a/', ...$p], '', $q);"), None);
    assert_eq!(patterns("preg_replace(['/a/', ['/b/']], '', $q);"), None);
    assert_eq!(patterns("preg_replace(['/a/', 5], '', $q);"), None);
    assert_eq!(patterns("preg_replace(['/a/'], '', subject: $q);"), None);
    assert_eq!(patterns("preg_replace(...$p);"), None);
    // The keys of a callback map must be string literals, and a value-only list has no pattern.
    assert_eq!(patterns("preg_replace_callback_array(['/a/' => 'f', $p => 'g'], $q);"), None);
    assert_eq!(patterns("preg_replace_callback_array(['/a/', '/b/'], $q);"), None);
    assert_eq!(patterns("preg_replace_callback_array([5 => 'f'], $q);"), None);
    // Only a `preg_*` call records it.
    assert_eq!(patterns("str_replace(['/a/'], '', $q);"), None);
}

/// ADR-0101 §3.13: the literal arguments of a call to an encoding-taking builtin, at the position
/// they sit (up to the fifth), whatever the kind of the call's other arguments; nothing for a
/// named or spread list, and nothing for a call to any other function.
#[test]
fn scans_the_literal_arguments_of_an_encoding_call() {
    use steins_syntax::ArgLiteral::{Int, Null, Other, Str};
    fn literals(body: &str) -> Vec<(u8, steins_syntax::ArgLiteral)> {
        let src = format!("<?php function f($p, $q): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. } | EffectOrigin::HigherOrder { const_args, .. } => {
                const_args.literals
            }
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    let text = |s: &str| Str(s.to_owned());
    assert_eq!(literals("mb_strlen($p, 'UTF-8');"), [(1, text("UTF-8"))]);
    assert_eq!(literals("mb_strlen($p, null);"), [(1, Null)]);
    assert_eq!(literals("mb_strlen($p, NULL);"), [(1, Null)]);
    assert_eq!(literals("mb_strlen($p);"), []);
    assert_eq!(
        literals("mb_strpos($p, 'b', 0, 'UTF-8');"),
        [(1, text("b")), (2, Int(0)), (3, text("UTF-8"))]
    );
    assert_eq!(
        literals("mb_str_pad($p, 4, ' ', 1, null);"),
        [(1, Int(4)), (2, text(" ")), (3, Int(1)), (4, Null)]
    );
    assert_eq!(literals("mb_substitute_character(-65);"), [(0, Int(-65))]);
    assert_eq!(literals("mb_detect_order(['UTF-8']);"), [(0, Other)]);
    assert_eq!(literals("mb_internal_encoding(true);"), [(0, Other)]);
    assert_eq!(literals("htmlspecialchars($p, ENT_QUOTES, 'UTF-8');"), [(2, text("UTF-8"))]);
    assert_eq!(
        literals("html_entity_decode('&', 3, '');"),
        [(0, text("&")), (1, Int(3)), (2, text(""))]
    );
    assert_eq!(literals("iconv_strlen($p, 'ISO-8859-1');"), [(1, text("ISO-8859-1"))]);
    assert_eq!(
        literals("get_html_translation_table(1, 3, 'UTF-8');"),
        [(0, Int(1)), (1, Int(3)), (2, text("UTF-8"))]
    );
    // A value the scan cannot read is absent, and an interpolated string is not a literal.
    assert_eq!(literals("mb_strlen($p, $q);"), []);
    assert_eq!(literals("mb_strlen($p, \"{$q}\");"), []);
    assert_eq!(literals("mb_strlen($p, 'UTF' . '-8');"), []);
    // Positions past the fifth are not read; a named or spread list defeats positions wholesale.
    assert_eq!(
        literals("mb_str_pad($p, 4, ' ', 1, 'UTF-8', 7);"),
        [(1, Int(4)), (2, text(" ")), (3, Int(1)), (4, text("UTF-8")), (5, Int(7))]
    );
    assert_eq!(literals("mb_str_pad($p, 4, ' ', 1, 'UTF-8', 7, 8);").len(), 5);
    assert_eq!(literals("mb_strlen($p, encoding: 'UTF-8');"), []);
    assert_eq!(literals("mb_strlen(...$p);"), []);
    // Only the encoding-taking spellings record it.
    assert_eq!(literals("strlen('x');"), []);
    assert_eq!(literals("str_pad($p, 4, ' ', 1);"), []);
}

/// ADR-0101 §3.14: the time family's timestamp arguments are recorded the same way, at the
/// position they sit, for the nine names that decide the clock by one; `mktime` and `time` record
/// nothing (the constructors' function spellings record theirs since §3.17).
#[test]
fn scans_the_timestamp_arguments_of_a_time_family_call() {
    use steins_syntax::ArgLiteral::{Int, Null, Other, Str};
    fn literals(body: &str) -> Vec<(u8, steins_syntax::ArgLiteral)> {
        let src = format!("<?php function f($p, $q): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. }
            | EffectOrigin::HigherOrder { const_args, .. } => const_args.literals,
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    let text = |s: &str| Str(s.to_owned());
    assert_eq!(literals("date('Y', 0);"), [(0, text("Y")), (1, Int(0))]);
    assert_eq!(literals("DATE('Y', -3);"), [(0, text("Y")), (1, Int(-3))]);
    assert_eq!(literals("date('Y', null);"), [(0, text("Y")), (1, Null)]);
    assert_eq!(literals("date('Y', $p);"), [(0, text("Y"))]);
    assert_eq!(literals("gmdate($p, 5);"), [(1, Int(5))]);
    assert_eq!(literals("idate('y', 5);"), [(0, text("y")), (1, Int(5))]);
    assert_eq!(literals("strtotime('+1 day', 7);"), [(0, text("+1 day")), (1, Int(7))]);
    assert_eq!(literals("getdate(9);"), [(0, Int(9))]);
    assert_eq!(literals("localtime(9, true);"), [(0, Int(9)), (1, Other)]);
    assert_eq!(literals("strftime('%Y', 4);"), [(0, text("%Y")), (1, Int(4))]);
    assert_eq!(literals("gmstrftime('%Y', 4);"), [(0, text("%Y")), (1, Int(4))]);
    assert_eq!(
        literals("gmmktime(1, 2, 3, 4, 5, 2020);"),
        [(0, Int(1)), (1, Int(2)), (2, Int(3)), (3, Int(4)), (4, Int(5)), (5, Int(2020))]
    );
    assert_eq!(literals("date('Y', timestamp: 0);"), []);
    assert_eq!(literals("date(...$p);"), []);
    assert_eq!(literals("mktime(1, 2, 3, 4, 5, 2020);"), []);
    assert_eq!(literals("time();"), []);
}

/// ADR-0101 §3.17: a `DateTime` constructor-side call records its literal arguments and its null
/// evidence on the site, whether it is a function call, a `new` or a static call; any other `new`
/// or static call records nothing.
#[test]
fn scans_the_arguments_of_a_date_constructor() {
    use steins_syntax::ArgLiteral::{Null, Str};
    use steins_syntax::NullEvidence;
    fn consts(body: &str) -> steins_syntax::ConstArgs {
        let src = format!(
            "<?php class D extends \\DateTime {{ function f($p, \\DateTimeZone $z) {{ {body} }} }}"
        );
        let tree = SourceTree::parse(&src);
        let class = tree.classes().iter().find(|c| c.name == "D").expect("D").clone();
        let f = class.methods.iter().find(|m| m.name == "f").expect("f").clone();
        let call = |s: &&steins_syntax::SiteOrigin| {
            matches!(
                s.kind,
                steins_syntax::SiteKind::Call { .. }
                    | steins_syntax::SiteKind::New { .. }
                    | steins_syntax::SiteKind::MethodCall { .. }
            )
        };
        f.sites.iter().find(call).expect("one call site").const_args.clone()
    }
    let text = |s: &str| Str(s.to_owned());
    for body in [
        "new \\DateTime('@0', $z);",
        "new DateTimeImmutable('@0', $z);",
        "date_create('@0', $z);",
        "parent::__construct('@0', $z);",
        "\\DateTime::createFromFormat('@0', $z);",
    ] {
        let c = consts(body);
        assert_eq!(c.literals, [(0, text("@0"))], "{body}");
        assert_eq!(c.timestamps.len(), 2, "{body}: {c:?}");
        assert_eq!(c.timestamps[0], (0, NullEvidence::NonNull), "{body}");
    }
    assert_eq!(consts("new \\DateTime('now', null);").literals, [(0, text("now")), (1, Null)]);
    assert_eq!(consts("new \\DateTime(...$p);").literals, []);
    for body in ["new \\ArrayObject('x');", "\\DateTime::modify('x');", "new D('x');"] {
        let c = consts(body);
        assert!(c.literals.is_empty() && c.timestamps.is_empty(), "{body}: {c:?}");
    }
}

/// ADR-0101 §3.15: a float renderer records the float evidence of each positional argument, an
/// array literal as the evidence of its elements, and nothing for another name or for an argument
/// list whose positions cannot be read.
#[test]
fn scans_the_rendered_arguments_of_a_float_renderer() {
    use steins_syntax::FloatEvidence::{Float, Members, NoFloat, OneOf};
    fn rendered(body: &str) -> Vec<(u8, steins_syntax::FloatEvidence)> {
        let src = format!("<?php function f($p, $q): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        match derive_effect_origins(&f.sites).first().expect("one origin").clone() {
            EffectOrigin::Call { const_args, .. }
            | EffectOrigin::HigherOrder { const_args, .. } => const_args.rendered,
            other => panic!("expected a named-call origin, got {other:?}"),
        }
    }
    assert_eq!(rendered("strval(1.5);"), [(0, Float)]);
    assert_eq!(rendered("STRVAL('a');"), [(0, NoFloat)]);
    assert_eq!(rendered("json_encode([1, [2.5]]);"), [(
        0,
        Members(vec![NoFloat, Members(vec![Float])])
    )]);
    assert_eq!(rendered("json_encode([]);"), [(0, Members(Vec::new()))]);
    assert_eq!(rendered("implode(',', [1.5]);"), [(0, NoFloat), (1, Members(vec![Float]))]);
    assert_eq!(rendered("var_dump(1, 2.5);"), [(0, NoFloat), (1, Float)]);
    assert_eq!(rendered("print_r($p ? [1] : [1.5], true);").len(), 2);
    assert_eq!(
        rendered("print_r($p ? [1] : [1.5]);"),
        [(0, OneOf(vec![Members(vec![NoFloat]), Members(vec![Float])]))]
    );
    assert_eq!(rendered("serialize((array) 1.5);"), [(0, Members(vec![Float]))]);
    // An element the scan cannot place, a spread, a cast of a variable and a variable's array:
    // nothing is recorded for the position.
    assert_eq!(rendered("json_encode([$p[0]]);"), []);
    assert_eq!(rendered("json_encode([...$p]);"), []);
    assert_eq!(rendered("json_encode((array) $p);"), []);
    assert_eq!(rendered("strval(value: 1.5);"), []);
    assert_eq!(rendered("strval(...$p);"), []);
    assert_eq!(rendered("round(1.5);"), []);
}

// Class / method lowering (class-world extension)

use steins_syntax::{Callee, ClassDecl, Receiver, ScopeOwner, StaticClass, StmtKind, Visibility};

fn class<'a>(tree: &'a SourceTree, name: &str) -> &'a ClassDecl {
    tree.classes().iter().find(|c| c.name == name).expect("class present")
}

#[test]
fn lowers_class_and_method_shape() {
    let src = "<?php\nfinal class Foo extends Bar {\n  use SomeTrait;\n  public function __construct(int $w) {}\n  protected static final function s(string $x): void {}\n  private function p(): void {}\n  abstract public function a(): void;\n}\n";
    let tree = SourceTree::parse(src);
    let foo = class(&tree, "Foo");
    assert!(foo.is_final);
    assert_eq!(foo.parent.as_ref().map(|r| r.raw.as_str()), Some("Bar"));
    assert!(foo.uses_traits, "`use SomeTrait;` sets uses_traits");
    assert_eq!(foo.methods.len(), 4);

    let ctor = foo.methods.iter().find(|m| m.is_constructor).unwrap();
    assert_eq!(ctor.name, "__construct");
    assert_eq!(ctor.visibility, Visibility::Public);
    assert_eq!(ctor.params.len(), 1);

    let s = foo.methods.iter().find(|m| m.name == "s").unwrap();
    assert_eq!(s.visibility, Visibility::Protected);
    assert!(s.is_static && s.is_final);

    let p = foo.methods.iter().find(|m| m.name == "p").unwrap();
    assert_eq!(p.visibility, Visibility::Private);

    let a = foo.methods.iter().find(|m| m.name == "a").unwrap();
    assert!(a.is_abstract);
}

#[test]
fn class_likes_are_all_lowered_as_names() {
    // Interfaces (ADR-0033), enums (ADR-0043), and traits (ADR-0049 §5) all enter
    // the class-like index; a trait is name-only but occupies its FQN.
    let src = "<?php\ninterface I {}\ntrait T {}\nenum E { case A; }\nclass C {}\n";
    let tree = SourceTree::parse(src);
    assert_eq!(tree.classes().len(), 4, "class, interface, enum, and trait are lowered");
    let c = tree.classes().iter().find(|d| d.name == "C").unwrap();
    assert!(!c.is_interface && !c.is_enum && !c.is_trait);
    let i = tree.classes().iter().find(|d| d.name == "I").unwrap();
    assert!(i.is_interface, "interface I is marked is_interface");
    let e = tree.classes().iter().find(|d| d.name == "E").unwrap();
    assert!(e.is_enum, "enum E is marked is_enum");
    assert!(e.is_final, "an enum is implicitly final");
    assert_eq!(e.enum_cases.len(), 1);
    assert_eq!(e.enum_cases[0].name, "A");
    let t = tree.classes().iter().find(|d| d.name == "T").unwrap();
    assert!(t.is_trait, "trait T is marked is_trait (ADR-0049 §5)");
}

#[test]
fn method_bodies_become_method_scopes() {
    let src = "<?php\nclass Foo {\n  public function go(): void { $x = 1; }\n  abstract public function skip(): void;\n}\n";
    let tree = SourceTree::parse(src);
    let method_scopes: Vec<_> = tree
        .scopes()
        .iter()
        .filter(|s| matches!(&s.owner, ScopeOwner::Method { .. }))
        .collect();
    // Only the concrete method gets a scope; the abstract one has no body.
    assert_eq!(method_scopes.len(), 1);
    assert!(matches!(
        &method_scopes[0].owner,
        ScopeOwner::Method { class, method } if class == "Foo" && method == "go"
    ));
    assert!(method_scopes[0].function_name.is_none());
}

#[test]
fn lowers_new_expression_as_class_fact_rvalue() {
    let src = "<?php $x = new Foo(\"abc\");";
    let tree = SourceTree::parse(src);
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    let StmtKind::Assign { value, call, .. } = &top.stmts[0].kind else { panic!("assign") };
    assert!(matches!(value, ArgValue::New(c, _, _) if c.raw == "Foo"), "value is New(Foo)");
    // The RHS also carries a constructor CallExpr for arg-checking.
    let call = call.as_ref().expect("ctor call carried");
    assert!(matches!(&call.receiver, Callee::Construct { class } if class.raw == "Foo"));
    assert_eq!(call.args[0].value, ArgValue::Str("abc".into()));
}

#[test]
fn lowers_method_and_static_call_receivers() {
    let src = "<?php\nclass Foo {\n  public function go(): void { $this->m(); self::s(); parent::p(); static::x(); Bar::b(); $v->d(); }\n}\n";
    let tree = SourceTree::parse(src);
    let go = tree
        .scopes()
        .iter()
        .find(|s| matches!(&s.owner, ScopeOwner::Method { method, .. } if method == "go"))
        .unwrap();
    let receivers: Vec<&Callee> = go
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            StmtKind::Call(c) => Some(&c.receiver),
            _ => None,
        })
        .collect();
    assert!(receivers.iter().any(|r| matches!(r, Callee::Method { receiver: Receiver::This, method, .. } if method == "m")));
    assert!(receivers.iter().any(|r| matches!(r, Callee::Static { class: StaticClass::SelfKw, method } if method == "s")));
    assert!(receivers.iter().any(|r| matches!(r, Callee::Static { class: StaticClass::Parent, method } if method == "p")));
    assert!(receivers.iter().any(|r| matches!(r, Callee::Static { class: StaticClass::Static, method } if method == "x")));
    assert!(receivers.iter().any(|r| matches!(r, Callee::Static { class: StaticClass::Named(c), method } if c.raw == "Bar" && method == "b")));
    assert!(receivers.iter().any(|r| matches!(r, Callee::Method { receiver: Receiver::Var(v), method, .. } if v == "v" && method == "d")));
}

#[test]
fn nested_closure_bodies_are_not_scanned() {
    // The echo is inside a closure (separate scope) — not the outer function's origin.
    let src = "<?php function f(): void { $g = function () { echo 1; }; }";
    let tree = SourceTree::parse(src);
    let f = &tree.functions()[0];
    assert!(
        !derive_effect_origins(&f.sites).iter().any(|o| matches!(o, EffectOrigin::Output { .. })),
        "closure-nested echo is not the outer function's effect"
    );
}

/// ADR-0055 amendment (2026-09-26): the structural state constructs are effect
/// origins, one per construct, recorded at the construct itself.
#[test]
fn scans_structural_state_constructs() {
    use steins_syntax::StateConstruct as S;

    /// The state constructs of `f`'s body, each with the source text of its span.
    fn states(body: &str) -> Vec<(S, String)> {
        let src = format!("<?php function f($o, $a, $c): void {{ {body} }}");
        let tree = SourceTree::parse(&src);
        let f = tree.functions().iter().find(|f| f.name == "f").expect("f").clone();
        derive_effect_origins(&f.sites)
            .iter()
            .filter_map(|o| match o {
                EffectOrigin::State { construct, span } => {
                    Some((*construct, src[span.start as usize..span.end as usize].to_owned()))
                }
                _ => None,
            })
            .collect()
    }
    let one = |c: S, text: &str| vec![(c, text.to_owned())];

    assert_eq!(states("global $g;"), one(S::Global, "global $g;"));
    assert_eq!(states("static $n = 0;"), one(S::StaticVar, "static $n = 0;"));
    for sg in steins_syntax::SUPERGLOBALS {
        let access = format!("${sg}");
        assert_eq!(states(&format!("{access}['k'] = 1;")), one(S::Superglobal, &access), "{sg}");
    }
    assert_eq!(states("return;"), vec![], "no construct, no origin");
    // Case matters to PHP, and a variable variable cannot reach a superglobal in a function.
    assert_eq!(states("$_get = 1; $n = '_GET'; $$n;"), vec![]);
    for access in ["self::$p", "static::$p", "Foo::$p", "$c::$p"] {
        assert_eq!(states(&format!("$x = {access};")), one(S::StaticProperty, access), "{access}");
    }
    // `Foo::$_GET` names a property; the superglobal is not read.
    assert_eq!(states("$x = Foo::$_GET;"), one(S::StaticProperty, "Foo::$_GET"));
    for (write, lvalue) in [
        ("$o->p = 1;", "$o->p"),
        ("$o->p .= 'x';", "$o->p"),
        ("$o->p ??= 1;", "$o->p"),
        ("$o->p++;", "$o->p"),
        ("--$o->p;", "$o->p"),
        ("unset($o->p['k']);", "$o->p['k']"),
        ("$o->p[] = 1;", "$o->p[]"),
        ("$o->p['k'] = 1;", "$o->p['k']"),
        ("$a[0]->p = 1;", "$a[0]->p"),
        ("$o->p->q = 1;", "$o->p->q"),
        ("[$o->p, $x] = $a;", "[$o->p, $x]"),
        ("$r = &$o->p;", "$o->p"),
        ("foreach ($a as $o->p) {}", "$o->p"),
        ("foreach ($o->p as &$v) {}", "$o->p"),
    ] {
        assert_eq!(states(write), one(S::PropertyWrite, lvalue), "{write}");
    }
    // A property read, and a property in an offset's index, write nothing.
    assert_eq!(states("$x = $o->p; $a[$o->p] = 1; foreach ($o->p as $v) {}"), vec![]);
}

/// ADR-0055's constructor-creation exemption (#313) as ADR-0108 §4 narrows it, for
/// exhaustiveness only: a `__construct` body's write that replaces or rearranges a slot of
/// literally `$this` whole records nothing; a binding of the slot, a write through an offset
/// of it and a by-reference `foreach` over it stay, as does every other write.
#[test]
fn a_constructor_initializing_this_records_no_property_write() {
    use steins_syntax::StateConstruct as S;

    /// The property writes of method `name`, whose body is `body`, as source text.
    fn writes(name: &str, body: &str) -> Vec<String> {
        let src = format!(
            "<?php class C {{ public $p; public $q = []; public static $s; public function {name}($o, $a) {{ {body} }} }}"
        );
        let tree = SourceTree::parse(&src);
        let m = tree.classes()[0].methods[0].clone();
        derive_effect_origins(&m.sites)
            .iter()
            .filter_map(|o| match o {
                EffectOrigin::State { construct: S::PropertyWrite, span } => {
                    Some(src[span.start as usize..span.end as usize].to_owned())
                }
                _ => None,
            })
            .collect()
    }

    for init in [
        "$this->p = $o;",
        "$this->p .= 'x';",
        "$this->p ??= 1;",
        "$this->p++;",
        "--$this->p;",
        "$this->q[] = 1;",
        "[$this->p, $x] = $a;",
        "foreach ($a as $this->p) {}",
    ] {
        assert_eq!(writes("__construct", init), Vec::<String>::new(), "{init}");
        assert_eq!(writes("__CONSTRUCT", init), Vec::<String>::new(), "{init}, any case");
        assert_eq!(writes("init", init).len(), 1, "{init} outside a constructor");
    }
    for (write, lvalue) in [
        ("$self = $this; $self->p = 1;", "$self->p"),
        ("$o->p = 1;", "$o->p"),
        ("$this->p->q = 1;", "$this->p->q"),
        ("unset($this->p);", "$this->p"),
        ("$r = &$this->p;", "$this->p"),
        ("[$this->p, $o->p] = $a;", "[$this->p, $o->p]"),
        ("$this->p = &$o;", "$this->p"),
        ("$this->q['k'] = &$o;", "$this->q['k']"),
        ("$this->q['k'] = 1;", "$this->q['k']"),
        ("$this->q['k'] += 1;", "$this->q['k']"),
        ("$this->q['k']++;", "$this->q['k']"),
        ("$this->q['k'][] = 1;", "$this->q['k'][]"),
        ("$this->q[] += 1;", "$this->q[]"),
        ("unset($this->q['k']);", "$this->q['k']"),
        ("[$this->q['k']] = $a;", "[$this->q['k']]"),
        ("foreach ($this->q as &$v) { $v = 0; }", "$this->q"),
        ("foreach ($a as &$this->p) {}", "$this->p"),
    ] {
        assert_eq!(writes("__construct", write), [lvalue], "{write}");
    }
    // A by-reference promoted parameter binds its slot before the body runs.
    let src = "<?php class C { public function __construct(public array &$p, public array $q) {} }";
    let tree = SourceTree::parse(src);
    let promoted: Vec<&str> = derive_effect_origins(&tree.classes()[0].methods[0].sites)
        .iter()
        .filter_map(|o| match o {
            EffectOrigin::State { construct: S::PropertyWrite, span } => {
                Some(&src[span.start as usize..span.end as usize])
            }
            _ => None,
        })
        .collect();
    assert_eq!(promoted, ["public array &$p"]);
    let src = "<?php class C { public $p; public function __construct() { $f = function () { $this->p = 1; }; $f(); } }";
    let tree = SourceTree::parse(src);
    let closure_writes = tree.scopes().iter().any(|s| {
        derive_effect_origins(&s.sites).iter().any(|o| matches!(o, EffectOrigin::State { construct: S::PropertyWrite, .. }))
    });
    assert!(closure_writes, "a closure defined in a constructor can run after construction");
}

/// A state construct inside a closure or arrow function belongs to that scope,
/// exactly as an `echo` does.
#[test]
fn a_nested_scope_owns_its_state_constructs() {
    let src = "<?php function f($o): void { $g = function () { global $x; }; $h = fn () => $_GET; }";
    let tree = SourceTree::parse(src);
    let state = |o: &EffectOrigin| matches!(o, EffectOrigin::State { .. });
    assert!(!derive_effect_origins(&tree.functions()[0].sites).iter().any(state), "f owns none of them");
    let owners = tree.scopes().iter().filter(|s| derive_effect_origins(&s.sites).iter().any(state)).count();
    assert_eq!(owners, 2, "the closure and the arrow function each carry their own");
}

#[test]
fn comments_are_exposed_with_kind_span_and_text() {
    let src = "<?php\n// line one\n# hashed\n/* block */\nfunction f(): void {}\n";
    let tree = SourceTree::parse(src);
    let comments = tree.comments();
    assert_eq!(comments.len(), 3, "three comment trivia, got: {comments:?}");
    assert_eq!(comments[0].kind, CommentKind::Line);
    assert!(comments[0].text.contains("line one"));
    assert_eq!(comments[1].kind, CommentKind::Hash);
    assert_eq!(comments[2].kind, CommentKind::Block);
    assert_eq!(tree.position(comments[0].span.start).line, 2);
}

#[test]
fn is_line_leading_distinguishes_trailing_from_own_line() {
    // A comment alone on its line leads; one trailing code does not.
    let src = "<?php\n// leading\n$x = 1; // trailing\n";
    let tree = SourceTree::parse(src);
    let leading = &tree.comments()[0];
    let trailing = &tree.comments()[1];
    assert!(tree.is_line_leading(leading.span.start), "own-line comment leads");
    assert!(!tree.is_line_leading(trailing.span.start), "trailing comment does not lead");
}

// ADR-0043 stage 1: object types, enums, class-const/enum-case values

#[test]
fn object_param_lowers_to_instance_member() {
    // A class hint lowers to a namespace-resolved `Instance` member (ADR-0043):
    // lowercase `fqn` for matching, source-cased `display` for diagnostics.
    let src = "<?php\nnamespace App;\nuse Other\\Bar;\nfunction f(Foo $a, Bar $b, \\Ns\\Baz $c): void {}\n";
    let tree = SourceTree::parse(src);
    let f = &tree.functions()[0];
    let member = |p: usize| match &tree.functions()[0].params[p].ty {
        Some(NativeType { members, nullable: false }) if members.len() == 1 => match &members[0] {
            TypeMember::Instance { fqn, display } => (fqn.clone(), display.clone()),
            other => panic!("expected Instance, got {other:?}"),
        },
        other => panic!("expected single Instance member, got {other:?}"),
    };
    assert_eq!(member(0), ("app\\foo".into(), "App\\Foo".into()));
    assert_eq!(member(1), ("other\\bar".into(), "Other\\Bar".into()));
    // Fully-qualified `\Ns\Baz` passes through: leading `\` trimmed, fqn lowercased.
    assert_eq!(member(2), ("ns\\baz".into(), "Ns\\Baz".into()));
    assert!(f.ret.is_none(), "a `void` return stays unlowered");
}

#[test]
fn object_scalar_union_is_one_shape() {
    // `Foo|null` and `A|B` are now a single union shape mixing objects and scalars.
    let src = "<?php\nfunction f(?Foo $a, int|Bar $b): void {}\n";
    let tree = SourceTree::parse(src);
    let a = tree.functions()[0].params[0].ty.as_ref().unwrap();
    assert!(a.nullable, "`?Foo` is nullable");
    assert_eq!(
        a.members,
        vec![TypeMember::Instance { fqn: "foo".into(), display: "Foo".into() }]
    );
    assert!(a.has_instance());
    let b = tree.functions()[0].params[1].ty.as_ref().unwrap();
    assert_eq!(
        b.members,
        vec![
            TypeMember::Scalar(ScalarType::Int),
            TypeMember::Instance { fqn: "bar".into(), display: "Bar".into() }
        ]
    );
    assert!(b.has_instance(), "a union mixing a scalar and an object is object-bearing");
    assert!(!b.nullable);
}

#[test]
fn self_static_return_lower_parent_param_unlowered_intersection_lowers() {
    // Return-position `self`/`static` lower to a synthesized single-member
    // `Instance` of the enclosing class bound (ADR-0043 amendment, LSB minimum-bound);
    // in *parameter* position they stay unlowered. `A&B` lowers to one `InstanceInter`.
    let src = "<?php\nnamespace App;\nclass C {\n  function a(): self { return $this; }\n  function b(): static { return $this; }\n  function c(parent $p): void {}\n  function d(A&B $x): void {}\n}\n";
    let tree = SourceTree::parse(src);
    let c = tree.classes().iter().find(|d| d.name == "C").unwrap();
    let m = |name: &str| c.methods.iter().find(|m| m.name == name).unwrap();
    let enclosing =
        vec![TypeMember::Instance { fqn: "app\\c".into(), display: "App\\C".into() }];
    let a = m("a").ret.as_ref().expect("self return lowers to the enclosing-class bound");
    assert_eq!(a.members, enclosing, "self bound = enclosing class App\\C");
    assert!(!a.nullable);
    let b = m("b").ret.as_ref().expect("static return lowers to the enclosing-class bound");
    assert_eq!(b.members, enclosing, "static bound = enclosing class App\\C");
    assert!(!b.nullable);
    assert!(m("c").params[0].ty.is_none(), "parent param stays None");
    let d = m("d").params[0].ty.as_ref().expect("A&B lowers to an intersection member");
    assert_eq!(
        d.members,
        vec![TypeMember::InstanceInter(vec![
            ClassRef { fqn: "app\\a".into(), display: "App\\A".into() },
            ClassRef { fqn: "app\\b".into(), display: "App\\B".into() },
        ])],
        "A&B → one conjunctive InstanceInter member with both resolved classes"
    );
    assert!(!d.nullable);
    assert!(d.has_instance(), "an intersection member is object-bearing");
}

#[test]
fn enum_lowered_with_backing_and_cases() {
    // A backed enum records backing scalar, cases, and interfaces; final, is_enum.
    let src = "<?php\nnamespace App;\nenum Suit: string implements HasLabel {\n  case Hearts = 'H';\n  case Spades = 'S';\n}\n";
    let tree = SourceTree::parse(src);
    let e = tree.classes().iter().find(|d| d.name == "Suit").unwrap();
    assert!(e.is_enum && e.is_final && !e.is_interface);
    assert_eq!(e.fqn, "app\\suit");
    assert_eq!(e.enum_backing, Some(ScalarType::String));
    assert_eq!(e.enum_cases.len(), 2);
    assert_eq!(e.enum_cases[0].name, "Hearts");
    assert_eq!(e.enum_cases[0].value, Some(ArgValue::Str("H".into())));
    assert_eq!(e.implements.len(), 1, "the implemented interface is recorded");
    assert!(e.methods.is_empty(), "enum method bodies are not lowered in v1");
    let src2 = "<?php\nenum Dir { case Up; case Down; }\n";
    let tree2 = SourceTree::parse(src2);
    let d = tree2.classes().iter().find(|d| d.name == "Dir").unwrap();
    assert!(d.is_enum && d.enum_backing.is_none());
    assert_eq!(d.enum_cases.len(), 2);
    assert!(d.enum_cases[0].value.is_none(), "a unit case has no backed value");
}

#[test]
fn class_const_access_lowers_to_class_const_value() {
    // `Class::CONST`/`Enum::Case` lower to the uniform ClassConst value, not erased to Other.
    let src = "<?php\nf(Foo::BAR, self::BAZ, $x::DYN, Suit::Hearts);\n";
    let tree = SourceTree::parse(src);
    let args = &tree.calls()[0].args;
    match &args[0].value {
        ArgValue::ClassConst(_, name) => assert_eq!(name, "BAR"),
        other => panic!("expected ClassConst, got {other:?}"),
    }
    match &args[1].value {
        ArgValue::ClassConst(_, name) => assert_eq!(name, "BAZ"),
        other => panic!("expected ClassConst for self::BAZ, got {other:?}"),
    }
    // A dynamic class expression `$x::DYN` is not statically named → Other.
    assert_eq!(args[2].value, ArgValue::Other);
    match &args[3].value {
        ArgValue::ClassConst(_, name) => assert_eq!(name, "Hearts"),
        other => panic!("expected ClassConst, got {other:?}"),
    }
}

// ADR-0046 §2: dynamism sites (eval / include / require)

use steins_syntax::{DynamismKind, IncludePath};

#[test]
fn eval_is_collected_as_a_dynamism_site() {
    let tree = SourceTree::parse("<?php\neval('foo(42)');\n");
    assert!(tree.contains_eval());
    let sites = tree.dynamism_sites();
    assert_eq!(sites.len(), 1);
    assert!(matches!(sites[0].kind, DynamismKind::Eval));
    // The site's starting line is the vouching key.
    assert_eq!(tree.position(sites[0].span.start).line, 2);
}

#[test]
fn eval_inside_a_function_body_is_collected_file_wide() {
    // Unlike the per-scope poison flag, dynamism collection descends into bodies.
    let tree = SourceTree::parse("<?php\nfunction f() { eval('x();'); }\n");
    assert!(tree.contains_eval());
    assert_eq!(tree.dynamism_sites().len(), 1);
}

#[test]
fn include_path_shapes_lower_as_expected() {
    let cases: &[(&str, IncludePath)] = &[
        ("<?php require 'inc/util.php';", IncludePath::Literal("inc/util.php".to_owned())),
        ("<?php include_once __DIR__ . '/a.php';", IncludePath::DirRelative("/a.php".to_owned())),
        ("<?php require __DIR__ . '/a' . '/b.php';", IncludePath::DirRelative("/a/b.php".to_owned())),
        ("<?php require 'a' . 'b.php';", IncludePath::Literal("ab.php".to_owned())),
        ("<?php require $page;", IncludePath::Unproven),
        ("<?php require dirname(__FILE__) . '/x.php';", IncludePath::Unproven),
    ];
    for (src, want) in cases {
        let tree = SourceTree::parse(src);
        let sites = tree.dynamism_sites();
        assert_eq!(sites.len(), 1, "`{src}`");
        match &sites[0].kind {
            DynamismKind::Include(ip) => assert_eq!(ip, want, "`{src}`"),
            other => panic!("`{src}`: expected include, got {other:?}"),
        }
    }
}

#[test]
fn all_four_import_keywords_are_collected() {
    let tree = SourceTree::parse(
        "<?php\ninclude 'a.php';\ninclude_once 'b.php';\nrequire 'c.php';\nrequire_once 'd.php';\n",
    );
    assert_eq!(tree.dynamism_sites().len(), 4);
    assert!(!tree.contains_eval());
}

#[test]
fn a_clean_file_has_no_dynamism_sites() {
    let tree = SourceTree::parse("<?php\nfunction f(int $x): int { return $x; }\nf(1);\n");
    assert!(tree.dynamism_sites().is_empty());
    assert!(!tree.contains_eval());
}

// ADR-0049 §5: trait names into the class-like index

#[test]
fn trait_enters_the_class_like_index_as_a_name() {
    let tree = SourceTree::parse("<?php\nnamespace App;\ntrait Greet { public function hi(): void {} }\n");
    let t = class(&tree, "Greet");
    assert!(t.is_trait, "trait carries is_trait");
    assert!(!t.is_interface && !t.is_enum);
    assert_eq!(t.fqn, "app\\greet", "trait FQN is indexed lowercase");
    let names: Vec<&str> = t.methods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["hi"], "trait members are lowered (ADR-0105)");
    assert!(!t.conditional, "a top-level namespaced trait is unconditional");
}

// ADR-0105: trait, enum and anonymous-class members and scopes

#[test]
fn trait_enum_and_anonymous_method_bodies_get_scopes() {
    let src = "<?php\nnamespace App;\ntrait T { public function t(): self { return $this; } abstract function a(); }\n\
               enum E { case A; public function e(): int { return 1; } }\n\
               $o = new class { public function n(int $x): int { return $x; } };\n";
    let tree = SourceTree::parse(src);
    let owners: Vec<&ScopeOwner> = tree.scopes().iter().map(|s| &s.owner).collect();
    assert!(owners.iter().any(|o| matches!(o, ScopeOwner::TraitMethod { class, method }
        if class == "App\\T" && method == "t")), "{owners:?}");
    assert!(owners.iter().any(|o| matches!(o, ScopeOwner::Method { class, method }
        if class == "App\\E" && method == "e")), "{owners:?}");
    let anon = tree
        .scopes()
        .iter()
        .find(|s| matches!(&s.owner, ScopeOwner::AnonMethod { method, .. } if method == "n"))
        .expect("an anonymous class's method gets a scope");
    assert_eq!(anon.params.len(), 1, "its parameters ride on the scope");
    assert!(anon.ret_ty.is_some(), "and its native return type");
    // The abstract trait method has no body, and so no scope; it is a lowered member.
    let t = class(&tree, "T");
    let names: Vec<&str> = t.methods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["t", "a"]);
    // `self` in a trait names the importer: no bound is stamped.
    assert!(t.methods[0].ret.is_none(), "{:?}", t.methods[0].ret);
    let e = class(&tree, "E");
    assert_eq!(e.methods.len(), 1, "an enum's methods are lowered");
}

#[test]
fn a_trait_use_with_an_adaptation_is_marked() {
    let src = "<?php\ntrait T { function m() {} }\nclass A { use T; }\nclass B { use T {} }\nclass C { use T { m as n; } }\n";
    let tree = SourceTree::parse(src);
    assert!(!class(&tree, "A").trait_adapted);
    assert!(!class(&tree, "B").trait_adapted, "an empty block adapts nothing");
    assert!(class(&tree, "C").trait_adapted);
}

#[test]
fn a_trait_adaptation_gives_its_names() {
    let src = "<?php\ntrait T { function m() {} function o() {} }\nclass A { use T { T::m /* x */ AS h; o as protected; o as private p; } }\nclass B { use T, U { T::m insteadof U; } }\n$o = new class { use T { m as n; } };\n";
    let tree = SourceTree::parse(src);
    let of = |aliases: &[steins_syntax::TraitAlias]| -> Vec<(String, String)> {
        aliases.iter().map(|a| (a.method.clone(), a.alias.clone())).collect()
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(of(&class(&tree, "A").trait_aliases), [pair("m", "h"), pair("o", "p")]);
    assert!(class(&tree, "B").trait_aliases.is_empty());
    assert_eq!(of(&tree.anonymous_class_edges()[0].trait_aliases), [pair("m", "n")]);
}

/// Each with what `ReflectionFunctionAbstract::getDocComment` gives (PHP 8.6.1).
#[test]
fn a_docblock_php_reflects_and_the_declaration_does_not_adopt_is_kept() {
    let reflected = |src: &str| -> Vec<String> {
        let tree = SourceTree::parse(&format!("<?php\n{src}\n"));
        tree.reflected_docs().iter().map(|d| d.text.clone()).collect()
    };
    let none: [&str; 0] = [];
    assert_eq!(reflected("/** a */ function f() {}"), none, "adopted");
    assert_eq!(reflected("/** a */ // x\nfunction f() {}"), ["/** a */"]);
    assert_eq!(reflected("#[X] /** a */ function f() {}"), ["/** a */"]);
    assert_eq!(reflected("function /** a */ f() {}"), ["/** a */"]);
    assert_eq!(reflected("/** a */ #[X] /** b */ function f() {}"), ["/** b */"]);
    assert_eq!(reflected("function f /** a */ (/** b */ $x) /** c */ {}"), none);
    assert_eq!(reflected("/** a */ $x = 1; function f() {}"), none);
    assert_eq!(reflected("class A { public /** a */ function m() {} }"), ["/** a */"]);
    assert_eq!(reflected("class A /** a */ extends B /** b */ {}"), ["/** b */"]);
    assert_eq!(reflected("class A { /** a */ }"), none);
    assert_eq!(reflected("$f = static /** a */ fn () => 1;"), ["/** a */"]);
    assert_eq!(reflected("$o = new class { /** a */ function m() {} };"), ["/** a */"]);
}

#[test]
fn a_new_by_a_keyword_keeps_its_class() {
    let src = "<?php\nclass A { function m() { return [new /* x */ SELF(new static), new parent, new A]; } }\n";
    let tree = SourceTree::parse(src);
    let at = |text: &str| {
        let start = src.find(text).expect("the source holds it") as u32;
        tree.keyword_new_at(steins_syntax::Span { start, end: start + text.len() as u32 })
    };
    assert_eq!(at("new /* x */ SELF(new static)"), Some(&StaticClass::SelfKw));
    assert_eq!(at("new static"), Some(&StaticClass::Static));
    assert_eq!(at("new parent"), Some(&StaticClass::Parent));
    assert_eq!(at("new A"), None);
}

// ADR-0049 A2i: the conditional flag

#[test]
fn top_level_and_namespaced_declarations_are_unconditional() {
    let tree = SourceTree::parse("<?php\nclass A {}\nnamespace N;\nclass B {}\n");
    assert!(!class(&tree, "A").conditional);
    assert!(!class(&tree, "B").conditional);
}

#[test]
fn a_braced_namespace_body_is_unconditional_like_an_unbraced_one() {
    // ADR-0049 A2i, issue #973: `namespace A { … }` is the same declaration scope
    // as `namespace A;`. The braced body is a `Block` node, and before the fix it
    // tainted every declaration beneath it.
    let braced = SourceTree::parse(
        "<?php\nnamespace A {\n  class C {}\n  function f(): void {}\n}\nnamespace {\n  class G {}\n}\n",
    );
    let unbraced = SourceTree::parse("<?php\nnamespace A;\nclass C {}\nfunction f(): void {}\n");
    assert!(!class(&braced, "C").conditional, "a class in a braced namespace is unconditional");
    assert!(!class(&braced, "G").conditional, "a class in a braced global namespace is unconditional");
    assert!(!braced.functions()[0].conditional, "a function in a braced namespace is unconditional");
    assert_eq!(class(&braced, "C").conditional, class(&unbraced, "C").conditional);
    assert_eq!(braced.functions()[0].conditional, unbraced.functions()[0].conditional);
}

#[test]
fn a_declaration_under_a_statement_in_a_braced_namespace_stays_conditional() {
    // The fix admits the namespace BODY, not the statements in it: an `if` inside
    // the braces still makes its class conditional, exactly as it does unbraced.
    let tree = SourceTree::parse(
        "<?php\nnamespace A {\n  if (!class_exists('C')) {\n    class C {}\n  }\n}\n",
    );
    assert!(class(&tree, "C").conditional, "a class inside `if` in a braced namespace is conditional");
}

#[test]
fn a_function_in_a_top_level_bare_block_is_hoisted_like_php_hoists_it() {
    // PHP's `zend_compile_top_stmt` recurses into a statement list, so a `{ … }`
    // at file level declares its functions at compile time (verified on PHP 8.5:
    // a call above the block succeeds). Admitting `Block` lowers them as such.
    let tree = SourceTree::parse("<?php\n{ function hoisted(): int { return 1; } }\n");
    assert!(!tree.functions()[0].conditional);
}

#[test]
fn a_class_guarded_by_class_exists_is_conditional() {
    let tree = SourceTree::parse(
        "<?php\nif (!class_exists('C')) {\n  class C {}\n}\n",
    );
    assert!(class(&tree, "C").conditional, "a class inside `if` is conditional");
}

#[test]
fn declarations_inside_a_function_body_are_conditional() {
    let tree = SourceTree::parse(
        "<?php\nfunction boot(): void {\n  class Inner {}\n  interface I {}\n  enum E {}\n  trait T {}\n}\n",
    );
    for name in ["Inner", "I", "E", "T"] {
        assert!(class(&tree, name).conditional, "{name} inside a function body is conditional");
    }
}

// ADR-0049 §2: class_alias edges + non-literal dam sites

use steins_syntax::ClassAliasEdge;

#[test]
fn literal_class_alias_lowers_to_an_edge() {
    let tree = SourceTree::parse("<?php\nclass_alias('App\\\\Legacy', 'App\\\\Modern');\n");
    let edges = tree.class_alias_edges();
    assert_eq!(edges.len(), 1);
    let ClassAliasEdge { alias_fqn, target_fqn, .. } = &edges[0];
    // arg 0 = existing target, arg 1 = new alias name; both lowercase FQN.
    assert_eq!(target_fqn, "app\\legacy");
    assert_eq!(alias_fqn, "app\\modern");
    // A literal alias is NOT a dynamism/dam site.
    assert!(tree.dynamism_sites().is_empty());
}

#[test]
fn fully_qualified_class_alias_is_recognized() {
    let tree = SourceTree::parse("<?php\n\\class_alias('A', 'B');\n");
    assert_eq!(tree.class_alias_edges().len(), 1);
    assert!(tree.dynamism_sites().is_empty());
}

#[test]
fn non_literal_class_alias_is_a_dynamism_site() {
    // A computed target/alias cannot mint an edge — it is a runtime name mint.
    let tree = SourceTree::parse("<?php\nclass_alias($src, 'B');\n");
    assert!(tree.class_alias_edges().is_empty());
    let sites = tree.dynamism_sites();
    assert_eq!(sites.len(), 1);
    assert!(matches!(sites[0].kind, DynamismKind::ClassAlias));
}

// Issue #36: `X::class` is compile-time — mints an edge, not a dam

/// The single edge a source lowers to, as `(target_fqn, alias_fqn)`, asserting the
/// call left no dam site behind. Panics unless there is exactly one edge.
fn only_edge(tree: &SourceTree) -> (String, String) {
    assert!(tree.dynamism_sites().is_empty(), "unexpected dam site: {:?}", tree.dynamism_sites());
    let edges = tree.class_alias_edges();
    assert_eq!(edges.len(), 1, "{edges:?}");
    (edges[0].target_fqn.clone(), edges[0].alias_fqn.clone())
}

/// Whether a source dams (a `ClassAlias` dynamism site, no edge).
fn alias_dams(src: &str) -> bool {
    let tree = SourceTree::parse(src);
    tree.class_alias_edges().is_empty()
        && tree.dynamism_sites().iter().any(|s| matches!(s.kind, DynamismKind::ClassAlias))
}

#[test]
fn class_const_target_lowers_to_an_edge() {
    // Minimal repro: `X::class` is compiler-resolved — an alias edge, not a runtime mint.
    let tree = SourceTree::parse("<?php\nclass Thing {}\nclass_alias(Thing::class, 'Legacy_Thing');\n");
    assert_eq!(only_edge(&tree), ("thing".to_owned(), "legacy_thing".to_owned()));
}

#[test]
fn class_const_in_either_or_both_positions_lowers_to_an_edge() {
    // The alias position too — `class_alias('A', B::class)` is equally compile-time.
    let tree = SourceTree::parse("<?php\nclass_alias('A', B::class);\n");
    assert_eq!(only_edge(&tree), ("a".to_owned(), "b".to_owned()));
    let tree = SourceTree::parse("<?php\nclass_alias(A::class, B::class);\n");
    assert_eq!(only_edge(&tree), ("a".to_owned(), "b".to_owned()));
}

#[test]
fn class_const_target_resolves_through_the_namespace_context() {
    // `X::class` follows class-name resolution, unlike a literal (runtime FQN as-written).
    let tree = SourceTree::parse("<?php\nnamespace App;\nclass Thing {}\nclass_alias(Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("app\\thing".to_owned(), "legacy".to_owned()));
    // …a fully-qualified spelling escapes it…
    let tree = SourceTree::parse("<?php\nnamespace App;\nclass_alias(\\Other\\Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("other\\thing".to_owned(), "legacy".to_owned()));
    // …and `namespace\X` resolves against the namespace without doubling it.
    let tree = SourceTree::parse("<?php\nnamespace App;\nclass_alias(namespace\\Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("app\\thing".to_owned(), "legacy".to_owned()));
}

#[test]
fn class_const_target_resolves_through_use_imports() {
    // Plain, aliased, GROUPED `use` — grouped previously mis-resolved to the fallback ns.
    let tree = SourceTree::parse("<?php\nuse Vendor\\Pkg\\Thing;\nclass_alias(Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("vendor\\pkg\\thing".to_owned(), "legacy".to_owned()));
    let tree = SourceTree::parse("<?php\nuse Vendor\\Pkg\\Thing as T;\nclass_alias(T::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("vendor\\pkg\\thing".to_owned(), "legacy".to_owned()));
    let tree = SourceTree::parse("<?php\nuse Vendor\\{Pkg\\Thing, Other};\nclass_alias(Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("vendor\\pkg\\thing".to_owned(), "legacy".to_owned()));
    // A qualified reference imports on its FIRST segment only.
    let tree = SourceTree::parse("<?php\nuse Vendor\\Pkg;\nclass_alias(Pkg\\Thing::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("vendor\\pkg\\thing".to_owned(), "legacy".to_owned()));
}

#[test]
fn class_const_on_an_unresolvable_name_still_lowers_to_an_edge() {
    // `X::class` neither autoloads nor requires `X` to exist (PHP 8.0+), so lowering
    // is unconditional; an edge to an absent target costs nothing and must not dam.
    let tree = SourceTree::parse("<?php\nclass_alias(NeverDeclared::class, 'Legacy');\n");
    assert_eq!(only_edge(&tree), ("neverdeclared".to_owned(), "legacy".to_owned()));
}

#[test]
fn self_static_and_parent_class_still_dam() {
    // `static::class` is late-static-bound (unknowable here); `self`/`parent::class`
    // need lexical-class context this walk lacks. All three keep damming (sound).
    for kw in ["self", "static", "parent"] {
        let src = format!(
            "<?php\nclass C extends P {{ public function f(): void {{ class_alias({kw}::class, 'Legacy'); }} }}\n"
        );
        assert!(alias_dams(&src), "{kw}::class must dam");
    }
}

#[test]
fn genuinely_runtime_alias_names_still_dam() {
    // Widening stops at `::class`; anything run-time-minted — variable, concat,
    // call, constant, dynamic expression/name — keeps damming.
    for src in [
        "<?php\nclass_alias($src, 'B');\n",
        "<?php\nclass_alias('A', $dst);\n",
        "<?php\nclass_alias(Thing::class . 'Suffix', 'B');\n",
        "<?php\nclass_alias('Prefix' . Thing::class, 'B');\n",
        "<?php\nclass_alias(get_class($o), 'B');\n",
        "<?php\nclass_alias(TARGET_CLASS, 'B');\n",
        "<?php\nclass_alias($cls::class, 'B');\n",
        "<?php\nclass_alias(Thing::{$k}, 'B');\n",
        "<?php\nclass_alias(Thing::NAME, 'B');\n",
        "<?php\nclass_alias(...$args);\n",
        "<?php\nclass_alias(alias: 'B', class: A::class);\n",
    ] {
        assert!(alias_dams(src), "must dam: {src}");
    }
}

// Issue #30: the opaque-construct inventory behind the poison flag

use steins_syntax::{OpaqueConstruct, ReflectionKind};

/// The give-up-list constructs of the top-level scope, in source order.
fn top_opaque(src: &str) -> Vec<OpaqueConstruct> {
    let tree = SourceTree::parse(src);
    let top = tree.scopes().iter().find(|s| s.function_name.is_none()).unwrap();
    top.opaque.iter().map(|s| s.construct).collect()
}

#[test]
fn every_poison_marker_names_itself_in_the_inventory() {
    // Same sources as `poison_markers_are_detected`, asserting WHICH construct is recognized.
    for (src, want) in [
        ("<?php $r = &$w; width($w);", OpaqueConstruct::ReferenceAssign),
        ("<?php extract($d); width($w);", OpaqueConstruct::Extract),
        ("<?php compact('w'); width($w);", OpaqueConstruct::Compact),
        ("<?php global $w; width($w);", OpaqueConstruct::Global),
        ("<?php static $w = 1; width($w);", OpaqueConstruct::StaticVar),
        ("<?php $$w = 1; width($w);", OpaqueConstruct::VariableVariable),
        ("<?php $f = function () use (&$w) {}; width($w);", OpaqueConstruct::ByRefCapture),
        ("<?php eval($c);", OpaqueConstruct::Eval),
        ("<?php include $p;", OpaqueConstruct::Include),
        ("<?php include_once $p;", OpaqueConstruct::Include),
        ("<?php require $p;", OpaqueConstruct::Include),
        ("<?php require_once $p;", OpaqueConstruct::Include),
    ] {
        assert_eq!(top_opaque(src), vec![want], "`{src}`");
    }
}

#[test]
fn the_poison_flag_is_the_inventory_being_non_empty() {
    // Anti-drift invariant: flag and inventory come from one walk, so they cannot disagree.
    let tree = SourceTree::parse(
        "<?php\n\
         function clean(int $a): int { return $a; }\n\
         function dirty(array $r): void { extract($r); }\n\
         $f = function () use (&$t) {};\n\
         $g = fn($n) => eval($n);\n\
         class C { public function m(): void { global $x; } }\n",
    );
    assert!(tree.scopes().len() >= 5, "scopes: {}", tree.scopes().len());
    for scope in tree.scopes() {
        assert_eq!(scope.poisoned, !scope.opaque.is_empty(), "{:?}", scope.owner);
    }
    let poisoned = tree.scopes().iter().filter(|s| s.poisoned).count();
    // Top level is poisoned too: by-ref `use (&$t)` aliases one of ITS locals (ADR-0033).
    assert_eq!(poisoned, 5, "top level + dirty + the closure + the arrow fn + C::m");
}

#[test]
fn a_clean_scope_carries_no_sites() {
    let tree = SourceTree::parse("<?php\nfunction f(int $x): int { return $x; }\nf(1);\n");
    assert!(tree.scopes().iter().all(|s| s.opaque.is_empty() && !s.poisoned));
}

#[test]
fn a_byref_capture_is_a_site_on_both_scopes() {
    // One aliasing fact, two scopes (ADR-0033): both enclosing and closure must name it.
    let tree = SourceTree::parse("<?php\n$t = 0;\n$f = function () use (&$t) { $t++; };\n");
    let sites: Vec<OpaqueConstruct> =
        tree.scopes().iter().flat_map(|s| s.opaque.iter().map(|o| o.construct)).collect();
    assert_eq!(sites, vec![OpaqueConstruct::ByRefCapture, OpaqueConstruct::ByRefCapture]);
}

#[test]
fn a_nested_scopes_construct_belongs_to_that_scope_only() {
    // A function body's `extract` poisons the function, never the top level.
    let tree = SourceTree::parse("<?php\nfunction f(array $r): void { extract($r); }\n$w = 1;\n");
    assert!(top_opaque("<?php\nfunction f(array $r): void { extract($r); }\n$w = 1;\n").is_empty());
    let f = tree.scopes().iter().find(|s| s.function_name.as_deref() == Some("f")).unwrap();
    assert_eq!(f.opaque.iter().map(|o| o.construct).collect::<Vec<_>>(), vec![OpaqueConstruct::Extract]);
}

#[test]
fn every_construct_kind_has_a_label() {
    // `ALL` sits beside an exhaustive `label` match; pins the pair so a variant can't vanish.
    assert_eq!(OpaqueConstruct::ALL.len(), 10);
    let mut labels: Vec<&str> = OpaqueConstruct::ALL.iter().map(|c| c.label()).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), OpaqueConstruct::ALL.len(), "labels must be distinct");
}

// Issue #30: reflection-driven invocation (report-only, admitted guess)

fn reflection_kinds(src: &str) -> Vec<ReflectionKind> {
    SourceTree::parse(src).reflection_sites().iter().map(|s| s.kind).collect()
}

#[test]
fn invoke_and_new_instance_shapes_are_inventoried() {
    for (src, want) in [
        ("<?php $m->invoke($o);", ReflectionKind::Invoke),
        ("<?php $m->invokeArgs($o, $a);", ReflectionKind::Invoke),
        ("<?php $c->newInstance();", ReflectionKind::NewInstance),
        ("<?php $c->newInstanceArgs($a);", ReflectionKind::NewInstance),
        ("<?php $c->newInstanceWithoutConstructor();", ReflectionKind::NewInstance),
        ("<?php $c?->invoke($o);", ReflectionKind::Invoke),
    ] {
        assert_eq!(reflection_kinds(src), vec![want], "`{src}`");
    }
    // `__invoke` is not the `invoke` prefix, and an unrelated method is not a site.
    assert!(reflection_kinds("<?php $c->__invoke(); $o->render();").is_empty());
}

#[test]
fn closure_bind_counts_only_a_computed_scope() {
    assert_eq!(
        reflection_kinds("<?php \\Closure::bind($fn, $o, $scope);"),
        vec![ReflectionKind::ClosureBindComputedScope]
    );
    // A statically named scope resolves — nothing is hidden from the analyzer.
    for literal in [
        "<?php Closure::bind($fn, $o, 'App\\\\Legacy');",
        "<?php Closure::bind($fn, $o, Legacy::class);",
        "<?php Closure::bind($fn, $o, null);",
        "<?php Closure::bind($fn, $o);",
        "<?php Other::bind($fn, $o, $scope);",
    ] {
        assert!(reflection_kinds(literal).is_empty(), "`{literal}`");
    }
}

#[test]
fn func_get_args_counts_only_under_a_typed_signature() {
    // A parameter hint is a claim about the argument list; so is a return hint.
    for src in [
        "<?php function f(int $a) { return func_get_args(); }",
        "<?php function f($a): array { return func_get_args(); }",
        "<?php class C { public function m(int $a) { return func_get_args(); } }",
        "<?php $f = function (int $a) { return func_get_args(); };",
        "<?php $f = fn(int $a) => func_get_args();",
    ] {
        assert_eq!(
            reflection_kinds(src),
            vec![ReflectionKind::FuncGetArgsInTypedSignature],
            "`{src}`"
        );
    }
    // No hint anywhere: the signature claims nothing, so nothing is contradicted.
    for src in [
        "<?php function f($a) { return func_get_args(); }",
        "<?php func_get_args();",
        // Nearest function-like decides: an untyped closure in a typed method is untyped.
        "<?php class C { public function m(int $a): array { $f = function () { return func_get_args(); }; return []; } }",
    ] {
        assert!(reflection_kinds(src).is_empty(), "`{src}`");
    }
}

#[test]
fn reflection_sites_poison_nothing() {
    // Report-only: recognizing a reflective call must not change a single analysis decision.
    let tree = SourceTree::parse("<?php\nfunction f(\\ReflectionMethod $m, object $o): mixed {\n  return $m->invoke($o);\n}\n");
    assert_eq!(tree.reflection_sites().len(), 1);
    assert!(tree.scopes().iter().all(|s| !s.poisoned));
    assert!(tree.dynamism_sites().is_empty());
}

/// A multibyte method name must not panic reflection-site lowering (issue #30):
/// `name[..11]` isn't a char boundary. Found running the analyzer over ec-cube's
/// Japanese-named domain methods — real code, not a fuzzer artifact.
#[test]
fn multibyte_method_names_do_not_panic_reflection_lowering() {
    let src = "<?php\n\
        $q->キャンセル処理を実行する();\n\
        $q->invoke何か();\n\
        $q->newInstance生成();\n\
        $q->invokeHandler();\n";
    let tree = steins_syntax::SourceTree::parse(src);
    // ASCII-prefixed calls still classify; the multibyte-led one is not a reflection site.
    assert!(tree.parse_errors().is_empty());
}

/// A function scope carries the FQN of its declaration (issue #925): two functions of one
/// simple name in different namespaces of one file are told apart by it, and it folds onto
/// `FunctionDecl::fqn` — the key every lookup of "the declaration of this scope" matches.
#[test]
fn a_function_scope_carries_its_namespaced_fqn() {
    for (src, global) in [
        (
            "<?php\nnamespace One { function F() {} }\nnamespace Two { function f() {} }\n\
             namespace { function f() {} }\n",
            true,
        ),
        ("<?php\nnamespace One;\nfunction F() {}\nnamespace Two;\nfunction f() {}\n", false),
    ] {
        let tree = SourceTree::parse(src);
        let owners: Vec<(&str, &str)> = tree
            .scopes()
            .iter()
            .filter_map(|s| match &s.owner {
                ScopeOwner::Function { name, fqn } => Some((name.as_str(), fqn.as_str())),
                _ => None,
            })
            .collect();
        let mut want = vec![("F", "One\\F"), ("f", "Two\\f")];
        let mut want_fqn = vec!["one\\f", "two\\f"];
        if global {
            want.push(("f", "f"));
            want_fqn.push("f");
        }
        assert_eq!(owners, want, "{src}");
        let folded: Vec<&str> = tree.functions().iter().map(|f| f.fqn.as_str()).collect();
        assert_eq!(folded, want_fqn, "{src}");
        let scope_names: Vec<&str> =
            tree.scopes().iter().filter_map(|s| s.function_name.as_deref()).collect();
        assert_eq!(scope_names, want.iter().map(|(_, f)| *f).collect::<Vec<_>>(), "{src}");
    }
}
