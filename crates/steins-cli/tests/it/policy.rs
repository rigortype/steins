//! End-to-end tests for scoped policy (ADR-0023, issue #15): `[paths.sets]` and
//! `[[policy]]`. Each test runs the real `steins` binary in a private temp
//! directory, so `./steins.toml` is the test's own.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh, unique working directory under the system temp dir.
pub(super) fn workdir(tag: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("steins-policy-{}-{tag}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create workdir");
    dir
}

pub(super) struct Run {
    pub(super) code: i32,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// Run `steins <args>` in `dir`, with `GITHUB_ACTIONS` scrubbed so the format
/// auto-detection (ADR-0054 §6) cannot change the spelling.
pub(super) fn run_in(dir: &Path, args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_steins"))
        .env_remove("GITHUB_ACTIONS")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run steins");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

pub(super) fn write(dir: &Path, name: &str, contents: &str) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().expect("fixture has a parent")).expect("mkdir");
    std::fs::write(&p, contents).expect("write fixture");
}

/// One proof-layer finding, `type.argument-mismatch`, per file.
fn bad_call(function: &str) -> String {
    format!("<?php\nfunction {function}(int $w): int {{ return $w; }}\n{function}(\"abc\");\n")
}

/// Two files with one finding each: `src/A.php` and `tests/ATest.php`.
fn project(tag: &str, config: &str) -> PathBuf {
    let dir = workdir(tag);
    write(&dir, "src/A.php", &bad_call("width_src"));
    write(&dir, "tests/ATest.php", &bad_call("width_test"));
    if !config.is_empty() {
        write(&dir, "steins.toml", config);
    }
    dir
}

const CHECK: &[&str] = &["check", "--no-php", "--no-cache", "src", "tests"];

const TESTS_SET: &str = r#"
[paths.sets]
tests = ["**/*Test.php", "tests/**"]

[[policy]]
disable = ["type.*"]
in      = "@tests"
reason  = "tests pass wrong types on purpose"
"#;

pub(super) fn finding_lines(out: &str) -> Vec<&str> {
    out.lines().filter(|l| l.contains("error[") || l.contains("warning[")).collect()
}

#[test]
fn a_policy_disables_ids_inside_its_path_set_and_nowhere_else() {
    let dir = project("basic", TESTS_SET);
    let r = run_in(&dir, CHECK);
    let findings = finding_lines(&r.stdout);
    assert_eq!(findings.len(), 1, "stdout:\n{}\nstderr:\n{}", r.stdout, r.stderr);
    assert!(findings[0].starts_with("src/A.php:"), "{findings:?}");
    assert_eq!(r.code, 1, "the kept finding still fails the run");
    assert!(
        r.stdout.contains(
            "[[policy]] #1 suppressed 1 finding(s): disable type.* in @tests \
             (reason: tests pass wrong types on purpose)"
        ),
        "reach is reported beside the entry, got:\n{}",
        r.stdout
    );
    assert!(!r.stderr.contains("unknown"), "no warnings: {}", r.stderr);
}

