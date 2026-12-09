//! End-to-end CLI tests for `steins transform` (ADR-0020/0034) — every
//! docblock-writing transform (`loop-to-array-map` has its own file). Dry-run
//! prints a diff + refusal report and never writes; `--apply` writes only after
//! the dual-verification post-check passes, on the default display surface (issue #115).

use std::path::PathBuf;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_steins")
}

/// Spawns with `GITHUB_ACTIONS` scrubbed so `check`'s CI auto-detection
/// (ADR-0054 §6) doesn't emit workflow commands where a test expects text.
fn steins_cmd() -> Command {
    let mut cmd = Command::new(bin());
    cmd.env_remove("GITHUB_ACTIONS");
    cmd
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str]) -> Run {
    let out = steins_cmd().args(args).output().expect("run steins");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// A throwaway project directory under the OS temp dir, cleaned on drop.
struct TempProject {
    dir: PathBuf,
}

impl TempProject {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "steins-transform-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let p = self.dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, contents).unwrap();
        p
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap()
    }
    fn path(&self) -> &str {
        self.dir.to_str().unwrap()
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn dry_run_prints_diff_and_does_not_write() {
    let proj = TempProject::new("dryrun");
    let lib_before = "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n";
    proj.write("lib.php", lib_before);
    proj.write("main.php", "<?php\nf(1);\nf(2);\n");

    let r = run(&["transform", "phpdoc-to-native", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("+function f(int $x)"), "diff missing native hint:\n{}", r.stdout);
    assert!(r.stdout.contains("1 enumerated: 1 promoted"), "oracle line:\n{}", r.stdout);
    assert!(r.stdout.contains("Post-check OK"), "postcheck:\n{}", r.stdout);
    // The file on disk is unchanged by a dry run.
    assert_eq!(proj.read("lib.php"), lib_before);
}

#[test]
fn apply_writes_the_promotion() {
    let proj = TempProject::new("apply");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\nf(1);\n");

    let r = run(&["transform", "phpdoc-to-native", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let after = proj.read("lib.php");
    assert!(after.contains("function f(int $x)"), "not promoted on disk:\n{after}");
    assert!(!after.contains("@param"), "tag not removed:\n{after}");
}

#[test]
fn refusal_is_reported_and_nothing_written() {
    let proj = TempProject::new("refuse");
    let before = "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n";
    proj.write("lib.php", before);
    // A wrong literal at a call site → argument-not-proven refusal.
    proj.write("main.php", "<?php\nf(\"nope\");\n");

    let r = run(&["transform", "phpdoc-to-native", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "a refusal is not a failure; stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("argument-not-proven"), "refusal reason:\n{}", r.stdout);
    assert!(r.stdout.contains("0 promoted, 1 refused"), "oracle:\n{}", r.stdout);
    // Refused → the file is untouched.
    assert_eq!(proj.read("lib.php"), before);
}

#[test]
fn json_format_emits_report_and_postcheck() {
    let proj = TempProject::new("json");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\nf(1);\n");

    let r = run(&["transform", "phpdoc-to-native", "--format", "json", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["report"]["oracle"]["enumerated"], 1);
    assert_eq!(v["report"]["oracle"]["transformed"], 1);
    assert_eq!(v["postcheck"]["ok"], true);
    assert_eq!(v["applied"], false);
    // The EditPlan is present and serialized.
    assert!(v["report"]["plan"]["edits"].as_array().unwrap().len() >= 2);
}

#[test]
fn missing_transform_name_is_usage_error() {
    let r = run(&["transform"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("transform requires a name"), "stderr:\n{}", r.stderr);
}

#[test]
fn unknown_transform_name_is_usage_error() {
    let r = run(&["transform", "bogus-transform", "."]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("unknown transform"), "stderr:\n{}", r.stderr);
}

// phpdoc-honesty (Transform #2)

#[test]
fn honesty_dry_run_prints_diff_and_does_not_write() {
    let proj = TempProject::new("honesty-dryrun");
    // `@param int $id` but callers pass an int and numeric strings — a lie.
    let lib_before = "<?php\n/** @param int $id */\nfunction f($id) { return $id; }\n";
    proj.write("lib.php", lib_before);
    proj.write("main.php", "<?php\nf(1);\nf(\"12\");\nf(\"34\");\n");

    let r = run(&["transform", "phpdoc-honesty", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(
        r.stdout.contains("+/** @param int|numeric-string $id */"),
        "diff missing widened tag:\n{}",
        r.stdout
    );
    assert!(r.stdout.contains("1 enumerated: 1 rewritten"), "oracle line:\n{}", r.stdout);
    assert!(r.stdout.contains("Post-check OK"), "postcheck:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), lib_before);
}

#[test]
fn honesty_apply_writes_the_widened_tag() {
    let proj = TempProject::new("honesty-apply");
    proj.write("lib.php", "<?php\n/** @param int $id */\nfunction f($id) { return $id; }\n");
    proj.write("main.php", "<?php\nf(1);\nf(\"12\");\nf(\"34\");\n");

    let r = run(&["transform", "phpdoc-honesty", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let after = proj.read("lib.php");
    assert!(after.contains("@param int|numeric-string $id"), "not widened on disk:\n{after}");
}

#[test]
fn honesty_refusal_is_reported_and_nothing_written() {
    let proj = TempProject::new("honesty-refuse");
    // A lying tag (array arg violates int) with no faithful scalar spelling.
    let before = "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n";
    proj.write("lib.php", before);
    proj.write("main.php", "<?php\nf([1, 2]);\n");

    let r = run(&["transform", "phpdoc-honesty", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "a refusal is not a failure; stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("type-not-renderable"), "refusal reason:\n{}", r.stdout);
    assert!(r.stdout.contains("0 rewritten, 1 refused"), "oracle:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), before);
}

#[test]
fn honesty_json_format_emits_report_and_postcheck() {
    let proj = TempProject::new("honesty-json");
    proj.write("lib.php", "<?php\n/** @param int $id */\nfunction f($id) { return $id; }\n");
    proj.write("main.php", "<?php\nf(1);\nf(\"12\");\nf(\"34\");\n");

    let r = run(&["transform", "phpdoc-honesty", "--format", "json", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["report"]["oracle"]["enumerated"], 1);
    assert_eq!(v["report"]["oracle"]["transformed"], 1);
    assert_eq!(v["postcheck"]["ok"], true);
    assert_eq!(v["applied"], false);
    assert_eq!(v["report"]["plan"]["edits"].as_array().unwrap().len(), 1);
}

// ADR-0046 §2: dynamic-code obstacles + the vouching valve

/// `eval` in a project file raises `eval-present` (once) and blocks every promotion.
#[test]
fn eval_obstacle_fires_and_blocks_promotion() {
    let proj = TempProject::new("eval-obstacle");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction foo($x) { return $x; }\n");
    proj.write("main.php", "<?php\nfoo(1);\n");
    proj.write("evil.php", "<?php\neval('foo(42)');\n");

    let r = run(&["transform", "phpdoc-to-native", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("Dynamic-code obstacles"), "obstacle block missing:\n{}", r.stdout);
    assert!(r.stdout.contains("eval-present"), "reason missing:\n{}", r.stdout);
    assert!(r.stdout.contains("0 promoted"), "promotion must be blocked:\n{}", r.stdout);
    // Untouched: dry run, and nothing promotable anyway.
    assert!(proj.read("lib.php").contains("@param"));
}

/// A dynamic `require $x` raises `dynamic-include-present`.
#[test]
fn dynamic_include_obstacle_fires() {
    let proj = TempProject::new("dyn-include");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\n$p = $_GET['p'];\nrequire $p;\nf(1);\n");

    let r = run(&["transform", "phpdoc-to-native", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("dynamic-include-present"), "reason missing:\n{}", r.stdout);
    assert!(r.stdout.contains("0 promoted"), "{}", r.stdout);
}

/// Vouching valve: a vouched eval site doesn't raise its obstacle; promotion
/// proceeds, with a downgrade note.
#[test]
fn vouched_eval_proceeds_with_downgrade_note() {
    let proj = TempProject::new("vouch-text");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\nf(1);\n");
    proj.write("evil.php", "<?php\neval('legacy_boot();');\n"); // eval on line 2
    let cfg = proj.write("steins.toml", "[transform.vouch]\nsites = [\"evil.php:2\"]\n");

    let r = run(&[
        "transform",
        "phpdoc-to-native",
        "--config",
        cfg.to_str().unwrap(),
        proj.path(),
    ]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("1 promoted"), "vouched run must promote:\n{}", r.stdout);
    assert!(r.stdout.contains("DOWNGRADE"), "downgrade note missing:\n{}", r.stdout);
    assert!(r.stdout.contains("1 user-vouched dynamic-code exemption"), "{}", r.stdout);
}

/// Obstacle + downgrade note both appear in JSON (ADR-0046 §2: must be machine-visible).
#[test]
fn json_carries_obstacles_and_downgrade_note() {
    let proj = TempProject::new("vouch-json");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\nf(1);\n");
    proj.write("evil.php", "<?php\neval('legacy_boot();');\n");

    // Without a vouch: the obstacle is present in JSON and blocks.
    let r = run(&["transform", "phpdoc-to-native", "--format", "json", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["report"]["obstacles"][0]["reason"], "eval-present");
    assert_eq!(v["report"]["oracle"]["transformed"], 0);
    assert!(v["downgrade_note"].is_null());

    // With a vouch: obstacle clears, downgrade note appears, promotion proceeds.
    let cfg = proj.write("steins.toml", "[transform.vouch]\nsites = [\"evil.php:2\"]\n");
    let r2 = run(&[
        "transform",
        "phpdoc-to-native",
        "--format",
        "json",
        "--config",
        cfg.to_str().unwrap(),
        proj.path(),
    ]);
    assert_eq!(r2.code, 0, "stderr:\n{}", r2.stderr);
    let v2: serde_json::Value = serde_json::from_str(&r2.stdout).expect("valid json");
    assert_eq!(v2["report"]["oracle"]["transformed"], 1);
    assert_eq!(v2["report"]["vouched_exemptions"].as_array().unwrap().len(), 1);
    assert!(
        v2["downgrade_note"].as_str().unwrap().contains("conditional on 1"),
        "downgrade note:\n{}",
        r2.stdout
    );
}

/// A literal include resolving inside the analyzed universe is benign — no obstacle.
#[test]
fn in_universe_include_does_not_obstruct() {
    let proj = TempProject::new("in-universe");
    proj.write("lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("main.php", "<?php\nrequire __DIR__ . '/lib.php';\nf(1);\n");

    let r = run(&["transform", "phpdoc-to-native", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(!r.stdout.contains("Dynamic-code obstacles"), "should be benign:\n{}", r.stdout);
    assert!(r.stdout.contains("1 promoted"), "{}", r.stdout);
}

// `[transform.partitions]` parsing (ADR-0047)

/// A well-formed `[transform.partitions]` section parses and threads through
/// to the planner without changing the result (ADR-0047 §6/§7: observers + sets).
#[test]
fn partitions_config_parses_and_changes_nothing() {
    let proj = TempProject::new("partitions-ok");
    proj.write("svc-a.example/lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    proj.write("svc-a.example/main.php", "<?php\nf(1);\n");
    let cfg = proj.write(
        "steins.toml",
        "[transform.partitions]\n\
         observers = [\"tests/**\"]\n\n\
         [transform.partitions.sets]\n\
         svc-a = [\"svc-a.example/**\"]\n\
         batch = [\"batch/**\"]\n",
    );

    let with_cfg = run(&[
        "transform",
        "phpdoc-to-native",
        "--config",
        cfg.to_str().unwrap(),
        proj.dir.join("svc-a.example").to_str().unwrap(),
    ]);
    assert_eq!(with_cfg.code, 0, "stderr:\n{}", with_cfg.stderr);
    assert!(with_cfg.stdout.contains("1 promoted"), "should still promote:\n{}", with_cfg.stdout);
    assert!(!with_cfg.stderr.contains("partitions"), "no error expected:\n{}", with_cfg.stderr);

    // No partition config: --config points at a file lacking [transform.partitions].
    let plain = proj.write("plain.toml", "[transform.vouch]\nsites = []\n");
    let without = run(&[
        "transform",
        "phpdoc-to-native",
        "--config",
        plain.to_str().unwrap(),
        proj.dir.join("svc-a.example").to_str().unwrap(),
    ]);
    assert_eq!(without.code, 0, "stderr:\n{}", without.stderr);
    assert_eq!(with_cfg.stdout, without.stdout, "partition config must not change output");
}

/// Overlapping partition path-sets are a hard config error (ADR-0047 §7): exits
/// 2 naming the conflict, rather than proceeding on an ambiguous assignment.
#[test]
fn overlapping_partitions_are_a_config_error() {
    let proj = TempProject::new("partitions-overlap");
    proj.write("svc-a.example/lib.php", "<?php\n/** @param int $x */\nfunction f($x) { return $x; }\n");
    let cfg = proj.write(
        "steins.toml",
        "[transform.partitions.sets]\n\
         outer = [\"svc-a.example/**\"]\n\
         inner = [\"svc-a.example/sub/**\"]\n",
    );

    let r = run(&[
        "transform",
        "phpdoc-to-native",
        "--config",
        cfg.to_str().unwrap(),
        proj.path(),
    ]);
    assert_eq!(r.code, 2, "overlap must exit 2; stdout:\n{}\nstderr:\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("overlap"), "error should name the overlap:\n{}", r.stderr);
    assert!(
        r.stderr.contains("[transform.partitions]"),
        "error should name the config section:\n{}",
        r.stderr
    );
}

// throws-envelope (Transform #3, issue #115)

#[test]
fn throws_envelope_dry_run_prints_diff_and_does_not_write() {
    let proj = TempProject::new("envelope-dryrun");
    let lib_before = "<?php\nfunction f(): void { throw new \\RuntimeException(\"boom\"); }\n";
    proj.write("lib.php", lib_before);

    let r = run(&["transform", "throws-envelope", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(
        r.stdout.contains("+ * @throws \\RuntimeException"),
        "diff missing seeded tag:\n{}",
        r.stdout
    );
    assert!(r.stdout.contains("1 enumerated: 1 seeded, 0 refused"), "oracle line:\n{}", r.stdout);
    assert!(r.stdout.contains("Post-check OK"), "postcheck:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), lib_before);
}

#[test]
fn throws_envelope_apply_writes_and_a_second_run_is_a_noop() {
    let proj = TempProject::new("envelope-idempotent");
    proj.write("lib.php", "<?php\nfunction f(): void { throw new \\RuntimeException(\"boom\"); }\n");

    let first = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(first.code, 0, "stderr:\n{}", first.stderr);
    let seeded = proj.read("lib.php");
    assert!(seeded.contains(" * @throws \\RuntimeException"), "not seeded on disk:\n{seeded}");

    // Idempotence (issue #115): the second run refuses `already-declared`, never a rewrite.
    let second = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(second.code, 0, "stderr:\n{}", second.stderr);
    assert!(
        second.stdout.contains("1 enumerated: 0 seeded, 1 refused"),
        "oracle line:\n{}",
        second.stdout
    );
    assert!(second.stdout.contains("already-declared"), "refusal reason:\n{}", second.stdout);
    assert_eq!(proj.read("lib.php"), seeded, "second run must not touch the file");
}

#[test]
fn throws_envelope_maybe_escape_refuses_and_writes_nothing() {
    let proj = TempProject::new("envelope-maybe");
    // MyExc's ancestry leaves known territory; the catch MIGHT absorb it — a Maybe
    // escape never becomes declared (ADR-0037/0040).
    let before = "<?php\nclass MyExc extends \\Vendor\\Base {}\nfunction f(): void { try { throw new MyExc(); } catch (\\Vendor\\Other $e) {} }\n";
    proj.write("lib.php", before);

    let r = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "a refusal is not a failure; stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("escape-not-proven"), "refusal reason:\n{}", r.stdout);
    assert!(r.stdout.contains("0 seeded, 1 refused"), "oracle:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), before);
}

/// Adoption arc: a partial envelope + proven direct escape fails `check
/// --profile throws-direct`; one seed later, the same check is clean.
#[test]
fn throws_envelope_seeding_clears_throws_direct() {
    let proj = TempProject::new("envelope-adoption");
    proj.write(
        "lib.php",
        "<?php\n/**\n * @throws \\JsonException\n */\nfunction f(bool $b): void {\n    if ($b) { throw new \\JsonException(\"j\"); }\n    throw new \\RuntimeException(\"boom\");\n}\n",
    );

    let before = run(&["check", "--no-php", "--profile", "throws-direct", proj.path()]);
    assert_eq!(before.code, 1, "the direct escape must fail pre-seed:\n{}", before.stdout);
    assert!(before.stdout.contains("throw.undeclared"), "{}", before.stdout);

    let t = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(t.code, 0, "stderr:\n{}", t.stderr);
    assert!(t.stdout.contains("1 seeded"), "oracle:\n{}", t.stdout);
    let after_src = proj.read("lib.php");
    assert!(after_src.contains(" * @throws \\RuntimeException"), "extended:\n{after_src}");
    assert!(after_src.contains(" * @throws \\JsonException"), "existing tag preserved:\n{after_src}");

    let after = run(&["check", "--no-php", "--profile", "throws-direct", proj.path()]);
    assert_eq!(after.code, 0, "seeded envelope must clear throws-direct:\n{}", after.stdout);
    assert!(!after.stdout.contains("throw.undeclared"), "{}", after.stdout);
}

/// Post-check surface pin (issue #115): only this transform is measured on the
/// DEFAULT surface. An override narrowing an inherited envelope surfaces
/// `throw.liskov-widened` under an opt-up profile — debt made visible, not a
/// regression — so post-check still passes; forcing half lives in
/// `the_broad_surface_would_veto_a_legitimate_throws_seed` (main.rs).
#[test]
fn throws_envelope_postcheck_runs_on_the_default_surface() {
    let proj = TempProject::new("envelope-surface-pin");
    proj.write(
        "lib.php",
        "<?php\nclass P {\n    /**\n     * @throws \\JsonException\n     */\n    public function m(): void {}\n}\nclass C extends P {\n    public function m(): void { throw new \\RuntimeException(\"x\"); }\n}\n",
    );

    let t = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(
        t.code, 0,
        "post-check must pass on the default surface; stdout:\n{}\nstderr:\n{}",
        t.stdout, t.stderr
    );
    assert!(t.stdout.contains("1 seeded"), "oracle:\n{}", t.stdout);
    assert!(t.stdout.contains("Post-check OK"), "postcheck:\n{}", t.stdout);
    let seeded = proj.read("lib.php");
    assert!(seeded.contains("@throws \\RuntimeException"), "seeded:\n{seeded}");

    // The interaction is real: the seeded envelope surfaces the Liskov widening
    // under the contract layer — exactly what the default-surface post-check must not veto.
    let contracts = run(&["check", "--no-php", "--profile", "contracts", proj.path()]);
    assert_eq!(contracts.code, 1, "the widened override must fail contracts:\n{}", contracts.stdout);
    assert!(contracts.stdout.contains("throw.liskov-widened"), "{}", contracts.stdout);
}

#[test]
fn throws_envelope_json_format_emits_report_and_postcheck() {
    let proj = TempProject::new("envelope-json");
    proj.write("lib.php", "<?php\nfunction f(): void { throw new \\RuntimeException(\"boom\"); }\n");

    let r = run(&["transform", "throws-envelope", "--format", "json", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["report"]["oracle"]["enumerated"], 1);
    assert_eq!(v["report"]["oracle"]["transformed"], 1);
    assert_eq!(v["postcheck"]["ok"], true);
    assert_eq!(v["applied"], false);
    assert_eq!(v["report"]["plan"]["edits"].as_array().unwrap().len(), 1);
}

// effects-envelope (Transform #5, issue #303 / ADR-0082 §7)

#[test]
fn effects_envelope_dry_run_prints_diff_and_does_not_write() {
    let proj = TempProject::new("effects-dryrun");
    let lib_before = "<?php\nfunction f(): void { file_put_contents(\"/x\", \"y\"); }\n";
    proj.write("lib.php", lib_before);

    let r = run(&["transform", "effects-envelope", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(
        r.stdout.contains("+ * @phpstan-impure io.files.write"),
        "diff missing the written envelope:\n{}",
        r.stdout
    );
    assert!(r.stdout.contains("1 enumerated: 1 seeded, 0 refused"), "oracle line:\n{}", r.stdout);
    assert!(r.stdout.contains("Post-check OK"), "postcheck:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), lib_before, "a dry run writes nothing");
}

#[test]
fn effects_envelope_apply_writes_and_a_second_run_is_a_noop() {
    let proj = TempProject::new("effects-idempotent");
    proj.write("lib.php", "<?php\nfunction f(): void { file_put_contents(\"/x\", \"y\"); }\n");

    let first = run(&["transform", "effects-envelope", "--apply", proj.path()]);
    assert_eq!(first.code, 0, "stderr:\n{}", first.stderr);
    let written = proj.read("lib.php");
    assert!(
        written.contains(" * @phpstan-impure io.files.write"),
        "not written on disk:\n{written}"
    );

    // Idempotence (ADR-0082 §7): the second run refuses `already-declared`, never a rewrite.
    let second = run(&["transform", "effects-envelope", "--apply", proj.path()]);
    assert_eq!(second.code, 0, "stderr:\n{}", second.stderr);
    assert!(
        second.stdout.contains("1 enumerated: 0 seeded, 1 refused"),
        "oracle line:\n{}",
        second.stdout
    );
    assert!(second.stdout.contains("already-declared"), "refusal reason:\n{}", second.stdout);
    assert_eq!(proj.read("lib.php"), written, "the second run must not touch the file");
}

/// The written envelope is a contract the analyzer then *checks*: adopt the
/// effect layer with one command and have the tags be real bounds.
#[test]
fn effects_envelope_writes_a_bound_the_checker_reads_back() {
    let proj = TempProject::new("effects-adoption");
    proj.write(
        "lib.php",
        "<?php\nclass C {\n    public function get(): int { return 1; }\n}\n",
    );

    let r = run(&["transform", "effects-envelope", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let out = proj.read("lib.php");
    assert!(out.contains(" * @phpstan-all-methods-pure"), "class tag written:\n{out}");
    assert!(!out.contains("@phpstan-pure"), "no per-method pure tag is ever written:\n{out}");

    // The emitted claim is true, so the checked project stays clean.
    let check = run(&["check", "--no-php", proj.path()]);
    assert_eq!(check.code, 0, "stdout:\n{}\nstderr:\n{}", check.stdout, check.stderr);
}

#[test]
fn effects_envelope_non_exhaustive_refuses_and_writes_nothing() {
    let proj = TempProject::new("effects-nonexhaustive");
    let before = "<?php\nfunction f(): void { file_put_contents(\"/x\", \"y\"); some_unknown_fn(); }\n";
    proj.write("lib.php", before);

    let r = run(&["transform", "effects-envelope", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "a refusal is not a failure; stderr:\n{}", r.stderr);
    assert!(r.stdout.contains("effects-not-exhaustive"), "refusal reason:\n{}", r.stdout);
    assert!(r.stdout.contains("0 seeded, 1 refused"), "oracle:\n{}", r.stdout);
    assert_eq!(proj.read("lib.php"), before);
}

#[test]
fn effects_envelope_json_format_emits_report_and_postcheck() {
    let proj = TempProject::new("effects-json");
    proj.write("lib.php", "<?php\nfunction f(): void { file_put_contents(\"/x\", \"y\"); }\n");

    let r = run(&["transform", "effects-envelope", "--format", "json", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["report"]["oracle"]["enumerated"], 1);
    assert_eq!(v["report"]["oracle"]["transformed"], 1);
    assert_eq!(v["postcheck"]["ok"], true);
    assert_eq!(v["applied"], false);
    assert_eq!(v["report"]["plan"]["edits"].as_array().unwrap().len(), 1);
}

// The strict floor (ADR-0100): a tag a transform writes is verifiable

/// A project whose bodies are exhaustive in both lanes, annotated by both writers,
/// checks clean of the `maybe-` siblings at `--profile strict`, on the very tags
/// they wrote. That holds because the fixture's bodies are exhaustive: only
/// `effects-envelope` writes solely from an exhaustive summary, and
/// `throws-envelope` also writes on a `…?` body, which the next test pins.
#[test]
fn written_envelopes_leave_no_sibling_finding_at_strict() {
    let proj = TempProject::new("floor-written-tags");
    proj.write(
        "lib.php",
        "<?php\n\
         function writes(): void { file_put_contents(\"/x\", \"y\"); }\n\
         function shouts(string $s): void { echo strtoupper($s); }\n\
         function fails(): void { throw new \\RuntimeException(\"boom\"); }\n\
         function calls(): void { writes(); fails(); }\n\
         class Box {\n\
         \x20   public function open(int $d): int { if ($d === 0) { throw new \\LogicException(\"zero\"); } return $d; }\n\
         \x20   public function save(): void { file_put_contents(\"/y\", \"z\"); }\n\
         }\n",
    );

    for transform in ["effects-envelope", "throws-envelope"] {
        let r = run(&["transform", transform, "--apply", proj.path()]);
        assert_eq!(r.code, 0, "{transform} stderr:\n{}", r.stderr);
    }
    let written = proj.read("lib.php");
    assert!(
        written.contains("@phpstan-impure io.files.write"),
        "no effect tag written:\n{written}"
    );
    assert!(written.contains("@throws"), "no throws tag written:\n{written}");

    let args = ["check", "--profile", "strict", "--no-cache", "--no-php", "--format", "json"];
    let r = run(&[args.as_slice(), &[proj.path()]].concat());
    assert!(
        !r.stdout.contains("effect.maybe-envelope-exceeded")
            && !r.stdout.contains("throw.maybe-undeclared"),
        "a written tag drew a sibling finding:\n{}",
        r.stdout
    );
}

/// The other half, pinned rather than hidden (ADR-0100 §5): `throws-envelope` seeds
/// the escapes it **proved**, whether or not the body's throw set is exhaustive, so
/// the `@throws` it writes on a `…?` body is an envelope nothing verified, and the
/// strict floor says so. `effects-envelope` writes only where its lane is
/// exhaustive, which is why the test above holds for it unconditionally.
#[test]
fn a_written_throws_tag_on_a_gapped_body_is_named_at_strict() {
    let proj = TempProject::new("floor-written-throws-gapped");
    proj.write(
        "lib.php",
        "<?php\nfunction g(callable $c): void { $c(); throw new \\RuntimeException(\"x\"); }\n",
    );

    let r = run(&["transform", "throws-envelope", "--apply", proj.path()]);
    assert_eq!(r.code, 0, "stderr:\n{}", r.stderr);
    assert!(proj.read("lib.php").contains("@throws \\RuntimeException"), "no tag written");

    let args = ["check", "--profile", "strict", "--no-cache", "--no-php", "--format", "json"];
    let r = run(&[args.as_slice(), &[proj.path()]].concat());
    assert_eq!(r.stdout.matches("throw.maybe-undeclared").count(), 1, "{}", r.stdout);
    assert!(r.stdout.contains("dynamic-callee"), "{}", r.stdout);
}
