//! End-to-end tests for the `where` matchers of `[[policy]]` (ADR-0023, issue #15):
//! fixtures P1 (the worked example) and P2 (nesting) of the design, each row run cold
//! and warm, plus the config-error table.

use std::path::{Path, PathBuf};

use super::policy::{Run, finding_lines, run_in, workdir, write};

const WIDGET_TEST: &str = "<?php
namespace App\\Tests;

abstract class BaseCase {}

final class WidgetTest extends BaseCase {
    public function test_adds(int $x) {}
    public function test_rows(): array { return []; }
    public static function dataProvider_adds(): array { return [[1]]; }
    public function helper(int $z) {}
    public function TEST_case(int $c) {}
}

function test_free(int $v) {}
";

const WIDGET: &str = "<?php
namespace App;

final class Widget {
    public function test_adds(int $x) {}
}
";

const S5: &str = "src/Widget.php:5";
const T7: &str = "tests/WidgetTest.php:7";
const T8: &str = "tests/WidgetTest.php:8";
const T9: &str = "tests/WidgetTest.php:9";
const T10: &str = "tests/WidgetTest.php:10";
const T11: &str = "tests/WidgetTest.php:11";
const T14: &str = "tests/WidgetTest.php:14";
const ALL: [&str; 7] = [S5, T7, T8, T9, T10, T11, T14];

const IDS: &str = r#"disable = ["untyped.return", "untyped.iterable-value"]"#;

/// P1 with one `[[policy]]` entry: its `in` and `where` as written.
fn p1(tag: &str, scope: &str, narrowing: &str) -> PathBuf {
    let dir = workdir(tag);
    write(&dir, "tests/WidgetTest.php", WIDGET_TEST);
    write(&dir, "src/Widget.php", WIDGET);
    write(
        &dir,
        "steins.toml",
        &format!(
            "[paths.sets]\ntests = [\"tests/**\"]\n\n[[policy]]\n{IDS}\nin = {scope}\n\
             where = {narrowing}\nreason = \"PHPUnit constrains these signatures\"\n"
        ),
    );
    dir
}

/// `path:line` of every displayed finding, in output order.
fn kept(out: &str) -> Vec<String> {
    finding_lines(out)
        .iter()
        .map(|l| l.splitn(3, ':').take(2).collect::<Vec<_>>().join(":"))
        .collect()
}

fn reach_line(out: &str) -> &str {
    out.lines().find(|l| l.starts_with("[[policy]] #1")).unwrap_or("")
}

/// Cold (`--no-cache`), then warm twice: the three must print the same.
fn cold_and_warm(dir: &Path, profile: &str) -> Run {
    let cold = run_in(dir, &["check", "--no-php", "--no-cache", "--profile", profile, "src", "tests"]);
    for pass in ["first warm", "second warm"] {
        let warm = run_in(dir, &["check", "--no-php", "--profile", profile, "src", "tests"]);
        assert_eq!(warm.stdout, cold.stdout, "{pass} equals cold");
    }
    cold
}

fn expect_rows(tag: &str, scope: &str, narrowing: &str, go: &[&str], reach: usize) {
    let dir = p1(tag, scope, narrowing);
    let r = cold_and_warm(&dir, "contracts");
    let mut want: Vec<String> =
        ALL.iter().filter(|f| !go.contains(f)).map(|f| (*f).to_owned()).collect();
    want.sort();
    let mut got = kept(&r.stdout);
    got.sort();
    assert_eq!(got, want, "{tag}:\n{}\n{}", r.stdout, r.stderr);
    let line = reach_line(&r.stdout);
    assert!(line.contains(&format!("suppressed {reach} finding(s)")), "{tag}: {line}");
    assert_eq!(line.contains("matched nothing"), reach == 0, "{tag}: {line}");
    assert!(!line.contains("could not be decided"), "{tag}: {line}");
}

