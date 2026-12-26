//! Syntax-layer acceptance tests for the closure wave (ADR-0033): closures,
//! arrow functions, and first-class callables lower to `ArgValue::Closure` with
//! their own `ScopeOwner::Closure` scope; by-ref `use (&$x)` poisons, by-value doesn't.

use steins_syntax::{
    ArgValue, Callee, ClosureRef, Receiver, Scope, ScopeOwner, SourceTree, StmtKind,
    derive_effect_origins, derive_throw_origins,
};

/// The closure scopes in a parsed file (ADR-0033 own-scope discipline).
fn closure_scopes(tree: &SourceTree) -> Vec<&Scope> {
    tree.scopes()
        .iter()
        .filter(|s| matches!(s.owner, ScopeOwner::Closure { .. }))
        .collect()
}

/// The `ArgValue` assigned to `$var` in the top-level scope's trace.
fn assigned_value<'a>(tree: &'a SourceTree, var: &str) -> Option<&'a ArgValue> {
    tree.scopes().iter().find_map(|s| {
        s.stmts.iter().find_map(|st| match &st.kind {
            StmtKind::Assign { var: v, value, .. } if v == var => Some(value),
            _ => None,
        })
    })
}

#[test]
fn closure_expression_lowers_to_closure_value_with_own_scope() {
    let src = "<?php\n$f = function () { return 1; };\n";
    let tree = SourceTree::parse(src);
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::Anonymous { captures, .. })) => {
            assert!(captures.is_empty(), "no use() → no captures");
        }
        other => panic!("expected Closure value, got {other:?}"),
    }
    assert_eq!(closure_scopes(&tree).len(), 1, "one closure scope");
}

#[test]
fn arrow_function_lowers_and_auto_captures_free_vars() {
    let src = "<?php\n$x = 1;\n$f = fn () => $x;\n";
    let tree = SourceTree::parse(src);
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::Anonymous { captures, .. })) => {
            assert_eq!(captures, &vec!["x".to_owned()], "arrow captures free var $x");
        }
        other => panic!("expected Closure value, got {other:?}"),
    }
    assert_eq!(closure_scopes(&tree).len(), 1);
}

#[test]
fn arrow_params_are_not_captures() {
    let src = "<?php\n$f = fn (int $w) => width($w);\n";
    let tree = SourceTree::parse(src);
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::Anonymous { captures, .. })) => {
            assert!(captures.is_empty(), "$w is a param, not a capture: {captures:?}");
        }
        other => panic!("expected Closure value, got {other:?}"),
    }
    let cs = closure_scopes(&tree);
    assert_eq!(cs.len(), 1);
    assert_eq!(cs[0].params.len(), 1);
    assert_eq!(cs[0].params[0].name, "w");
    assert!(cs[0].params[0].ty.is_some(), "int $w param has a native type");
}

#[test]
fn closure_use_by_value_records_captures() {
    let src = "<?php\n$a = 1; $b = 2;\n$f = function () use ($a, $b) { return $a; };\n";
    let tree = SourceTree::parse(src);
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::Anonymous { captures, .. })) => {
            assert_eq!(captures, &vec!["a".to_owned(), "b".to_owned()]);
        }
        other => panic!("expected Closure value, got {other:?}"),
    }
}

#[test]
fn by_ref_use_poisons_enclosing_and_closure_scope() {
    let src = "<?php\n$x = 1;\n$f = function () use (&$x) { return $x; };\n";
    let tree = SourceTree::parse(src);
    let top = tree
        .scopes()
        .iter()
        .find(|s| matches!(s.owner, ScopeOwner::TopLevel))
        .unwrap();
    assert!(top.poisoned, "by-ref use poisons the enclosing scope");
    let cs = closure_scopes(&tree);
    assert_eq!(cs.len(), 1);
    assert!(cs[0].poisoned, "by-ref use poisons the closure's own scope");
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::Anonymous { captures, .. })) => {
            assert!(captures.is_empty(), "by-ref use is not a by-value capture");
        }
        other => panic!("expected Closure value, got {other:?}"),
    }
}

#[test]
fn first_class_callable_lowers_to_function_name() {
    let src = "<?php\n$f = strtolower(...);\n";
    let tree = SourceTree::parse(src);
    match assigned_value(&tree, "f") {
        Some(ArgValue::Closure(ClosureRef::FunctionName(n))) => {
            assert_eq!(n.simple(), "strtolower");
        }
        other => panic!("expected first-class callable, got {other:?}"),
    }
    assert_eq!(closure_scopes(&tree).len(), 0);
}

/// Issue #1178: the callee of the call written the same way; no variable, no value.
#[test]
fn method_first_class_callable_lowers_to_its_callee() {
    let src = "<?php
$f = $obj->m(...); $g = Foo::m(...); $h = $a->b->m(...); $i = (new Foo())->m(...); $j = $o->$m(...);
";
    let tree = SourceTree::parse(src);
    let callee = |var: &str| match assigned_value(&tree, var) {
        Some(ArgValue::Closure(ClosureRef::Method(callee))) => Some((**callee).clone()),
        _ => None,
    };
    assert!(matches!(
        callee("f"),
        Some(Callee::Method { receiver: Receiver::Var(v), method, nullsafe: false })
            if v == "obj" && method == "m"
    ));
    assert!(matches!(callee("g"), Some(Callee::Static { method, .. }) if method == "m"));
    for var in ["h", "i", "j"] {
        assert!(matches!(assigned_value(&tree, var), Some(ArgValue::Other)), "{var}");
    }
}

