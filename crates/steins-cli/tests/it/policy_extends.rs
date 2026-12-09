//! End-to-end tests for `where.extends` of `[[policy]]` (ADR-0023, issue #15 slice B):
//! fixture P4 of the design, rows E1–E15, each run cold (`--no-cache`) and warm (twice: the
//! second replays everything), the three printing the same bytes.

use std::path::{Path, PathBuf};

use super::policy::{Run, run_in, workdir, write};

/// Every class has one `test_x(int $a) {}` and so one `untyped.return`; the trailing
/// comment names it. The anonymous class's methods draw no `untyped.return`, so a
/// `type.invalid-operand` stands for it.
const CORE: &str = "<?php
namespace App\\Tests;

use PHPUnit\\Framework\\TestCase;

trait Helps {
    public function test_x(int $a) {} // @Helps
}

class DirectTest extends \\PHPUnit\\Framework\\TestCase {
    use Helps;
    public function test_x(int $a) {} // @DirectTest
    public function helper(int $h) {} // @DirectTest.helper
}

abstract class BaseCase extends TestCase {
    public function test_x(int $a) {} // @BaseCase
}

class DeepTest extends BaseCase {
    public function test_x(int $a) {} // @DeepTest
}

class PlainTest {
    public function test_x(int $a) {} // @PlainTest
}

class SubPlain extends PlainTest {
    public function test_x(int $a) {} // @SubPlain
}

class OrphanTest extends \\Gone\\Base {
    public function test_x(int $a) {} // @OrphanTest
}

class TwinChild extends Twin {
    public function test_x(int $a) {} // @TwinChild
}

class L1 extends L2 { public function test_x(int $a) {} } // @L1
class L2 extends L1 { public function test_x(int $a) {} } // @L2

function make() { // @make
    return new class extends TestCase {
        public function o(int $a): int { return $a + []; } // @Anon
    };
}
";

const TWIN_A: &str = "<?php
namespace App\\Tests;

class Twin extends \\PHPUnit\\Framework\\TestCase {}
";

const TWIN_B: &str = "<?php
namespace App\\Tests;

class Twin {}
";

const REST: &str = "<?php
namespace App\\Tests;

interface Marker {}
interface Sub extends Marker {}
abstract class BaseCase {}
class_alias('App\\\\Tests\\\\BaseCase', 'App\\\\Tests\\\\Old');

class Marked implements Marker {
    public function test_x(int $a) {} // @Marked
}

class ViaSub implements Sub {
    public function test_x(int $a) {} // @ViaSub
}

class Oops extends \\RuntimeException {
    public function test_x(int $a) {} // @Oops
}

enum Suit: string {
    case A = 'a';
    public function test_x(int $a) {} // @Suit
}

class ViaAlias extends Old {
    public function test_x(int $a) {} // @ViaAlias
}

class Loner {
    public function test_x(int $a) {} // @Loner
}
";

fn project(tag: &str, files: &[(&str, &str)], narrowing: &str) -> PathBuf {
    let dir = workdir(tag);
    for (name, text) in files {
        write(&dir, name, text);
    }
    write(
        &dir,
        "steins.toml",
        &format!(
            "[[policy]]\ndisable = [\"untyped.return\", \"type.invalid-operand\"]\nin = \"**\"\n\
             where = {narrowing}\n"
        ),
    );
    dir
}

/// Cold, then warm twice: the three must print the same bytes.
fn cold_and_warm(dir: &Path) -> Run {
    let args = ["check", "--no-php", "--profile", "contracts", "src"];
    let cold = run_in(dir, &["check", "--no-php", "--no-cache", "--profile", "contracts", "src"]);
    for pass in ["first warm", "second warm"] {
        let warm = run_in(dir, &args);
        assert_eq!(warm.stdout, cold.stdout, "{pass} equals cold");
        assert_eq!(warm.code, cold.code, "{pass} code");
    }
    cold
}

/// The markers of the `untyped.return` and `type.invalid-operand` findings still displayed.
fn left(out: &str, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found: Vec<String> = out
        .lines()
        .filter(|l| l.starts_with("src/Core.php:") || l.starts_with("src/Rest.php:"))
        .filter(|l| l.contains("untyped.return") || l.contains("type.invalid-operand"))
        .filter_map(|l| {
            let at: usize = l.split(':').nth(1)?.parse().ok()?;
            Some(lines[at - 1].rsplit("// ").next()?.to_owned())
        })
        .collect();
    found.sort();
    found
}

fn policy_line(out: &str) -> &str {
    out.lines().find(|l| l.starts_with("[[policy]] #1")).unwrap_or("")
}

fn markers(source: &str) -> Vec<String> {
    let mut all: Vec<String> =
        source.lines().filter_map(|l| l.split_once("// @").map(|(_, m)| format!("@{m}"))).collect();
    all.sort();
    all
}

/// Everything in `source` except `go`: what must remain displayed.
fn stay(source: &str, go: &[&str]) -> Vec<String> {
    markers(source).into_iter().filter(|m| !go.contains(&m.as_str())).collect()
}

fn core(tag: &str, narrowing: &str) -> (Run, PathBuf) {
    let files = [("src/Core.php", CORE), ("src/TwinA.php", TWIN_A), ("src/TwinB.php", TWIN_B)];
    let dir = project(tag, &files, narrowing);
    (cold_and_warm(&dir), dir)
}

const TEST_CASE: &str = r#"{ extends = "PHPUnit\\Framework\\TestCase" }"#;

