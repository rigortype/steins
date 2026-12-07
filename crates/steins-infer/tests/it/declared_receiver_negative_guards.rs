//! Issue #1167 — the declared-receiver lane reads the class guards that failed. An
//! `instanceof` that failed (the false side of a test, an early return, `!`, an `else`,
//! a `match (true)` arm, a negative `@phpstan-assert`) excludes the classes it names
//! from what reaches the call; when the arm's closed descendant set is excluded whole,
//! no value reaches the call through the arm and it drops out of the union, as an arm
//! a positive guard admits nothing of does (#1095).
//!
//! The guard's class name resolves as a type position resolves it, so a literal
//! `class_alias` name and its target are one class. Where the name cannot be resolved
//! with certainty (an alias declared twice), a guard that may have excluded the arm
//! leaves it undecided, and the lane is silent.
//!
//! Every row was run on PHP 8.6 (`php -n`) with a driver that calls the function with
//! each class: a silenced row returns before the call, a kept row fails on it (but for
//! the two kept rows whose comments say no value reaches them).

use std::path::PathBuf;

use steins_db::{Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, Diagnostic, FinalKeyword, Folder, PHPDOC_UNDEFINED_METHOD_ID,
    check_project_with_postures,
};

/// A ready boot surface: the A9 family gate is open and no name is a resident homonym.
struct Boot;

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
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
}

/// The method findings of a project of `files`, as `id Arm::method` sorted.
fn check_files(files: &[(&str, &str)]) -> Vec<String> {
    let db = SteinsDatabase::default();
    let sources = files
        .iter()
        .map(|(name, src)| SourceFile::new(&db, format!("/proj/{name}"), (*src).to_owned()))
        .collect();
    let layout = ProjectLayout::new(PathBuf::from("/proj"), vec![]);
    let project = Project::new(&db, sources, layout, steins_db::PluginFacts::none());
    let found: Vec<Diagnostic> =
        check_project_with_postures(&db, project, &mut Boot, true, FinalKeyword::Enforced);
    let mut out: Vec<String> = found
        .into_iter()
        .filter(|d| d.id == CALL_UNDEFINED_METHOD_ID || d.id == PHPDOC_UNDEFINED_METHOD_ID)
        .map(|d| {
            let subject = d.message.trim_start_matches("call to undefined method ");
            let subject = subject.split(" — ").next().unwrap_or_default();
            format!("{} {subject}", d.id)
        })
        .collect();
    out.sort();
    out
}

/// Assert each `(function, expected findings)` row over a one-file `fixture`.
fn rows(fixture: &str, cases: &[(&str, &[&str])]) {
    for (f, want) in cases {
        let got = check_files(&[("t.php", &format!("<?php\n{fixture}\n{f}\n"))]);
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got, want, "{f}");
    }
}

/// `Base` has one implementor, `Wide` two; `Par` is a concrete parent. `AP4\Shim` is a
/// literal alias of `Sub`.
const HIERARCHY: &str = "
interface Base {}
interface Wide {}
interface Lone {}
class Sub implements Base, Wide {}
class Sub2 implements Wide {}
class Par {}
class Kid extends Par {}
\\class_alias(Sub::class, 'AP4\\Shim');
/** @phpstan-assert !Sub $v */
function notSub(mixed $v): void { if ($v instanceof Sub) { throw new \\InvalidArgumentException(); } }
";

