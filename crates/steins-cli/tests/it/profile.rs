//! End-to-end tests for the profile engine (ADR-0050): the proof-only default
//! surface, the named opt-up profiles (`contracts`, `throws-direct`), the
//! `origin` facet selector, exit levels (`fail`/`warn`), config errors, and
//! baseline capture-surface awareness.
//!
//! Each test runs in a private temp dir (its own CWD) so the auto-loaded
//! `steins.toml`/`.steins-baseline.jsonl` are isolated; `--no-php` for determinism.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_steins")
}

/// Every test scrubs `GITHUB_ACTIONS`: `check`'s format auto-detection
/// (ADR-0054 §6) reads it and would else emit workflow commands instead of text.
fn steins_cmd() -> Command {
    let mut cmd = Command::new(bin());
    cmd.env_remove("GITHUB_ACTIONS");
    cmd
}

fn workdir(tag: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("steins-profile-{}-{tag}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create workdir");
    dir
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_in(dir: &Path, args: &[&str]) -> Run {
    let out = steins_cmd().args(args).current_dir(dir).output().expect("run steins");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn write(dir: &Path, name: &str, contents: &str) {
    std::fs::write(dir.join(name), contents).expect("write fixture");
}

/// A fixture with **one proof** finding (`width("abc")` — type.argument-mismatch)
/// and **two contract** findings on `f()`: a DIRECT undeclared throw (RangeException
/// in its own body) and a PROPAGATED one (RuntimeException up the call to `g()`).
const MIXED: &str = "<?php\n\
    function width(int $w): int { return $w; }\n\
    width(\"abc\");\n\
    function g(): void { throw new \\RuntimeException(); }\n\
    /** @throws \\JsonException */\n\
    function f(): void { g(); throw new \\RangeException(); }\n";

/// A fixture with only a single DIRECT undeclared throw and no proof finding.
const THROW_ONLY: &str =
    "<?php\n/** @throws \\JsonException */\nfunction f(): void { throw new \\RuntimeException(); }\n";

// Default = proof only

#[test]
fn default_surface_is_proof_plus_mechanics_only() {
    let dir = workdir("default");
    write(&dir, "a.php", MIXED);
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 1, "the proof finding fails; stdout:\n{}", r.stdout);
    assert!(r.stdout.contains("type.argument-mismatch"), "proof shown, got:\n{}", r.stdout);
    assert!(
        !r.stdout.contains("throw.undeclared"),
        "contract layer must be OFF by default, got:\n{}",
        r.stdout
    );
}

#[test]
fn contracts_profile_opts_up_the_whole_contract_layer() {
    let dir = workdir("contracts");
    write(&dir, "a.php", MIXED);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert_eq!(r.code, 1);
    assert!(r.stdout.contains("type.argument-mismatch"), "proof still on");
    let n = r.stdout.matches("throw.undeclared").count();
    assert_eq!(n, 2, "both direct and propagated throws shown, got:\n{}", r.stdout);
    assert!(r.stdout.contains("RangeException can escape"));
    assert!(r.stdout.contains("RuntimeException can escape"));
}

#[test]
fn throws_direct_profile_selects_the_origin_facet() {
    let dir = workdir("throws-direct");
    write(&dir, "a.php", MIXED);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "throws-direct", "a.php"]);
    assert_eq!(r.code, 1);
    assert!(r.stdout.contains("type.argument-mismatch"), "proof still on");
    let n = r.stdout.matches("throw.undeclared").count();
    assert_eq!(n, 1, "only the direct throw shown, got:\n{}", r.stdout);
    assert!(r.stdout.contains("RangeException can escape"), "direct throw shown");
    assert!(!r.stdout.contains("RuntimeException can escape"), "propagated throw hidden");
}

