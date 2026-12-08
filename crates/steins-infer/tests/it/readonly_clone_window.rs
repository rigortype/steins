//! The readonly clone window (PHP 8.3, widened by 8.6's readonly defaults): while a
//! `__clone` runs, each readonly property of the clone may be written once more, so a
//! property a default or a promotion initialized is not "already written" there, nor in
//! a method the `__clone` reaches. Every shape below was run on PHP 8.2.33, 8.3.33,
//! 8.4.25, 8.5.10 and 8.6.0 (a default on 8.6 only); the cells are the table in
//! `clone_window.rs`.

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

/// `self::m()` and `m(...)` reach a method as `$this->m()` does, and so does a method
/// a reached method calls.
#[test]
fn methods_reached_by_self_call_first_class_callable_or_transitively_are_silent() {
    let by_self = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { self::reset(); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    let by_callable = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $f = $this->reset(...); $f(); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    let transitive = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->a(); }\n\
        \x20 private function a(): void { $this->b(); }\n\
        \x20 private function b(): void { $this->t = 3; }\n\
        }\n";
    for src in [by_self, by_callable, transitive] {
        assert_eq!(lines(&reassigned(src)), Vec::<u32>::new(), "{src}");
    }
}

/// Must stay: a method no `__clone` names, though the class has one that calls other
/// methods.
#[test]
fn a_method_the_clone_does_not_name_still_reports() {
    let src = "<?php\nclass C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->other(); }\n\
        \x20 public function other(): void {}\n\
        \x20 public function set(): void { $this->t = 3; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![6]);
}

/// Must stay: an empty `__clone`, the class's own or a subclass's, reaches nothing.
#[test]
fn an_empty_clone_reaches_no_method() {
    let own = "<?php\nclass C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void {}\n\
        \x20 public function set(): void { $this->t = 2; }\n\
        }\n";
    let sub = "<?php\nclass Base {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function set(): void { $this->t = 2; }\n\
        }\n\
        final class Unrelated extends Base { public function __clone(): void {} }\n";
    assert_eq!(lines(&reassigned(own)), vec![5]);
    assert_eq!(lines(&reassigned(sub)), vec![4]);
}

/// Must stay: the window closes when `clone` returns, so a wither's write to the copy
/// is the `Error` on every version, whatever the `__clone` does and however the
/// property was initialized.
#[test]
fn a_write_to_a_returned_clone_reports() {
    let promoted = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { self::log($this); }\n\
        \x20 private static function log(self $c): void {}\n\
        \x20 public function with(int $t): static { $c = clone $this; $c->t = $t; return $c; }\n\
        }\n";
    let defaulted = "<?php\nfinal class C {\n\
        \x20 public readonly int $t = 1;\n\
        \x20 public function with(int $t): static { $c = clone $this; $c->t = $t; return $c; }\n\
        }\n";
    assert_eq!(lines(&reassigned(promoted)), vec![6]);
    assert_eq!(lines(&reassigned(defaulted)), vec![4]);
}

/// A closure a `__clone` runs writes through its window.
#[test]
fn a_closure_run_in_clone_is_silent() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $f = function (): void { $this->t = 2; }; $f(); }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// A `__clone` that hands `$this` out lets a parameter of its class be the clone.
#[test]
fn a_parameter_a_clone_hands_this_to_is_silent() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { self::poke($this); }\n\
        \x20 private static function poke(self $o): void { $o->t = 4; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), Vec::<u32>::new());
}

/// Must stay: a parameter where no `__clone` hands `$this` out, in a method or in a
/// free function.
#[test]
fn a_parameter_no_clone_hands_this_to_still_reports() {
    let method = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { self::poke(new C()); }\n\
        \x20 private static function poke(C $o): void { $o->t = 9; }\n\
        }\n";
    let function = "<?php\nclass C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void {}\n\
        }\n\
        function f(C $c): void { $c->t = 2; }\n";
    assert_eq!(lines(&reassigned(method)), vec![5]);
    assert_eq!(lines(&reassigned(function)), vec![6]);
}

/// From PHP 8.4 a readonly property is `protected(set)`: a write from a free function
/// or a class outside the property's family is the `Error` even on the clone a
/// `__clone` hands out, so a floor of 8.4 reports it; 8.3 accepts it, so a range
/// reaching 8.3 does not; `public(set)` lifts the rule.
#[test]
fn a_write_from_outside_the_family_reports_from_an_8_4_floor() {
    let function = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { poke($this); }\n\
        }\n\
        function poke(C $c): void { $c->t = 2; }\n";
    let class = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { (new Helper())->poke($this); }\n\
        }\n\
        final class Helper { public function poke(C $c): void { $c->t = 2; } }\n";
    let public_set = "<?php\nfinal class C {\n\
        \x20 public function __construct(public public(set) readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { poke($this); }\n\
        }\n\
        function poke(C $c): void { $c->t = 2; }\n";
    let floor_8_4 = || declaring(">=8.4", (8, 4), None);
    assert_eq!(lines(&reassigned_under(function, floor_8_4())), vec![6]);
    assert_eq!(lines(&reassigned_under(class, floor_8_4())), vec![6]);
    assert_eq!(lines(&reassigned_under(public_set, floor_8_4())), Vec::<u32>::new());
    let reaching_8_3 = declaring("^8.3", (8, 3), Some((8, 99)));
    assert_eq!(lines(&reassigned_under(function, reaching_8_3)), Vec::<u32>::new());
}

