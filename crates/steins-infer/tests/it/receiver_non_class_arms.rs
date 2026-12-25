//! Issue #1289 — an arm of a declared receiver that is never an object fails the call as
//! surely as a class arm that lacks the method. `null` fails unless the call is `?->`; a
//! scalar or an array fails either way. The declared-receiver lane reports when **every**
//! arm fails, and stays silent as soon as one may pass.
//!
//! With a class arm in the lane the id is the undefined-method pair, routed by the weakest
//! premise (ADR-0049 A13). With none it is `call.on-non-object`, `Verified` premises only.
//!
//! The `PHP:` note of every row was read off PHP 8.6.1 (strict mode, no `conf.d`) by a
//! driver that calls the function with each value its declaration admits.

use std::path::PathBuf;

use steins_db::{Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{
    CALL_ON_NON_OBJECT_ID, CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, Diagnostic, Folder,
    PHPDOC_UNDEFINED_METHOD_ID, check_project,
};

/// A ready boot surface, or one with the A9 family gate shut.
struct Boot {
    available: bool,
}

impl Folder for Boot {
    fn fold(
        &mut self,
        _name: &str,
        _args: &[steins_syntax::ArgValue],
        _strict: bool,
    ) -> Option<steins_syntax::ArgValue> {
        None
    }
    /// `settype(mixed &$var, string $type): bool`, as PHP reflects it.
    fn builtin_return_type(&mut self, name: &str) -> Option<String> {
        name.eq_ignore_ascii_case("settype").then(|| "bool".to_owned())
    }
    fn builtin_param_counts(&mut self, name: &str) -> Option<(u32, u32)> {
        name.eq_ignore_ascii_case("settype").then_some((2, 2))
    }
    fn absence_family_available(&mut self) -> bool {
        self.available
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        self.available.then_some(false)
    }
}

const PRELUDE: &str = "<?php
declare(strict_types=1);
final class User { public function name(): string { return 'u'; } }
final class Guest { public function missing(): int { return 1; } }
final class NotStr {}
final class Magic { public function __call(string $m, array $a): mixed { return null; } }
class Open { public function nm(): string { return ''; } }
class Sub extends Open { public function missing(): int { return 1; } }
/** @phpstan-assert !Guest $x */ function notGuest(mixed $x): void {}
function set(mixed &$x): void { $x = new Guest(); }
";

fn check_files(files: &[(&str, &str)], available: bool) -> Vec<Diagnostic> {
    let db = SteinsDatabase::default();
    let sources = files
        .iter()
        .map(|(name, src)| SourceFile::new(&db, format!("/proj/{name}"), (*src).into()))
        .collect();
    let layout = ProjectLayout::new(PathBuf::from("/proj"), vec![]);
    let project = Project::new(&db, sources, layout, steins_db::PluginFacts::none());
    check_project(&db, project, &mut Boot { available })
        .into_iter()
        .filter(|d| {
            [
                CALL_ON_NON_OBJECT_ID,
                CALL_ON_NULL_ID,
                CALL_UNDEFINED_METHOD_ID,
                PHPDOC_UNDEFINED_METHOD_ID,
            ]
            .contains(&d.id)
        })
        .collect()
}

fn findings(body: &str) -> Vec<Diagnostic> {
    check_files(&[("a.php", &format!("{PRELUDE}{body}\n"))], true)
}

fn ids(body: &str) -> Vec<&'static str> {
    findings(body).iter().map(|d| d.id).collect()
}