/// ADR-0046 amendment (owner ruling 2026-09-26): `eval` and an inclusion are
/// proven effects, judged against a `@pure` envelope on the same surface as
/// `echo` — the contract layer, so the default surface stays silent.
#[test]
fn eval_and_include_exceed_a_pure_envelope_under_contracts() {
    let dir = workdir("dynamic-code");
    write(
        &dir,
        "a.php",
        "<?php\n/** @pure */\nfunction nondet(string $s): mixed { return eval($s); }\n\
         /** @pure */\nfunction inc(string $f): mixed { return include $f; }\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 0, "the default surface has no contract layer, got:\n{}", r.stdout);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert_eq!(r.code, 1, "got:\n{}", r.stdout);
    assert!(
        r.stdout.contains(
            "a.php:3:44: error[effect.envelope-exceeded]: eval has effect eval, but nondet() is declared @phpstan-pure"
        ),
        "got:\n{}",
        r.stdout
    );
    assert!(
        r.stdout.contains("include has effect io.files.read, but inc() is declared @phpstan-pure"),
        "got:\n{}",
        r.stdout
    );
}

// Config selection

#[test]
fn config_selects_profile_and_flag_beats_config() {
    let dir = workdir("precedence");
    write(&dir, "a.php", MIXED);
    write(&dir, "steins.toml", "[check]\nprofile = \"contracts\"\n");

    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(r.stdout.contains("throw.undeclared"), "config profile applied, got:\n{}", r.stdout);

    let r = run_in(&dir, &["check", "--no-php", "--profile", "default", "a.php"]);
    assert!(!r.stdout.contains("throw.undeclared"), "flag beats config, got:\n{}", r.stdout);
}

#[test]
fn unknown_profile_is_a_config_error() {
    let dir = workdir("unknown");
    write(&dir, "a.php", THROW_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "nope", "a.php"]);
    assert_eq!(r.code, 2, "unknown profile → exit 2");
    assert!(r.stderr.contains("unknown profile `nope`"), "got:\n{}", r.stderr);
}

#[test]
fn reserved_profile_name_is_a_config_error() {
    let dir = workdir("reserved");
    write(&dir, "a.php", THROW_ONLY);
    let name = "boundary";
    let r = run_in(&dir, &["check", "--no-php", "--profile", name, "a.php"]);
    assert_eq!(r.code, 2, "reserved `{name}` → exit 2");
    assert!(r.stderr.contains("reserved name"), "got:\n{}", r.stderr);
}

#[test]
fn user_profile_facet_token_is_rejected() {
    // Deferred-with-design (§4/§11): user profiles reject facet selectors.
    let dir = workdir("facet-token");
    write(&dir, "a.php", THROW_ONLY);
    write(
        &dir,
        "steins.toml",
        "[check]\nprofile = \"p\"\n\n[profile.p]\nextends = \"default\"\nenable = [\"throw.undeclared@direct\"]\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 2, "facet token → config error");
    assert!(r.stderr.contains("throw.undeclared@direct"), "got:\n{}", r.stderr);
}

// [runtime] config errors

#[test]
fn unknown_runtime_key_is_a_hard_config_error() {
    // ADR-0050 §7 / ADR-0052 §5 N2: `deny_unknown_fields` makes a misspelled key
    // a HARD error (exit 2), never a silent warn-and-proceed.
    let dir = workdir("runtime-typo");
    write(&dir, "a.php", THROW_ONLY);
    write(&dir, "steins.toml", "[runtime]\nwarning-hadler = \"abort\"\n");
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 2, "unknown [runtime] key → exit 2; stderr:\n{}", r.stderr);
    assert!(r.stderr.contains("parse error"), "names the parse failure, got:\n{}", r.stderr);
}

#[test]
fn abolished_zend_assertions_key_is_a_hard_config_error() {
    // ADR-0052 amendment: `zend-assertions` abolished from `[runtime]` (assert()
    // is now an unconditional throw-guard) — same exit-2 path.
    let dir = workdir("runtime-zend-abolished");
    write(&dir, "a.php", THROW_ONLY);
    write(&dir, "steins.toml", "[runtime]\nzend-assertions = \"enabled\"\n");
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 2, "abolished zend-assertions key → exit 2; stderr:\n{}", r.stderr);
    assert!(r.stderr.contains("parse error"), "names the parse failure, got:\n{}", r.stderr);
}

#[test]
fn valid_runtime_section_proceeds() {
    let dir = workdir("runtime-ok");
    write(&dir, "a.php", THROW_ONLY);
    write(&dir, "steins.toml", "[runtime]\nwarning-handler = \"abort\"\n");
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 0, "valid runtime + throw-only default surface → exit 0; stdout:\n{}", r.stdout);
}

#[test]
fn malformed_toml_is_a_hard_config_error() {
    let dir = workdir("toml-garbage");
    write(&dir, "a.php", THROW_ONLY);
    write(&dir, "steins.toml", "this is not = valid = toml [[[\n");
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 2, "malformed steins.toml → exit 2; stderr:\n{}", r.stderr);
}

// Exit levels