/// An anonymous class's body is not on record, so its parent, or any ancestor, may
/// be cloned by a `__clone` that reaches any of its methods.
#[test]
fn an_anonymous_subclass_opens_the_window_of_its_ancestors() {
    let parent = "<?php\nabstract class Base {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function reset(): void { $this->t = 5; }\n\
        }\n\
        $o = new class extends Base { public function __clone(): void { $this->reset(); } };\n";
    let grandparent = "<?php\nabstract class Base {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function reset(): void { $this->t = 5; }\n\
        }\n\
        abstract class Mid extends Base {}\n\
        $o = new class extends Mid { public function __clone(): void { $this->reset(); } };\n";
    assert_eq!(lines(&reassigned(parent)), Vec::<u32>::new());
    assert_eq!(lines(&reassigned(grandparent)), Vec::<u32>::new());
}

/// Must stay: a constructor write after a promotion reports, and a `__clone` writing
/// the same property once does not.
#[test]
fn a_constructor_write_reports_beside_a_clone_write() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) { $this->t = 2; }\n\
        \x20 public function __clone(): void { $this->t = 5; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![3]);
}

/// Must stay: the window is the clone's alone; a write to another object in a
/// `__clone` reports.
#[test]
fn another_object_written_in_clone_still_reports() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $o = new C(); $o->t = 9; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![4]);
}

/// Must stay: `clone($o, [...])` (PHP 8.5) returns with the window closed too, so a
/// later write to the copy reports whether the list named the property or not, and
/// however the method's own `$this` entered.
#[test]
fn a_write_to_a_returned_clone_with_reports() {
    let unlisted = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1, public readonly int $u = 1) {}\n\
        \x20 public function __clone(): void { self::log($this); }\n\
        \x20 private static function log(self $c): void {}\n\
        \x20 public function with(): static { $c = clone($this, ['u' => 2]); $c->t = 3; return $c; }\n\
        }\n";
    let listed = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function with(): static { $c = clone($this, ['t' => 2]); $c->t = 3; return $c; }\n\
        }\n";
    let floor_8_5 = || declaring(">=8.5", (8, 5), None);
    assert_eq!(lines(&reassigned_under(unlisted, floor_8_5())), vec![6]);
    assert_eq!(lines(&reassigned_under(listed, floor_8_5())), vec![4]);
}

/// The list of `clone($o, [...])` may write a readonly property its `__clone` already
/// wrote (accepted on PHP 8.5.10 and 8.6.0), and the `__clone`'s own write is its
/// first.
#[test]
fn a_clone_with_after_a_clone_write_is_silent() {
    let src = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->t = 2; }\n\
        \x20 public function with(): static { return clone($this, ['t' => 5]); }\n\
        }\n";
    assert_eq!(lines(&reassigned_under(src, declaring(">=8.5", (8, 5), None))), Vec::<u32>::new());
}

/// A parent named by its own name, or by an imported alias, reaches as `parent::`
/// does; so do `self` with blanks around `::` and a call with a comment before its
/// `(` (each accepted on PHP 8.6.0).
#[test]
fn a_named_ancestor_and_spaced_or_commented_calls_reach() {
    let by_name = "<?php\nclass Base {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function reset(): void { $this->t = 3; }\n\
        }\n\
        final class Sub extends Base { public function __clone(): void { Base::reset(); } }\n";
    let by_alias = "<?php\nnamespace A { class Base {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function reset(): void { $this->t = 3; }\n\
        } }\n\
        namespace B { use A\\Base as P;\n\
        final class Sub extends P { public function __clone(): void { P::reset(); } } }\n";
    let spaced = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { self :: reset(); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    let block_comment = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->reset /* why */ (); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    let hash_comment = "<?php\nfinal class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { $this->reset # c\n  (); }\n\
        \x20 private function reset(): void { $this->t = 3; }\n\
        }\n";
    for src in [by_name, by_alias, spaced, block_comment, hash_comment] {
        assert_eq!(lines(&reassigned(src)), Vec::<u32>::new(), "{src}");
    }
}

/// Must stay: a static call on a class that is not the object's, or an ancestor of
/// it, reaches no method of the object.
#[test]
fn a_static_call_on_an_unrelated_class_does_not_reach() {
    let src = "<?php\nfinal class Other { public static function reset(): void {} }\n\
        class C {\n\
        \x20 public function __construct(public readonly int $t = 1) {}\n\
        \x20 public function __clone(): void { Other::reset(); }\n\
        \x20 public function reset(): void { $this->t = 3; }\n\
        }\n";
    assert_eq!(lines(&reassigned(src)), vec![6]);
}
