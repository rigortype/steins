//! The pin-gated lanes follow the catalog's verified window (issue #1160, slice 3):
//! ADR-0049 A11 is skewed unless the declared target's floor and the runtime are window
//! minors, a walk that expands a hierarchy row newer than the analysis floor is demoted
//! for arm deletion (R-row), and such a row is no extra silence for `class.undefined`.
//!
//! Every fixture is the witness table's (#1163 §8), run as a project against a boot
//! surface standing in for the engine at one minor, with or without a declared target.
//! The PHP truth beside each one was measured with `php -n` on 8.3.33, 8.4.25, 8.5.10 and
//! 8.6.0.

use std::path::PathBuf;

use steins_db::{
    GoverningRoot, PhpTarget, PhpTargetSource, Project, ProjectLayout, SourceFile, SteinsDatabase,
};
use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, CLASS_UNDEFINED_ID, Diagnostic, Folder, check_project_with_runtime,
};

/// A boot surface at one PHP minor: the classes it has beyond the catalog's, and the
/// issue-#28 gate (a runtime outside the declared range is no witness).
struct Engine {
    minor: (u16, u16),
    target: Option<PhpTarget>,
}

impl Folder for Engine {
    fn fold(
        &mut self,
        _name: &str,
        _args: &[steins_syntax::ArgValue],
        _strict: bool,
    ) -> Option<steins_syntax::ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        self.target.as_ref().is_none_or(|t| t.contains(self.minor))
    }
    fn boot_surface_class_like(&mut self, fqn: &str) -> Option<bool> {
        // The two 8.6 names the K7 fixture spells, present from 8.6 on; every other
        // name a fixture asks about is a project name the engine lacks.
        let since_86 = ["streamexception", "io\\ioexception"];
        let key = fqn.trim_start_matches('\\').to_ascii_lowercase();
        Some(self.minor >= (8, 6) && since_86.contains(&key.as_str()))
    }
    fn php_minor(&mut self) -> Option<(u16, u16)> {
        Some(self.minor)
    }
}

/// A declared target as Composer's `require.php` or `config.platform.php` reads.
fn target(raw: &str, floor: (u16, u16), ceiling: Option<(u16, u16)>) -> PhpTarget {
    PhpTarget { floor, ceiling, source: PhpTargetSource::Require, raw: raw.to_owned() }
}

fn caret(minor: u16) -> PhpTarget {
    target(&format!("^8.{minor}"), (8, minor), Some((8, u16::MAX)))
}

fn platform(minor: u16) -> PhpTarget {
    target(&format!("8.{minor}.0"), (8, minor), Some((8, minor)))
}

/// The findings of `id` over `files` with the engine at `minor` and `declared` as the
/// project's target.
fn run(
    files: &[(&str, &str)],
    minor: (u16, u16),
    declared: Option<PhpTarget>,
    id: &str,
) -> Vec<Diagnostic> {
    run_declared(files, minor, (declared, false), id)
}

/// [`run`] with the declaration whole: the readable target, and whether a declared
/// string was unreadable (issue #1112).
fn run_declared(
    files: &[(&str, &str)],
    minor: (u16, u16),
    (declared, unreadable): (Option<PhpTarget>, bool),
    id: &str,
) -> Vec<Diagnostic> {
    let root = GoverningRoot::new(
        PathBuf::from("/proj/composer.json"),
        PathBuf::from("/proj"),
        vec![PathBuf::from("/proj/vendor")],
        vec![],
    )
    .with_php_target(declared.clone())
    .with_php_target_unreadable(unreadable);
    let layout = ProjectLayout::new(PathBuf::from("/proj"), vec![root]);
    let db = SteinsDatabase::default();
    let handles: Vec<SourceFile> = files
        .iter()
        .map(|(path, src)| SourceFile::new(&db, format!("/proj/{path}"), (*src).to_owned()))
        .collect();
    let project = Project::new(&db, handles, layout, steins_db::PluginFacts::none());
    let mut engine = Engine { minor, target: declared };
    check_project_with_runtime(&db, project, &mut engine, true)
        .into_iter()
        .filter(|d| d.id == id)
        .collect()
}

