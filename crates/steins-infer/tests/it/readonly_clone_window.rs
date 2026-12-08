//! The readonly clone window (PHP 8.3, widened by 8.6's readonly defaults): while a
//! `__clone` runs, each readonly property of the clone may be written once more, so a
//! property a default or a promotion initialized is not "already written" there, nor in
//! a method `__clone` may call. Every shape below was run on PHP 8.6.0.

use std::path::PathBuf;

use steins_db::{
    GoverningRoot, PhpTarget, PhpTargetSource, Project, ProjectLayout, SourceFile, SteinsDatabase,
};
use steins_infer::{Diagnostic, NoFold, READONLY_REASSIGNED_ID, check_project};

fn reassigned(src: &str) -> Vec<Diagnostic> {
    reassigned_under(src, ProjectLayout::fallback())
}

fn reassigned_under(src: &str, layout: ProjectLayout) -> Vec<Diagnostic> {
    let db = SteinsDatabase::default();
    let input = SourceFile::new(&db, "/proj/main.php".to_owned(), src.to_owned());
    let project = Project::new(&db, vec![input], layout, steins_db::PluginFacts::none());
    check_project(&db, project, &mut NoFold)
        .into_iter()
        .filter(|d| d.id == READONLY_REASSIGNED_ID)
        .collect()
}

/// A project declaring `raw` as its `require.php`, read as `floor..=ceiling`.
fn declaring(raw: &str, floor: (u16, u16), ceiling: Option<(u16, u16)>) -> ProjectLayout {
    let source = PhpTargetSource::Require;
    let target = PhpTarget { floor, ceiling, source, raw: raw.to_owned() };
    let root = GoverningRoot::new(
        PathBuf::from("/proj/composer.json"),
        PathBuf::from("/proj"),
        vec![PathBuf::from("/proj/vendor")],
        vec![],
    )
    .with_php_target(Some(target));
    ProjectLayout::new(PathBuf::from("/proj"), vec![root])
}

fn lines(f: &[Diagnostic]) -> Vec<u32> {
    f.iter().map(|d| d.line).collect()
}

/// PHP 8.6 accepts the write: `__clone` reinitializes a defaulted readonly property.
#[test]
fn a_default_written_once_in_clone_is_accepted() {
    let src = "<?php\nfinal class C {\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function __clone(): void { $this->t = 2; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// The same window has been open for a promoted property since PHP 8.3.
#[test]
fn a_promoted_property_written_once_in_clone_is_accepted() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->t = 2; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// The second write in the window is the `Error`, and only it reports.
#[test]
fn the_second_write_in_clone_reports_once() {
    let src = "<?php\nfinal class C {\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function __clone(): void {\n\
        \x20   $this->t = 2;\n\
        \x20   $this->t = 3;\n\
        \x20 }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![6]);
}

/// The window is not lexical: a method `__clone` calls writes through it.
#[test]
fn a_method_of_a_class_with_clone_is_silent() {
    let src = "<?php\nfinal class C {\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function __clone(): void { $this->reset(); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// A `__clone` a trait brings opens the window as one written in the class does.
#[test]
fn a_clone_from_a_trait_opens_the_window() {
    let src = "<?php\ntrait Reclone { public function __clone(): void { $this->reset(); } }\n\
        final class C {\n\
        \x20 use Reclone;\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function reset(): void { $this->t = 3; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// A subclass's `__clone` may call a method of its parent.
#[test]
fn a_subclass_clone_opens_the_parents_window() {
    let src = "<?php\nclass Base {\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function reset(): void { $this->t = 3; }\n\
        }\n\
        final class Sub extends Base { public function __clone(): void { $this->reset(); } }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// Must stay: a constructor runs on a fresh object, so no `__clone` is running there,
/// whether or not the class declares one.
#[test]
fn a_constructor_write_after_a_default_still_reports() {
    let src = "<?php\nfinal class C {\n\
        \x20 public readonly int $t = 30;\n\
        \x20 public function __construct() { $this->t = 60; }\n\
        \x20 public function __clone(): void {}\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![4]);
}

/// Must stay: a subclass constructor writing the parent's defaulted property.
#[test]
fn a_subclass_constructor_write_after_a_default_still_reports() {
    let src = "<?php\nclass Base { public readonly int $t = 1; }\n\
        class Sub extends Base { public function __construct() { $this->t = 2; } }\n";
    assert_eq!(lines(&reassigned(src)), vec![3]);
}

/// Must stay: a method of a class no `__clone` reaches.
#[test]
fn a_method_write_where_no_clone_reaches_still_reports() {
    let src = "<?php\nclass C {\n\
        \x20 public function __construct(public readonly int $t) {}\n\
        \x20 public function set(): void { $this->t = 2; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![4]);
}

/// PHP 8.2 has no window: a project whose whole range is below 8.3 keeps the report,
/// in `__clone` and in a method it calls alike.
#[test]
fn a_target_below_8_3_has_no_window() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->t = 2; $this->reset(); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    let below = declaring("~8.2.0", (8, 2), Some((8, 2)));
    assert_eq!(lines(&reassigned_under(src, below)), vec![4, 5]);
}

/// A range that reaches 8.3 has the window on some PHP it runs on, so the write is no
/// proof there.
#[test]
fn a_target_reaching_8_3_has_the_window() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->t = 2; }\n\
        }\n";
    let straddling = declaring("^8.2", (8, 2), Some((8, 99)));
    assert_eq!(lines(&reassigned_under(src, straddling)), Vec::<u32>::new());
}