#[test]
fn in_takes_a_glob_and_a_glob_list_and_sets_mix_into_a_list() {
    for (tag, scope) in [
        ("glob", r#""tests/**""#),
        ("suffix", r#""**/*Test.php""#),
        ("list", r#"["nowhere/**", "tests/*.php"]"#),
        ("mixed", r#"["nowhere/**", "@t"]"#),
    ] {
        let config = format!(
            "[paths.sets]\nt = [\"tests/**\"]\n[[policy]]\ndisable = [\"type.argument-mismatch\"]\nin = {scope}\n"
        );
        let dir = project(tag, &config);
        let r = run_in(&dir, CHECK);
        let findings = finding_lines(&r.stdout);
        assert_eq!(findings.len(), 1, "{tag}:\n{}\n{}", r.stdout, r.stderr);
        assert!(findings[0].starts_with("src/"), "{tag}: {findings:?}");
    }
}

/// `**/` spans whole directories only: `**/tests/**` is not `mytests/`, and
/// `**/ATest.php` is not `BATest.php`.
#[test]
fn double_star_stops_at_segment_boundaries() {
    let dir = workdir("segments");
    write(&dir, "mytests/B.php", &bad_call("f_one"));
    write(&dir, "src/BATest.php", &bad_call("f_two"));
    write(&dir, "tests/C.php", &bad_call("f_three"));
    write(&dir, "ATest.php", &bad_call("f_four"));
    write(
        &dir,
        "steins.toml",
        "[[policy]]\ndisable = [\"type\"]\nin = [\"**/tests/**\", \"**/ATest.php\"]\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "."]);
    let findings = finding_lines(&r.stdout);
    let paths: Vec<&str> =
        findings.iter().map(|l| l.split(':').next().unwrap_or("").trim_start_matches("./")).collect();
    assert_eq!(paths, ["mytests/B.php", "src/BATest.php"], "stdout:\n{}", r.stdout);
}

/// Globs are relative to the directory `steins.toml` is read from, however the
/// path argument was spelled.
#[test]
fn globs_match_config_relative_paths_however_the_argument_is_spelled() {
    let dir = project("spelling", TESTS_SET);
    let absolute = dir.join("tests").to_string_lossy().into_owned();
    for arg in ["tests", "./tests", absolute.as_str(), "src/../tests"] {
        let r = run_in(&dir, &["check", "--no-php", "--no-cache", arg]);
        assert!(finding_lines(&r.stdout).is_empty(), "{arg}:\n{}", r.stdout);
        assert_eq!(r.code, 0, "{arg}");
    }
}

#[test]
fn an_entry_that_matches_nothing_is_reported_at_reach_zero() {
    let dir = project(
        "dead",
        "[[policy]]\ndisable = [\"type.*\"]\nin = \"legacy/**\"\n",
    );
    let r = run_in(&dir, CHECK);
    assert!(
        r.stdout.contains(
            "[[policy]] #1 suppressed 0 finding(s): disable type.* in legacy/** \
             — matched nothing in this run"
        ),
        "{}",
        r.stdout
    );
    assert_eq!(finding_lines(&r.stdout).len(), 2);
}

/// Each entry's reach counts what its own scope matched, so a shadowed entry is
/// not reported as dead.
#[test]
fn overlapping_entries_each_report_their_own_reach() {
    let dir = project(
        "overlap",
        "[[policy]]\ndisable = [\"type.*\"]\nin = \"tests/**\"\n\n\
         [[policy]]\ndisable = [\"type.argument-mismatch\"]\nin = \"**\"\n",
    );
    let r = run_in(&dir, CHECK);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #2 suppressed 2 finding(s)"), "{}", r.stdout);
    assert_eq!(r.code, 0);
}

#[test]
fn json_and_sarif_carry_the_reach() {
    let dir = project("formats", TESTS_SET);
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--format", "json", "src", "tests"]);
    let doc: serde_json::Value = serde_json::from_str(&r.stdout).expect("json");
    assert_eq!(
        doc["policy"],
        serde_json::json!([{
            "entry": 1,
            "disable": ["type.*"],
            "in": ["@tests"],
            "reason": "tests pass wrong types on purpose",
            "reach": 1,
        }])
    );
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--format", "sarif", "src", "tests"]);
    let doc: serde_json::Value = serde_json::from_str(&r.stdout).expect("sarif");
    assert_eq!(doc["runs"][0]["properties"]["policy"][0]["reach"], 1);
    assert_eq!(doc["runs"][0]["results"].as_array().expect("results").len(), 1);
}

#[test]
fn triage_shows_each_entry_with_its_reach() {
    let dir = project("triage", TESTS_SET);
    let r = run_in(&dir, &["triage", "--no-php", "src", "tests"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains("[[policy]] #1 suppressed 1 finding(s): disable type.* in @tests"),
        "{}",
        r.stdout
    );
}

/// Reach rows carry the entry's position in the file, so an unapplied entry
/// above does not renumber the ones below it.
#[test]
fn a_skipped_entry_keeps_the_numbering_of_the_declared_ones() {
    let dir = project(
        "ordinal",
        "[[policy]]\ndisable = [\"type.*\"]\nin = \"src/**\"\ntypo = 1\n\n\
         [[policy]]\ndisable = [\"type.*\"]\nin = \"tests/**\"\n",
    );
    let r = run_in(&dir, CHECK);
    assert!(r.stderr.contains("[[policy]] #1: unknown key `typo`"), "{}", r.stderr);
    assert!(r.stdout.contains("[[policy]] #2 suppressed 1 finding(s)"), "{}", r.stdout);
    assert!(!r.stdout.contains("[[policy]] #1"), "{}", r.stdout);

    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--format", "json", "src", "tests"]);
    let doc: serde_json::Value = serde_json::from_str(&r.stdout).expect("json");
    assert_eq!(doc["policy"][0]["entry"], 2, "{}", r.stdout);
    let r = run_in(&dir, &["triage", "--no-php", "src", "tests"]);
    assert!(r.stdout.contains("[[policy]] #2 suppressed 1 finding(s)"), "{}", r.stdout);
}

/// An absolute argument that enters the project through a symlink is followed up
/// to the project directory only: below it, paths keep their spelling, so a
/// symlinked file or directory inside the tree stays where the glob names it.
#[cfg(unix)]
#[test]
fn a_link_to_the_project_keeps_in_tree_symlinks_as_spelled() {
    use std::os::unix::fs::symlink;
    let dir = project("linked", TESTS_SET);
    write(&dir, "lib/L.php", &bad_call("width_lib"));
    symlink("../src/A.php", dir.join("tests/linkfile.php")).expect("file link");
    symlink("../lib", dir.join("tests/linkdir")).expect("dir link");
    let link = dir.with_extension("link");
    let _ = std::fs::remove_file(&link);
    symlink(&dir, &link).expect("project link");
    for tail in ["tests/linkfile.php", "tests/linkdir/L.php", "src/../tests/linkfile.php"] {
        for root in [&link, &dir] {
            let arg = root.join(tail).to_string_lossy().into_owned();
            let r = run_in(&dir, &["check", "--no-php", "--no-cache", &arg]);
            assert!(finding_lines(&r.stdout).is_empty(), "{arg}:\n{}", r.stdout);
            assert!(r.stdout.contains("[[policy]] #1 suppressed 1"), "{arg}:\n{}", r.stdout);
        }
    }
    std::fs::remove_file(&link).expect("unlink");
}

/// Every output format of a project that declares neither table is the output
/// the same project gives with no `steins.toml` at all.
#[test]
fn a_project_without_these_tables_is_byte_identical() {
    let bare = project("bare", "");
    let configured = project("unrelated", "[check]\nprofile = \"default\"\n[paths]\nvendor-dirs = []\n");
    for format in ["text", "json", "github", "sarif"] {
        let args = ["check", "--no-php", "--no-cache", "--format", format, "src", "tests"];
        let (a, b) = (run_in(&bare, &args), run_in(&configured, &args));
        assert_eq!((a.code, &a.stdout, &a.stderr), (b.code, &b.stdout, &b.stderr), "{format}");
        assert!(!a.stdout.contains("policy"), "{format}: {}", a.stdout);
    }
}

#[test]
fn config_errors_stop_the_run_and_say_why() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "where-extends",
            "[[policy]]\ndisable = [\"type.*\"]\nin = \"**\"\nwhere = { extends = \"X\" }\n",
            "`extends` is not implemented yet",
        ),
        (
            "enable",
            "[[policy]]\nenable = [\"phpdoc.*\"]\nin = \"**\"\n",
            "`enable` is not implemented",
        ),
        (
            "message",
            "[[policy]]\ndisable = [\"type.*\"]\nin = \"**\"\nmessage = \"#abc#\"\n",
            "message matching is not supported",
        ),
        (
            "unknown-set",
            "[paths.sets]\ntests = [\"tests/**\"]\n[[policy]]\ndisable = [\"type.*\"]\nin = \"@test\"\n",
            "unknown path set `@test` (defined: tests)",
        ),
        (
            "unknown-id",
            "[[policy]]\ndisable = [\"type.argumnet-mismatch\"]\nin = \"**\"\n",
            "unknown diagnostic id `type.argumnet-mismatch`",
        ),
        (
            "bad-glob",
            "[[policy]]\ndisable = [\"type.*\"]\nin = \"tests/*.{php,inc}\"\n",
            "malformed glob `tests/*.{php,inc}`",
        ),
        (
            "bad-set-glob",
            "[paths.sets]\nunused = [\"tests/\"]\n",
            "malformed glob `tests/`",
        ),
        ("no-in", "[[policy]]\ndisable = [\"type.*\"]\n", "`in` is required"),
        ("no-disable", "[[policy]]\nin = \"**\"\n", "`disable` is required"),
        ("empty-in", "[[policy]]\ndisable = [\"type\"]\nin = []\n", "`in` must not be empty"),
        ("not-array", "[policy]\ndisable = [\"type\"]\n", "written `[[policy]]`"),
    ];
    for (tag, config, want) in cases {
        let dir = project(tag, config);
        let r = run_in(&dir, CHECK);
        assert_eq!(r.code, 2, "{tag}: stdout:\n{}\nstderr:\n{}", r.stdout, r.stderr);
        assert!(r.stderr.contains(want), "{tag}: want `{want}` in:\n{}", r.stderr);
        assert!(r.stdout.is_empty(), "{tag}: {}", r.stdout);

        let d = run_in(&dir, &["doctor", "--no-php", "."]);
        assert_eq!(d.code, 1, "{tag}: doctor calls it a contradiction:\n{}", d.stdout);
        assert!(d.stdout.contains(want), "{tag}: {}", d.stdout);
    }
}

#[test]
fn unknown_tables_and_keys_warn() {
    let dir = project(
        "typos",
        "[polcy]\nx = 1\n\n[paths]\nsest = {}\n\n\
         [[policy]]\ndisable = [\"type.*\"]\nin = \"tests/**\"\nresaon = \"typo\"\n",
    );
    let r = run_in(&dir, CHECK);
    for want in [
        "steins.toml: unknown table `[polcy]`; ignored",
        "steins.toml [paths]: unknown key `sest`; ignored",
        "steins.toml [[policy]] #1: unknown key `resaon`; the entry is not applied",
    ] {
        assert!(r.stderr.contains(want), "want `{want}` in:\n{}", r.stderr);
    }
    // An entry that may be narrowing its scope with a key this build does not
    // know suppresses nothing.
    assert_eq!(finding_lines(&r.stdout).len(), 2, "{}", r.stdout);
    assert!(!r.stdout.contains("[[policy]]"), "{}", r.stdout);
    let d = run_in(&dir, &["doctor", "--no-php", "."]);
    assert!(d.stdout.contains("unknown table `[polcy]`"), "{}", d.stdout);
}

/// Mechanics ids and the debug lane are outside every suppression channel
/// (ADR-0050 §1, ADR-0053 §4), scoped policy included.
#[test]
fn mechanics_and_debug_ids_are_out_of_policy_reach() {
    let dir = workdir("exempt");
    write(
        &dir,
        "src/a.php",
        "<?php\n$x = 1; // @steins-ignore type.argument-mismatch\nvar_dump($x);\n",
    );
    write(
        &dir,
        "steins.toml",
        "[[policy]]\ndisable = [\"suppress.*\", \"debug.*\"]\nin = \"**\"\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "src"]);
    assert!(r.stdout.contains("[suppress.unmatched]"), "{}", r.stdout);
    assert!(r.stdout.contains("[debug.var-dump]"), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 0 finding(s)"), "{}", r.stdout);
}

/// ADR-0050 §6 order: policy runs before inline ignores, so an ignore inside a
/// disabled scope matches nothing and says so.
#[test]
fn an_inline_ignore_made_redundant_by_policy_is_unmatched() {
    let dir = workdir("redundant-ignore");
    write(
        &dir,
        "tests/a.php",
        "<?php\nfunction width(int $w): int { return $w; }\nwidth(\"abc\"); // @steins-ignore type.argument-mismatch\n",
    );
    write(&dir, "steins.toml", "[[policy]]\ndisable = [\"type.*\"]\nin = \"tests/**\"\n");
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "tests"]);
    assert!(r.stdout.contains("[suppress.unmatched]"), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}", r.stdout);
    assert!(!r.stdout.contains("suppressed by inline ignores"), "{}", r.stdout);
}

/// ADR-0050 §6: a policy disable leaves the baseline entries of its scope
/// stale, and `--set-baseline` does not capture what policy removed.
#[test]
fn the_baseline_never_sees_what_policy_removed() {
    let dir = project("baseline", "");
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--set-baseline", "src", "tests"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    write(&dir, "steins.toml", TESTS_SET);
    let r = run_in(&dir, CHECK);
    assert!(r.stdout.contains("1 findings in baseline"), "{}", r.stdout);
    assert!(r.stdout.contains("1 baseline entries no longer match"), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}", r.stdout);

    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--set-baseline", "src", "tests"]);
    assert!(r.stderr.contains("wrote 1 baseline entries"), "{}", r.stderr);
    assert!(r.stderr.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}", r.stderr);
}

/// A dump belongs to the debug lane, which no policy reaches (ADR-0053 §4):
/// `--fix` removes one inside a `debug.*` scope all the same.
#[test]
fn fix_still_removes_a_dump_inside_a_policy_scope() {
    let dir = workdir("fix");
    write(&dir, "tests/a.php", "<?php\n$x = 5;\n\\PHPStan\\dumpType($x);\n");
    write(&dir, "steins.toml", "[[policy]]\ndisable = [\"debug.*\"]\nin = \"tests/**\"\n");
    let r = run_in(&dir, &["check", "--no-php", "--no-cache", "--fix", "tests"]);
    assert!(r.stdout.contains("fixed[debug.type]"), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 0 finding(s)"), "{}", r.stdout);
    let after = std::fs::read_to_string(dir.join("tests/a.php")).expect("read");
    assert_eq!(after, "<?php\n$x = 5;\n");
}

/// `--fix` applies the fixes of displayed findings only: the locale-read fix of
/// an envelope finding a policy removed is not written.
#[test]
fn fix_leaves_a_finding_policy_removed_alone() {
    const SRC: &str = "<?php\n#[\\Steins\\Pure]\nfunction fmt(float $x): string {\n    return sprintf('%.2f', $x);\n}\n";
    let dir = workdir("fix-removed");
    write(&dir, "tests/a.php", SRC);
    write(&dir, "steins.toml", "[[policy]]\ndisable = [\"effect.*\"]\nin = \"tests/**\"\n");
    let r = run_in(
        &dir,
        &["check", "--no-php", "--no-cache", "--profile", "contracts", "--fix", "tests"],
    );
    assert_eq!(r.code, 0, "{}\n{}", r.stdout, r.stderr);
    assert!(!r.stdout.contains("fixed["), "{}", r.stdout);
    assert!(r.stdout.contains("[[policy]] #1 suppressed 1 finding(s)"), "{}", r.stdout);
    assert_eq!(std::fs::read_to_string(dir.join("tests/a.php")).expect("read"), SRC);
}

/// `annotate` runs no suppression channel, so policy leaves its margin alone.
#[test]
fn annotate_ignores_policy() {
    let dir = project("annotate", TESTS_SET);
    let r = run_in(&dir, &["annotate", "--no-php", "tests/ATest.php"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stdout.contains("type.argument-mismatch"), "{}", r.stdout);
}

/// The cache holds findings before any channel ran: editing the policy changes
/// what a warm run shows, with no stale scope served.
#[test]
fn a_warm_run_applies_the_policy_as_it_is_now() {
    let dir = project("warm", "");
    let args = ["check", "--no-php", "src", "tests"];
    let cold = run_in(&dir, &args);
    assert_eq!(finding_lines(&cold.stdout).len(), 2, "{}", cold.stdout);
    write(&dir, "steins.toml", TESTS_SET);
    let warm = run_in(&dir, &args);
    assert_eq!(finding_lines(&warm.stdout).len(), 1, "{}", warm.stdout);
    let uncached = run_in(&dir, CHECK);
    assert_eq!(warm.stdout, uncached.stdout, "warm equals cold");
    std::fs::remove_file(dir.join("steins.toml")).expect("remove config");
    let back = run_in(&dir, &args);
    assert_eq!(back.stdout, cold.stdout);
}
