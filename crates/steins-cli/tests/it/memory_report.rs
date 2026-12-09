//! Issue #1206: `STEINS_MEMORY_REPORT=1` prints one `steins: memory:` line
//! after each phase line on stderr, and changes nothing else.
//!
//! Every run is `--no-php`: the report is a property of the pipeline, not of
//! the sidecar.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

const PHASES_COLD: [&str; 8] =
    ["discover", "parse", "universe", "purity oracle", "walk", "report", "suppress", "output"];

const FILES: usize = 4;

/// A comment of this many bytes pads each fixture file, so the source text is
/// a size the resident set can be compared with.
const PAD: usize = 250_000;

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

/// A throwaway project directory, removed on drop.
struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A project of [`FILES`] files, one finding each, and the total source bytes.
fn project() -> (Project, usize) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("steins-memory-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("create project");
    std::fs::write(
        dir.join("composer.json"),
        r#"{"name": "fixture/memory", "autoload": {"psr-4": {"App\\": "src/"}}}"#,
    )
    .expect("write manifest");
    let mut bytes = 0;
    for i in 0..FILES {
        let body = format!(
            "<?php declare(strict_types = 1);\nnamespace App\\N{i};\n/* {} */\n\
             function f(int $x): int {{ return $x; }}\nfunction g(): int {{ return f(\"a\"); }}\n",
            "x".repeat(PAD)
        );
        bytes += body.len();
        std::fs::write(dir.join(format!("src/F{i:03}.php")), body).expect("write fixture");
    }
    (Project(dir), bytes)
}

fn check(dir: &Path, args: &[&str], memory: Option<&str>) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_steins"));
    cmd.env_remove("GITHUB_ACTIONS")
        .env_remove("STEINS_PROGRESS")
        .env_remove("STEINS_MEMORY_REPORT")
        .args(["check", "--no-php"])
        .args(args)
        .arg("src")
        .current_dir(dir);
    if let Some(value) = memory {
        cmd.env("STEINS_MEMORY_REPORT", value);
    }
    let out = cmd.output().expect("run steins");
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    }
}

/// One parsed memory line: the phase and its `key=value` fields.
struct Memory<'a> {
    phase: &'a str,
    fields: Vec<(&'a str, &'a str)>,
}

impl Memory<'_> {
    fn number(&self, key: &str) -> f64 {
        let (_, value) = self.fields.iter().find(|(k, _)| *k == key).unwrap_or_else(|| {
            panic!("no `{key}` in the {} line", self.phase);
        });
        value.parse().unwrap_or_else(|_| panic!("`{key}={value}` is not a number"))
    }
}

fn memory_lines(stderr: &str) -> Vec<Memory<'_>> {
    stderr
        .lines()
        .filter_map(|l| l.strip_prefix("steins: memory: "))
        .map(|rest| {
            let (phase, fields) = rest.split_once(": ").expect("a phase, then its fields");
            let fields = fields
                .split(' ')
                .map(|f| f.split_once('=').unwrap_or_else(|| panic!("bad field {f:?}")))
                .collect();
            Memory { phase, fields }
        })
        .collect()
}

/// The phase names of the progress lines, in order.
fn phases(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter_map(|l| l.strip_prefix("steins: progress: "))
        .filter(|l| !l.starts_with("slow file: "))
        .filter_map(|l| l.split_once(": ").map(|(name, _)| name))
        .collect()
}

#[test]
fn each_phase_line_is_followed_by_its_memory_line() {
    let (dir, source) = project();
    let run = check(&dir.0, &["--no-cache"], Some("1"));
    let memory = memory_lines(&run.stderr);
    let named: Vec<&str> = memory.iter().map(|m| m.phase).collect();
    assert_eq!(named, PHASES_COLD, "stderr was:\n{}", run.stderr);
    assert_eq!(phases(&run.stderr), PHASES_COLD, "the variable turns the channel on");
    // Each memory line sits straight after its phase line.
    let lines: Vec<&str> = run.stderr.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("steins: progress: ") {
            let phase = rest.split_once(": ").unwrap().0;
            let next = lines.get(i + 1).copied().unwrap_or_default();
            let wanted = format!("steins: memory: {phase}: ");
            assert!(next.starts_with(&wanted), "after {line:?} came {next:?}");
        }
    }
    let footprint = cfg!(any(target_os = "macos", target_os = "linux"));
    for m in &memory {
        let keys: Vec<&str> = m.fields.iter().map(|(k, _)| *k).collect();
        let mut wanted = vec!["live", "live_high_in_phase", "blocks"];
        if footprint {
            wanted = [&["footprint", "footprint_peak"][..], &wanted].concat();
        }
        assert_eq!(keys, wanted, "{}", m.phase);
        for (key, _) in &m.fields {
            assert!(m.number(key) >= 0.0, "{} {key}", m.phase);
        }
        assert!(m.number("live_high_in_phase") >= m.number("live"), "{}", m.phase);
        if footprint {
            assert!(m.number("footprint_peak") >= m.number("footprint"), "{}", m.phase);
        }
    }
    let parse = memory.iter().find(|m| m.phase == "parse").unwrap();
    // One decimal of a megabyte, so allow for the rounding.
    assert!(parse.number("live") + 0.05 >= source as f64 / 1e6, "live at the end of parse");
}

#[test]
fn the_store_path_reports_its_phases_too() {
    let (dir, _) = project();
    let run = check(&dir.0, &[], Some("1"));
    let named: Vec<&str> = memory_lines(&run.stderr).iter().map(|m| m.phase).collect();
    assert_eq!(named, phases(&run.stderr), "stderr was:\n{}", run.stderr);
    assert!(named.contains(&"persist"), "the run went through the store");
}

#[test]
fn only_one_switches_it_on() {
    let (dir, _) = project();
    for value in ["0", "true", ""] {
        let run = check(&dir.0, &["--no-cache"], Some(value));
        assert!(!run.stderr.contains("steins: "), "{value:?} is off:\n{}", run.stderr);
    }
}

/// The report is measurement only: stdout and the exit code are what they were
/// without it, and without it stderr is unchanged.
#[test]
fn the_report_changes_no_other_byte() {
    let (dir, _) = project();
    for args in [&["--no-cache"][..], &[][..], &["--no-cache", "--format", "json"][..]] {
        let off = check(&dir.0, args, None);
        let on = check(&dir.0, args, Some("1"));
        assert!(off.stdout.contains("type.argument-mismatch"), "the fixture has findings");
        assert_eq!(on.stdout, off.stdout, "{args:?}: stdout");
        assert_eq!(on.code, off.code, "{args:?}: exit code");
        let quiet: String = on
            .stderr
            .lines()
            .filter(|l| !l.starts_with("steins: progress: ") && !l.starts_with("steins: memory: "))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(quiet, off.stderr, "{args:?}: stderr minus the report lines");
        assert!(!off.stderr.contains("steins: memory: "), "{args:?}: off prints nothing");
    }
}
