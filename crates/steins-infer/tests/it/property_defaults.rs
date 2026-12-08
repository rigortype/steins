//! A property default PHP's compiler refuses (issue #1154), reported as
//! `type.property-mismatch`. Every shape was run on PHP 8.6.0 in both modes.

use steins_db::{Project, SourceFile, SteinsDatabase};
use steins_infer::{Diagnostic, NoFold, PROP_MISMATCH_ID, check_project};

fn mismatches(src: &str) -> Vec<Diagnostic> {
    let db = SteinsDatabase::default();
    let input = SourceFile::new(&db, "main.php".to_owned(), src.to_owned());
    let project = Project::new(
        &db,
        vec![input],
        steins_db::ProjectLayout::fallback(),
        steins_db::PluginFacts::none(),
    );
    check_project(&db, project, &mut NoFold)
        .into_iter()
        .filter(|d| d.id == PROP_MISMATCH_ID)
        .collect()
}

fn lines(f: &[Diagnostic]) -> Vec<u32> {
    f.iter().map(|d| d.line).collect()
}

/// The issue's shape: a PHP 8.6 readonly default the type refuses.
#[test]
fn a_readonly_default_the_type_refuses_reports() {
    let src = "<?php\ndeclare(strict_types=1);\n\
        final class MismatchedDefault {\n\
        \x20 public readonly int $limit = 'ten';\n\
        }\n";
    let f = mismatches(src);
    assert_eq!(lines(&f), vec![4], "{f:#?}");
    let message = &f[0].message;
    assert!(message.contains("readonly property MismatchedDefault::$limit"), "{message}");
    assert!(message.contains("compile time"), "{message}");
}

/// The compiler's check ignores `strict_types`, and holds for plain, static and trait
/// properties alike.
#[test]
fn every_refused_default_reports_in_either_mode() {
    let src = "<?php\n\
        class C {\n\
        \x20 public int $a = 1.0;\n\
        \x20 public static string $b = 1;\n\
        \x20 public bool $c = 0;\n\
        \x20 public int $d = null;\n\
        \x20 public int $e = [];\n\
        \x20 public false|int $f = true;\n\
        \x20 public ?string $g = 1;\n\
        }\n\
        trait T { public float $h = '1'; }\n";
    assert_eq!(lines(&mismatches(src)), vec![3, 4, 5, 6, 7, 8, 9, 11]);
}

/// The accepted cells: `int` widening to `float`, `null` under a nullable type, an exact
/// literal, and a type this lowering does not spell.
#[test]
fn an_accepted_default_is_silent() {
    let src = "<?php\ndeclare(strict_types=1);\n\
        class C {\n\
        \x20 public float $a = 1;\n\
        \x20 public ?int $b = null;\n\
        \x20 public int|null $c = null;\n\
        \x20 public readonly string $d = 'x';\n\
        \x20 public false $e = false;\n\
        \x20 public array $f = [];\n\
        \x20 public mixed $g = 'x';\n\
        \x20 public $h = 'x';\n\
        \x20 public int $i = -1;\n\
        \x20 public float $j = PHP_INT_MAX;\n\
        }\n";
    assert_eq!(lines(&mismatches(src)), Vec::<u32>::new());
}

/// A constant expression is evaluated later and declined, and a promoted parameter's
/// default is a parameter's (PHP words its fatal that way).
#[test]
fn a_constant_expression_and_a_promoted_default_are_declined() {
    let src = "<?php\n\
        class C {\n\
        \x20 const X = 'a';\n\
        \x20 public int $p = self::X;\n\
        \x20 public function __construct(public int $q = 'a') {}\n\
        }\n";
    assert_eq!(lines(&mismatches(src)), Vec::<u32>::new());
}