#[test]
fn warn_demotion_reports_without_failing() {
    let dir = workdir("warn");
    write(&dir, "a.php", THROW_ONLY);
    write(
        &dir,
        "steins.toml",
        "[check]\nprofile = \"migration\"\n\n[profile.migration]\nextends = \"contracts\"\nwarn = [\"throw.*\"]\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 0, "warn-only run exits 0; stdout:\n{}", r.stdout);
    assert!(r.stdout.contains("warning[throw.undeclared]"), "warn level printed, got:\n{}", r.stdout);
    assert!(!r.stdout.contains("error[throw.undeclared]"), "not error-level");
}

// JSON output

#[test]
fn json_carries_level_and_origin_facet() {
    let dir = workdir("json");
    write(&dir, "a.php", MIXED);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "--format", "json", "a.php"]);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("valid json");
    assert_eq!(v["profile"], "contracts");
    let arr = v["findings"].as_array().expect("findings array");
    // Every finding carries an additive `level`; only throws carry `origin`.
    for d in arr {
        assert_eq!(d["level"], "fail", "fail by default (§7)");
    }
    let throws: Vec<&serde_json::Value> =
        arr.iter().filter(|d| d["id"] == "throw.undeclared").collect();
    assert_eq!(throws.len(), 2);
    let origins: std::collections::HashSet<&str> =
        throws.iter().filter_map(|d| d["origin"].as_str()).collect();
    assert!(origins.contains("direct"), "direct facet present, got:\n{}", r.stdout);
    assert!(origins.contains("propagated"), "propagated facet present");
    let proof = arr.iter().find(|d| d["id"] == "type.argument-mismatch").expect("proof finding");
    assert!(proof.get("origin").is_none(), "proof finding has no facet key");
}

// Baseline capture surface

#[test]
fn baseline_captured_under_default_drowns_loudly_under_contracts() {
    let dir = workdir("baseline-notice");
    write(&dir, "a.php", MIXED);
    // Capture under the default surface (proof + mechanics only).
    let r = run_in(&dir, &["check", "--no-php", "--set-baseline", "a.php"]);
    assert_eq!(r.code, 0, "set-baseline exits 0");
    // Run under contracts: the throw findings are unbaselined → drowns-loudly.
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert!(
        r.stdout.contains("active profile `contracts`") && r.stdout.contains("did not"),
        "surface-exceeds notice printed, got:\n{}",
        r.stdout
    );
}

#[test]
fn out_of_surface_baseline_entries_are_dormant_not_stale() {
    let dir = workdir("dormant");
    write(&dir, "a.php", MIXED);
    // Capture under contracts: the baseline holds proof + throw entries.
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "--set-baseline", "a.php"]);
    assert_eq!(r.code, 0);
    // Run under default: the throw entries are outside the surface → dormant, NOT
    // stale. The proof entry matches, so there is nothing to report.
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(
        !r.stdout.contains("no longer match"),
        "dormant entries must not be reported stale, got:\n{}",
        r.stdout
    );
    assert_eq!(r.code, 0, "proof finding is baselined; exit 0");
}

// ADR-0053 D4: var_dump lane

/// A fixture whose ONLY finding is a default-on `var_dump` dump.
const VAR_DUMP_ONLY: &str = "<?php\n$x = 5;\nvar_dump($x);\n";

#[test]
fn var_dump_dumps_by_default_and_is_exit_neutral() {
    // ADR-0053 §3/§4: `var_dump` is default-ON at warn in every profile, so this
    // run stays exit-neutral forever — warn, never a lint red.
    let dir = workdir("vardump");
    write(&dir, "a.php", VAR_DUMP_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(r.stdout.contains("warning[debug.var-dump]"), "var_dump dumps by default:\n{}", r.stdout);
    // Value-precise, not collapsed: `$x = 5` renders as the constant `5`, not
    // base `int` (ADR-0053 §9's collapse reversed, matching PHPStan's constant types).
    assert!(r.stdout.contains("dumped type: 5"), "renders the fact value-precisely:\n{}", r.stdout);
    assert_eq!(r.code, 0, "a var_dump-only run is exit-neutral; stdout:\n{}", r.stdout);
}

#[test]
fn var_dump_json_carries_debug_layer_and_warn_level() {
    let dir = workdir("vardump-json");
    write(&dir, "a.php", VAR_DUMP_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "--format", "json", "a.php"]);
    assert!(r.stdout.contains("\"id\": \"debug.var-dump\""), "{}", r.stdout);
    assert!(r.stdout.contains("\"layer\": \"debug\""), "{}", r.stdout);
    assert!(r.stdout.contains("\"level\": \"warn\""), "{}", r.stdout);
    assert_eq!(r.code, 0);
}