/// E1–E8 together.
#[test]
fn e1_to_e8_transitive_and_undecided() {
    let (r, _) = core("e1", TEST_CASE);
    // E1 DirectTest (both methods), E2 BaseCase and DeepTest, E7 the anonymous class go;
    // E3 PlainTest and SubPlain stay decided, E4 OrphanTest and E5 TwinChild stay
    // undecided, E6 the trait stays decided, E8 the cycle stays decided.
    let go = ["@DirectTest", "@DirectTest.helper", "@BaseCase", "@DeepTest", "@Anon"];
    assert_eq!(left(&r.stdout, CORE), stay(CORE, &go), "{}", r.stdout);
    assert_eq!(
        policy_line(&r.stdout),
        "[[policy]] #1 suppressed 5 finding(s): disable untyped.return, type.invalid-operand \
         in ** where extends PHPUnit\\Framework\\TestCase — 2 more left in place: \
         `where` could not be decided",
        "{}",
        r.stdout
    );
}

#[test]
fn e9_names_compare_ignoring_ascii_case() {
    let (r, _) = core("e9", r#"{ extends = "phpunit\\framework\\testcase" }"#);
    let go = ["@DirectTest", "@DirectTest.helper", "@BaseCase", "@DeepTest", "@Anon"];
    assert_eq!(left(&r.stdout, CORE), stay(CORE, &go), "{}", r.stdout);
}

#[test]
fn e11_extends_is_proper_the_class_itself_stays() {
    let (r, _) = core("e11", r#"{ extends = "App\\Tests\\PlainTest" }"#);
    assert_eq!(left(&r.stdout, CORE), stay(CORE, &["@SubPlain"]), "{}", r.stdout);
    assert!(policy_line(&r.stdout).contains("suppressed 1 finding(s)"), "{}", r.stdout);
}

#[test]
fn e15_extends_and_method_are_both_required() {
    let (r, _) = core("e15", r#"{ extends = "PHPUnit\\Framework\\TestCase", method = "test_*" }"#);
    // The anonymous class has no matchable method, so its finding stays; `helper` stays.
    let go = ["@DirectTest", "@BaseCase", "@DeepTest"];
    assert_eq!(left(&r.stdout, CORE), stay(CORE, &go), "{}", r.stdout);
}

fn rest(tag: &str, extends: &str) -> Run {
    let dir = project(tag, &[("src/Rest.php", REST)], &format!(r#"{{ extends = "{extends}" }}"#));
    cold_and_warm(&dir)
}

#[test]
fn e10_an_interface_is_a_supertype_directly_and_through_an_interface() {
    let r = rest("e10", "App\\\\Tests\\\\Marker");
    assert_eq!(left(&r.stdout, REST), stay(REST, &["@Marked", "@ViaSub"]), "{}", r.stdout);
}

#[test]
fn e12_the_builtin_catalog_supplies_the_ancestors_of_a_builtin() {
    let r = rest("e12", "Throwable");
    assert_eq!(left(&r.stdout, REST), stay(REST, &["@Oops"]), "{}", r.stdout);
}

#[test]
fn e13_an_enum_has_its_implicit_interfaces() {
    let r = rest("e13", "BackedEnum");
    assert_eq!(left(&r.stdout, REST), stay(REST, &["@Suit"]), "{}", r.stdout);
}

#[test]
fn e14_a_class_alias_matches_by_both_names() {
    let r = rest("e14", "App\\\\Tests\\\\BaseCase");
    assert_eq!(left(&r.stdout, REST), stay(REST, &["@ViaAlias"]), "{}", r.stdout);
    let r = rest("e14b", "App\\\\Tests\\\\Old");
    assert_eq!(left(&r.stdout, REST), stay(REST, &["@ViaAlias"]), "{}", r.stdout);
}

/// An alias that points at a class the walk reaches is a name of that class too.
#[test]
fn an_alias_of_a_reached_declaration_matches() {
    const SRC: &str = "<?php
namespace App\\Tests;

class Real {}
class_alias(Real::class, 'App\\Tests\\Old');
class ViaReal extends Real {
    public function test_x(int $a) {} // @ViaReal
}
";
    let narrowing = r#"{ extends = "App\\Tests\\Old" }"#;
    let dir = project("alias-reached", &[("src/Rest.php", SRC)], narrowing);
    let r = cold_and_warm(&dir);
    assert!(left(&r.stdout, SRC).is_empty(), "{}", r.stdout);
    assert!(policy_line(&r.stdout).contains("suppressed 1 finding(s)"), "{}", r.stdout);
}

/// An ancestor whose file did not parse cleanly has unknown supertypes: a non-match above
/// it stays and is counted, as a finding inside such a file does.
#[test]
fn an_ancestor_in_a_recovered_file_is_incomplete() {
    const CHILD: &str = "<?php
namespace App\\Tests;

class Child extends Base {
    public function test_x(int $a) {} // @Child
}
";
    const BASE: &str = "<?php
namespace App\\Tests;

class Base extends \\Known\\Parent_ {
    public function f( { }
}
";
    let files = [("src/Rest.php", CHILD), ("src/Base.php", BASE)];
    let dir = project("recovered-ancestor", &files, r#"{ extends = "Other\\Thing" }"#);
    let r = cold_and_warm(&dir);
    assert_eq!(left(&r.stdout, CHILD), ["@Child"], "{}", r.stdout);
    assert!(policy_line(&r.stdout).contains("1 more left in place"), "{}", r.stdout);
}