#[test]
fn a1_the_worked_example_removes_the_test_method_findings_in_tests() {
    let dir = p1(
        "a1",
        r#""@tests""#,
        r#"{ method = ["test_*", "dataProvider_*"] }"#,
    );
    let r = cold_and_warm(&dir, "contracts");
    assert_eq!(kept(&r.stdout), [S5, T10, T14], "{}", r.stdout);
    assert_eq!(
        reach_line(&r.stdout),
        "[[policy]] #1 suppressed 4 finding(s): disable untyped.return, untyped.iterable-value \
         in @tests where method test_*, dataProvider_* (reason: PHPUnit constrains these signatures)"
    );
    assert_eq!(r.code, 1);
}

#[test]
fn a2_to_a9_each_row_holds() {
    expect_rows("a2", r#""@tests""#, r#"{ method = "helper" }"#, &[T10], 1);
    let a3 = [T7, T8, T9, T10, T11];
    expect_rows("a3", r#""@tests""#, r#"{ class = "App\\Tests\\WidgetTest" }"#, &a3, 5);
    expect_rows("a4", r#""@tests""#, r#"{ class = "**\\*Test" }"#, &a3, 5);
    expect_rows("a5", r#""@tests""#, r#"{ class = "*Test" }"#, &[], 0);
    expect_rows("a6", r#""@tests""#, r#"{ class = "\\app\\tests\\widgettest" }"#, &a3, 5);
    expect_rows(
        "a7",
        r#""@tests""#,
        r#"{ class = "App\\Tests\\**", method = "test_*" }"#,
        &[T7, T8, T11],
        3,
    );
    expect_rows("a8", r#""**""#, r#"{ method = "test_adds" }"#, &[S5, T7], 2);
    expect_rows("a9", r#""@tests""#, r#"{ class = "App\\Tests\\BaseCase" }"#, &[], 0);
}

#[test]
fn the_declared_where_is_printed_in_key_order_and_in_every_document() {
    let dir = p1("keys", r#""@tests""#, r#"{ method = "helper", class = "**\\*Test" }"#);
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "contracts", "src", "tests"]);
    assert!(
        reach_line(&r.stdout).contains(" in @tests where class **\\*Test and method helper ("),
        "{}",
        r.stdout
    );
    let expect = serde_json::json!({
        "entry": 1,
        "disable": ["untyped.return", "untyped.iterable-value"],
        "in": ["@tests"],
        "reason": "PHPUnit constrains these signatures",
        "reach": 1,
        "where": { "class": ["**\\*Test"], "method": ["helper"] },
        "undecided": 0,
    });
    for (format, at) in [("json", "/policy/0"), ("sarif", "/runs/0/properties/policy/0")] {
        let r = run_in(
            &dir,
            &["check", "--no-php", "--no-cache", "--profile", "contracts", "--format", format, "src", "tests"],
        );
        let doc: serde_json::Value = serde_json::from_str(&r.stdout).expect(format);
        assert_eq!(doc.pointer(at), Some(&expect), "{format}:\n{}", r.stdout);
    }
    let t = run_in(&dir, &["triage", "--no-php", "--profile", "contracts", "src", "tests"]);
    assert!(t.stdout.contains(" where class **\\*Test and method helper"), "{}\n{}", t.stdout, t.stderr);
}

#[test]
fn a10_bare_check_displays_nothing_either_way() {
    let dir = p1("a10", r#""@tests""#, r#"{ method = ["test_*", "dataProvider_*"] }"#);
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "src", "tests"]);
    assert!(kept(&r.stdout).is_empty(), "{}", r.stdout);
    assert!(reach_line(&r.stdout).contains("suppressed 0 finding(s)"), "{}", r.stdout);
    assert!(reach_line(&r.stdout).contains("matched nothing"), "{}", r.stdout);
}

#[test]
fn a11_an_ignore_over_a_finding_policy_removed_is_unmatched() {
    let dir = p1("a11", r#""@tests""#, r#"{ method = ["test_*", "dataProvider_*"] }"#);
    let with_ignore = WIDGET_TEST.replace(
        "    public function test_adds",
        "    // @steins-ignore untyped.return\n    public function test_adds",
    );
    write(&dir, "tests/WidgetTest.php", &with_ignore);
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "contracts", "src", "tests"]);
    assert!(reach_line(&r.stdout).contains("suppressed 4 finding(s)"), "{}", r.stdout);
    assert!(r.stdout.contains("suppress.unmatched"), "{}", r.stdout);
    assert_eq!(kept(&r.stdout), [S5, "tests/WidgetTest.php:7", "tests/WidgetTest.php:11", "tests/WidgetTest.php:15"]);
}

#[test]
fn a12_the_baseline_records_what_where_left_and_the_rest_returns_without_the_entry() {
    let dir = p1("a12", r#""@tests""#, r#"{ method = ["test_*", "dataProvider_*"] }"#);
    let args = ["--no-php", "--no-cache", "--profile", "contracts"];
    let r = run_in(&dir, &[&["check"], &args[..], &["--set-baseline", "src", "tests"]].concat());
    assert!(r.stderr.contains("wrote 3 baseline entries"), "{}", r.stderr);
    assert!(r.stderr.contains("suppressed 4 finding(s)"), "{}", r.stderr);

    let mut doc = std::fs::read_to_string(dir.join("steins.toml")).expect("read");
    doc.truncate(doc.find("[[policy]]").expect("entry"));
    write(&dir, "steins.toml", &doc);
    let r = run_in(&dir, &[&["check"], &args[..], &["src", "tests"]].concat());
    let mut got = kept(&r.stdout);
    got.sort();
    assert_eq!(got, [T11, T7, T8, T9], "{}", r.stdout);
    assert!(!r.stdout.contains("[[policy]]"), "no entry, no row: {}", r.stdout);
}

#[test]
fn a_changed_where_applies_on_the_next_run_with_no_source_change() {
    let dir = p1("rerun", r#""@tests""#, r#"{ method = "helper" }"#);
    let args = ["check", "--no-php", "--profile", "contracts", "src", "tests"];
    let first = run_in(&dir, &args);
    assert_eq!(kept(&first.stdout).len(), 6, "{}", first.stdout);
    let config = std::fs::read_to_string(dir.join("steins.toml")).expect("read");
    write(&dir, "steins.toml", &config.replace(r#"{ method = "helper" }"#, r#"{ method = "test_*" }"#));
    let second = run_in(&dir, &args);
    assert_eq!(kept(&second.stdout).len(), 4, "T7 T8 T9 T11 are gone:\n{}", second.stdout);
    assert!(reach_line(&second.stdout).contains("where method test_*"), "{}", second.stdout);
}

const DOC_TEST: &str = r#"<?php
namespace App\Tests;

final class DocTest {
    public function test_doc(string $x): int {
        $f = function (int $y): int { return strlen($y, 1, 2); };
        $g = fn(int $w): string => $w + [];
        return "a" + [];
    }

    public function other(): int {
        return "a" + [];
    }

    public function test_anon() {
        $o = new class { public function m(): int { return "a" + []; } };
        return $o;
    }
}

function test_doc(): int {
    return "a" + [];
}
echo "a" + [];
"#;

fn p2(tag: &str, source: &str, config: &str) -> Run {
    let dir = workdir(tag);
    write(&dir, "src/DocTest.php", source);
    write(&dir, "steins.toml", config);
    let cold = run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "strict", "src"]);
    for pass in ["first warm", "second warm"] {
        let warm = run_in(&dir, &["check", "--no-php", "--profile", "strict", "src"]);
        assert_eq!(warm.stdout, cold.stdout, "{pass} equals cold");
    }
    cold
}

fn lines_of(out: &str) -> Vec<String> {
    kept(out).iter().map(|l| l.rsplit(':').next().unwrap_or("").to_owned()).collect()
}

#[test]
fn p2_a_closure_is_transparent_and_other_scopes_stay() {
    let config = "[[policy]]\ndisable = [\"type.invalid-operand\"]\nin = \"**\"\n\
                  where = { method = \"test_doc\" }\n";
    let r = p2("b1", DOC_TEST, config);
    // B1 (8) and B2 (7) go; B4 (12), the anonymous class (16), the free function (22)
    // and top-level code (24) stay; 15 is an `untyped.return` no entry disables.
    assert_eq!(lines_of(&r.stdout), ["12", "15", "16", "22", "24"], "{}", r.stdout);
    assert!(r.stdout.contains("suppressed 2 finding(s)"), "{}", r.stdout);
}

#[test]
fn p2_an_anonymous_class_is_its_own_class_like() {
    // `test_anon` encloses the `new class` textually, but the class-like is the anonymous
    // one: its finding (16) stays, the method's own `untyped.return` (15) goes.
    let config = "[[policy]]\ndisable = [\"type.invalid-operand\", \"untyped.return\"]\nin = \"**\"\n\
                  where = { method = [\"test_anon\", \"m\"] }\n";
    let r = p2("b6", DOC_TEST, config);
    assert_eq!(lines_of(&r.stdout), ["7", "8", "12", "16", "22", "24"], "{}", r.stdout);
    assert!(r.stdout.contains("suppressed 1 finding(s)"), "{}", r.stdout);
}

const MISC: &str = "<?php
namespace App\\Tests;

final class Split {
    #[\\Deprecated]
    public
    function
    test_split(int $a) {}

    public $prop;
}

interface Shape { public function test_area(int $s); }
trait Helps { public function test_help(int $t) {} }
enum Suit { case A; public function test_label(int $u): int { return $u; } }
";

fn misc(tag: &str, narrowing: &str) -> Run {
    let dir = workdir(tag);
    write(&dir, "src/Misc.php", MISC);
    let config = format!(
        "[[policy]]\ndisable = [\"untyped.return\", \"untyped.property\"]\nin = \"**\"\nwhere = {narrowing}\n"
    );
    write(&dir, "steins.toml", &config);
    run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "strict", "src"])
}

#[test]
fn b7_a_declaration_split_over_lines_is_judged_as_the_method() {
    let r = misc("b7", r#"{ method = "test_split" }"#);
    assert!(!finding_lines(&r.stdout).iter().any(|l| l.contains("test_split")), "{}", r.stdout);
    assert!(r.stdout.contains("suppressed 1 finding(s)"), "{}", r.stdout);
}

#[test]
fn b8_a_property_has_no_method_but_has_a_class() {
    let r = misc("b8-method", r#"{ method = "*" }"#);
    let has_property = |r: &Run| finding_lines(&r.stdout).iter().any(|l| l.contains("untyped.property"));
    assert!(has_property(&r), "stays:\n{}", r.stdout);
    let r = misc("b8-class", r#"{ class = "App\\Tests\\Split" }"#);
    assert!(!has_property(&r), "goes:\n{}", r.stdout);
}

#[test]
fn b9_trait_interface_and_enum_members_are_matched_by_their_own_declaration() {
    let r = misc("b9-method", r#"{ method = "test_*" }"#);
    for name in ["test_area", "test_help", "test_label", "test_split"] {
        assert!(!r.stdout.contains(&format!("{name}() has no return")), "{name}:\n{}", r.stdout);
    }
    for class in ["Shape", "Helps", "Suit"] {
        let r = misc(&format!("b9-{class}"), &format!(r#"{{ class = "App\\Tests\\{class}" }}"#));
        assert!(!r.stdout.contains(&format!("{class}::test_")), "{class}:\n{}", r.stdout);
        assert!(r.stdout.contains("Split::"), "{class} only:\n{}", r.stdout);
    }
}

#[test]
fn where_config_errors_and_warnings() {
    let errors: &[(&str, &str, &str)] = &[
        ("str", r#"where = "x""#, "`where` must be a table"),
        ("empty", "where = {}", "`where` is empty"),
        ("empty-array", "where = { method = [] }", "want a pattern or a non-empty array"),
        ("int", "where = { method = [1] }", "want a string"),
        ("m-sep", r#"where = { method = "a\\b" }"#, "malformed pattern `a\\b`"),
        ("m-colon", r#"where = { method = "A::b" }"#, "malformed pattern `A::b`"),
        ("m-star2", r#"where = { method = "**" }"#, "malformed pattern `**`"),
        ("m-q", r#"where = { method = "a?" }"#, "malformed pattern `a?`"),
        ("m-not", r#"where = { method = "!a" }"#, "malformed pattern `!a`"),
        ("m-empty", r#"where = { method = "" }"#, "malformed pattern ``"),
        ("c-slash", r#"where = { class = "App/Tests/*" }"#, "malformed pattern `App/Tests/*`"),
        ("c-star2", r#"where = { class = "App\\**Test" }"#, "`**` must be a whole segment"),
        ("c-empty-seg", r#"where = { class = "App\\\\X" }"#, "empty segments never match"),
        ("c-not", r#"where = { class = "!X" }"#, "malformed pattern `!X`"),
        ("c-set", r#"where = { class = "[ab]" }"#, "malformed pattern `[ab]`"),
        ("e-slash", r#"where = { extends = "A/B" }"#, "malformed pattern `A/B`"),
        ("e-empty-array", "where = { extends = [] }", "want a pattern or a non-empty array"),
        ("message", r#"where = { message = "x" }"#, "message matching is not supported"),
        ("regex", r#"where = { regex = "x" }"#, "message matching is not supported"),
    ];
    for (tag, narrowing, want) in errors {
        let dir = workdir(tag);
        write(&dir, "src/A.php", "<?php\n");
        write(
            &dir,
            "steins.toml",
            &format!("[[policy]]\ndisable = [\"type.*\"]\nin = \"**\"\n{narrowing}\n"),
        );
        let r = run_in(&dir, &["check", "--no-php", "--no-cache", "src"]);
        assert_eq!(r.code, 2, "{tag}:\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stderr.contains(want), "{tag}: want `{want}` in:\n{}", r.stderr);
        let d = run_in(&dir, &["doctor", "--no-php", "."]);
        assert!(d.stdout.contains(want), "{tag} (doctor):\n{}", d.stdout);
    }
}

#[test]
fn an_unknown_where_key_warns_and_leaves_the_entry_unapplied() {
    let dir = workdir("where-typo");
    write(&dir, "tests/WidgetTest.php", WIDGET_TEST);
    write(
        &dir,
        "steins.toml",
        "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = { function = \"test_free\" }\n\n\
         [[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = { method = \"helper\" }\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "contracts", "tests"]);
    assert!(
        r.stderr.contains("[[policy]] #1: unknown key `where.function`; the entry is not applied"),
        "{}",
        r.stderr
    );
    assert!(!r.stdout.contains("[[policy]] #1"), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #2 suppressed 1 finding(s)"), "{}", r.stdout);
    let d = run_in(&dir, &["doctor", "--no-php", "."]);
    assert!(d.stdout.contains("unknown key `where.function`"), "{}", d.stdout);
}

#[test]
fn a_where_table_may_be_written_as_a_subtable() {
    let dir = workdir("subtable");
    write(&dir, "tests/WidgetTest.php", WIDGET_TEST);
    write(
        &dir,
        "steins.toml",
        "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\n\n[policy.where]\nmethod = [\"helper\"]\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--profile", "contracts", "tests"]);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}\n{}", r.stdout, r.stderr);
}
