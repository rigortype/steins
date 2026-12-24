//! What a statement's evaluation does to the frame's locals (`Stmt::uses`, ADR-0110).

use steins_syntax::{HandedSlot, HandedTo, SlotTo, SourceTree, Stmt, StmtKind};

fn last(src: &str) -> Stmt {
    let tree = SourceTree::parse(&format!("<?php function f() {{ {src} }}"));
    let scope = tree.scopes().iter().find(|s| s.function_name.is_some()).unwrap();
    scope.stmts.last().unwrap().clone()
}

/// `name:mentions[w][u][ handed]…`, in order of first mention, then `#calls`. A name the
/// statement only reads has no entry.
fn uses(stmt: &Stmt) -> String {
    let Some(uses) = &stmt.uses else { return String::new() };
    let mut parts: Vec<String> = Vec::new();
    for u in &uses.names {
        let mut s = format!("{}:{}", u.name, u.mentions);
        s.push_str(if u.written { "w" } else { "" });
        s.push_str(if u.unset { "u" } else { "" });
        for h in &u.handed {
            let to = match &h.to {
                HandedTo::Function(r) => r.raw.clone(),
                HandedTo::New(r) => format!("new {}", r.raw),
                HandedTo::Method(_) => "method".to_owned(),
                HandedTo::Value(name) => format!("${name}"),
                HandedTo::Yield => "yield".to_owned(),
                HandedTo::Anonymous(_) => "anon".to_owned(),
                HandedTo::Unknown => "?".to_owned(),
            };
            let slot = match &h.slot {
                HandedSlot::Position(at) => at.to_string(),
                HandedSlot::Named(n) => n.clone(),
                HandedSlot::Unknown => "?".to_owned(),
            };
            s.push_str(&format!(" {to}@{slot}"));
        }
        parts.push(s);
    }
    parts.push(format!("#{}", uses.calls));
    parts.join(" ")
}

