//! What a destructuring assignment binds its targets to (issue #1182).
//!
//! The rule is the twin's: `[$a] = E` leaves `$a` what `$t = E; $a = $t[0];` leaves it, so
//! most rows here run both spellings over the same probes and compare every finding. The
//! PHP outcomes named beside the rows were run on PHP 8.6.1.

use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Diagnostic, Folder, ID, PARAM_MISMATCH_ID,
    PHPDOC_UNDEFINED_METHOD_ID, check_with,
};
use steins_syntax::{ArgValue, SourceTree};

/// Answers only that no engine class is called `User` or `Order`, which the method ladder asks.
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

/// The bodies answer nothing, so a call here is worth its `@return` alone.
const DECLS: &str = "<?php
declare(strict_types=1);
final class User { public function name(): string { return 'u'; } }
final class Order { public function total(): int { return 1; } }
function takesInt(int $i): void {}
/** @return array{user: User, id: int, s: string, opt?: string, mu: ?User, us: User|string, in: array{user: User, 0: int}} */
function load(): array { return nowhere(); }
/** @return list{bool, float} */
function pair(): array { return nowhere(); }
/** @return list<User> */
function users(): array { return nowhere(); }
/** @return null|array{user: User} */
function maybe(): ?array { return nowhere(); }
function sink(array &$a): void { $a = ['user' => new Order()]; }
";

fn findings(body: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(&format!("{DECLS}{body}"));
    check_with(&tree, &[], "t.php", &mut Boot)
}

/// `(id, message)` of the findings that read a value, in order.
fn reads(body: &str) -> Vec<(&'static str, String)> {
    let of_value = |d: &Diagnostic| {
        [DEBUG_TYPE_ID, ID, CALL_UNDEFINED_METHOD_ID, PHPDOC_UNDEFINED_METHOD_ID]
            .contains(&d.id)
    };
    findings(body).into_iter().filter(of_value).map(|d| (d.id, d.message)).collect()
}

/// The dumps `body` answers, in order.
fn answers(body: &str) -> Vec<String> {
    reads(body)
        .into_iter()
        .filter(|(id, _)| *id == DEBUG_TYPE_ID)
        .map(|(_, m)| m.trim_start_matches("dumped type: ").to_owned())
        .collect()
}

/// What a body of `f` that ends in a dump of `$a` answers there.
fn a_after(body: &str) -> String {
    let src = format!("function f(int $z, bool $c, string $k): void {{ {body} \\PHPStan\\dumpType($a); }}");
    answers(&src).pop().expect("the last dump answers")
}

/// Probe each name in every lane: a dump, an argument, a method no class here has.
fn probes(names: &[&str]) -> String {
    let probe = |n: &&str| format!("\\PHPStan\\dumpType(${n}); takesInt(${n}); ${n}->nope(); ");
    names.iter().map(probe).collect()
}

