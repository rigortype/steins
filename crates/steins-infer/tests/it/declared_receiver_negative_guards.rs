//! Issue #1167 — the declared-receiver lane reads the class guards that failed. An
//! `instanceof` that failed (the false side of a test, an early return, `!`, an `else`,
//! a `match (true)` arm, a negative `@phpstan-assert`) excludes the classes it names
//! from what reaches the call; when the arm's closed descendant set is excluded whole,
//! no value reaches the call through the arm and it drops out of the union, as an arm
//! a positive guard admits nothing of does (#1095).
//!
//! A guard on a name that reaches a project class only through `class_alias` excludes
//! nothing with certainty: `instanceof` never autoloads, so the test fails on the
//! target's own instances whenever the alias is not yet declared (a call in a branch
//! not taken, after the guard, or in a function never called). Such a guard leaves the
//! arm undecided and the lane silent, wherever the alias is declared; the arm-deletion
//! path (`normalize::subtract_arm`) keeps the arm alive likewise. That
//! costs the findings the base reported on a guard it ignored (`alias_single` below).
//!
//! An arm that dies lets the union's other arm speak: a call the base left silent
//! because the dead arm declared the method is now reported on the arm that lacks it.
//!
//! Every row was run on PHP 8.6 (`php -n`) with a driver that calls the function with
//! each class: a silenced row returns before the call, a kept row fails on it (but for
//! the two kept rows whose comments say no value reaches them).

use std::path::PathBuf;