/// Assert each `(row, code, ids)` and list every row that moved.
fn rows(table: &[(&str, &str, &[&str])]) {
    let moved: Vec<String> = table
        .iter()
        .filter_map(|(row, code, want)| {
            let got = ids(code);
            (got != *want).then(|| format!("{row}: want {want:?}, got {got:?}\n    {code}"))
        })
        .collect();
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

const UNDEFINED: &[&str] = &[CALL_UNDEFINED_METHOD_ID];
const ASSERTED: &[&str] = &[PHPDOC_UNDEFINED_METHOD_ID];
const NON_OBJECT: &[&str] = &[CALL_ON_NON_OBJECT_ID];
const SILENT: &[&str] = &[];

#[test]
fn the_witness_table() {
    rows(&[
        // PHP: Error for `User`, Error for null.
        ("E07", "function f(?User $u): void { $u->missing(); }", UNDEFINED),
        // PHP: Error on both arms.
        ("R2", "function f(User|int $v): void { $v->missing(); }", UNDEFINED),
        // PHP: Error on both arms.
        ("R6", "function f(?int $v): void { $v->m(); }", NON_OBJECT),
        // PHP: null clean, `User` Error.
        ("N20", "function f(?User $u): void { $u?->missing(); }", SILENT),
        // PHP: `User` clean, null Error.
        ("N21", "function f(?User $u): void { $u->name(); }", SILENT),
        // PHP: `Magic` clean, `User` Error.
        ("N22", "function f(User|Magic $v): void { $v->missing(); }", SILENT),
        // PHP: Error on both arms.
        ("R5", "function f(User|NotStr $v): void { $v->missing(); }", UNDEFINED),
        // PHP: Error, `?->` does not excuse a scalar.
        ("R7", "function f(int $i): void { $i?->m(); }", NON_OBJECT),
    ]);
}

#[test]
fn nullsafe_excuses_null_and_nothing_else() {
    rows(&[
        // PHP: Error on both arms.
        ("class and scalar", "function f(User|int $v): void { $v?->missing(); }", UNDEFINED),
        // PHP: Error on both arms.
        ("two scalars", "function f(int|string $v): void { $v?->m(); }", NON_OBJECT),
        // PHP: null clean.
        ("null arm", "function f(User|int|null $v): void { $v?->missing(); }", SILENT),
        // PHP: null clean.
        ("nullable scalar", "function f(?int $v): void { $v?->m(); }", SILENT),
        // PHP: null clean, though no arm spells it.
        ("implicit null", "function f(User|int $v = null): void { $v?->missing(); }", SILENT),
        // PHP: null clean, though no arm spells it.
        ("implicit null, scalars", "function f(int|string $v = null): void { $v?->m(); }", SILENT),
        // PHP: null clean; the docblock leaves the arm out.
        (
            "null the docblock omits",
            "/** @param User|int $v */ function f(User|int|null $v): void { $v?->missing(); }",
            SILENT,
        ),
        // PHP: Error; a class-only lane keeps ADR-0049's leg (l).
        ("class alone", "function f(User $v): void { $v?->missing(); }", SILENT),
    ]);
}

#[test]
fn one_arm_that_may_pass_is_silence() {
    rows(&[
        // PHP: `Magic` clean.
        ("__call beside null", "function f(?Magic $v): void { $v->missing(); }", SILENT),
        // PHP: `Guest` clean.
        ("a class has it", "function f(User|Guest|null $v): void { $v->missing(); }", SILENT),
        // PHP: `Sub` clean.
        ("a descendant has it", "function f(?Open $v): void { $v->missing(); }", SILENT),
        // PHP: `Guest` clean.
        ("object", "function f(object|int $v): void { $v->missing(); }", SILENT),
        // PHP: an object handle may be behind the word.
        ("resource", "/** @param User|resource $v */ function f($v): void { $v->missing(); }", SILENT),
        // PHP: a closure may be behind it.
        ("callable", "/** @param User|callable $v */ function f($v): void { $v->missing(); }", SILENT),
        // PHP: `Guest` clean after the by-reference call.
        ("by-ref write", "function f(User|int $v): void { set($v); $v->missing(); }", SILENT),
        // PHP: clean.
        ("rebound", "function f(?int $v): void { $v = new Guest(); $v->missing(); }", SILENT),
        // PHP: clean on the second pass.
        (
            "rebound in a loop",
            "function f(?int $v): void { foreach ([1, 2] as $i) { if ($i === 2) { $v->missing(); } $v = new Guest(); } }",
            SILENT,
        ),
    ]);
}

#[test]
fn the_id_follows_the_weakest_premise() {
    rows(&[
        // PHP: Error for both claimed types; nothing enforces the claim.
        ("docblock lane", "/** @param User|int $v */ function f($v): void { $v->missing(); }", ASSERTED),
        // PHP: Error for both claimed types.
        ("array arm", "/** @param User|list<int> $v */ function f($v): void { $v->missing(); }", ASSERTED),
        // `call.on-non-object` takes `Verified` premises only.
        ("docblock scalars", "/** @param int|null $v */ function f($v): void { $v->m(); }", SILENT),
        // PHP: `Guest` clean, and the hint admits it; the docblock alone leaves it out.
        (
            "an arm the docblock omits",
            "/** @param User|int $v */ function f(User|Guest|int $v): void { $v->missing(); }",
            ASSERTED,
        ),
        // PHP: `Guest` clean.
        (
            "an arm the docblock omits, scalars left",
            "/** @param int|null $v */ function f(Guest|int|null $v): void { $v->missing(); }",
            SILENT,
        ),
        // PHP: `Guest` clean, since the assertion helper checks nothing.
        (
            "an arm an assertion deleted",
            "function f(User|Guest|int $v): void { notGuest($v); $v->missing(); }",
            ASSERTED,
        ),
        // PHP: `Guest` clean.
        (
            "an arm an assertion deleted, scalars left",
            "function f(Guest|int|null $v): void { notGuest($v); $v->missing(); }",
            SILENT,
        ),
        // PHP: Error; the runtime test holds `Guest` out whatever the docblock says.
        (
            "a runtime test settles the omitted arm",
            "/** @param int|null $v */ function f(Guest|int|null $v): void { if (!$v instanceof Guest) { $v->missing(); } }",
            NON_OBJECT,
        ),
    ]);
}

/// A guard that no value of the lane passes leaves a dead body, as it does for a lane of
/// classes alone (issue #930): `is_callable` is false on a null or a scalar, and
/// `method_exists` throws on one. A `string` may name a class, so it keeps the body alive.
#[test]
fn a_member_guard_no_arm_passes_is_a_dead_body() {
    rows(&[
        // PHP: the body never runs.
        (
            "is_callable, null",
            "function f(?User $v): void { if (is_callable([$v, 'missing'])) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: the body never runs.
        (
            "is_callable, scalar",
            "function f(User|int $v): void { if (is_callable([$v, 'missing'])) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: the body never runs.
        (
            "is_callable, no class",
            "function f(?int $v): void { if (is_callable([$v, 'm'])) { $v->m(); } }",
            SILENT,
        ),
        // PHP: `User` clean, int a TypeError from the guard.
        (
            "method_exists, scalar",
            "function f(User|int $v): void { if (method_exists($v, 'missing')) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: Error on both arms, in the branch the guard failed on.
        (
            "the other side",
            "function f(?User $v): void { if (is_callable([$v, 'missing'])) { return; } $v->missing(); }",
            UNDEFINED,
        ),
        // PHP: Error for the string 'Guest', which passes the guard.
        (
            "method_exists, string",
            "function f(User|string $v): void { if (method_exists($v, 'missing')) { $v->missing(); } }",
            NON_OBJECT,
        ),
    ]);
}

/// In one walk of one scope the value lane goes first: where it reports the call, this lane
/// says nothing of it. A call that binds a value is walked apart from the scope's own pass,
/// and each says what it proved: the first of that value, the second of every value.
#[test]
fn the_value_lane_goes_first_within_one_walk() {
    rows(&[
        (
            "narrowed to int",
            "function f(User|int $v): void { if (is_int($v)) { $v->missing(); } }",
            NON_OBJECT,
        ),
        (
            "narrowed to int, in an argument",
            "function f(User|int $v): void { if (is_int($v)) { set($v->missing()); } }",
            NON_OBJECT,
        ),
        (
            "narrowed to null",
            "function f(?User $v): void { if ($v === null) { $v->missing(); } }",
            &[CALL_ON_NULL_ID],
        ),
        (
            "two sites",
            "function f(?User $v): void { $v->missing(); }\nfunction g(?User $v): void { $v->missing(); }\nf(null);",
            &[CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, CALL_UNDEFINED_METHOD_ID],
        ),
        (
            "null bound",
            "function f(?int $v): void { $v->m(); }\nf(null);",
            &[CALL_ON_NULL_ID, CALL_ON_NON_OBJECT_ID],
        ),
        (
            "int bound",
            "function f(User|int $v): void { $v->missing(); }\nf(3);",
            &[CALL_ON_NON_OBJECT_ID, CALL_UNDEFINED_METHOD_ID],
        ),
    ]);
    // The binding call in another file.
    let callee = format!("{PRELUDE}function f(?User $v): void {{ $v->missing(); }}\n");
    let got = check_files(&[("a.php", &callee), ("b.php", "<?php\nf(null);\n")], true);
    let got: Vec<_> = got.iter().map(|d| d.id).collect();
    assert_eq!(got, [CALL_UNDEFINED_METHOD_ID, CALL_ON_NULL_ID]);
}

#[test]
fn the_messages_name_the_non_class_arms() {
    let mixed = findings("function f(User|int|null $v): void { $v->missing(); }");
    assert_eq!(
        mixed[0].message,
        "call to undefined method User::missing() — declared receiver $v narrowed to {User|int|null}, \
         hierarchy and descendants fully enumerated, no __call, no @method/@property/@mixin; \
         every other arm is an Error (Call to a member function on int|null)"
    );
    let plain = findings("function f(?int $v): void { $v->m(); }");
    assert_eq!(
        plain[0].message,
        "method call $v->m() — $v is proven int|null on this path, no object arm left in its \
         declared type — proven Error (Call to a member function on int|null)"
    );
    let classes = findings("function f(User $v): void { $v->missing(); }");
    assert!(classes[0].message.ends_with("no @method/@property/@mixin"), "{classes:?}");
}

/// A class arm's absence needs the A9 family; a scalar's does not.
#[test]
fn only_a_class_arm_needs_the_absence_family() {
    let run = |body: &str| -> Vec<&'static str> {
        check_files(&[("a.php", &format!("{PRELUDE}{body}\n"))], false).iter().map(|d| d.id).collect()
    };
    assert_eq!(run("function f(?User $v): void { $v->missing(); }"), SILENT);
    assert_eq!(run("function f(?int $v): void { $v->m(); }"), NON_OBJECT);
}

/// The record of what a docblock keeps off a lane belongs to the lane, so every operation
/// on the lane keeps it: a deletion, a deletion of the last arm, a join, a copy. Each row
/// lets a `Guest`, which has the method, through to the call.
///
/// PHP, every row unless noted: `Guest` clean, every other value an Error.
#[test]
fn a_type_only_a_docblock_keeps_off_the_lane_is_never_forgotten() {
    const DOC: &str = "/** @param int|null $v */ function f(Guest|int|null $v): void ";
    const MIXED: &str = "/** @param User|null $v */ function f(User|Guest|null $v): void ";
    let scalars = |body: &str| ids(&format!("{DOC}{{ {body} }}"));
    let mixed = |body: &str| ids(&format!("{MIXED}{{ {body} }}"));

    // A guard empties the lane on one side and the join meets the other side's arms. With no
    // class arm the id would be a proof's, so the record silences it.
    for body in [
        "if ($v instanceof Guest) { echo ''; } $v->missing();",
        "if (!$v instanceof Guest) { echo ''; } $v->missing();",
        "if (is_object($v)) { echo ''; } $v->missing();",
        "if (is_int($v)) { echo 1; } elseif (is_null($v)) { echo 2; } else { echo 3; } $v->missing();",
        "if ($v instanceof Guest) { try { echo ''; } finally {} } $v->missing();",
        "$v instanceof Guest && print(''); $v->missing();",
        "$b = $v instanceof Guest; if ($b) { echo ''; } $v->missing();",
        "$c = $v; if ($c instanceof Guest) { echo ''; } $c->missing();",
        "switch (true) { case $v instanceof Guest: echo ''; break; default: } $v->missing();",
        "$r = match (true) { $v instanceof Guest => 1, default => 2 }; $v->missing();",
        "$r = match (true) { is_int($v) => 1, $v === null => 2, default => 3 }; $v->missing();",
        "foreach ([1, 2] as $_) { if ($v instanceof Guest) { continue; } } $v->missing();",
        "if (method_exists($v, 'missing')) { echo ''; } $v->missing();",
        "if ($v === 5) { echo ''; } $v->missing();",
        "$f = function () use ($v) { $v->missing(); }; $f();",
    ] {
        assert_eq!(scalars(body), SILENT, "{body}");
    }
    // With a class arm left, the join is the lane the guard split, and the finding rests on
    // the docblock as it does with no guard at all.
    for body in [
        "$v->missing();",
        "if ($v instanceof Guest) { $n = 'g'; } else { $n = 'o'; } $v->missing();",
        "if (!$v instanceof Guest) { echo ''; } $v->missing();",
        "switch (true) { case $v instanceof Guest: echo ''; break; default: } $v->missing();",
        "$b = $v instanceof Guest ? 1 : 2; $v->missing();",
        "while ($v instanceof Guest) { break; } $v->missing();",
        // PHP: only a `Guest` arrives, clean; the docblock says none does.
        "if ($v instanceof Guest || rand() < 0) { $v->missing(); }",
        // The arm that carried the record dies after the join and hands it on.
        "if ($v instanceof User) { $k = 1; } else { $k = 2; } if ($v !== null) { $v->missing(); }",
    ] {
        assert_eq!(mixed(body), ASSERTED, "{body}");
    }

    // `=== null` pins the value and drops the lane on its side, so the join has none.
    assert_eq!(
        mixed("if ($v === null) { $k = 0; } elseif (method_exists($v, 'missing')) { $k = 1; } else { $k = 2; } $v->missing();"),
        SILENT
    );

    rows(&[
        (
            "a declared return",
            "/** @return User|null */ function mk(): User|Guest|null { return $GLOBALS['g'] ?? new Guest(); }\nfunction f(): void { $x = mk(); if ($x instanceof Guest) { $k = 1; } $x->missing(); }",
            ASSERTED,
        ),
        // An assertion helper checks nothing, so what it deletes is a docblock's word too.
        (
            "an assertion, then a test",
            "function f(Guest|User|int $v): void { notGuest($v); if ($v instanceof Guest) { echo ''; } $v->missing(); }",
            ASSERTED,
        ),
        (
            "an assertion, then a test, scalars left",
            "function f(Guest|int|null $v): void { notGuest($v); if ($v instanceof Guest) { echo ''; } $v->missing(); }",
            SILENT,
        ),
        // The assertion deletes the last arm the test left.
        (
            "a test, then an assertion",
            "function f(User|Guest|null $v): void { if ($v instanceof Guest) { notGuest($v); } $v->missing(); }",
            ASSERTED,
        ),
        (
            "a test, then an assertion, scalars left",
            "function f(Guest|int|null $v): void { if ($v instanceof Guest) { notGuest($v); } $v->missing(); }",
            SILENT,
        ),
        // A lane of classes alone reads the record as the mixed one does.
        (
            "classes alone",
            "/** @param User $v */ function f(User|Guest $v): void { $v->missing(); }",
            ASSERTED,
        ),
        (
            "classes alone, joined",
            "/** @param User $v */ function f(User|Guest $v): void { if ($v instanceof Guest) { echo ''; } $v->missing(); }",
            ASSERTED,
        ),
        // A shape guard deletes the array arm. PHP: a `Bag` answers `isset` with false.
        (
            "a shape guard",
            "final class Bag extends ArrayObject { public function missing(): void {} }\n/** @param User|array{k: int} $v */ function f(User|Bag|array $v): void { if (!isset($v['k'])) { $v->missing(); } }",
            ASSERTED,
        ),
        // The value fact a join mints from the lane is no stronger than the lane.
        (
            "a value joined with the lane",
            "/** @param int $v */ function f(Guest|int $v): void { if (rand() < 0) { $v = 4; } $v->missing(); }",
            SILENT,
        ),
    ]);
}

/// PHP: `Guest` clean in the first branch, an Error for every value in the second, which a
/// runtime test keeps `Guest` out of.
#[test]
fn a_runtime_test_that_deletes_the_recorded_type_restores_the_proof() {
    rows(&[
        (
            "both branches of the test",
            "/** @param User|null $v */ function f(User|Guest|null $v): void { if ($v instanceof Guest) { $v->missing(); } else { $v->missing(); } }",
            UNDEFINED,
        ),
        (
            "an early return",
            "/** @param int|null $v */ function f(Guest|int|null $v): void { if ($v instanceof Guest) { return; } $v->missing(); }",
            NON_OBJECT,
        ),
        (
            "a type predicate",
            "/** @param int|null $v */ function f(Guest|int|null $v): void { if (is_object($v)) { return; } $v->missing(); }",
            NON_OBJECT,
        ),
    ]);
}

/// A held `is_callable([$v, 'm'])` vouches the call for the binding it tested.
#[test]
fn a_held_is_callable_vouches_the_call_it_guards() {
    rows(&[
        // PHP: `Guest` clean, everything else skips the body.
        (
            "nullable docblock",
            "/** @param ?User $v */ function f($v): void { if (is_callable([$v, 'missing'])) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: `Guest` clean, everything else skips the body.
        (
            "a native arm the docblock omits",
            "/** @param User|null $v */ function f(User|Guest|null $v): void { if (is_callable([$v, 'missing'])) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: `Guest` clean, everything else skips the body.
        (
            "class alone",
            "/** @param User $v */ function f($v): void { if (is_callable([$v, 'MISSING'])) { $v->missing(); } }",
            SILENT,
        ),
        // PHP: another method; `User` an Error.
        (
            "another method",
            "/** @param User $v */ function f($v): void { if (is_callable([$v, 'name'])) { $v->missing(); } }",
            ASSERTED,
        ),
        // PHP: the vouched value is gone; Error.
        (
            "rebound",
            "/** @param User $w */ function f($v, $w): void { if (is_callable([$v, 'missing'])) { $v = $w; $v->missing(); } }",
            ASSERTED,
        ),
        // PHP: Error for `User` after the guard.
        (
            "after the guard",
            "/** @param User $v */ function f($v): void { if (is_callable([$v, 'missing'])) { echo ''; } $v->missing(); }",
            ASSERTED,
        ),
        // PHP: a `Guest` runs the body, and `$z->zap()` is an Error on null.
        (
            "the body is live where a docblock alone omits a type",
            "/** @param User|null $v */ function f(User|Guest|null $v): void { if ($v instanceof Guest) { echo ''; } if (is_callable([$v, 'missing'])) { $z = null; $z->zap(); } }",
            &[CALL_ON_NULL_ID],
        ),
        // PHP: an ancestor-qualified name is callable on `Sub`, so the body runs.
        (
            "an ancestor-qualified name",
            "function f(?Sub $v): void { if (is_callable([$v, 'Open::nm'])) { $z = null; $z->zap(); } }",
            &[CALL_ON_NULL_ID],
        ),
    ]);
}

/// PHP: `true` or a `Guest` takes the object branch and runs clean; only `null` and `false`
/// raise. An out-parameter reads its input off the lane, and the docblock that names `null`
/// alone is no proof of it.
#[test]
fn an_out_parameter_input_rests_on_the_docblock_that_names_it() {
    rows(&[
        (
            "a bool beside",
            "/** @param null $v */ function f(User|bool|null $v): void { settype($v, 'bool'); $x = $v ? new Guest() : null; $x->missing(); }",
            SILENT,
        ),
        (
            "a nullable bool",
            "/** @param null $v */ function f(?bool $v): void { settype($v, 'bool'); $x = $v ? new Guest() : null; $x->missing(); }",
            SILENT,
        ),
        (
            "an object and a string beside",
            "/** @param null $v */ function f(Guest|string|null $v): void { settype($v, 'bool'); $x = $v ? new Guest() : null; $x->missing(); }",
            SILENT,
        ),
        // PHP: `false` stays `false`, so every call raises.
        (
            "a native hint alone",
            "function f(false $v): void { settype($v, 'bool'); $x = $v ? new Guest() : null; $x->missing(); }",
            &[CALL_ON_NULL_ID],
        ),
    ]);
}