// ADR-0074: trace-annotation lane

/// A fixture whose ONLY finding is a `@psalm-trace` annotation report (#94) —
/// the annotation above the assignment reports the type it leaves behind (ADR-0074 §5).
const TRACE_ANNOTATION_ONLY: &str = "<?php\n/** @psalm-trace $x */\n$x = 5;\n";

#[test]
fn trace_annotation_warns_by_default_and_is_exit_neutral() {
    // ADR-0074 §8: `debug.trace` is born and fixed at warn — a runtime-inert,
    // committable docblock, so the fail-forcing "explicit pair" argument doesn't apply.
    let dir = workdir("trace-annotation");
    write(&dir, "a.php", TRACE_ANNOTATION_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(r.stdout.contains("warning[debug.trace]"), "trace reports at warn:\n{}", r.stdout);
    assert!(r.stdout.contains("traced type of $x: 5"), "the answer rides the message:\n{}", r.stdout);
    assert_eq!(r.code, 0, "a trace-only run is exit-neutral; stdout:\n{}", r.stdout);
}

#[test]
fn var_dump_is_profile_disableable() {
    // ADR-0053 §4: a profile can `disable = ["debug.var-dump"]` for legacy sites.
    let dir = workdir("vardump-off");
    write(&dir, "a.php", VAR_DUMP_ONLY);
    write(
        &dir,
        "steins.toml",
        "[profile.quiet]\nextends = \"default\"\ndisable = [\"debug.var-dump\"]\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--profile", "quiet", "a.php"]);
    assert!(!r.stdout.contains("debug.var-dump"), "disabled var_dump must not display:\n{}", r.stdout);
    assert_eq!(r.code, 0);
}

#[test]
fn an_inline_ignore_never_suppresses_a_dump() {
    // ADR-0053 §4: the debug lane is exempt from all three suppression channels;
    // `@steins-ignore debug.var-dump` does NOT mute it but earns `suppress.unmatched`.
    let dir = workdir("vardump-ignore");
    write(&dir, "a.php", "<?php\n$x = 5;\nvar_dump($x); // @steins-ignore debug.var-dump\n");
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(r.stdout.contains("debug.var-dump"), "the dump is NOT suppressed:\n{}", r.stdout);
    assert!(
        r.stdout.contains("suppress.unmatched"),
        "an ignore naming a dump earns suppress.unmatched:\n{}",
        r.stdout
    );
    // suppress.unmatched is fail-level mechanics; exit 1 is on it, not the dump.
    assert_eq!(r.code, 1, "the unmatched-ignore mechanics finding fails; stdout:\n{}", r.stdout);
}

// strict (ADR-0062 A-G10 / #51)

/// An unguarded read of a declared-optional key (`offset.maybe-missing`) and
/// one the sealed shape excludes (`offset.undeclared`); no proof/contract
/// finding, so each profile's output is its own rung's contribution.
const STRICT_ONLY: &str = "<?php\n\
    /** @param array{a?: string, b: string} $d */\n\
    function f(array $d): void { $x = $d['a']; $y = $d['zzz']; }\n";