use steins_db::{Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{
    CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Diagnostic, FinalKeyword, Folder,
    PHPDOC_UNDEFINED_METHOD_ID, PROPERTY_UNDEFINED_ID, check_project_with_postures,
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

/// The member and null-call findings of a project of `files`, as `id subject` sorted.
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
        .filter(|d| {
            let ids = [
                CALL_UNDEFINED_METHOD_ID,
                PHPDOC_UNDEFINED_METHOD_ID,
                PROPERTY_UNDEFINED_ID,
                CALL_ON_NULL_ID,
            ];
            ids.contains(&d.id)
        })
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
            // The issue's row: the alias name, an early return. The alias rows are
            // silent because the alias name leaves the arm undecided; the rows spelling
            // `Sub` (n02, n11, n13) because the arm dies.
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
            (
                "function n13(Wide $x): void { if ($x instanceof Sub) { return; } if ($x instanceof Sub2) { return; } $x->tyop(); }",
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

/// A union whose `Base` arm holds `m()` through Sub and whose `Other` arm lacks it.
const SUB_HOLDS_M: &str = "interface Base {}\nclass Sub implements Base { public function m(): void {} public int $p = 1; }\nclass Other {}";

#[test]
fn a_failed_guard_on_an_alias_name_excludes_nothing_with_certainty() {
    // Each alias is undeclared when the guard runs: in a branch not taken, after the
    // only call, in a function never called. PHP 8.6 reaches `$x->m()` on a Sub, which
    // holds it; reading the guard as excluding Sub would report the `Other` arm.
    for decl in [
        "if (PHP_VERSION_ID < 80000) { \\class_alias(Sub::class, 'AP4\\Shim'); }",
        "function setup(): void { \\class_alias(Sub::class, 'AP4\\Shim'); }",
        // Declared at the top level too: its order against the call is not read.
        "\\class_alias(Sub::class, 'AP4\\Shim');",
    ] {
        for body in [
            "if ($x instanceof \\AP4\\Shim) { return; } $x->m();",
            "if ($x instanceof \\AP4\\Shim) { return; } echo $x->p;",
        ] {
            let src = format!("<?php\n{SUB_HOLDS_M}\n{decl}\nfunction f(Base|Other $x): void {{ {body} }}\n");
            assert_eq!(check_files(&[("t.php", &src)]), Vec::<String>::new(), "{decl} {body}");
        }
    }
    // The arm the guard names directly survives the failed alias test: Sub reaches.
    let src = "<?php\nclass Sub { public function m(): void {} }\nclass Other {}\nfunction setup(): void { \\class_alias(Sub::class, 'AP4\\Shim'); }\nfunction f(Sub|Other $x): void { if ($x instanceof \\AP4\\Shim) { return; } $x->m(); }\n";
    assert_eq!(check_files(&[("t.php", src)]), Vec::<String>::new());
}

#[test]
fn a_failed_guard_on_an_alias_name_decides_no_later_test() {
    // The failed alias test leaves `$x instanceof Sub` open, so the body runs (it does
    // on PHP 8.6, the alias undeclared); a failed test on `Sub` itself does decide a
    // later test on the alias, which an undeclared alias fails too.
    let src = "<?php\ninterface Base {}\nclass Sub implements Base {}\nfunction setup(): void { \\class_alias(Sub::class, 'AP4\\Shim'); }\n\
               function f(Base $x): void { if (!$x instanceof \\AP4\\Shim) { if ($x instanceof Sub) { \\PHPStan\\dumpType($x); } } }\n\
               function g(Base $x): void { if (!$x instanceof Sub) { if ($x instanceof \\AP4\\Shim) { \\PHPStan\\dumpType($x); } } }\n";
    let db = SteinsDatabase::default();
    let file = SourceFile::new(&db, "/proj/t.php".to_owned(), src.to_owned());
    let layout = ProjectLayout::new(PathBuf::from("/proj"), vec![]);
    let project = Project::new(&db, vec![file], layout, steins_db::PluginFacts::none());
    let dumps: Vec<u32> =
        check_project_with_postures(&db, project, &mut Boot, true, FinalKeyword::Enforced)
            .into_iter()
            .filter(|d| d.id == DEBUG_TYPE_ID)
            .map(|d| d.line)
            .collect();
    assert_eq!(dumps, vec![5], "only f's body is live");
}

#[test]
fn a_failed_guard_on_an_alias_name_drops_what_the_base_reported() {
    // PHP 8.6 fails on `$x->tyop()` in each (the alias is never declared in time), and
    // the base reported it because it ignored the guard. The undecided arm is silent:
    // the cost of not proving when an alias is declared.
    for decl in [
        "if (PHP_VERSION_ID < 80000) { \\class_alias(Sub::class, 'AP4\\Shim'); }",
        "function setup(): void { \\class_alias(Sub::class, 'AP4\\Shim'); }",
    ] {
        let src = format!("<?php\ninterface Base {{}}\nclass Sub implements Base {{}}\n{decl}\nfunction f(Base $x): void {{ if ($x instanceof \\AP4\\Shim) {{ return; }} $x->tyop(); }}\n");
        assert_eq!(check_files(&[("t.php", &src)]), Vec::<String>::new(), "{decl}");
    }
}

#[test]
fn a_dead_arm_lets_the_other_arm_report() {
    // Sub declares `m()` and `$p`; once the failed guard kills the `Base` arm, the
    // `Other` arm lacks both. PHP 8.6 with `f(new Other())`: Error on `m()`, a warning
    // on `$p`, and `$r->m()` on null where `method_exists` is now decided false.
    let cases: [(&str, &[&str]); 3] = [
        (
            "function f(Base|Other $x): void { if ($x instanceof Sub) { return; } $x->m(); }",
            &["call.undefined-method Other::m()"],
        ),
        ("function f(Base|Other $x): void { if ($x instanceof Sub) { return; } echo $x->p; }", &["property.undefined read of undefined property $x->p"]),
        (
            "function f(Base|Other $x): void { if ($x instanceof Sub) { return; } $r = null; if (method_exists($x, 'm')) { $r = new Sub(); } $r->m(); }",
            &["call.on-null method call $r->m()"],
        ),
    ];
    for (f, want) in cases {
        let got = check_files(&[("t.php", &format!("<?php\n{SUB_HOLDS_M}\n{f}\n"))]);
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got, want, "{f}");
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
