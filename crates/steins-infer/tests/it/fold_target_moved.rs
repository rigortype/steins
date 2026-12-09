//! Issue #1158: the value fold answers by the runtime's minor, so a call whose answer
//! moved between minors (measured 8.5 to 8.6: the trim family on `\f`, `array_filter`
//! with an invalid `$mode`) is declined when the declared target admits the other
//! side of the move, and folds as before everywhere else.
//!
//! The engine here is a mock that answers like the PHP minor it reports, so the
//! tests need no `php` on `PATH`; the answers were probed on 8.5.10 and 8.6.0.

use steins_db::{PhpTarget, PhpTargetSource};
use steins_infer::{EngineFolder, FoldEngine, RETURN_ID, check_with};
use steins_sidecar::{
    ClassReflection, ConstantDefined, EnvInfo, FoldArg, FoldKey, FoldResult, FoldValue,
    PregCompile, Reflection,
};
use steins_syntax::SourceTree;

struct Mock {
    version: &'static str,
}

impl Mock {
    fn at_least_86(&self) -> bool {
        self.version.starts_with("8.6")
    }
}

impl FoldEngine for Mock {
    fn env(&mut self) -> Option<EnvInfo> {
        Some(EnvInfo {
            php_version: self.version.to_owned(),
            extensions: vec!["Core".to_owned(), "standard".to_owned()],
            sapi: "cli".to_owned(),
            int_size: Some(8),
        })
    }
    fn reflect(&mut self, _target: &str) -> Option<Reflection> {
        None
    }
    fn reflect_class(&mut self, _target: &str) -> Option<ClassReflection> {
        None
    }
    fn fold(&mut self, name: &str, args: &[FoldArg], _strict: bool) -> FoldResult {
        if name == "array_filter" {
            // `array_filter([1, 0, 2], null, 5)`: a value on 8.5, a `ValueError` on 8.6.
            return if self.at_least_86() {
                FoldResult::Throw { class: "ValueError".to_owned() }
            } else {
                let kept = vec![
                    (FoldKey::Int(0), FoldValue::Int(1)),
                    (FoldKey::Int(2), FoldValue::Int(2)),
                ];
                FoldResult::Value(FoldValue::Array(kept))
            };
        }
        if let (&"count", Some(FoldArg::Array(items))) = (&name, args.first()) {
            return FoldResult::Value(FoldValue::Int(items.len() as i64));
        }
        let Some(FoldArg::Str(s)) = args.first() else { return FoldResult::widen("mock") };
        let mut mask: Vec<char> = " \t\n\r\0\x0b".chars().collect();
        if self.at_least_86() {
            mask.push('\x0c');
        }
        let explicit = match args.get(1) {
            None => None,
            Some(FoldArg::Str(m)) => Some(m.clone()),
            Some(_) => return FoldResult::widen("mock"),
        };
        let strips = |c: char| match &explicit {
            Some(m) => m.contains(c),
            None => mask.contains(&c),
        };
        let kept = match name {
            "trim" => s.trim_matches(strips),
            "ltrim" => s.trim_start_matches(strips),
            "rtrim" | "chop" => s.trim_end_matches(strips),
            _ => return FoldResult::widen("mock"),
        };
        FoldResult::Value(FoldValue::Str(kept.to_owned()))
    }
    fn preg_compile(&mut self, _pattern: &str) -> Option<PregCompile> {
        None
    }
    fn constant_defined(&mut self, _name: &str) -> Option<ConstantDefined> {
        None
    }
    fn restarts(&self) -> u32 {
        0
    }
}