/// Issue #633: a call of a callable value keeps its callee and arguments in value position.
#[test]
fn a_call_of_a_callable_value_is_carried_in_value_position() {
    let src = "<?php
$a = $f(1); $b = (fn () => 1)(2); $c = [$o, 'm'](); $d = $f(...$xs); $e = $o->p[0]();
";
    let tree = SourceTree::parse(src);
    let callee = |var: &str| match assigned_value(&tree, var) {
        Some(ArgValue::MethodCall { callee, args, .. }) => Some((callee.clone(), args.len())),
        _ => None,
    };
    assert!(matches!(callee("a"), Some((Callee::DynamicVar(f), 1)) if f == "f"));
    assert!(matches!(callee("b"), Some((Callee::InPlace(v), 1)) if matches!(*v, ArgValue::Closure(_))));
    assert!(matches!(callee("c"), Some((Callee::InPlace(v), 0)) if matches!(*v, ArgValue::Array(_))));
    assert!(callee("d").is_none() && callee("e").is_none());
}

#[test]
fn closure_body_effect_and_throw_origins_are_captured() {
    let src = "<?php\n$f = function () { echo 1; throw new \\RuntimeException(); };\n";
    let tree = SourceTree::parse(src);
    let cs = closure_scopes(&tree);
    assert_eq!(cs.len(), 1);
    assert!(!derive_effect_origins(&cs[0].sites).is_empty(), "echo is an effect origin");
    assert!(!derive_throw_origins(&cs[0].sites).is_empty(), "throw is a throw origin");
}

#[test]
fn nested_closures_each_get_a_scope() {
    let src = "<?php\n$f = function () { $g = fn () => 1; return $g; };\n";
    let tree = SourceTree::parse(src);
    assert_eq!(closure_scopes(&tree).len(), 2, "outer closure + inner arrow");
}

#[test]
fn closure_inside_function_body_gets_its_own_scope() {
    let src = "<?php\nfunction outer() { $f = fn () => 1; return $f; }\n";
    let tree = SourceTree::parse(src);
    assert!(tree.scopes().iter().any(|s| matches!(&s.owner, ScopeOwner::Function { name: n, .. } if n == "outer")));
    assert_eq!(closure_scopes(&tree).len(), 1);
}

// The `static` keyword (ADR-0063 P3): a closure declared `static` can never
// bind to an object (never reaches `$this`); syntactic, so the scope records it
// verbatim and the contract layer's binding obligation is mechanical.

#[test]
fn static_keyword_is_recorded_on_closure_and_arrow_scopes() {
    let src = "<?php\n$a = static function () { return 1; };\n$b = static fn () => 1;\n";
    let tree = SourceTree::parse(src);
    let scopes = closure_scopes(&tree);
    assert_eq!(scopes.len(), 2);
    assert!(scopes.iter().all(|s| s.is_static), "both forms carry the keyword");
}

#[test]
fn a_bindable_closure_is_not_static() {
    let src = "<?php\n$a = function () { return 1; };\n$b = fn () => 1;\n";
    let tree = SourceTree::parse(src);
    let scopes = closure_scopes(&tree);
    assert_eq!(scopes.len(), 2);
    assert!(scopes.iter().all(|s| !s.is_static), "no keyword, no static binding");
}

#[test]
fn function_and_top_level_scopes_are_never_static() {
    // The keyword has no meaning outside a closure; the flag must not leak.
    let src = "<?php\nfunction f() { return 1; }\n$x = 1;\n";
    let tree = SourceTree::parse(src);
    assert!(tree.scopes().iter().all(|s| !s.is_static));
}

// Docblock adoption (issue #128): two positions, one whitespace-gap grammar.

#[test]
fn closure_scope_adopts_the_inline_docblock() {
    // Inline: the docblock immediately precedes the closure expression's first
    // token — `static` included when present.
    let plain = "<?php\n$f = /** @return string */ function () { return 1; };\n";
    let statik = "<?php\n$f = /** @return string */ static fn () => 1;\n";
    for src in [plain, statik] {
        let tree = SourceTree::parse(src);
        let scopes = closure_scopes(&tree);
        assert_eq!(scopes.len(), 1);
        assert!(
            scopes[0].docblock.as_deref().unwrap().contains("@return string"),
            "inline docblock adopted"
        );
    }
}

#[test]
fn closure_scope_adopts_the_statement_docblock_of_a_simple_assignment() {
    let src = "<?php\n/** @return string */\n$f = function () { return 1; };\n";
    let tree = SourceTree::parse(src);
    let scopes = closure_scopes(&tree);
    assert_eq!(scopes.len(), 1);
    assert!(scopes[0].docblock.as_deref().unwrap().contains("@return string"));
}

#[test]
fn embedded_closure_adopts_no_statement_docblock() {
    // A closure in a call-argument position is not the statement's whole RHS;
    // the statement docblock stays with the statement.
    let src = "<?php\n/** @return string */\n$r = array_map(function () { return 1; }, []);\n";
    let tree = SourceTree::parse(src);
    let scopes = closure_scopes(&tree);
    assert_eq!(scopes.len(), 1);
    assert!(scopes[0].docblock.is_none(), "call-argument closures stay statement-silent");
}

#[test]
fn function_and_top_level_scopes_carry_no_adopted_docblock() {
    // Functions adopt on their decls (ADR-0029); the scope field is closure-only.
    let src = "<?php\n/** @return int */\nfunction f() { return 1; }\n";
    let tree = SourceTree::parse(src);
    assert!(tree.scopes().iter().all(|s| s.docblock.is_none()));
}