#[test]
fn strict_leg_ids_respect_their_post_triage_floors() {
    // Post-triage floors (2026-07-29 sweep ruling): default shows neither id;
    // contracts shows `offset.undeclared` (promoted, zero corpus findings) but
    // never `offset.maybe-missing` (held at strict, pending assertion-helper discharge).
    let dir = workdir("strict-hidden");
    write(&dir, "a.php", STRICT_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(r.code, 0, "default is clean; stdout:\n{}", r.stdout);
    assert!(!r.stdout.contains("offset.maybe-missing"), "got:\n{}", r.stdout);
    assert!(!r.stdout.contains("offset.undeclared"), "got:\n{}", r.stdout);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert_eq!(r.code, 1, "the promoted id surfaces on contracts; stdout:\n{}", r.stdout);
    assert_eq!(r.stdout.matches("offset.undeclared").count(), 1, "got:\n{}", r.stdout);
    assert!(!r.stdout.contains("offset.maybe-missing"), "still strict-only:\n{}", r.stdout);
}

/// A synthetic stream (no network; the analyzer runs nothing) whose `crypto` block is read for
/// the key PHP 8.6 added (#1221), and `meta` itself for a key no PHP has.
fn crypto_source(read: &str) -> String {
    format!(
        "<?php\n\
         $s = fopen('php://memory', 'r+');\n\
         if ($s === false) {{ exit(1); }}\n\
         $m = stream_get_meta_data($s);\n\
         $c = $m['crypto'] ?? [];\n\
         echo {read};\n"
    )
}

#[test]
fn the_86_crypto_keys_of_stream_meta_data_are_optional_on_every_target() {
    // PHP 8.6 fills `crypto` with `session_reused` and `early_data` (php-src `xp_ssl.c`). Both
    // are declared optional with no version gate, so the contracts profile is silent on every
    // target, and a target below 8.6 keeps the row: a key no PHP has still reports.
    for (tag, target) in [("none", None), ("86", Some(">=8.6")), ("85", Some("8.5.0"))] {
        let dir = workdir(&format!("crypto-{tag}"));
        if let Some(php) = target {
            write(&dir, "composer.json", &format!(r#"{{"require":{{"php":"{php}"}}}}"#));
        }
        write(&dir, "a.php", &crypto_source("$c['session_reused'] ? 'y' : 'n'"));
        let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
        assert_eq!(r.code, 0, "target {tag}: no finding; stdout:\n{}", r.stdout);
        assert!(!r.stdout.contains("offset.undeclared"), "target {tag}: got:\n{}", r.stdout);
        write(&dir, "b.php", &crypto_source("$m['typo']"));
        let r = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "b.php"]);
        assert_eq!(r.stdout.matches("offset.undeclared").count(), 1, "target {tag}: {}", r.stdout);
    }
}

#[test]
fn strict_profile_surfaces_the_offset_strict_leg() {
    let dir = workdir("strict-on");
    write(&dir, "a.php", STRICT_ONLY);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "strict", "a.php"]);
    assert_eq!(r.code, 1, "a surfaced fail-level finding exits 1; stdout:\n{}", r.stdout);
    assert_eq!(r.stdout.matches("offset.maybe-missing").count(), 1, "got:\n{}", r.stdout);
    assert_eq!(r.stdout.matches("offset.undeclared").count(), 1, "got:\n{}", r.stdout);
}

#[test]
fn strict_profile_keeps_everything_contracts_shows() {
    // Cumulative, not a replacement: the contract layer's own ids remain.
    let dir = workdir("strict-cumulative");
    write(&dir, "a.php", MIXED);
    let r = run_in(&dir, &["check", "--no-php", "--profile", "strict", "a.php"]);
    assert_eq!(r.code, 1);
    assert!(r.stdout.contains("type.argument-mismatch"), "proof still on, got:\n{}", r.stdout);
    assert_eq!(r.stdout.matches("throw.undeclared").count(), 2, "got:\n{}", r.stdout);
}

#[test]
fn a_guarded_read_is_clean_at_strict() {
    // The discharge ladder through the real binary: guarded code must be clean
    // by PROOF at the strictest surface, or the leg is unusable (issue #51 §3).
    let dir = workdir("strict-guarded");
    write(
        &dir,
        "a.php",
        "<?php\n\
         /** @param array{a?: string, b?: string} $d */\n\
         function f(array $d): void {\n\
             if (isset($d['a'])) { $x = $d['a']; }\n\
             if (array_key_exists('b', $d)) { $y = $d['b']; }\n\
             assert(isset($d['a']) || isset($d['b']));\n\
             $z = $d['a'] ?? $d['b'];\n\
         }\n",
    );
    let r = run_in(&dir, &["check", "--no-php", "--profile", "strict", "a.php"]);
    assert_eq!(r.code, 0, "guarded + discharged code must be clean at strict:\n{}", r.stdout);
}