/// A declared target as `(raw, floor, ceiling)`.
type Declared = Option<(&'static str, (u16, u16), Option<(u16, u16)>)>;

/// `type.return-mismatch` lines of `src` on runtime `version` under `target`, as
/// `(raw, floor, ceiling)` — `None` is no declaration.
fn reports(src: &str, version: &'static str, target: Declared) -> Vec<u32> {
    reports_declaring(src, version, target, false)
}

/// [`reports`] under a declaration the parser could not read (`require.php` `"<8.6"`).
fn reports_unreadable(src: &str, version: &'static str) -> Vec<u32> {
    reports_declaring(src, version, None, true)
}

fn reports_declaring(
    src: &str,
    version: &'static str,
    target: Declared,
    unreadable: bool,
) -> Vec<u32> {
    let mut folder = EngineFolder::with_engine(Mock { version });
    folder.set_php_declaration(
        target.map(|(raw, floor, ceiling)| PhpTarget {
            floor,
            ceiling,
            source: PhpTargetSource::Require,
            raw: raw.to_owned(),
        }),
        unreadable,
    );
    let tree = SourceTree::parse(src);
    let mut lines: Vec<u32> = check_with(&tree, &[], "t.php", &mut folder)
        .into_iter()
        .filter(|d| d.id == RETURN_ID)
        .map(|d| d.line)
        .collect();
    lines.sort_unstable();
    lines
}

/// The audit's `fold_trim_family.php`: four guards that hold on 8.6 and not on 8.5.
const FAMILY: &str = "<?php
function a(): int { if (rtrim(\"x\\f\") === 'x') { return 'r'; } return 1; }
function b(): int { if (ltrim(\"\\fx\") === 'x') { return 'l'; } return 1; }
function d(): int { if (trim(\"\\f\\f x\") === 'x') { return 't'; } return 1; }
const T = \"\\fk\";
function e(): int { $s = trim(T); if ($s === 'k') { return 'k'; } return 1; }
";

/// The audit's `fold_trim_mirror.php`: the guard holds on 8.5 and not on 8.6.
const MIRROR: &str = "<?php
function g(): int { if (trim(\"\\f\") !== '') { return 'x'; } return 1; }
";

const E84: Declared = Some(("8.4.0", (8, 4), Some((8, 4))));
const E85: Declared = Some(("8.5.0", (8, 5), Some((8, 5))));
const E86: Declared = Some(("8.6.0", (8, 6), Some((8, 6))));
const GE84: Declared = Some((">=8.4", (8, 4), None));

#[test]
fn a_runtime_86_with_a_target_below_it_folds_the_targets_answer_for_the_trim_family() {
    for target in [E84, E85] {
        assert_eq!(reports(FAMILY, "8.6.0", target), Vec::<u32>::new(), "{target:?}");
    }
}

/// [`reports`] over a one-file project whose manifest declares `target`, so the
/// `PHP_VERSION_ID` guards read the target's interval as `composer.json` gives it.
fn reports_in_project(src: &str, version: &'static str, target: Declared) -> Vec<u32> {
    use steins_db::{GoverningRoot, Project, ProjectLayout, SourceFile, SteinsDatabase};
    let t = target.map(|(raw, floor, ceiling)| PhpTarget {
        floor,
        ceiling,
        source: PhpTargetSource::Require,
        raw: raw.to_owned(),
    });
    let mut folder = EngineFolder::with_engine(Mock { version });
    folder.set_php_target(t.clone());
    let root = GoverningRoot::new(
        std::path::PathBuf::from("/proj/composer.json"),
        std::path::PathBuf::from("/proj"),
        vec![std::path::PathBuf::from("/proj/vendor")],
        vec![],
    )
    .with_php_target(t);
    let layout = ProjectLayout::new(std::path::PathBuf::from("/proj"), vec![root]);
    let db = SteinsDatabase::default();
    let file = SourceFile::new(&db, "/proj/t.php".to_owned(), src.into());
    let project = Project::new(&db, vec![file], layout, steins_db::PluginFacts::none());
    let found = steins_infer::check_project_with_runtime(&db, project, &mut folder, true);
    let mut lines: Vec<u32> = found
        .into_iter()
        .filter(|d| d.id == RETURN_ID)
        .map(|d| d.line)
        .collect();
    lines.sort_unstable();
    lines
}

const CARET85: Declared = Some(("^8.5", (8, 5), Some((8, u16::MAX))));

/// The review's `vguard.php`: a `PHP_VERSION_ID` guard around each side of the move.
const VGUARD: &str = "<?php
function f(): int {
    if (PHP_VERSION_ID >= 80600) { if (trim(\"\\f\") !== '') { return 'f'; } }
    return 1;
}
function g(): int {
    if (PHP_VERSION_ID < 80600) { if (trim(\"\\f\") === '') { return 'g'; } }
    return 1;
}
";

#[test]
fn a_straddling_target_folds_by_the_runtime_as_it_did_before_the_gate() {

    // The runtime is a version the project admits; declining would make both arms of
    // a version-guarded pair live and report a branch that runs on no version.
    for target in [GE84, CARET85] {
        assert_eq!(reports_in_project(VGUARD, "8.5.10", target), vec![3], "8.5.10 {target:?}");
        assert_eq!(reports_in_project(VGUARD, "8.6.0", target), vec![7], "8.6.0 {target:?}");
        assert_eq!(reports(FAMILY, "8.6.0", target), vec![2, 3, 4, 6], "8.6.0 {target:?}");
        assert_eq!(reports(FAMILY, "8.5.10", target), Vec::<u32>::new(), "8.5.10 {target:?}");
    }
}

#[test]
fn an_unreadable_declaration_folds_by_the_runtime_as_it_did_before_the_gate() {
    assert_eq!(reports_unreadable(FAMILY, "8.5.10"), Vec::<u32>::new());
    assert_eq!(reports_unreadable(FAMILY, "8.6.0"), vec![2, 3, 4, 6]);
    assert_eq!(reports_unreadable(MIRROR, "8.5.10"), vec![2]);
}

#[test]
fn array_filter_with_an_invalid_mode_keeps_the_runtimes_answer_under_every_target() {
    let src = "<?php
function a(): int { $r = array_filter([1, 0, 2], null, 5); if (count($r) === 2) { return 'a'; } return 1; }
function b(): int { $r = array_filter([1, 0, 2], null, 5); if (count($r) !== 2) { return 'b'; } return 1; }
";
    // The reference is the run with no target, which no gate reaches: it is the base's.
    for version in ["8.5.10", "8.6.0"] {
        let base = reports(src, version, None);
        for target in [E85, E86, GE84, CARET85] {
            assert_eq!(reports(src, version, target), base, "{version} {target:?}");
        }
    }
}

#[test]
fn the_runtime_minor_as_target_or_no_target_still_reports() {
    for target in [E86, None] {
        assert_eq!(reports(FAMILY, "8.6.0", target), vec![2, 3, 4, 6], "{target:?}");
    }
    for target in [E85, None] {
        assert_eq!(reports(MIRROR, "8.5.10", target), vec![2], "{target:?}");
    }
}

#[test]
fn a_trim_without_a_form_feed_in_a_trimmed_position_is_decided_under_every_target() {
    let src = "<?php
function r(): int { if (rtrim(\"x \") === 'x') { return 'r'; } return 1; }
function m(): int { if (trim(\"a\\fb\") === \"a\\fb\") { return 'm'; } return 1; }
function k(): int { if (trim(\"\\fx\", \"\\f\") === 'x') { return 'k'; } return 1; }
";
    for version in ["8.5.10", "8.6.0"] {
        for target in [E84, E85, E86, GE84, None] {
            assert_eq!(reports(src, version, target), vec![2, 3, 4], "{version} {target:?}");
        }
    }
}

#[test]
fn a_resident_folder_answers_each_target_afresh() {
    let mut folder = EngineFolder::with_engine(Mock { version: "8.6.0" });
    let tree = SourceTree::parse(MIRROR.replace("!== ''", "=== ''").as_str());
    let run = |folder: &mut EngineFolder<Mock>, t: Option<PhpTarget>| {
        folder.set_php_target(t);
        check_with(&tree, &[], "t.php", folder).iter().filter(|d| d.id == RETURN_ID).count()
    };
    let t = |floor| PhpTarget {
        floor,
        ceiling: Some(floor),
        source: PhpTargetSource::Require,
        raw: String::new(),
    };
    assert_eq!(run(&mut folder, Some(t((8, 6)))), 1);
    assert_eq!(run(&mut folder, Some(t((8, 5)))), 0, "the memo holds no stale answer");
    assert_eq!(run(&mut folder, Some(t((8, 6)))), 1);
}

#[test]
fn a_dead_return_under_an_unmoved_fold_stays_pruned_under_every_target() {
    // The same shapes with the guard reversed: decided false, so the return is dead.
    let src = "<?php
function r(): int { if (rtrim(\"x \") !== 'x') { return 'r'; } return 1; }
function m(): int { if (trim(\"a\\fb\") !== \"a\\fb\") { return 'm'; } return 1; }
function n(): int { if (!is_numeric(\"1\")) { return 'n'; } return 1; }
";
    for version in ["8.5.10", "8.6.0"] {
        for target in [E84, E85, E86, GE84, None] {
            assert_eq!(reports(src, version, target), Vec::<u32>::new(), "{version} {target:?}");
        }
    }
}

/// `type.return-mismatch` findings of two sibling projects, as `(project, line)`, on
/// runtime `version`, where `sub1` declares `first` and `sub2` declares `second`. The
/// layout speaks with one root's declaration (the last, `sub2`'s), so this is the
/// multi-root run `steins check sub1 sub2` makes.
fn reports_in_siblings(
    version: &'static str,
    first: (&'static str, (u16, u16)),
    second: (&'static str, (u16, u16)),
) -> Vec<(&'static str, u32)> {
    use steins_db::{GoverningRoot, Project, ProjectLayout, SourceFile, SteinsDatabase};
    let target = |(raw, minor): (&str, (u16, u16))| PhpTarget {
        floor: minor,
        ceiling: Some(minor),
        source: PhpTargetSource::Require,
        raw: raw.to_owned(),
    };
    let root = |dir: &str, declared| {
        GoverningRoot::new(
            std::path::PathBuf::from(format!("/proj/{dir}/composer.json")),
            std::path::PathBuf::from(format!("/proj/{dir}")),
            vec![std::path::PathBuf::from(format!("/proj/{dir}/vendor"))],
            vec![],
        )
        .with_php_target(Some(target(declared)))
    };
    let layout = ProjectLayout::new(
        std::path::PathBuf::from("/proj"),
        vec![root("sub1", first), root("sub2", second)],
    );
    let mut folder = EngineFolder::with_engine(Mock { version });
    folder.set_php_layout(&layout);
    let src = "<?php
function g(): int { if (trim(\"\\f\") !== '') { return 'x'; } return 1; }
function h(): int { if (trim(\"\\f\") === '') { return 'y'; } return 1; }
";
    let db = SteinsDatabase::default();
    let files = ["sub1", "sub2"].map(|d| {
        let text = src.replace("g()", &format!("g_{d}()"));
        SourceFile::new(&db, format!("/proj/{d}/a.php"), text.into())
    });
    let project = Project::new(&db, files.to_vec(), layout, steins_db::PluginFacts::none());
    let found = steins_infer::check_project_with_runtime(&db, project, &mut folder, true);
    let mut out: Vec<(&'static str, u32)> = found
        .into_iter()
        .filter(|d| d.id == RETURN_ID)
        .map(|d| (if d.path.contains("sub1") { "sub1" } else { "sub2" }, d.line))
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn sibling_projects_declaring_both_sides_fold_by_the_runtime_as_before_the_gate() {
    // One project's declaration must not be applied to the other's files: the layout's
    // outermost target is `sub2`'s, and `sub1` declares the other side.
    let (s1, s2) = (("8.5.0", (8, 5)), ("8.6.0", (8, 6)));
    for (first, second) in [(s1, s2), (s2, s1)] {
        assert_eq!(
            reports_in_siblings("8.6.0", first, second),
            vec![("sub1", 3), ("sub2", 3)],
            "8.6.0 {first:?} {second:?}"
        );
        assert_eq!(
            reports_in_siblings("8.5.10", first, second),
            vec![("sub1", 2), ("sub2", 2)],
            "8.5.10 {first:?} {second:?}"
        );
    }
}

#[test]
fn sibling_projects_declaring_the_same_side_still_fold_the_targets_answer() {
    let s1 = ("8.5.0", (8, 5));
    let both = vec![("sub1", 2), ("sub2", 2)];
    assert_eq!(reports_in_siblings("8.6.0", s1, s1), both, "runtime 8.6, both 8.5");
    let s2 = ("8.6.0", (8, 6));
    assert_eq!(reports_in_siblings("8.5.10", s2, s2), vec![("sub1", 3), ("sub2", 3)]);
}