#[test]
fn a_failed_guard_that_excludes_every_candidate_kills_the_arm() {
    rows(
        HIERARCHY,
        &[
            // The issue's row: the alias name, an early return.
            ("function n01(Base $x): void { if ($x instanceof \\AP4\\Shim) { return; } $x->tyop(); }", &[]),
            // The original name.
            ("function n02(Base $x): void { if ($x instanceof Sub) { return; } $x->tyop(); }", &[]),
            // Negation, else, early throw, a case-folded spelling.
            ("function n03(Base $x): void { if (!$x instanceof \\AP4\\Shim) { $x->tyop(); } }", &[]),
            ("function n04(Base $x): void { if ($x instanceof \\AP4\\Shim) { } else { $x->tyop(); } }", &[]),
            (
                "function n05(Base $x): void { if ($x instanceof \\AP4\\Shim) { throw new \\Exception(); } $x->tyop(); }",
                &[],
            ),
            ("function n06(Base $x): void { if ($x instanceof \\ap4\\SHIM) { return; } $x->tyop(); }", &[]),
            // `&&`, `||` and `match (true)` carry the failed side.
            ("function n07(Base $x): void { if (!($x instanceof \\AP4\\Shim) && true) { $x->tyop(); } }", &[]),
            ("function n08(Base $x): void { if ($x instanceof \\AP4\\Shim || false) { return; } $x->tyop(); }", &[]),
            (
                "function n09(Base $x): void { match (true) { $x instanceof \\AP4\\Shim => null, default => $x->tyop() }; }",
                &[],
            ),
            // `assert()` and a negative `@phpstan-assert`.
            ("function n10(Base $x): void { assert(!$x instanceof \\AP4\\Shim); $x->tyop(); }", &[]),
            ("function n11(Base $x): void { notSub($x); $x->tyop(); }", &[]),
            // Two failed guards exclude both implementors of `Wide`.
            (
                "function n12(Wide $x): void { if ($x instanceof \\AP4\\Shim) { return; } if ($x instanceof Sub2) { return; } $x->tyop(); }",
                &[],
            ),
        ],
    );
}

#[test]
fn a_failed_guard_that_leaves_a_candidate_keeps_the_finding() {
    rows(
        HIERARCHY,
        &[
            // The positive side: Sub reaches the call.
            (
                "function k01(Base $x): void { if ($x instanceof \\AP4\\Shim) { $x->tyop(); } }",
                &["call.undefined-method Base::tyop()"],
            ),
            // Sub2 is not excluded.
            (
                "function k02(Wide $x): void { if ($x instanceof \\AP4\\Shim) { return; } $x->tyop(); }",
                &["call.undefined-method Wide::tyop()"],
            ),
            // A concrete arm is its own candidate: a Par that is no Kid reaches the call.
            (
                "function k03(Par $x): void { if ($x instanceof Kid) { return; } $x->tyop(); }",
                &["call.undefined-method Par::tyop()"],
            ),
            // An interface nothing implements was never inhabited: the guard changes nothing.
            (
                "function k04(Lone $x): void { if ($x instanceof Sub) { return; } $x->tyop(); }",
                &["call.undefined-method Lone::tyop()"],
            ),
            // The guard holds on one path only.
            (
                "function k05(Base $x, bool $b): void { if ($b) { if ($x instanceof \\AP4\\Shim) { return; } } $x->tyop(); }",
                &["call.undefined-method Base::tyop()"],
            ),
            // A rebinding drops the guard with the lane. No value reaches this call
            // either (every Base returns at the guard), so the row pins that the record
            // does not outlive the lane, as on the base, not a PHP failure.
            (
                "function k06(Base $x, Base $y): void { if ($x instanceof \\AP4\\Shim) { return; } $x = $y; $x->tyop(); }",
                &["call.undefined-method Base::tyop()"],
            ),
            // `Shim::class` is the alias's own spelling, never `get_class()`'s answer, and
            // `is_subclass_of` is false on the class itself: Sub reaches the call.
            (
                "function k07(Base $x): void { if (get_class($x) === \\AP4\\Shim::class) { return; } $x->tyop(); }",
                &["call.undefined-method Base::tyop()"],
            ),
            (
                "function k08(Base $x): void { if (is_subclass_of($x, 'AP4\\Shim')) { return; } $x->tyop(); }",
                &["call.undefined-method Base::tyop()"],
            ),
        ],
    );
}

/// A union whose two arms both lack `tyop()`: both failed guards leave no arm.
const UNION_DEAD: &str = "function f(Sub|Other $x): void { if ($x instanceof \\AP4\\Shim) { return; } if ($x instanceof Other) { return; } $x->tyop(); }";