fn lines(
    files: &[(&str, &str)],
    minor: (u16, u16),
    declared: Option<PhpTarget>,
    id: &str,
) -> Vec<u32> {
    run(files, minor, declared, id).iter().map(|d| d.line).collect()
}

const K1: &str = "<?php
interface Named { public function name(): string; }
class Account { public function id(): int { return 1; } }
final class NamedAccount extends Account implements Named {
    public function name(): string { return 'n'; }
}
function f(Account $a): void {
    if ($a instanceof Named) { echo $a->missing(); }
}
";

const K4: &str = "<?php
class AppError extends \\RuntimeException {}
final class Plain {}
function k(AppError|Plain $x): void {
    if ($x instanceof \\Throwable) { return; }
    $x->ctx();
}
";

/// K1 with an unrelated class over a builtin parent, which makes every closure walk
/// read the catalog.
fn k5() -> String {
    format!("{K1}class Unrelated extends \\RuntimeException {{}}\n")
}

/// Every cell the witness table counts as "win": the analysis floor in 8.4 to 8.6 and
/// the runtime in the declared range.
fn window_cells() -> Vec<((u16, u16), Option<PhpTarget>)> {
    let mut cells = Vec::new();
    for rt in [4, 5, 6] {
        cells.push(((8, rt), None));
        cells.push(((8, rt), Some(platform(rt))));
        cells.push(((8, rt), Some(caret(4))));
        cells.push(((8, rt), Some(target(">=8.4", (8, 4), None))));
        if rt >= 5 {
            cells.push(((8, rt), Some(caret(5))));
            cells.push(((8, rt), Some(target(">=8.5 <8.7", (8, 5), Some((8, 6))))));
        }
    }
    cells
}

/// Cells whose floor lies below the window (#1160 D3) or whose runtime does.
fn below_window_cells() -> Vec<((u16, u16), Option<PhpTarget>)> {
    vec![
        ((8, 3), None),
        ((8, 3), Some(caret(3))),
        ((8, 5), Some(caret(3))),
        ((8, 5), Some(caret(1))),
        ((8, 6), Some(caret(1))),
        ((8, 6), Some(target(">=8.1", (8, 1), None))),
    ]
}

