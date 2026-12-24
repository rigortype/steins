//! An abstract `Verified` fact whose **every** arm the native type rejects is a definite
//! finding (ADR-0109, issue #554): `type.argument-mismatch` at an argument,
//! `type.return-mismatch` at a return.
//!
//! The first two sections are the ADR's witness table, row for row by id. Every PHP
//! outcome quoted was run on PHP 8.6.1. The rest pins the premise ladder: the path rule
//! (a site behind a condition point is the possibly grade), what carries its mark, the two
//! walks of a scope the fact-liveness gate forgot something in, and the `float` decline.

use std::collections::HashMap;

use steins_domain::{Base, Fact};
use steins_infer::{
    Diagnostic, Folder, ID, PARAM_MISMATCH_ID, PHPDOC_MAYBE_ARGUMENT_MISMATCH_ID, RETURN_ID,
    RETURN_MISMATCH_ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID, TYPE_MAYBE_RETURN_MISMATCH_ID, check_with,
};
use steins_sidecar::BuiltinParam;
use steins_syntax::{ArgValue, SourceTree};

/// An engine that knows `strlen(string $string): int` and nothing else.
struct Engine {
    returns: HashMap<&'static str, Fact>,
}

impl Folder for Engine {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn builtin_return_fact(&mut self, name: &str) -> Option<Fact> {
        self.returns.get(name).cloned()
    }
    fn builtin_param_types(&mut self, name: &str) -> Option<Vec<BuiltinParam>> {
        (name == "strlen").then(|| {
            vec![BuiltinParam {
                name: "string".to_owned(),
                ty: Some("string".to_owned()),
                by_ref: false,
                variadic: false,
                optional: false,
            }]
        })
    }
}

const PRELUDE: &str = "function takesInt(int $v): void {}
function takesString(string $v): void {}
function takesFloat(float $v): void {}
function takesIntOrString(int|string $v): void {}
interface Tagged {}
class Open {}
class OpenChild extends Open implements Tagged {}
function takesTagged(Tagged $v): void {}
function mutate(&$x): void { $x = 'now a string'; }
function c(): bool { return (bool) random_int(0, 1); }
function g(): int { return random_int(1, 9); }
function isStr(mixed $x): bool { return is_string($x); }
function onlyInt(int $v): void {}
function two(string $a, int $b): void {}
/** @phpstan-assert string $x */
function mustStr(mixed $x): void { if (!is_string($x)) { throw new \\LogicException(); } }
final class Holder { private mixed $q; public function hold(mixed &$p): void { $this->q = &$p; } public function set(): void { $this->q = 5; } }
";

pub(crate) fn run(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let mut engine = Engine {
        returns: HashMap::from([("strlen", Fact::General { base: Base::Int, nullable: false })]),
    };
    check_with(&tree, tree.functions(), "t.php", &mut engine)
        .into_iter()
        .filter(|d| d.id.starts_with("type.") || d.id.starts_with("phpdoc."))
        .collect()
}

pub(crate) fn strict(body: &str) -> Vec<Diagnostic> {
    run(&format!("<?php\ndeclare(strict_types=1);\n{PRELUDE}{body}\n"))
}

fn coercive(body: &str) -> Vec<Diagnostic> {
    run(&format!("<?php\n{PRELUDE}{body}\n"))
}

fn ids(d: &[Diagnostic]) -> Vec<&str> {
    d.iter().map(|d| d.id).collect()
}

#[track_caller]
fn reports(row: &str, d: &[Diagnostic], id: &str) {
    assert_eq!(ids(d), vec![id], "{row}: {d:?}");
}

#[track_caller]
fn silent(row: &str, d: &[Diagnostic]) {
    assert!(d.is_empty(), "{row}: {d:?}");
}

// ---------------------------------------------------------------------------
// The witness table: the rows that report
// ---------------------------------------------------------------------------