#[test]
fn a_strict_baseline_entry_is_dormant_on_a_default_run() {
    // Per-entry capture surface (A-G10): captured-at-strict entries go dormant on
    // a default run (no `suppress.unmatched`), not stale-complained-about.
    let dir = workdir("strict-baseline");
    write(&dir, "a.php", STRICT_ONLY);
    let set = run_in(&dir, &["check", "--no-php", "--profile", "strict", "--set-baseline", "a.php"]);
    assert!(set.stderr.contains("wrote 2 baseline entries"), "stderr:\n{}", set.stderr);

    let written = std::fs::read_to_string(dir.join(".steins-baseline.jsonl")).expect("baseline");
    assert!(written.contains(r#""surface":"strict""#), "entries carry the rung:\n{written}");

    let strict_run = run_in(&dir, &["check", "--no-php", "--profile", "strict", "a.php"]);
    assert_eq!(strict_run.code, 0, "baselined at strict:\n{}", strict_run.stdout);

    let default_run = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert_eq!(default_run.code, 0, "stdout:\n{}", default_run.stdout);
    assert!(
        !default_run.stdout.contains("suppress.unmatched"),
        "a strict-captured entry must never cry unmatched on a default run:\n{}",
        default_run.stdout
    );
}

// ---------------------------------------------------------------------------
// `phpdoc.unknown-vocabulary` on the contract rung, end to end (ADR-0091 §6 /
// issue #479).
//
// The profile engine sits between an id and the user, and **nothing below the
// CLI can observe it**: the library entry returns the finding whatever the
// surface decides, so a library-level test passes while the product prints
// nothing. This id shipped emitting and unreachable for one review round —
// registered at `Floor::Pedantic`, which no rung admits, and not named in the
// one `enable` list that reaches that floor — because this file had no case for
// either. It now sits at `Floor::Contracts` by measurement (§6 made the floor a
// measurement, not a decision), so the surface set below is the ordinary
// contract-family one, and these tests are what keep it honest.
// ---------------------------------------------------------------------------

/// A docblock whose `@param` names a hyphenated spelling that is not vocabulary
/// (ADR-0091 §6). Deliberately the plainest possible fixture: the finding is
/// about the annotation, so nothing else in the file can affect it.
const UNKNOWN_VOCABULARY: &str = "<?php\n\
    /** @param non-empy-string $s */\n\
    function f($s): void {}\n";

/// Every profile at or above the `contracts` rung reports the id, and the bare
/// `default` surface stays silent.
///
/// Both halves fail in opposite directions: without the first the id is
/// unreachable through the product, and without the second a contract-layer
/// finding has leaked onto the surface a bare `steins check` runs — which is the
/// one surface that must stay proof-and-mechanics only.
#[test]
fn the_contract_rung_reports_unknown_vocabulary_and_default_stays_silent() {
    let dir = workdir("vocab-surfaces");
    write(&dir, "a.php", UNKNOWN_VOCABULARY);

    for profile in ["contracts", "strict", "pedantic"] {
        let r = run_in(&dir, &["check", "--no-php", "--profile", profile, "a.php"]);
        assert!(
            r.stdout.contains("phpdoc.unknown-vocabulary"),
            "`{profile}` must report the id:\n{}",
            r.stdout
        );
        assert!(r.stdout.contains("non-empy-string"), "`{profile}` stdout:\n{}", r.stdout);
        assert_eq!(r.code, 1, "a reported finding fails the run (`{profile}`):\n{}", r.stdout);
    }

    // The bare default surface, pinned explicitly: `contracts` is an opt-up, so
    // a docblock-premised finding must never reach a plain `steins check`.
    let default_run = run_in(&dir, &["check", "--no-php", "a.php"]);
    assert!(
        !default_run.stdout.contains("phpdoc.unknown-vocabulary"),
        "the default surface must stay silent on a contract-layer id:\n{}",
        default_run.stdout
    );
    assert_eq!(default_run.code, 0, "stdout:\n{}", default_run.stdout);

    // `throws-direct` branches off `default`, so it is silent for the same reason.
    let td = run_in(&dir, &["check", "--no-php", "--profile", "throws-direct", "a.php"]);
    assert!(!td.stdout.contains("phpdoc.unknown-vocabulary"), "stdout:\n{}", td.stdout);
    assert_eq!(td.code, 0, "stdout:\n{}", td.stdout);
}

/// The contracts surface is **identical cold and warm** (ADR-0092 §5).
///
/// The fp-gate's own warm ≡ cold oracle runs over the corpus, where this id
/// measured zero — so a corpus that never fires it cannot show that a replayed
/// generation reproduces it. This is that coverage: run twice with the store on
/// (the default — no `--no-cache`), and the second run must reproduce the first
/// exactly.
#[test]
fn the_contracts_surface_is_identical_cold_and_warm() {
    let dir = workdir("vocab-warm");
    write(&dir, "a.php", UNKNOWN_VOCABULARY);

    let cold = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert!(dir.join(".steins").is_dir(), "the store must exist, or this is cold twice");

    let warm = run_in(&dir, &["check", "--no-php", "--profile", "contracts", "a.php"]);
    assert_eq!(warm.stdout, cold.stdout, "warm run diverged from cold");
    assert_eq!(warm.code, cold.code);
    assert!(warm.stdout.contains("phpdoc.unknown-vocabulary"), "stdout:\n{}", warm.stdout);
}
