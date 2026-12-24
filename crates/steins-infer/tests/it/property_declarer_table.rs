//! The table of property declarers is built on first use, and what builds it never asks for
//! it (issue #1307).
//!
//! An anonymous class's row needs the properties of the traits it uses. A trait declared more
//! than once is looked up in the table's own map of duplicates, so the initializer that asked
//! the table for it waited on itself, and `steins check` sat at 0% CPU forever.
//!
//! Two things met to hang: an anonymous class using such a trait, directly or through another
//! trait, and a first use of the table. The walk of any trait method's body is one, since the
//! scope's display name is the trait's one importer, read off the table. A write to a property
//! only a subclass may declare is another, once a docblock (`pure`, `throws`) makes the check
//! compute effects or throws at all.
//!
//! Each test runs the check on its own thread and fails on a deadline instead of hanging the
//! suite.

use std::sync::mpsc;
use std::time::Duration;

use steins_db::{PluginFacts, Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{NoFold, check_project, effect_summaries_project};

/// Far above what a check of these files costs in a debug build.
const DEADLINE: Duration = Duration::from_secs(60);

/// `run`'s answer, computed on a thread of its own and failed on [`DEADLINE`].
fn within_deadline<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run());
    });
    match rx.recv_timeout(DEADLINE) {
        Ok(answer) => answer,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("the check waits on itself"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the check panicked"),
    }
}

fn project(db: &SteinsDatabase, files: &[(&str, String)]) -> (Project, Vec<SourceFile>) {
    let inputs: Vec<SourceFile> = files
        .iter()
        .map(|(path, text)| SourceFile::new(db, (*path).to_owned(), text.as_str().into()))
        .collect();
    let project =
        Project::new(db, inputs.clone(), ProjectLayout::fallback(), PluginFacts::none());
    (project, inputs)
}

/// The findings of a project holding `main` and a trait `T` declared in two files, as
/// `path:line id`, in order.
fn findings(main: &str) -> Vec<String> {
    let files = [
        ("a.php", "<?php\ntrait T { public ?D $d = null; }\n".to_owned()),
        ("b.php", "<?php\ntrait T { public ?D $d = null; }\n".to_owned()),
        ("main.php", format!("<?php\n{main}\n")),
    ];
    within_deadline(move || {
        let db = SteinsDatabase::default();
        let (project, _) = project(&db, &files);
        check_project(&db, project, &mut NoFold)
            .iter()
            .map(|d| format!("{}:{} {}", d.path, d.line, d.id))
            .collect()
    })
}

/// A write of a property the chain does not declare, so the subclasses' are asked.
const WRITE: &str = "final class D { public function __destruct() { echo '[D]'; } }\n\
    abstract class B { public function m(): void { $this->d = null; } }\n";

#[test]
fn a_check_that_computes_throws_ends() {
    let main = format!(
        "{WRITE}function f(): object {{ return new class {{ use T; }}; }}\n\
         /** @throws \\LogicException */\nfunction g(): void {{}}"
    );
    assert_eq!(findings(&main), Vec::<String>::new());
}

#[test]
fn a_check_that_computes_effects_ends() {
    let main = format!(
        "{WRITE}function f(): object {{ return new class {{ use T; }}; }}\n\
         /** @phpstan-pure */\nfunction g(): int {{ return 1; }}"
    );
    assert_eq!(findings(&main), Vec::<String>::new());
}

/// The trait declared twice is reached through one declared once.
#[test]
fn a_trait_reached_through_another_trait_ends() {
    let main = format!(
        "{WRITE}trait U {{ use T; }}\n\
         function f(): object {{ return new class {{ use U; }}; }}\n\
         /** @throws \\LogicException */\nfunction g(): void {{}}"
    );
    assert_eq!(findings(&main), Vec::<String>::new());
}

/// No docblock and no property write: the walk of a trait method's body names the importer
/// off the table. The issue's reduced file, whose trait is the one declared twice.
#[test]
fn the_walk_of_a_trait_method_ends() {
    let twice = "if (X) { trait U { public function m(int $p): void {} } } \
        else { trait U { public function m(int $p): void {} } }\n";
    let main = format!("{twice}function f(): void {{ $o = new class(1) {{ use U; }}; }}");
    assert_eq!(findings(&main), Vec::<String>::new());
    // Any trait's method asks, not only the ambiguous one's.
    let main = "trait M { public function n(): void {} }\n\
        function f(): object { return new class { use T; }; }";
    assert_eq!(findings(main), Vec::<String>::new());
}

/// A missing return in a trait's method names the one importer, as before.
#[test]
fn a_missing_return_in_a_trait_method_ends() {
    let main = "trait M { public function n(): int { } }\nfinal class C { use M; }\n\
        function f(): object { return new class { use T; }; }";
    assert_eq!(findings(main), ["main.php:2 type.return-missing"]);
}

/// Whether each method of `main` has a destructor gap, in a project where `T` is declared
/// with the property hints `first` and `second`.
fn destructor_gaps(first: &str, second: &str, main: &str) -> Vec<(String, bool)> {
    let files = [
        ("a.php", format!("<?php\ntrait T {{ {first} }}\n")),
        ("b.php", format!("<?php\ntrait T {{ {second} }}\n")),
        (
            "main.php",
            format!(
                "<?php\nfinal class D {{ public function __destruct() {{ echo '[D]'; }} }}\n\
                 final class E {{}}\n{main}\n"
            ),
        ),
    ];
    within_deadline(move || {
        let db = SteinsDatabase::default();
        let (project, inputs) = project(&db, &files);
        effect_summaries_project(&db, project, inputs[2])
            .iter()
            .filter(|s| s.symbol.contains("::") && !s.symbol.contains("__destruct"))
            .map(|s| {
                let effects = s.gaps.contains(&"destructor");
                assert_eq!(effects, s.throws_gaps.contains(&"destructor"), "{s:?}");
                (s.symbol.clone(), effects)
            })
            .collect()
    })
}

/// An anonymous subclass has the property of whichever declaration of the trait is loaded, so
/// each is asked: one that names a destructor's class makes the parent's write a gap (PHP
/// prints `[D]` before the statement after it), and none that does leaves it clean.
#[test]
fn an_anonymous_subclass_has_the_property_of_every_declaration_of_its_trait() {
    let main = "class B { public function m(): void { $this->d = null; } }\n\
        class N { public function m(): void { $this->d = null; } }\n\
        function f(): object { return new class extends B { use T; }; }";
    let rows = |gap: bool| vec![("B::m".to_owned(), gap), ("N::m".to_owned(), false)];
    let (d, e) = ("public ?D $d = null;", "public ?E $d = null;");
    assert_eq!(destructor_gaps(d, d, main), rows(true));
    assert_eq!(destructor_gaps(d, e, main), rows(true));
    assert_eq!(destructor_gaps(e, d, main), rows(true));
    assert_eq!(destructor_gaps(e, "", main), rows(false));
}

#[test]
fn a_trait_declared_twice_is_read_through_the_trait_that_uses_it() {
    let main = "class B { public function m(): void { $this->d = null; } }\n\
        trait U { use T; }\n\
        function f(): object { return new class extends B { use U; }; }";
    let (d, e) = ("public ?D $d = null;", "public ?E $d = null;");
    assert_eq!(destructor_gaps(e, d, main), [("B::m".to_owned(), true)]);
    assert_eq!(destructor_gaps(e, e, main), [("B::m".to_owned(), false)]);
}
