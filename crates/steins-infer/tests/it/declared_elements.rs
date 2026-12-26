//! When a declared array's element type may be read back (issues #1182, #1349): not past a
//! condition that may have tested the element, not where a write has replaced it, and not
//! out of a superglobal.
//!
//! Every guarded body here runs clean on PHP 8.6.1 with a `User` that is also a `Mk`, a
//! class the project does not see (`eval`, as a mock builder makes one).

use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Folder, ID, PHPDOC_UNDEFINED_METHOD_ID, check_with,
};
use steins_syntax::{ArgValue, SourceTree};

struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
}

const DECLS: &str = "<?php
declare(strict_types=1);
class User { public function name(): string { return 'u'; } public function ready(): bool { return true; } }
interface Mk { public function expects(): int; }
final class Order { public function total(): int { return 1; } }
function takesInt(int $i): void {}
function login(): void { $_SESSION['n'] = 5; }
function isMk(mixed $x): bool { return $x instanceof Mk; }
/** @phpstan-assert-if-true Mk $x */
function isMkIf(mixed $x): bool { return $x instanceof Mk; }
/** @phpstan-assert Mk $x */
function needMk(mixed $x): void { if (!$x instanceof Mk) { throw new \\Exception(); } }
class Chk { public function ok(mixed $x): bool { return $x instanceof Mk; } }
/** @return array{u: User, k: string} */
function row(): array { return ['u' => mk(), 'k' => 'x']; }
/** @return list<User> */
function users(): array { return [new User()]; }
";

/// The values and calls reported in `body`.
fn found(body: &str) -> Vec<String> {
    let tree = SourceTree::parse(&format!("{DECLS}{body}"));
    let ids = [DEBUG_TYPE_ID, ID, CALL_UNDEFINED_METHOD_ID, PHPDOC_UNDEFINED_METHOD_ID];
    let of_value = check_with(&tree, &[], "t.php", &mut Boot).into_iter();
    of_value.filter(|d| ids.contains(&d.id)).map(|d| d.message).collect()
}

/// `body` over each way to hold a declared array: `E` is its element, `READ` reads it into
/// `$v` spelled out and by a pattern, and calls what a `User` lacks.
fn each_way(body: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (doc, param, setup, key) in [
        ("/** @param array{u: User, k: string} $a */", "array $a", "", "'u'"),
        ("/** @param non-empty-list<User> $a */", "array $a", "", "0"),
        ("", "", "$a = row(); ", "'u'"),
    ] {
        for bind in ["$v = E;", "[KEY => $v] = $a;"] {
            let body = body.replace("READ", &format!("{bind} $v->expects();"));
            let body = body.replace("KEY", key).replace("E;", &format!("$a[{key}];"));
            let body = body.replace("ELEM", &format!("$a[{key}]"));
            let comma = if param.is_empty() { "" } else { ", " };
            let src = format!(
                "{doc} function f({param}{comma}bool $c, Chk $o, int $i, Order $r): void {{ {setup}{body} }}"
            );
            out.push((src.clone(), found(&src)));
        }
    }
    out
}

