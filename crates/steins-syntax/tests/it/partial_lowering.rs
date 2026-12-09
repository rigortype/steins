//! The vocabulary of PHP 8.6 partial application and of the const-receiver write (issue
//! #1154): `ClosureRef::Partial`, `ReadKind::CallPartial`, `StmtKind::ConstPropAssign`,
//! `GlobalConstDecl::init_new` and `ConstInit::alias`.
//!
//! Each shape is pinned, and so is what stays as it was: `f(...)`, a `new` with a hole, and
//! a method, static, closure-variable or string callee.

use steins_syntax::{
    ArgValue, ClosureRef, ConstRef, PartialSlot, ReadKind, RefKind, SourceTree, StaticClass, Stmt,
    StmtKind,
};

/// The statements of the top-level scope.
fn top(tree: &SourceTree) -> &[Stmt] {
    &tree.scopes().first().expect("a top-level scope").stmts
}

/// The value assigned to `$var` at the top level.
fn assigned(tree: &SourceTree, var: &str) -> ArgValue {
    top(tree)
        .iter()
        .find_map(|s| match &s.kind {
            StmtKind::Assign { var: v, value, .. } if v == var => Some(value.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no assignment to ${var}"))
}

/// The partial application assigned to `$var`.
fn partial(src: &str, var: &str) -> Option<ClosureRef> {
    match assigned(&SourceTree::parse(src), var) {
        ArgValue::Closure(c @ ClosureRef::Partial { .. }) => Some(c),
        _ => None,
    }
}

fn is_bound(slot: &PartialSlot, text: &ArgValue) -> bool {
    matches!(slot, PartialSlot::Bound(a) if &a.value == text)
}

#[test]
fn a_partial_application_keeps_each_slot_as_written() {
    let src = "<?php\n$p = f(1, ?, n: ?, m: 'x', ...);\n";
    let Some(ClosureRef::Partial { callee, slots, named, rest }) = partial(src, "p") else {
        panic!("not a partial application");
    };
    assert_eq!(callee.raw, "f");
    assert!(rest);
    assert_eq!(slots.len(), 2);
    assert!(is_bound(&slots[0], &ArgValue::Int(1)));
    assert_eq!(slots[1], PartialSlot::Hole);
    let names: Vec<&str> = named.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["n", "m"]);
    assert_eq!(named[0].1, PartialSlot::Hole);
    assert!(matches!(&named[1].1, PartialSlot::Bound(_)));
}

#[test]
fn a_partial_application_without_rest_has_none() {
    let Some(ClosureRef::Partial { slots, named, rest, .. }) =
        partial("<?php\n$p = f(?);\n", "p")
    else {
        panic!("not a partial application");
    };
    assert_eq!((slots, named, rest), (vec![PartialSlot::Hole], vec![], false));
}

#[test]
fn a_rest_alone_after_bound_arguments_is_a_partial_application() {
    let src = "<?php\n$p = f(1, ...);\n";
    let Some(ClosureRef::Partial { slots, rest, .. }) = partial(src, "p") else {
        panic!("not a partial application");
    };
    assert!(rest);
    assert_eq!(slots.len(), 1);
}

#[test]
fn a_qualified_callee_keeps_its_reference() {
    let Some(ClosureRef::Partial { callee, .. }) = partial("<?php\n$p = \\Lib\\f(?);\n", "p")
    else {
        panic!("not a partial application");
    };
    assert_eq!((callee.raw.as_str(), callee.kind), ("Lib\\f", RefKind::FullyQualified));
}

#[test]
fn a_first_class_callable_is_not_a_partial_application() {
    let tree = SourceTree::parse("<?php\n$f = f(...);\n");
    assert!(matches!(
        assigned(&tree, "f"),
        ArgValue::Closure(ClosureRef::FunctionName(n)) if n.raw == "f"
    ));
}

#[test]
fn other_callees_lower_as_they_did() {
    let src = "<?php\n$a = $o->m(?);\n$b = C::m(?);\n$c = $fn(?);\n$d = 'f'(?);\n$e = $o->m(...);\n";
    let tree = SourceTree::parse(src);
    for var in ["a", "b", "c", "d", "e"] {
        assert_eq!(assigned(&tree, var), ArgValue::Other, "${var}");
    }
}

#[test]
fn a_spread_or_misplaced_argument_does_not_lower() {
    // A spread argument and a rest that is not last are not a shape this vocabulary spells.
    let tree = SourceTree::parse("<?php\n$a = f(...$xs, ?);\n$b = f(n: ?, ?);\n");
    assert_eq!(assigned(&tree, "a"), ArgValue::Other);
    assert_eq!(assigned(&tree, "b"), ArgValue::Other);
}

#[test]
fn a_new_with_a_hole_stays_unparsable() {
    let tree = SourceTree::parse("<?php\n$o = new C(1, ?);\n");
    assert!(!tree.parse_errors().is_empty(), "the parser still refuses it");
    assert!(!matches!(assigned(&tree, "o"), ArgValue::Closure(_)));
}

#[test]
fn a_partial_application_is_a_read_position_of_its_own_kind() {
    let src = "<?php\n$p = f(1, ?);\n$q = f(...);\n$r = g(1);\n";
    let tree = SourceTree::parse(src);
    let kinds = |i: usize| -> Vec<String> {
        top(&tree)[i]
            .read_positions()
            .iter()
            .map(|p| match &p.kind {
                ReadKind::CallPartial(c) => {
                    assert!(matches!(**c, ClosureRef::Partial { .. }));
                    "partial".to_owned()
                }
                ReadKind::CallRef => "ref".to_owned(),
                ReadKind::Call => "call".to_owned(),
                other => format!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(kinds(0), ["partial"]);
    assert_eq!(kinds(1), ["ref"]);
    assert_eq!(kinds(2), ["call"]);
    // No call is recorded behind a partial application, as none runs.
    assert!(top(&tree)[0].read_calls().is_empty());
}

#[test]
fn a_method_partial_application_records_no_position() {
    let tree = SourceTree::parse("<?php\n$a = $o->m(?);\n$b = C::m(?);\n$c = f(?)(1);\n");
    for i in 0..2 {
        let kinds: Vec<_> = top(&tree)[i].read_positions().iter().map(|p| &p.kind).collect();
        assert!(!kinds.iter().any(|k| matches!(k, ReadKind::CallPartial(_))), "{kinds:?}");
    }
}

#[test]
fn a_const_receiver_write_is_a_statement_of_its_own() {
    let src = "<?php\nSETTINGS->id = 2;\nConfig::DEFAULT->name = 'x';\nself::D->n = $v;\nSETTINGS->id += 1;\n";
    let tree = SourceTree::parse(src);
    let writes: Vec<_> = top(&tree)
        .iter()
        .filter_map(|s| match &s.kind {
            StmtKind::ConstPropAssign { recv, prop, value, .. } => Some((recv, prop, value)),
            _ => None,
        })
        .collect();
    assert_eq!(writes.len(), 4, "{:?}", top(&tree).iter().map(|s| &s.kind).collect::<Vec<_>>());
    assert!(matches!(writes[0].0, ConstRef::Global(n) if n.raw == "SETTINGS"));
    assert_eq!((writes[0].1.as_str(), writes[0].2), ("id", &ArgValue::Int(2)));
    assert!(matches!(
        writes[1].0,
        ConstRef::Class { class: StaticClass::Named(c), name } if c.raw == "Config" && name == "DEFAULT"
    ));
    assert!(matches!(writes[2].0, ConstRef::Class { class: StaticClass::SelfKw, .. }));
    // A compound operator makes the value unknown, as it does for a variable receiver.
    assert_eq!(writes[3].2, &ArgValue::Other);
}

#[test]
fn a_const_receiver_write_spells_no_own_call() {
    let tree = SourceTree::parse("<?php\nSETTINGS->id = g(1);\n");
    let stmt = &top(&tree)[0];
    assert!(stmt.kind.own_calls().is_empty());
    assert_eq!(stmt.read_positions().len(), 1, "the call stays a read position");
}

#[test]
fn other_property_writes_lower_as_they_did() {
    let src = "<?php\n$s->id = 2;\nSETTINGS->$p = 1;\nSETTINGS->a->b = 1;\n$a[0]->p = 1;\nFoo::$s = 1;\nOther::class->p = 1;\nstatic::class->p = 1;\n";
    let tree = SourceTree::parse(src);
    let kinds: Vec<_> = top(&tree).iter().map(|s| &s.kind).collect();
    assert!(matches!(kinds[0], StmtKind::PropAssign { .. }));
    for k in &kinds[1..] {
        assert!(matches!(k, StmtKind::Barrier), "{k:?}");
    }
}

#[test]
fn a_global_const_new_keeps_its_initialiser() {
    let src = "<?php\nconst A = new Foo(1);\nconst B = 1;\nconst C = Foo::X;\ndefine('D', new Foo());\ndefine('E', 2);\nconst F = new $cls();\n";
    let tree = SourceTree::parse(src);
    let init: Vec<(&str, bool)> =
        tree.global_const_decls().iter().map(|d| (d.fqn.as_str(), d.init_new.is_some())).collect();
    assert_eq!(
        init,
        [("A", true), ("B", false), ("C", false), ("D", true), ("E", false), ("F", false)]
    );
    let a = &tree.global_const_decls()[0];
    assert!(matches!(&a.init_new, Some(ArgValue::New(c, args, _)) if c.raw == "Foo" && args == &[ArgValue::Int(1)]));
    // The literal-only `value` is as it was.
    assert_eq!(a.value, None);
    assert_eq!(tree.global_const_decls()[1].value, Some(ArgValue::Int(1)));
}

#[test]
fn a_class_constant_that_is_one_constant_is_an_alias() {
    let src = "<?php\nclass K {\n  const A = 1;\n  const B = self::A;\n  const C = DEFAULTS;\n  const D = self::A + 1;\n  const E = [self::A];\n  const F = Other::G;\n  const G = foo();\n  const N = Other::class;\n  const M = static::class;\n}\n";
    let tree = SourceTree::parse(src);
    let k = &tree.classes()[0];
    let alias = |n: &str| k.const_decls.iter().find(|d| d.name == n).unwrap().init.alias.clone();
    assert_eq!(alias("A"), None);
    assert!(matches!(alias("B"), Some(ConstRef::Class { class: StaticClass::SelfKw, name }) if name == "A"));
    assert!(matches!(alias("C"), Some(ConstRef::Global(n)) if n.raw == "DEFAULTS"));
    assert_eq!(alias("D"), None);
    assert_eq!(alias("E"), None);
    assert!(matches!(alias("F"), Some(ConstRef::Class { class: StaticClass::Named(c), .. }) if c.raw == "Other"));
    assert_eq!(alias("G"), None, "an opaque initializer is no alias");
    assert_eq!(alias("N"), None, "`Other::class` is a name, not a constant");
    assert_eq!(alias("M"), None, "`static::class` is a name, not a constant");
    // `refs` and `opaque` are as they were.
    let d = &k.const_decls.iter().find(|d| d.name == "D").unwrap().init;
    assert_eq!((d.refs.len(), d.opaque), (1, false));
}