#[test]
fn an_alias_resolved_with_certainty_deletes_its_target() {
    for decl in [
        // A literal alias, and one declared under a condition only.
        "\\class_alias(Sub::class, 'AP4\\Shim');",
        "if (PHP_VERSION_ID > 0) { \\class_alias(Sub::class, 'AP4\\Shim'); }",
    ] {
        let src = format!("<?php\nclass Sub {{}}\nclass Other {{}}\n{decl}\n{UNION_DEAD}\n");
        assert_eq!(check_files(&[("t.php", &src)]), Vec::<String>::new(), "{decl}");
    }
}

#[test]
fn an_alias_declared_two_ways_leaves_the_arm_undecided() {
    // The guard may name Sub or Other, so the Sub arm may be dead: silence.
    for decl in [
        "if (PHP_VERSION_ID > 0) { \\class_alias(Sub::class, 'AP4\\Shim'); } else { \\class_alias(Other::class, 'AP4\\Shim'); }",
        "if (false) { \\class_alias(Other::class, 'AP4\\Shim'); }\n\\class_alias(Sub::class, 'AP4\\Shim');",
    ] {
        let src = format!("<?php\nclass Sub {{}}\nclass Other {{}}\n{decl}\n{UNION_DEAD}\n");
        assert_eq!(check_files(&[("t.php", &src)]), Vec::<String>::new(), "{decl}");
    }
    // Two files declare the alias differently; which one runs first is the include order.
    let main = format!("<?php\nclass Sub {{}}\nclass Other {{}}\n\\class_alias(Sub::class, 'AP4\\Shim');\n{UNION_DEAD}\n");
    let other = "<?php\n\\class_alias(Other::class, 'AP4\\Shim');\n";
    assert_eq!(check_files(&[("t.php", &main), ("u.php", other)]), Vec::<String>::new());
    // The same over a closed interface: Sub may or may not be the alias.
    let main = "<?php\ninterface Base {}\nclass Sub implements Base {}\nclass Other {}\n\\class_alias(Sub::class, 'AP4\\Shim');\nfunction g(Base $x): void { if ($x instanceof \\AP4\\Shim) { return; } $x->tyop(); }\n";
    assert_eq!(check_files(&[("t.php", main), ("u.php", other)]), Vec::<String>::new());
    // A guard that held on the ambiguous name stays as quiet as before: the failed-guard
    // reading's `Unknown` does not reach the positive one, where it would admit Sub.
    let main = "<?php\ninterface Wide {}\nclass Sub implements Wide {}\nclass Sub2 implements Wide {}\nclass Other {}\n\\class_alias(Sub::class, 'AP4\\Shim');\nfunction g(Wide $x): void { if ($x instanceof \\AP4\\Shim) { $x->tyop(); } }\n";
    assert_eq!(check_files(&[("t.php", main), ("u.php", other)]), Vec::<String>::new());
}

#[test]
fn an_alias_of_a_builtin_stays_silent() {
    // The lane cannot close a builtin's descendants, before or after the guard.
    for (decl, ty) in [
        ("\\class_alias(\\ArrayObject::class, 'AP4\\AO');", "\\ArrayObject"),
        ("\\class_alias(\\StreamException::class, 'AP4\\AO');", "\\StreamException"),
    ] {
        let src = format!(
            "<?php\nclass Other {{}}\n{decl}\nfunction f({ty}|Other $x): void {{ if ($x instanceof \\AP4\\AO) {{ return; }} if ($x instanceof Other) {{ return; }} $x->tyop(); }}\n\
             interface Base {{}}\nclass Sub extends {ty} implements Base {{}}\nfunction g(Base $x): void {{ if ($x instanceof \\AP4\\AO) {{ return; }} $x->tyop(); }}\n"
        );
        assert_eq!(check_files(&[("t.php", &src)]), Vec::<String>::new(), "{decl}");
    }
}