/// Conditions that may tell a `Mk` among the `User`s, wherever they stand.
const TESTS: &[&str] = &[
    "if (ELEM instanceof Mk) { READ }",
    "if (!(ELEM instanceof Mk)) { return; } READ",
    "if (!(ELEM instanceof Mk)) { echo 1; } else { READ }",
    "if ($c && ELEM instanceof Mk) { READ }",
    "if (!$c || !(ELEM instanceof Mk)) { return; } READ",
    "if (!$c) { echo 1; } elseif (ELEM instanceof Mk) { READ }",
    "if ($c) { if (!ELEM instanceof Mk) { return; } } else { return; } READ",
    "$n = 'Mk'; if (ELEM instanceof $n) { READ }",
    "assert(ELEM instanceof Mk); READ",
    "match (true) { ELEM instanceof Mk => 1, default => throw new \\Exception() }; READ",
    "switch (true) { case ELEM instanceof Mk: READ break; default: }",
    "while (!(ELEM instanceof Mk)) { return; } READ",
    "for (; !(ELEM instanceof Mk);) { return; } READ",
    "do { $x = ELEM; } while (!($x instanceof Mk)); READ",
    "foreach ($a as $x) { if (is_object($x) && !$x instanceof Mk) { return; } } READ",
    "foreach ($a as $x) { if (is_object($x) && !isMk($x)) { throw new \\Exception(); } } READ",
    "if (method_exists(ELEM, 'expects')) { READ }",
    "if (is_a(ELEM, Mk::class)) { READ }",
    "if (is_callable([ELEM, 'expects'])) { READ }",
    "if (isMk(ELEM)) { READ }",
    "if (isMk(x: ELEM)) { READ }",
    "if (isMk(...[ELEM])) { READ }",
    "if (isMkIf(ELEM)) { READ }",
    "if (!isMk(ELEM)) { return; } READ",
    "if ($o->ok(ELEM)) { READ }",
    "if ($o->ok($a)) { READ }",
    "if (ELEM->ready()) { READ }",
    "needMk(ELEM); READ",
    "try { needMk(ELEM); } catch (\\Exception $e) { return; } READ",
    "ELEM instanceof Mk or die(); READ",
    "isMk(ELEM) or die(); READ",
    "$ok = ELEM instanceof Mk; if ($ok) { READ }",
    "$ok = $c && ELEM instanceof Mk; if ($ok) { READ }",
    "$ok = isMk(ELEM); if (!$ok) { return; } READ",
    "$t = ELEM instanceof Mk ? 1 : 0; if ($t === 1) { READ }",
    "if (ELEM::class !== User::class) { READ }",
    "if (get_class(ELEM) !== 'User') { READ }",
    "$m = mk(); if (ELEM === $m) { READ }",
    "if (in_array(mk(), $a, true)) { READ }",
    "if (array_any($a, fn ($x) => $x instanceof Mk)) { READ }",
    "if (array_filter($a, fn ($x) => $x instanceof Mk) !== []) { READ }",
    "if (count(array_filter($a, fn ($x) => $x instanceof Mk)) > 0) { READ }",
    "$x = ELEM; if ($x instanceof Mk) { READ }",
    "if (($x = ELEM) instanceof Mk) { READ }",
    "$x = ELEM ?? null; if ($x instanceof Mk) { READ }",
    "$b = $a; if ($b[KEY] instanceof Mk) { READ }",
    "if (ELEM instanceof Mk) { $b = $a; $v = $b[KEY]; $v->expects(); }",
    "if (ELEM instanceof Mk) { if ($c) { READ } }",
];

/// No condition stands undecided before the read, or every way through it has come out.
const KEPT: &[&str] = &[
    "READ",
    "if ($c) { echo 1; } READ",
    "if (ELEM instanceof Mk) { echo 1; } else { echo 2; } READ",
    "foreach ([1, 2] as $x) { echo $x; } READ",
    "if (true) { READ }",
];

/// Conditions that say nothing of the element: the price of asking none what it is about.
const LOST: &[&str] = &[
    "if ($c) { READ }",
    "if (!$c) { return; } READ",
    "if ($a !== []) { READ }",
    "if (isset(ELEM)) { READ }",
    "if ($r->total() > 1) { READ }",
    "if (isMk($r)) { return; } READ",
    "foreach ([1, 2] as $x) { if ($x === 2) { return; } } READ",
];

#[test]
fn an_element_is_not_read_back_past_an_undecided_condition() {
    for test in TESTS.iter().chain(LOST) {
        for (src, got) in each_way(test) {
            assert!(got.is_empty(), "{src}: {got:?}");
        }
    }
}

#[test]
fn an_element_is_read_back_where_no_condition_is_pending() {
    for body in KEPT {
        for (src, got) in each_way(body) {
            assert_eq!(got.len(), 1, "{src}: {got:?}");
            assert!(got[0].contains("User::expects()"), "{src}: {got:?}");
        }
    }
}

#[test]
fn a_variable_bound_before_the_condition_keeps_its_type() {
    for (src, got) in each_way("READ if ($c) { $v->nope(); }") {
        assert_eq!(got.len(), 2, "{src}: {got:?}");
    }
}

