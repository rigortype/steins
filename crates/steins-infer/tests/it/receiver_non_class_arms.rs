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
class Open {}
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

/// The value lane reports the same `Error` from a proven value, in the scope's own walk or
/// from a call that binds one. Its finding stays and this lane's goes.
#[test]
fn one_site_gets_one_finding() {
    rows(&[
        ("null bound", "function f(?int $v): void { $v->m(); }\nf(null);", &[CALL_ON_NULL_ID]),
        ("int bound", "function f(User|int $v): void { $v->missing(); }\nf(3);", NON_OBJECT),
        (
            "narrowed to null",
            "function f(?User $v): void { if ($v === null) { $v->missing(); } }",
            &[CALL_ON_NULL_ID],
        ),
        (
            "two sites",
            "function f(?User $v): void { $v->missing(); }\nfunction g(?User $v): void { $v->missing(); }\nf(null);",
            &[CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID],
        ),
    ]);
    // The binding call in another file.
    let callee = format!("{PRELUDE}function f(?User $v): void {{ $v->missing(); }}\n");
    let got = check_files(&[("a.php", &callee), ("b.php", "<?php\nf(null);\n")], true);
    assert_eq!(got.iter().map(|d| d.id).collect::<Vec<_>>(), [CALL_ON_NULL_ID], "{got:?}");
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