/// The places a statement writes that are not an embedded local, `!` marking its own last
/// write.
fn slots(stmt: &Stmt) -> String {
    let uses = stmt.uses.as_deref();
    let parts = uses.map_or(&[][..], |u| &u.slots).iter().map(|s| {
        let to = match &s.to {
            SlotTo::Held => "held".to_owned(),
            SlotTo::Local(name) => format!("${name}"),
            SlotTo::Handed(_) => "handed".to_owned(),
            SlotTo::Element { base, append, nested } => {
                let kind = if *append { "+" } else if *nested { "**" } else { "*" };
                format!("{base}{kind}")
            }
        };
        format!("{to}{}", if s.last { "!" } else { "" })
    });
    parts.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_write_beyond_an_embedded_local_is_a_slot() {
    for (src, want) in [
        ("$v = 1;", "$v!"),
        ("$o->p = 1;", "held!"),
        ("$o->p .= 1;", "held!"),
        ("$o->p++;", "held!"),
        ("--C::$p;", "held!"),
        ("$o->p['k'] = 1;", "held!"),
        ("$GLOBALS['v'] = 1;", "held!"),
        ("$a['k'] = 1;", "a*!"),
        ("$a[] = 1;", "a+!"),
        ("$a['k']['j'] = 1;", "a**!"),
        ("$a['k'][] = 1;", "a**!"),
        ("g($o->p = 1);", "held"),
        ("g($a['k'] = 1);", "a*"),
        ("g([$o->p, $v] = $a);", "held"),
        ("settype($o->p, 'int');", "handed"),
        ("sort($a['k']);", "handed"),
        ("g($v = 1);", ""),
        ("g($o->p + 1);", ""),
        ("$n = $o->p;", "$n!"),
    ] {
        assert_eq!(slots(&last(src)), want, "{src}");
    }
    let StmtKind::Foreach { head, .. } = last("foreach ($a as $o->k => $o->v) {}").kind else {
        panic!("a foreach");
    };
    assert_eq!(slots(head.eval.as_deref().unwrap()), "held held");
}

/// An `unset` of its own detaches the name on every path past it; one inside a construct
/// that is not structured may not run, and is a write.
#[test]
fn only_a_statement_unset_is_an_unset() {
    assert_eq!(uses(&last("unset($a['k'], $v);")), "v:1u #0");
    assert_eq!(uses(&last("switch ($k) { case 0: unset($v); case 1: break; }")), "v:1w #0");
    assert_eq!(uses(&last("declare(ticks=1) { unset($v); }")), "v:1w #0");
}

#[test]
fn every_embedded_write_form_is_a_write_and_a_mention() {
    for (src, want) in [
        ("g($v = 1, $v);", "v:2w g@1 #1"),
        ("g($v .= 'x', $v);", "v:2w g@1 #1"),
        ("g($v ??= 1, $v);", "v:2w g@1 #1"),
        ("g($v++, $v);", "v:2w g@1 #1"),
        ("g(--$v, $v);", "v:2w g@1 #1"),
        ("g([$v] = $a, $v);", "v:2w g@1 #1"),
        ("g(list('k' => $v) = $a, $v);", "v:2w g@1 #1"),
    ] {
        assert_eq!(uses(&last(src)), want, "{src}");
    }
}

#[test]
fn the_statements_own_target_is_no_embedded_write() {
    assert_eq!(uses(&last("$v = g($v);")), "v:1 g@0 #1");
    assert_eq!(uses(&last("$v = $w = $v;")), "w:1w #0");
    assert_eq!(uses(&last("unset($v);")), "v:1u #0");
}

#[test]
fn an_argument_names_its_callee_and_slot() {
    for (src, want) in [
        ("g($a, $v);", "a:1 g@0 v:1 g@1 #1"),
        ("g(x: $v);", "v:1 g@x #1"),
        ("g(...$v);", "v:1 g@? #1"),
        ("g($v['k']);", "v:1 g@0 #1"),
        ("$f($v);", "v:1 $f@0 #1"),
        ("yield $v;", "v:1 yield@? #0"),
        ("$o->m($v);", "v:1 method@0 #1"),
        ("C::m($v);", "v:1 method@0 #1"),
        ("new C($v);", "v:1 new C@0 #1"),
        ("($o->f)($v);", "v:1 ?@0 #1"),
        ("new class($v) { function __construct(&$p) {} };", "v:1 ?@0 #1"),
        ("new class($v) { function __construct($p) {} };", "#1"),
        ("new class(b: $v) { function __construct(&$a, $b) {} };", "#1"),
        ("new class($v) extends P {};", "v:1 anon@0 #1"),
        ("new class(1, ...$v) { use T; };", "v:1 anon@? #1"),
        ("new class($v) { use T { m as __construct; } };", "v:1 ?@0 #1"),
        ("g(h($v), $v);", "v:2 g@1 h@0 #2"),
    ] {
        assert_eq!(uses(&last(src)), want, "{src}");
    }
}

#[test]
fn a_header_carries_its_own_record_and_the_construct_none() {
    let stmt = last("if (g($v) && h($v)) { $w = 1; }");
    assert!(stmt.uses.is_none());
    let StmtKind::If { heads, .. } = &stmt.kind else { panic!("{:?}", stmt.kind) };
    assert_eq!(uses(heads[0].eval.as_deref().unwrap()), "v:2 g@0 h@0 #2");
}

#[test]
fn a_hoisted_match_carries_the_reading_statements_record() {
    let tree = SourceTree::parse(
        "<?php function f() { $w = [g($v), match (true) { default => h($v) }]; }",
    );
    let scope = tree.scopes().iter().find(|s| s.function_name.is_some()).unwrap();
    assert_eq!(scope.stmts.len(), 2, "the match is hoisted");
    assert_eq!(uses(&scope.stmts[0]), uses(&scope.stmts[1]));
    assert!(uses(&scope.stmts[0]).starts_with("v:2 "), "{}", uses(&scope.stmts[0]));
}