#[test]
fn a_loop_over_a_walked_result_reads_no_class_past_a_condition() {
    let f = |setup: &str| found(&format!("function f(bool $c): void {{ $r = users(); {setup} foreach ($r as $x) {{ $x->expects(); }} }}"));
    assert_eq!(f("").len(), 1);
    // PHP: only a list of `Mk`s reaches the second loop.
    assert_eq!(f("foreach ($r as $x) { if (!$x instanceof Mk) { return; } }"), [""; 0]);
}

#[test]
fn a_write_ends_what_the_declaration_says_of_the_elements_it_may_reach() {
    let f = |setup: &str, body: &str| {
        found(&format!(
            "/** @param list<User> $l
              * @param array{{u: User, w: User}} $s
              * @param array<string, User> $m */
             function f(array $l, array $s, array $m, string $k, bool $c): void {{ {setup} {body} }}"
        ))
    };
    let each = |of: &str| format!("foreach ({of} as $k => $x) {{ if ($k !== 7) {{ $x->total(); }} }}");
    // PHP: each ends in an `Order`, whose `total()` runs.
    for (setup, of) in [
        ("$r = users(); $r[0] = new Order();", "$r"),
        ("$r = users(); $r[] = new Order();", "$r"),
        ("$l[] = new Order();", "$l"),
        ("$l[0] = new Order();", "$l"),
        ("$m[$k] = new Order();", "$m"),
        ("$m['z'] = new Order();", "$m"),
        ("$s['u'] = new Order();", "$s"),
        ("$s[$k] = new Order();", "$s"),
        ("$s[] = new Order();", "$s"),
        ("if ($c) { $l[] = new Order(); }", "$l"),
        ("while ($c) { $l[] = new Order(); $c = false; }", "$l"),
        ("$l[] = new Order(); $n = $l;", "$n"),
        ("array_push($l, new Order());", "$l"),
    ] {
        assert_eq!(f(setup, &each(of)), [""; 0], "{setup}");
    }
    // Kept: nothing written, or nothing an element's type is lost to.
    for (setup, of) in [
        ("", "$l"),
        ("", "$s"),
        ("", "$m"),
        ("$r = users();", "$r"),
        ("unset($l[0]);", "$l"),
        ("unset($s['u']);", "$s"),
    ] {
        assert_eq!(f(setup, &each(of)).len(), 1, "{setup}");
    }
    let of = |setup: &str, key: &str| f(setup, &format!("$v = $s['{key}']; $v->total();")).len();
    assert_eq!(of("$s['u'] = new Order();", "u"), 0);
    assert_eq!(of("$s['u'] = new Order();", "w"), 1);
    assert_eq!(of("$s[$k] = new Order();", "w"), 0);
    // The dump names what the write left, and the fields it did not reach.
    let dump = f("$s['u'] = nowhere();", "\\PHPStan\\dumpType($s);");
    assert_eq!(dump, ["dumped type: array{u: mixed, w: User} (asserted)"]);
}

#[test]
fn an_element_of_a_superglobal_is_not_read() {
    // PHP: `login()` has replaced the `null` before the read.
    for read in ["$v = $_SESSION['n'];", "['n' => $v] = $_SESSION;"] {
        let src = format!(
            "function f(): void {{ $_SESSION = ['n' => null]; login(); {read} takesInt($v); }}"
        );
        assert_eq!(found(&src), [""; 0], "{read}");
        // The same code over a local is right to report.
        assert_eq!(found(&src.replace("$_SESSION", "$s")).len(), 1, "{read}");
    }
    for name in ["_GET", "_POST", "_COOKIE", "_SERVER", "_ENV", "_FILES", "_REQUEST"] {
        let src = format!(
            "function f(): void {{ ${name} = ['n' => null]; login(); ['n' => $v] = ${name}; takesInt($v); }}"
        );
        assert_eq!(found(&src), [""; 0], "{name}");
    }
    // Nor is one bound, since the call after it may write it.
    assert_eq!(found("function f(): void { [$_GET] = ['s']; login(); takesInt($_GET); }"), [""; 0]);
    let globals = "$n = null; login(); ['n' => $v] = $GLOBALS; takesInt($v); $w = $GLOBALS['n']; takesInt($w);";
    assert_eq!(found(globals), [""; 0]);
}