/// PHP raises a `TypeError` at each marked call, for every value of the declared type.
#[test]
fn every_arm_rejected_at_an_argument_is_definite() {
    for (row, body) in [
        ("E01", "function f(int $v): void { takesString($v); }"),
        // Both `'5'` and `'abc'`.
        ("E02", "function f(string $s): void { takesInt($s); }"),
        // Both `5` and `true`; the declared-arm lane, not the value lane.
        ("E05", "function f(int|bool $v): void { takesString($v); }"),
        ("E08", "function f(string $s): void { $l = strlen($s); takesString($l); }"),
        ("E08 nested", "function f(string $s): void { takesString(strlen($s)); }"),
        ("E10", "function f(int $v): void { $w = $v; takesString($w); }"),
        (
            "Hook",
            "final class H { public int $n = 0 { set { takesString($value); $this->n = $value; } } }",
        ),
        // Raised, then caught: the exact rung reports `takesString(5)` in the same `try`.
        ("N25", "function f(int $v): void { try { takesString($v); } catch (\\TypeError $e) {} }"),
        ("N27", "function f(int $v): void { takesString(...[$v]); }"),
        ("method", "final class M { public function m(string $s): void {} }
function f(int $v): void { $m = new M(); $m->m($v); }"),
        ("builtin", "function f(int $v): void { strlen($v); }"),
        // `null` is refused with the rest: `?string` into a non-nullable `int`.
        ("null too", "function f(?string $s): void { takesInt($s); }"),
    ] {
        reports(row, &strict(body), ID);
    }
}

#[test]
fn every_arm_rejected_at_a_return_is_definite() {
    // E06. PHP: "Return value must be of type string, int returned".
    let d = strict("function f(int $v): string { return $v; }");
    reports("E06", &d, RETURN_ID);
    assert_eq!(
        d[0].message,
        "return $v cannot become string (return type of f()) — every value of int raises a \
         TypeError (strict mode)"
    );
    reports("union", &strict("function f(int|bool $v): string { return $v; }"), RETURN_ID);
    reports(
        "call",
        &strict("function h(int $v): int { return $v; }\nfunction f(int $v): string { return h($v); }"),
        RETURN_ID,
    );
}

#[test]
fn the_message_names_the_type() {
    let d = strict("function f(int $v): void { takesString($v); }");
    assert_eq!(
        d[0].message,
        "argument $v to takesString() cannot become string $v — every value of int raises a \
         TypeError (strict mode)"
    );
}

// ---------------------------------------------------------------------------
// The witness table: the rows that keep their answer
// ---------------------------------------------------------------------------

/// PHP runs each of these clean, or throws on some paths only.
#[test]
fn the_neighbours_stay_silent() {
    for (row, body) in [
        ("N02", "function f(int $v): void { takesFloat($v); }"),
        // TypeError for an `Open`, clean for an `OpenChild`.
        ("N03", "function f(Open $o): void { takesTagged($o); }"),
        ("N05", "function f(int $v): void { if (is_string($v)) { takesString($v); } }"),
        ("N05 union", "function f(int|bool $v): void { if (is_string($v)) { takesString($v); } }"),
        ("N06", "function f(int $v): void { $v = (string) $v; takesString($v); }"),
        ("N07", "function f(int $v): void { mutate($v); takesString($v); }"),
        ("N07 union", "function f(int|bool $v): void { mutate($v); takesString($v); }"),
        ("N08", "function f(int $v): void { $r = &$v; $r = 'x'; takesString($v); }"),
        ("N08 union", "function f(int|bool $v): void { $r = &$v; $r = 'x'; takesString($v); }"),
        // The first pass throws; the fact is the loop's join, and partial.
        ("N13", "function f(int $v): void { while (c()) { takesString($v); $v = 'x'; } }"),
        ("N14", "function f(int $v): void { takesIntOrString($v); }"),
        (
            "N24",
            "function f(int $v): void { $f = function () use (&$v) { $v = 'x'; }; $f(); takesString($v); }",
        ),
        ("N28", "function f(mixed $v): void { takesString($v); }"),
        ("N29", "function f(int $v): void { extract(['v' => 'x']); takesString($v); }"),
        ("$$", "function f(int $v): void { $n = 'v'; $$n = 'x'; takesString($v); }"),
        // A property fetch is not a carrier (#421).
        ("property", "final class P { public int $n = 0; }\nfunction f(P $p): void { takesString($p->n); }"),
    ] {
        silent(row, &strict(body));
    }
}

/// `null` alone throws (N18), one path alone throws (N23): the possibly grade, as before.
#[test]
fn a_partial_rejection_keeps_the_possibly_grade() {
    for (row, body) in [
        ("N18", "function f(?int $v): void { takesInt($v); }"),
        ("N23", "function f(int $v): void { if (c()) { $v = 'x'; } takesString($v); }"),
    ] {
        reports(row, &strict(body), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
    }
}

#[test]
fn a_coercive_file_reports_only_a_cell_that_refuses_every_value() {
    // PHP coerces `5` to `'5'` and `'5'` to `5`, so neither declaration is refused whole.
    silent("E01c", &coercive("function f(int $v): void { takesString($v); }"));
    silent("E02c", &coercive("function f(string $s): void { takesInt($s); }"));
    silent("E05c", &coercive("function f(int|bool $v): void { takesString($v); }"));
    silent("E06c", &coercive("function f(int $v): string { return $v; }"));
    // Nothing coerces to an object, in either mode.
    reports("class", &coercive("function f(int $v): void { takesTagged($v); }"), ID);
}

/// G1 and G2: coercive PHP casts a `GMP` to a string through its cast handler and refuses
/// it as an `int`. The argument seam reads no class arm of an abstract fact, so a declared
/// `GMP` adds nothing to either answer.
#[test]
fn a_class_arm_is_not_read_at_an_argument() {
    silent("G1", &coercive("function f(\\GMP $g): void { takesString($g); }"));
    silent("G2 declared", &coercive("function f(\\GMP $g): void { takesInt($g); }"));
    let exact = coercive("takesString(new \\GMP(5));");
    silent("G1 exact", &exact);
}

#[test]
fn an_asserted_premise_never_reaches_the_definite_id() {
    for body in [
        "/** @param int $v */\nfunction f($v): void { takesString($v); }",
        "/** @template T of int\n * @param T $v */\nfunction f($v): void { takesString($v); }",
    ] {
        reports(body, &strict(body), PHPDOC_MAYBE_ARGUMENT_MISMATCH_ID);
    }
}

#[test]
fn a_float_arm_declines() {
    // PHP refuses a `float` for a strict `string`; the domain's `float` admits integers,
    // so the fact does not denote what PHP's type does.
    silent("value lane", &strict("function f(float $v): void { takesString($v); }"));
    silent("value lane return", &strict("function f(float $v): string { return $v; }"));
    silent("arm lane", &strict("function f(int|float $v): void { takesString($v); }"));
}

// ---------------------------------------------------------------------------
// The path rule: behind a condition point the verdict is the possibly grade
// ---------------------------------------------------------------------------

/// Each body, with what it reports; `None` is silent.
#[track_caller]
fn rows(expected: Option<&str>, bodies: &[(&str, &str)]) {
    for (row, body) in bodies {
        let d = strict(body);
        assert_eq!(ids(&d), expected.into_iter().collect::<Vec<_>>(), "{row}: {body}: {d:?}");
    }
}

/// PHP raises a `TypeError` whenever each function runs with the value its guard asks for:
/// no condition stands between the site and the point the fact was minted, or the guard is
/// the one that minted it.
#[test]
fn a_site_its_own_guard_decides_is_definite() {
    rows(Some(ID), &[
        ("g9", "function f(int $v): void { try { takesString($v); } finally { c(); } }"),
        ("g10", "function f(?int $v): void { if ($v !== null) { takesString($v); } }"),
        ("g11", "function f(mixed $v): void { if (is_int($v)) { takesString($v); } }"),
        ("g12", "function f(mixed $v): void { if (!is_int($v)) { return; } takesString($v); }"),
        ("assert", "function f(mixed $v): void { assert(is_int($v)); takesString($v); }"),
        ("two atoms", "function f(mixed $v): void { if (is_int($v) && $v > 0) { takesString($v); } }"),
        ("range", "function f(int $v): void { if ($v > 0) { takesString($v); } }"),
        ("lane", "function f(int|string $v): void { if (is_string($v)) { return; } takesString($v); }"),
        (
            "two exits",
            "function f(int|string|null $v): void { if ($v === null) { return; } if (is_string($v)) { return; } takesString($v); }",
        ),
        (
            "after a while its header ends",
            "function f(?int $v): void { while ($v === null) { c(); } takesString($v); }",
        ),
    ]);
}

/// A construct every way through which arrives after it hands the marks back. PHP raises a
/// `TypeError` at each.
#[test]
fn a_full_join_is_not_a_condition_point() {
    rows(Some(ID), &[
        ("if", "function f(int $v, bool $c): void { if ($c) { c(); } takesString($v); }"),
        ("lane", "function f(int|bool $v, bool $c): void { if ($c) { c(); } takesString($v); }"),
        ("else", "function f(int $v, bool $c): void { if ($c) { c(); } else { c(); } takesString($v); }"),
        (
            "elseif",
            "function f(int $v, bool $c): void { if ($c) { c(); } elseif (c()) { c(); } takesString($v); }",
        ),
        ("foreach", "function f(int $v): void { foreach ([1, 2] as $i) { c(); } takesString($v); }"),
        (
            "match",
            "function f(int $v, int $k): void { $r = match ($k) { 0 => c(), default => c() }; takesString($v); }",
        ),
        (
            "switch",
            "function f(int $v, int $k): void { switch ($k) { case 0: c(); } takesString($v); }",
        ),
        (
            "then a guard of its own",
            "function f(mixed $v, bool $c): void { if ($c) { c(); } if (is_int($v)) { takesString($v); } }",
        ),
    ]);
}

/// PHP never reaches the call: no value of the premise passes the condition before it.
#[test]
fn a_side_no_value_of_the_premise_enters_is_never_definite() {
    let maybe = Some(TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
    rows(maybe, &[
        ("f1", "function f(int $v): void { if (gettype($v) === 'string') { takesString($v); } }"),
        ("f2", "function f(int $v): void { if (get_debug_type($v) === 'string') { takesString($v); } }"),
        ("f3", "function f(int $v): void { $w = $v; if (is_string($w)) { takesString($v); } }"),
        ("f3 lane", "function f(int|bool $v): void { $w = $v; if (is_string($w)) { takesString($v); } }"),
        ("g2", "function f(int $v): void { $t = gettype($v); if ($t === 'string') { takesString($v); } }"),
        ("g3", "function f(int $v): void { if ($v !== $v) { takesString($v); } }"),
        ("a1", "function f(int $v): void { $w = $v; if (is_string($w) && $v > 0) { takesString($v); } }"),
        ("a2", "function f(int $v): void { $w = $v; if ($v > 0 && is_string($w)) { takesString($v); } }"),
        ("=== true", "function f(int $v): void { if (is_string($v) === true) { takesString($v); } }"),
        ("cast", "function f(int $v): void { if ($v === (string) $v) { takesString($v); } }"),
        ("switch", "function f(int $v): void { $w = $v; switch ($w) { case 'a': takesString($v); } }"),
        (
            "match",
            "function f(int $v): void { $w = $v; $r = match (true) { is_string($w) => takesString($v), default => 1 }; }",
        ),
        (
            "nested guard of its own",
            "function f(mixed $v): void { if (!is_int($v)) { return; } $w = $v; if (is_string($w)) { if (is_int($v)) { takesString($v); } } }",
        ),
        (
            "minted under it",
            "function f(mixed $v): void { $v = g(); $w = $v; if (is_string($w)) { $u = $v; takesString($u); } }",
        ),
        (
            "the guard tests the call itself",
            "function f(): void { if (is_string(g())) { takesString(g()); } }",
        ),
        (
            "the guard tests the call bound",
            "function f(): void { if (is_string(g())) { $w = g(); takesString($w); } }",
        ),
    ]);
    // D10: a condition that has nothing to do with the premise is a condition point too.
    // PHP raises a TypeError whenever `$c` is true.
    rows(maybe, &[("g8", "function f(int $v, bool $c): void { if ($c) { takesString($v); } }")]);
}

#[test]
fn a_direct_type_test_of_the_premise_stays_silent() {
    rows(None, &[
        ("is_string", "function f(int $v): void { if (is_string($v)) { takesString($v); } }"),
        ("is_scalar", "function f(int $v): void { if (is_scalar($v) && !is_int($v)) { takesString($v); } }"),
        ("match true", "function f(int $v): void { match (true) { is_string($v) => takesString($v), default => null }; }"),
        ("in_array", "function f(int $v): void { if (in_array($v, ['a', 'b'], true)) { takesString($v); } }"),
        ("instanceof", "function f(int $v): void { if ($v instanceof Tagged) { takesString($v); } }"),
    ]);
}

/// A call in an operand PHP may skip is judged by the env-free families alone, so the
/// abstract rung never sees one. PHP never evaluates it here.
#[test]
fn a_conditional_operand_is_not_a_site() {
    for expr in [
        "is_string($w) && takesString($v)",
        "!is_string($w) || takesString($v)",
        "$r = is_string($w) ? takesString($v) : 1",
        "$r = $w ?? takesString($v)",
        "two(is_string($w) ? takesString($v) : 'a', 1)",
        "$r = is_string($w) && takesString($v)",
    ] {
        silent(expr, &strict(&format!("function f(int $v): void {{ $w = $v; {expr}; }}")));
    }
    for stmt in [
        "if (is_string($w) && takesString($v)) {}",
        "if (is_int($w) || takesString($v)) {}",
        "while (is_string($w) && takesString($v)) {}",
        "echo is_string($w) ? takesString($v) : 1;",
        "return is_string($w) && takesString($v);",
    ] {
        silent(stmt, &strict(&format!("function f(int $v) {{ $w = $v; {stmt} }}")));
    }
}

/// What runs after a way out. PHP leaves the function, or never reaches the call, in every
/// one: each exit is taken by any `int`.
#[test]
fn an_exit_on_the_way_is_a_condition_point() {
    let exits = [
        "if (is_int($w)) { return; }",
        "if (is_int($w)) { throw new \\LogicException(); }",
        "if (is_int($w)) { if (!is_string($w)) { return; } }",
        "$z = is_string($w) ? 1 : throw new \\LogicException();",
        "if (is_string($w) ? true : throw new \\LogicException()) {}",
        "foreach ((is_string($w) ? [1] : throw new \\LogicException()) as $i) {}",
        "assert(is_string($w));",
        "mustStr($w);",
        "foreach ([1, 2] as $i) { if (is_int($w)) { return; } }",
        "while (is_int($w)) { return; }",
        "$r = match (true) { is_string($w) => 1 };",
        "$r = match ($w) { 'a' => 1, 'b' => 2 };",
        "if (c()) { assert(is_string($w)); } else { assert(is_string($w)); }",
        "try { c(); } catch (\\Exception $e) { return; }",
    ];
    for exit in exits {
        for (ty, arms) in [("int", "its int arm raises"), ("int|bool", "its int and bool arms raise")] {
            for tail in ["takesString($v);", "$u = $v; takesString($u);"] {
                let body = format!("function f({ty} $v): void {{ $w = $v; {exit} {tail} }}");
                let d = strict(&body);
                reports(&body, &d, TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
                assert!(d[0].message.contains(arms), "{}", d[0].message);
            }
        }
    }
}

/// A statement-level `or` keeps no local, so nothing is claimed after it.
#[test]
fn an_or_that_exits_is_silent() {
    for exit in ["die()", "throw new \\LogicException()"] {
        silent(exit, &strict(&format!("function f(int $v): void {{ $w = $v; is_string($w) or {exit}; takesString($v); }}")));
    }
}

/// `onlyInt` throws for no `int`, so PHP never enters the `catch`.
#[test]
fn a_catch_is_entered_on_a_condition() {
    let body = "function f(int $v): void { $w = $v; try { onlyInt($w); } catch (\\TypeError $e) { $u = $v . ''; takesInt($u); } }";
    reports("catch", &strict(body), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
}

#[test]
fn a_guarded_return_demotes_on_either_lane() {
    for ty in ["int", "int|bool"] {
        let body = format!("function f({ty} $v, bool $c): string {{ if ($c) {{ return ''; }} return $v; }}");
        reports(&body, &strict(&body), TYPE_MAYBE_RETURN_MISMATCH_ID);
    }
    let f4 = "function f(int $v): string { if (gettype($v) === 'string') { return $v; } return ''; }";
    reports("f4", &strict(f4), TYPE_MAYBE_RETURN_MISMATCH_ID);
}

// ---------------------------------------------------------------------------
// The mark travels with the value (ADR-0109 §2.2)
// ---------------------------------------------------------------------------

#[test]
fn a_rebuilt_premise_keeps_the_mark() {
    rows(Some(TYPE_MAYBE_ARGUMENT_MISMATCH_ID), &[
        (
            "refined",
            "function f(string $s, bool $c): void { $w = strlen($s); if ($c) { return; } if ($w > 0) { takesString($w); } }",
        ),
        (
            "copied",
            "function f(int $v, bool $c): void { if ($c) { return; } $w = $v; takesString($w); }",
        ),
        (
            "called with",
            "function id(int|bool $v): int { return g(); }
function f(int|bool $v, bool $c): void { if ($c) { return; } $w = id($v); takesString($w); }",
        ),
        (
            "called with, in place",
            "function id(int|bool $v): int { return g(); }
function f(int|bool $v, bool $c): void { if ($c) { return; } takesString(id($v)); }",
        ),
        (
            "rebound on one side",
            "function f(int $v, bool $c): void { if ($c) { $v = g(); } takesString($v); }",
        ),
        (
            "refined past a dead side",
            "function f(int $v): void { if (gettype($v) !== 'string') { return; } if ($v !== 3) { takesString($v); } }",
        ),
    ]);
    let h12 = "function f(int $v, bool $c): string { if ($c) { return ''; } if ($v > 0) { return $v; } return ''; }";
    reports("h12", &strict(h12), TYPE_MAYBE_RETURN_MISMATCH_ID);
}

// ---------------------------------------------------------------------------
// The two walks of a scope the fact-liveness gate forgot something in (ADR-0110)
// ---------------------------------------------------------------------------

/// Where the walks grade one site differently, the weaker claim is the one both make. PHP
/// raises a `TypeError` in each function.
#[test]
fn the_weaker_grade_of_two_walks_stands() {
    rows(Some(TYPE_MAYBE_ARGUMENT_MISMATCH_ID), &[
        // The gate forgets `$v` at `set()` and holds nothing where the guard mints it; the
        // other walk still holds the parameter.
        (
            "ungated definite",
            "function f(mixed $v, Holder $o): void { $o->hold($v); if (is_int($v)) { $o->set(); if (is_int($v)) { takesString($v); } } }",
        ),
        // Neither is definite: the ungated walk holds the `$v` one side of `$c` rebound.
        (
            "neither",
            "function f(bool $c, Holder $o): void { $v = 1; $o->hold($v); $v = 5; if ($c) { $v = g(); } $o->set(); if (is_int($v)) { takesString($v); } }",
        ),
    ]);
}

#[test]
fn a_finding_both_walks_grade_definite_stands() {
    let body = "function f(int $v, mixed &$r): void { g(); takesString($v); }";
    reports("both", &strict(body), ID);
}

#[test]
fn a_finally_that_exits_discards_the_error() {
    // PHP returns 'x': the `finally` replaces the TypeError the inner `return` raised.
    silent(
        "finally",
        &strict("function f(int $v): string { try { return $v; } finally { return 'x'; } }"),
    );
}

// ---------------------------------------------------------------------------
// Beside the other rungs
// ---------------------------------------------------------------------------

#[test]
fn a_bound_call_reports_beside_the_every_value_finding() {
    // The callee's own walk says every `int` throws; the walk `g(1)` binds says `1` does.
    // Two premises, two findings.
    let body = "function k(int $x): void { takesString($x); }\n";
    let d = strict(&format!("{body}k(1);"));
    assert_eq!(ids(&d), vec![ID, ID], "{d:?}");
    assert_eq!(d.iter().filter(|d| d.message.contains("every value of int")).count(), 1);
    assert_eq!(d.iter().filter(|d| d.message.contains("bound at k(1) call")).count(), 1);
}

#[test]
fn a_descent_adds_no_type_level_claim() {
    // The bound `true` decides the guard for that call alone. The site is the plain walk's to
    // grade, and it is behind a condition there.
    let body = "function k(int $x, bool $c): void { if ($c) { takesString($x); } }\nfunction f(int $v): void { k($v, true); }";
    reports("descent", &strict(body), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
}

#[test]
fn a_spread_sharing_a_column_keeps_its_finding() {
    let d = strict("function f(int $v): void { two(...[$v, 5]); }");
    reports("spread", &d, ID);
    let d = strict("function f(int $v): void { two(...[$v, 'x']); }");
    assert_eq!(ids(&d), vec![ID, ID], "{d:?}");
}

#[test]
fn the_definite_finding_stands_in_for_the_docblock_check() {
    // A docblock that repeats the native type reported the contract id before ADR-0109;
    // the definite id is the stronger claim about the same argument, as at the exact rung.
    let arg = strict("/** @param string $s */\nfunction p(string $s): void {}\nfunction f(int $v): void { p($v); }");
    reports("argument", &arg, ID);
    let ret = strict("/** @return string */\nfunction f(int $v): string { return $v; }");
    reports("return", &ret, RETURN_ID);
    // A docblock the native type does not already refuse keeps its own finding.
    let arg = strict("/** @param numeric-string $s */\nfunction p(string|int $s): void {}\nfunction f(int $v): void { p($v); }");
    reports("contract only", &arg, PARAM_MISMATCH_ID);
    // The possibly grade rides beside the contract check, as it did.
    let ret = strict("/** @return string */\nfunction f(int $v, bool $c): string { if ($c) { return ''; } return $v; }");
    assert_eq!(ids(&ret), vec![RETURN_MISMATCH_ID, TYPE_MAYBE_RETURN_MISMATCH_ID], "{ret:?}");
}