#[test]
fn k1_a_project_only_arm_reports_in_every_window_cell() {
    // `Error: Call to undefined method NamedAccount::missing()` on 8.3 to 8.6.
    for (rt, declared) in window_cells().into_iter().chain(below_window_cells()) {
        let files = [("intersection.php", K1)];
        let got = lines(&files, rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert_eq!(got, vec![8], "runtime {rt:?}, target {declared:?}");
    }
}

#[test]
fn k4_k5_a_catalog_walk_reports_in_the_window_and_is_demoted_below_it() {
    // K4: `k(new Plain)` is an `Error` on 8.3 to 8.6, and `AppError` is a `Throwable`
    // on all of them. K5: as K1. The deletion and the closure ride catalog rows every
    // window minor declares, so the window reports and a floor below it is skewed.
    let k5 = k5();
    for (rt, declared) in window_cells() {
        let k4 = lines(&[("k4.php", K4)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert_eq!(k4, vec![6], "K4, runtime {rt:?}, target {declared:?}");
        let k5 = lines(&[("k5.php", &k5)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert_eq!(k5, vec![8], "K5, runtime {rt:?}, target {declared:?}");
    }
    for (rt, declared) in below_window_cells() {
        let k4 = lines(&[("k4.php", K4)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert!(k4.is_empty(), "K4, runtime {rt:?}, target {declared:?}: {k4:?}");
        let k5 = lines(&[("k5.php", &k5)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert!(k5.is_empty(), "K5, runtime {rt:?}, target {declared:?}: {k5:?}");
    }
}

#[test]
fn k4_is_silent_on_a_runtime_above_the_pin() {
    // No table was read at 8.7, whatever the project declares.
    for declared in [None, Some(caret(5)), Some(target(">=8.4", (8, 4), None))] {
        let got = lines(&[("k4.php", K4)], (8, 7), declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert!(got.is_empty(), "target {declared:?}: {got:?}");
    }
}

const POLYFILL: &str = "<?php
namespace Io\\Poll;
class PollException extends \\RuntimeException {}
";

const S1_USE: &str = "<?php
final class Mine extends \\Io\\Poll\\PollException { public function only(): void {} }
final class Other {}
function g(Mine|Other $x): void {
    if ($x instanceof \\Io\\IoException) { return; }
    $x->only();
}
";

fn s1(rt: (u16, u16), declared: Option<PhpTarget>) -> Vec<u32> {
    let files = [("poly1.php", POLYFILL), ("alt/poly2.php", POLYFILL), ("use.php", S1_USE)];
    lines(&files, rt, declared, CALL_UNDEFINED_METHOD_ID)
}

#[test]
fn s1_a_twice_declared_polyfill_of_a_newer_class_is_silent_on_an_older_floor() {
    // 8.5.10 with the polyfill loaded: `g(new Mine)` runs line 6 without error, so a
    // finding that the receiver is `{Other}` is false there. On 8.6.0 the builtin
    // `PollException` is-a `Io\IoException`, `Mine` returns at the guard, and only
    // `Other` reaches line 6: a true `call.undefined-method`.
    assert!(s1((8, 5), None).is_empty(), "runtime 8.5");
    assert!(s1((8, 6), Some(caret(5))).is_empty(), "`^8.5` on 8.6: the floor is 8.5");
    assert!(s1((8, 5), Some(caret(5))).is_empty(), "`^8.5` on 8.5");
    assert!(s1((8, 6), Some(caret(4))).is_empty(), "`^8.4` on 8.6");
    assert_eq!(s1((8, 6), None), vec![6], "runtime 8.6");
    assert_eq!(s1((8, 6), Some(platform(6))), vec![6], "platform 8.6.0");
}

const K7: &str = "<?php
function k7(): void {
    try {
        $e = new \\StreamException('x');
    } catch (\\Io\\IoException $e) {
    }
}
";

#[test]
fn k7_a_class_newer_than_the_floor_is_undefined_on_an_older_runtime() {
    // 8.5.10: `Class \"StreamException\" not found`; 8.6.0 constructs it. The catalog's
    // 8.6 row is no extra silence for an 8.5 runtime: the sidecar decides, as it did
    // before the catalog read 8.6.
    let undefined = |rt, declared| lines(&[("k7.php", K7)], rt, declared, CLASS_UNDEFINED_ID);
    assert_eq!(undefined((8, 5), None), vec![4, 5], "runtime 8.5, no target");
    assert_eq!(undefined((8, 5), Some(platform(5))), vec![4, 5], "platform 8.5.0");
    assert!(undefined((8, 6), None).is_empty(), "runtime 8.6");
    assert!(undefined((8, 6), Some(platform(6))).is_empty(), "platform 8.6.0");
    // A floor of 8.5 on an 8.6 engine: the row is newer than the floor, so the engine
    // answers, and it has the classes.
    assert!(undefined((8, 6), Some(caret(5))).is_empty(), "`^8.5` on 8.6");
}

const S2: &str = "<?php
final class Bag extends \\SplObjectStorage {}
final class Plain {}
function g(Bag|Plain $x): mixed {
    if ($x instanceof \\SeekableIterator) { return null; }
    return $x->current();
}
";

#[test]
fn s2_an_edge_php_8_4_added_is_read_only_inside_the_window() {
    // 8.3.33: `Bag` is no `SeekableIterator`, and `Bag::current()` succeeds. 8.4 and
    // later: it is one, and only `Plain` reaches the call.
    for (rt, declared) in window_cells() {
        let got = lines(&[("s2.php", S2)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert_eq!(got, vec![6], "runtime {rt:?}, target {declared:?}");
    }
    for (rt, declared) in below_window_cells() {
        let got = lines(&[("s2.php", S2)], rt, declared.clone(), CALL_UNDEFINED_METHOD_ID);
        assert!(got.is_empty(), "runtime {rt:?}, target {declared:?}: {got:?}");
    }
}

#[test]
fn an_unreadable_declaration_is_outside_the_window_on_every_runtime() {
    // `"php": ">= 8.1"` (issue #1112) on an 8.4 to 8.6 engine: the declaration may
    // reach 8.1, where K4's deletion rides rows nothing verified, so the walk is
    // demoted as `^8.1`'s is. K1 rides project edges only and still reports.
    let k4 = [("k4.php", K4)];
    let k1 = [("intersection.php", K1)];
    for rt in [(8, 4), (8, 5), (8, 6)] {
        for declared in [None, Some(caret(5))] {
            let shape = (declared.clone(), true);
            let got = run_declared(&k4, rt, shape.clone(), CALL_UNDEFINED_METHOD_ID);
            assert!(got.is_empty(), "K4, runtime {rt:?}, beside {declared:?}: {got:?}");
            if declared.as_ref().is_none_or(|t| t.contains(rt)) {
                let got = run_declared(&k1, rt, shape, CALL_UNDEFINED_METHOD_ID);
                assert_eq!(got.len(), 1, "K1, runtime {rt:?}, beside {declared:?}");
            }
        }
    }
}

const POLYFILL_COUNTABLE: &str = "<?php
namespace Io\\Poll;
if (!class_exists(PollException::class)) {
    class PollException extends \\RuntimeException implements \\Countable {
        public function count(): int { return 1; }
    }
}
";

const POLY_ACCEPT: &str = "<?php
final class Mine extends \\Io\\Poll\\PollException {}
function c(\\Countable $c): int { return count($c); }
function go(): void { echo c(new Mine('m')), \"\\n\"; }
";

fn poly_accept(rt: (u16, u16), declared: Option<PhpTarget>) -> Vec<u32> {
    let files = [
        ("p1.php", POLYFILL_COUNTABLE),
        ("alt/p2.php", POLYFILL_COUNTABLE),
        ("use.php", POLY_ACCEPT),
    ];
    lines(&files, rt, declared, "type.argument-mismatch")
}

#[test]
fn a_polyfill_of_a_newer_class_is_not_judged_by_its_row_on_an_older_floor() {
    // 8.4.25 and 8.5.10 with the polyfill loaded: `Mine` is a `Countable` and `c(new
    // Mine('m'))` prints 1. The 8.6 row says `PollException` is no `Countable`, which
    // only an 8.6 floor may read (issue #1160 R-row, in acceptance as in deletion).
    for rt in [(8, 4), (8, 5)] {
        assert!(poly_accept(rt, None).is_empty(), "runtime {rt:?}");
        assert!(poly_accept(rt, Some(caret(4))).is_empty(), "`^8.4` on {rt:?}");
    }
    assert!(poly_accept((8, 6), Some(caret(5))).is_empty(), "`^8.5` on 8.6");
}

const THROW_86: &str = "<?php
/** @throws \\RuntimeException */
function t4(): void { throw new \\StreamException('x'); }
";

#[test]
fn a_throw_through_a_row_of_the_floor_is_judged_in_the_throw_fixpoint() {
    // 8.6.0: `t4()` lets a `StreamException` escape, which is an `Io\IoException` and
    // no `RuntimeException`. The throw fixpoint builds its own contexts; they carry the
    // run's floor, so an 8.6 row reads as one the floor has, and the finding stands.
    let undeclared = |declared| lines(&[("t.php", THROW_86)], (8, 6), declared, "throw.undeclared");
    assert_eq!(undeclared(None), vec![3], "runtime 8.6, no target");
    assert_eq!(undeclared(Some(platform(6))), vec![3], "platform 8.6.0");
    assert_eq!(undeclared(Some(caret(6))), vec![3], "`^8.6`");
    // A floor of 8.5 lacks the class, so the row says nothing there.
    assert!(undeclared(Some(caret(5))).is_empty(), "`^8.5` on 8.6");
}