/// `(source, pattern, the assignments it stands for, the names it binds, their dumps)`.
type Twin = (&'static str, &'static str, &'static str, &'static [&'static str], &'static [&'static str]);

const TWINS: &[Twin] = &[
    ("[1, 'x']", "[$a, $b]", "$a = $t[0]; $b = $t[1];", &["a", "b"], &["1", "'x'"]),
    ("['k' => 'x']", "['k' => $a]", "$a = $t['k'];", &["a"], &["'x'"]),
    ("[1, 'x']", "list($a, $b)", "$a = $t[0]; $b = $t[1];", &["a", "b"], &["1", "'x'"]),
    ("[1, 'x']", "[, $b]", "$b = $t[1];", &["b"], &["'x'"]),
    ("[1, [2, 'y']]", "[$a, [, $b]]", "$a = $t[0]; $n = $t[1]; $b = $n[1];", &["a", "b"], &["1", "'y'"]),
    ("['k' => [4]]", "list('k' => list($a))", "$n = $t['k']; $a = $n[0];", &["a"], &["4"]),
    ("[1, 'l']", "[$a, $a]", "$a = $t[0]; $a = $t[1];", &["a"], &["'l'"]),
    ("['z']", "['0' => $a]", "$a = $t['0'];", &["a"], &["'z'"]),
    ("['x', 's']", "[true => $a]", "$a = $t[true];", &["a"], &["'s'"]),
    ("[...[1, 2], 'x']", "[$a, , $b]", "$a = $t[0]; $b = $t[2];", &["a", "b"], &["unknown", "unknown"]),
    ("[$z, 'x']", "[$a, $b]", "$a = $t[0]; $b = $t[1];", &["a", "b"], &["int", "'x'"]),
    ("[new User()]", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("$c ? [1] : ['x']", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("load()", "['id' => $a, 's' => $b]", "$a = $t['id']; $b = $t['s'];", &["a", "b"],
        &["int (asserted)", "string (asserted)"]),
    ("load()", "['user' => $a]", "$a = $t['user'];", &["a"], &["User (asserted)"]),
    ("load()", "['in' => ['user' => $a, 0 => $b]]",
        "$n = $t['in']; $a = $n['user']; $b = $n[0];", &["a", "b"],
        &["User (asserted)", "int (asserted)"]),
    ("load()", "['opt' => $a]", "$a = $t['opt'];", &["a"], &["unknown"]),
    ("load()", "['mu' => $a]", "$a = $t['mu'];", &["a"], &["unknown"]),
    ("load()", "['us' => $a]", "$a = $t['us'];", &["a"], &["unknown"]),
    ("load()", "['none' => $a]", "$a = $t['none'];", &["a"], &["unknown"]),
    ("pair()", "[$a, $b]", "$a = $t[0]; $b = $t[1];", &["a", "b"],
        &["bool (asserted)", "float (asserted)"]),
    ("users()", "[$a]", "$a = $t[0];", &["a"], &["User (asserted)"]),
    ("maybe()", "['user' => $a]", "$a = $t['user'];", &["a"], &["unknown"]),
    ("[]", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("[5]", "[[$a]]", "$n = $t[0]; $a = $n[0];", &["a"], &["unknown"]),
    ("null", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("5", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("'str'", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("new \\ArrayObject([42])", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("new User()", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
    ("nowhere()", "[$a]", "$a = $t[0];", &["a"], &["unknown"]),
];

/// Every target starts out holding something each lane knows, so a stale binding shows.
const OLD: &str = "$a = 'old'; $b = new Order(); ";

#[test]
fn a_target_is_what_the_spelled_out_assignment_leaves() {
    for (source, pattern, spelled, names, expected) in TWINS {
        let head = "function f(int $z, bool $c): void {";
        let probe = probes(names);
        // The source may also be a name: the same twin, over the same value.
        for (setup, from) in [("", *source), ("$s = SRC; ", "$s")] {
            let setup = setup.replace("SRC", source);
            let twin = reads(&format!("{head} {OLD}{setup}$t = {source}; {spelled} {probe} }}"));
            let ours = reads(&format!("{head} {OLD}{setup}{pattern} = {from}; {probe} }}"));
            assert_eq!(ours, twin, "{pattern} = {from} ({source})");
            let dumps: Vec<String> = ours
                .iter()
                .filter(|(id, _)| *id == DEBUG_TYPE_ID)
                .map(|(_, m)| m.trim_start_matches("dumped type: ").to_owned())
                .collect();
            assert_eq!(&dumps, expected, "{pattern} = {from} ({source})");
        }
    }
}

#[test]
fn the_source_is_read_before_any_target_is_written() {
    // PHP: 2, 1; then 1, 2; then [10], 20; then 7, 8.
    let rows = [
        ("$a = 1; $b = 'two'; [$a, $b] = [$b, $a];", ["'two'", "1"]),
        ("$a = [1, 'x']; [$a, $b] = $a;", ["1", "'x'"]),
        ("$a = [[10], [20]]; [$a, [$b]] = $a;", ["list{10}", "20"]),
        ("$a = ['a' => ['b' => 7], 'c' => 8]; ['a' => ['b' => $a], 'c' => $b] = $a;", ["7", "8"]),
    ];
    for (body, expected) in rows {
        let src = format!("function f(): void {{ {body} \\PHPStan\\dumpType($a); \\PHPStan\\dumpType($b); }}");
        assert_eq!(answers(&src), expected, "{body}");
    }
}

#[test]
fn a_conflicting_element_is_reported_where_it_is_used() {
    // PHP: `takesInt(): Argument #1 ($i) must be of type int, string given`; `Call to
    // undefined method User::total()`.
    let ids = |body: &str| {
        let src = format!("function f(): void {{ {body} }}");
        reads(&src).into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(ids("['k' => $v] = ['k' => 'x']; takesInt($v);"), [ID]);
    assert_eq!(ids("['user' => $u] = load(); $u->total();"), [PHPDOC_UNDEFINED_METHOD_ID]);
    assert_eq!(ids("['user' => $u] = load(); $u->name();"), [""; 0]);
    assert_eq!(ids("['k' => $v] = ['k' => 1]; takesInt($v);"), [""; 0]);
}

#[test]
fn a_pattern_the_walk_cannot_order_binds_nothing() {
    // Each may write `$a` after its element, or read its key late.
    for body in [
        "$o = new \\stdClass(); [$a, $o->p] = [1, 2];",
        "[$a, $a['k']] = [[], 2];",
        "[$a, \\Foo::$s] = [1, 2];",
        "$n = 'a'; [$a, $$n] = [1, 2];",
        "[$a, [$x[0]]] = [1, [2]];",
        "['i' => $a, $k => $b] = ['i' => 1, 'k' => 2];",
        "[strtolower('X') => $a] = ['x' => 1];",
        "$m = [1]; [&$a] = $m;",
        "global $a; [$a] = [1];",
    ] {
        assert_eq!(a_after(&format!("$a = 'old'; {body}")), "unknown", "{body}");
    }
}

#[test]
fn an_embedded_destructuring_forgets_its_targets() {
    for body in [
        "$r = [$a] = [1];",
        "if ([$a] = [1]) {}",
        "if ($c && ([$a] = [1])) {}",
        "sink([$a] = [1]);",
        "strlen(([$a] = ['x'])[0]);",
        "for ($i = 0; $i < 3; $i++) { [$a] = [1]; }",
        "while ($c) { [$a] = [$z]; }",
        "foreach ([[1], [2]] as [$a]) {}",
        "try { [$a] = [1]; sink($c); } catch (\\Exception $e) {}",
        "if ($c) { [$a] = [1]; }",
    ] {
        let got = a_after(&format!("$a = 'old'; {body}"));
        assert!(!got.contains("old") || got.contains('1'), "{body}: {got}");
        assert_ne!(got, "'old'", "{body}");
    }
    // A loop body enters without what an earlier iteration may have bound.
    let entry = a_after("$a = 'old'; while ($c) { \\PHPStan\\dumpType($a); [$a] = [1]; }");
    assert_eq!(entry, "unknown");
    let looped = "function f(bool $c): void { $a = 'old'; while ($c) { \\PHPStan\\dumpType($a); [$a] = [1]; \\PHPStan\\dumpType($a); } }";
    assert_eq!(answers(looped), ["unknown", "1"]);
    // A closure's destructuring is its own frame's.
    assert_eq!(a_after("$a = 'old'; $g = function () use ($a) { [$a] = [2]; };"), "'old'");
}

#[test]
fn a_target_that_may_name_the_other_binds_nothing() {
    // PHP: `f($x, $x)` leaves both holding 'b'.
    let src = "function f(&$a, &$b): void { [$a, $b] = [1, 'b']; \\PHPStan\\dumpType($a); }";
    assert_eq!(answers(src), ["unknown"]);
}

#[test]
fn an_element_a_write_may_have_replaced_takes_no_declared_class() {
    let body = |write: &str, read: &str| {
        format!(
            "/** @param array{{user: User, in: array{{user: User}}}} $p
              * @param list<User> $l
              * @param non-empty-array<int, User> $m */
            function f(array $p, array $l, array $m, bool $c, int $i, string $k): void {{
                {write} {read} \\PHPStan\\dumpType($v); $v->total(); }}"
        )
    };
    // The kept shape: nothing was written.
    for read in ["$v = $p['user'];", "['user' => $v] = $p;", "[$v] = $l;", "[1 => $v] = $m;",
        "['in' => ['user' => $v]] = $p;"]
    {
        let ids: Vec<_> = reads(&body("", read)).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [DEBUG_TYPE_ID, PHPDOC_UNDEFINED_METHOD_ID], "{read}");
    }
    for (write, read) in [
        ("$p['user'] = new Order();", "['user' => $v] = $p;"),
        ("$p['user'] = new Order();", "$v = $p['user'];"),
        ("$p[$k] = new Order();", "['user' => $v] = $p;"),
        ("if ($c) { $p['user'] = new Order(); }", "['user' => $v] = $p;"),
        ("$p['user'] = new Order(); $q = $p;", "['user' => $v] = $q;"),
        ("$p['in']['user'] = new Order();", "['in' => ['user' => $v]] = $p;"),
        ("sink($p);", "['user' => $v] = $p;"),
        ("$l[] = new Order();", "[$v] = $l;"),
        ("array_unshift($l, new Order());", "[$v] = $l;"),
        ("$m[$i] = new Order();", "[1 => $v] = $m;"),
        ("while ($c) { $m[$i] = new Order(); }", "[1 => $v] = $m;"),
    ] {
        let got = reads(&body(write, read));
        assert_eq!(got.len(), 1, "{write} {read}: {got:?}");
        assert!(got[0].1.ends_with("unknown"), "{write} {read}: {got:?}");
    }
}

#[test]
fn a_walked_body_leaves_the_declared_class_of_an_object_it_returns() {
    // The body's own shape has no word for the object, whether the call passes arguments or not.
    let decls = "/** @return array{user: User, n: int} */
        function one(): array { return ['user' => new User(), 'n' => 1]; }
        /** @return null|array{user: User, n: int} */
        function two(int $n) { return ['user' => new User(), 'n' => $n]; }
        function bare(): array { return ['user' => new User(), 'n' => 1]; }";
    let of = |read: &str| answers(&format!(
        "{decls} function f(): void {{ {read} \\PHPStan\\dumpType($u); \\PHPStan\\dumpType($n); }}"
    ));
    for call in ["one()", "two(1)"] {
        let ours = of(&format!("['user' => $u, 'n' => $n] = {call};"));
        assert_eq!(ours, of(&format!("$t = {call}; $u = $t['user']; $n = $t['n'];")), "{call}");
        assert_eq!(ours, ["User (asserted)", "1"], "{call}");
    }
    assert_eq!(of("['user' => $u, 'n' => $n] = bare();"), ["unknown", "1"]);
    // The dump of the array says which part is the declaration's.
    assert_eq!(answers(&format!("{decls} function f(): void {{ $t = one(); \\PHPStan\\dumpType($t); }}")),
        ["array{user: User, n: 1} (asserted)"]);
    // A write to an element ends it, as for any declared array.
    let written = of("$t = one(); $t['user'] = new Order(); ['user' => $u, 'n' => $n] = $t;");
    assert_eq!(written[0], "unknown");
}

#[test]
fn a_guard_on_the_element_is_not_undone_by_the_read() {
    // `?User` past its guard is `User`; the declaration's `null` must not come back, and
    // nothing here says what is left, so nothing is bound.
    let src = "/** @param array{u: ?User, v: User|string} $p */
        function f(array $p): void {
            if ($p['u'] !== null && !is_string($p['v'])) {
                ['u' => $a, 'v' => $b] = $p;
                \\PHPStan\\dumpType($a); \\PHPStan\\dumpType($b); $a->name(); $b->name();
            }
        }";
    let got = reads(src);
    assert!(got.iter().all(|(id, m)| *id == DEBUG_TYPE_ID && m.ends_with("unknown")), "{got:?}");
}

#[test]
fn an_argument_its_declaration_refuses_is_reported_at_the_call_alone() {
    // PHP: `g([1, 'x'])` throws in the body, at `takesInt($b)`; so does `g(['x', 1])`, at
    // `takesInt($a)`, but there the caller broke the `@param` and the call says so.
    let of = |read: &str, arg: &str| {
        let src = format!(
            "/** @param list{{int, string}} $l */ function g(array $l): void {{ {read} }}\ng({arg});"
        );
        let found = findings(&src).into_iter();
        let ids = [ID, PARAM_MISMATCH_ID];
        found.filter(|d| ids.contains(&d.id)).map(|d| d.id).collect::<Vec<_>>()
    };
    let reads = [
        "[$a, $b] = $l; takesInt($a); takesInt($b);",
        "$a = $l[0]; $b = $l[1]; takesInt($a); takesInt($b);",
    ];
    for read in reads {
        assert_eq!(of(read, "[1, 'x']"), [ID], "{read}");
        assert_eq!(of(read, "['x', 1]"), [PARAM_MISMATCH_ID], "{read}");
    }
}

#[test]
fn an_element_that_doubles_with_each_read_of_itself_is_dropped() {
    // Two entries a level: the seventh step holds 254 entries, the eighth 510.
    let after = |n: usize| {
        let steps = "[$a] = [[$a, $a]]; ".repeat(n);
        a_after(&format!("$a = 1; {steps}"))
    };
    assert_ne!(after(7), "unknown");
    assert_eq!(after(8), "unknown");
    // Past it the array around `$a` is a shape, which is held to the same budget.
    assert_eq!(after(200), "unknown");
}

#[test]
fn a_destructured_value_crosses_a_call() {
    // PHP: `takesInt(): Argument #1 ($i) must be of type int, string given`.
    let src = |bind: &str| {
        format!("function relay($v): void {{ takesInt($v); }} function f(): void {{ {bind} relay($b); }}")
    };
    let ours = reads(&src("[$a, $b] = [1, 'x'];"));
    assert_eq!(ours, reads(&src("$t = [1, 'x']; $b = $t[1];")));
    assert_eq!(ours.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [ID], "{ours:?}");
}
