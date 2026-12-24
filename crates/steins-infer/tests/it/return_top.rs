//! `type.return-mismatch` against a bare enforced top `: array` / `: object` /
//! `: iterable` (issue #1217, #1154 item e, #727's definite half).
//!
//! The parameter side already judged these tops (`top_is_type_error`); the return side
//! read only the lowered scalar type, so `: int` in a method reported and `: array`
//! anywhere did not. Each row below is a row of witness table E, run on PHP 8.6.0 under
//! `declare(strict_types=1);`: [`REPORTS`] are the rows PHP raises (or would raise on the
//! first call) a `TypeError` for, [`SILENT`] the rows that stay quiet, among them the
//! declined shapes whose misses are accepted.

use steins_infer::{Diagnostic, RETURN_ID, check};
use steins_syntax::SourceTree;

fn run(body: &str) -> Vec<Diagnostic> {
    let src = format!("<?php\ndeclare(strict_types=1);\n{body}\necho \"OK\\n\";\n");
    let tree = SourceTree::parse(&src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php").into_iter().filter(|d| d.id == RETURN_ID).collect()
}

/// Rows that report exactly one `type.return-mismatch`. e40 reports like e41 does today:
/// the `TypeError` is raised and then discarded by `finally { return }`, a pre-existing
/// behaviour (#1145) this slice does not touch; e06/e07/e10/e41/e44/e46 are the `: int`
/// twins and are unchanged.
const REPORTS: &[(&str, &str)] = &[
    // The type alone refuses every value (ADR-0109); silent before it.
    ("e43", "function f(string $x): int { return $x; }"),
    ("e03", "enum E { case A; public function __debugInfo(): array { return \"invalid\"; } }"),
    ("e01", "enum E { case A; public function __debugInfo(): array { return \"invalid\"; } } E::A->__debugInfo();"),
    ("e02", "enum E { case A; public function __debugInfo(): array { return \"invalid\"; } } var_dump(E::A);"),
    ("e05", "enum E { case A; public function m(): array { return \"invalid\"; } } E::A->m();"),
    ("e08", "function f(): array { return \"x\"; } f();"),
    ("e09", "function f(): array { return \"x\"; }"),
    ("e11", "class C { public function __debugInfo(): array { return \"invalid\"; } } var_dump(new C);"),
    ("e16", "function f(): object { return \"x\"; } f();"),
    ("e17", "function f(): iterable { return \"x\"; } f();"),
    ("e18", "function f(): array { return 1; } f();"),
    ("e19", "function f(): array { return null; } f();"),
    ("e26", "function f(): array { return new stdClass; } f();"),
    ("e27", "function f(): iterable { return new stdClass; } f();"),
    ("e28", "function f(): object { return []; } f();"),
    ("e45", "function f(): array { $r = \"x\"; return $r; } f();"),
    ("e50", "$c = function (): array { return \"x\"; }; $c();"),
    ("e51", "$c = fn(): array => \"x\"; $c();"),
    ("e52", "class P { public array $a { get { return \"x\"; } } } echo count((new P)->a);"),
    ("e55", "function f(): array { return E::A; } enum E { case A; } f();"),
    ("e57", "function f(): iterable { return E::A; } enum E { case A; } f();"),
    ("e58", "function f(bool $b): array { if ($b) { return \"x\"; } return []; } f(false);"),
    ("e61", "abstract class A { abstract public function m(): array; } class B extends A { public function m(): array { return \"x\"; } }"),
    ("e40", "function f(): array { try { return \"x\"; } finally { return []; } } f();"),
    ("e06", "enum E { case A; public function m(): int { return \"invalid\"; } } E::A->m();"),
    ("e07", "enum E { case A; public function m(): int { return \"invalid\"; } }"),
    ("e10", "function f(): int { return \"x\"; }"),
    ("e41", "function f(): int { try { return \"x\"; } finally { return 1; } } f();"),
    ("e44", "function f(): int { return null; } "),
    ("e46", "function f(): int { $r = \"x\"; return $r; } f();"),
];

/// Rows that stay silent: `?array` is no bare top, a closure or an enum case is an
/// object, a generator body's `return` is not the call result, `callable` and unions
/// are not one of the three tops, `\PHP_EOL` is a platform constant the `: int` twin
/// also leaves alone, and the rest are declined shapes (the value is not
/// proven, or the family is another's).
const SILENT: &[(&str, &str)] = &[
    ("e04", "enum E { case A; public function __debugInfo(): array { return [\"k\" => 1]; } } var_dump(E::A);"),
    ("e14", "class C { public function __debugInfo(): ?array { return null; } } var_dump(new C);"),
    ("e15", "enum E { case A; public function __debugInfo(): ?array { return null; } } var_dump(E::A);"),
    ("e20", "function f(): ?array { return null; } f();"),
    ("e21", "function f(): array { return []; } f();"),
    ("e22", "function f(): iterable { return new ArrayIterator([]); } f();"),
    ("e23", "function f(): object { return fn() => 1; } f();"),
    ("e24", "function f(mixed $x): array { return $x; } f([]);"),
    ("e29", "function g(): Generator { yield 1; } function f(): iterable { return g(); } f();"),
    ("e42", "function f(): iterable { yield 1; return \"x\"; } foreach (f() as $_) {}"),
    ("e49", "function f(): callable { return \"strlen\"; } f();"),
    ("e54", "function f(): array|string { return \"x\"; } f();"),
    ("e56", "function f(): object { return E::A; } enum E { case A; } f();"),
    ("e59", "function f(): array { return true ? [] : \"x\"; } f();"),
    ("e25", "function f(string $x): array { return $x; }"),
    ("e30", "function f(): array { return \"x\" . rand(); } f();"),
    ("e48", "function f(): callable { return \"nope_fn\"; } f();"),
    ("e53", "function f(): array|string { return 1.5; } f();"),
    ("e12", "class C { public function __debugInfo(): int { return 1; } }"),
    ("e13", "class C { public function __debugInfo() { return \"invalid\"; } } var_dump(new C);"),
    ("e31", "enum E { case A; public function __toString(): string { return \"x\"; } }"),
    ("e32", "enum E { case A; public function __get($n) { return 1; } }"),
    ("e60", "function f(): static|array { return \"x\"; }"),
    ("e47", "function f(): array { return \\PHP_EOL; } f();"),
];

#[test]
fn every_reporting_row_reports_once() {
    let wrong: Vec<&str> =
        REPORTS.iter().filter(|(_, body)| run(body).len() != 1).map(|(id, _)| *id).collect();
    assert!(wrong.is_empty(), "rows that do not report exactly once: {wrong:?}");
}

#[test]
fn every_silent_row_stays_silent() {
    let wrong: Vec<&str> =
        SILENT.iter().filter(|(_, body)| !run(body).is_empty()).map(|(id, _)| *id).collect();
    assert!(wrong.is_empty(), "rows that report: {wrong:?}");
}

/// The message names the declared keyword and the owner, as the `: int` twin does.
#[test]
fn the_message_names_the_top_and_the_owner() {
    let ds = run("function f(): array { return \"x\"; }");
    assert_eq!(ds.len(), 1, "{ds:#?}");
    assert!(
        ds[0].message.contains("cannot become array (return type of f())"),
        "{}",
        ds[0].message
    );
    let ds = run("class C { public function m(): iterable { return new stdClass; } }");
    assert_eq!(ds.len(), 1, "{ds:#?}");
    assert!(
        ds[0].message.contains("cannot become iterable (return type of C::m())"),
        "{}",
        ds[0].message
    );
}
