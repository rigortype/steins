//! The warm ≡ cold oracle at full strength (ADR-0092 §5, issue #489 slice A):
//! the generation lifecycle — cold build → publish → warm rebuild — driven
//! end to end over a real store on the real filesystem, against the auditor's
//! mandatory tripwire fixture.
//!
//! What these tests pin:
//!
//! * **(a) The vendor-whitespace tripwire.** A whitespace-only edit in a
//!   vendor file moves every propagated finding's origin line, so a design
//!   that caches propagated results fails it by construction. Here the ROOT
//!   package is served from artifacts (zero reparses) while the propagated
//!   effect finding it reports names the vendor origin's NEW line — and the
//!   whole findings set is byte-identical to a FRESH cold run of the edited
//!   tree.
//! * **(b) The no-change warm rebuild.** An untouched tree warm-rebuilds with
//!   zero reparses anywhere (the orchestrator's own per-package counters say
//!   so), byte-identical findings, zero fold questions going live, and the
//!   generation left exactly as it was.
//! * **(c) The poisoned artifact.** Doctored artifact bytes degrade exactly
//!   that package to reparse — cost, never meaning: findings stay
//!   byte-identical, the other package still loads. Under an unchanged
//!   generation identity the store keeps the published copy (its own
//!   same-fingerprint rule), so the poison keeps costing that package's
//!   reparse — deterministic, and the recovery story is ADR-0092 §8's
//!   "throw the cache away".
//!
//! Needs a real `php` on PATH, like the other sidecar-backed oracles; a
//! PHP-less environment skips loudly.

use std::path::{Path, PathBuf};

use steins_db::{EffectsPolicy, PluginFacts, composer};
use steins_infer::{
    Diagnostic, GenerationMode, GenerationOutcome, GenerationParams, PackageKind, Progress,
    RuntimePostures, generation_check,
};
use steins_sidecar::Sidecar;

// ---------------------------------------------------------------------------
// Fixture and plumbing.
// ---------------------------------------------------------------------------

/// The root file: a pure envelope violated only transitively through the
/// vendor package (the propagated finding whose origin line the whitespace
/// edit moves), plus a fold the recorded table serves on the warm path.
const APP: &str = "<?php\n\
    #[\\Steins\\Pure]\n\
    function appMain(): string { return \\Acme\\emit(\"x\"); }\n\
    $up = strtoupper(\"ab\");\n\
    \\PHPStan\\dumpType($up);\n";

/// The fake vendor package's one file. `echo` on line 3 is the effect origin
/// every propagated copy embeds.
const VENDOR_LIB: &str = "<?php\n\
    namespace Acme;\n\
    function emit(string $s): string { echo $s; return $s; }\n";

const COMPOSER_JSON: &str =
    r#"{"name": "fixture/app", "require": {"acme/lib": "^1.0"}, "autoload": {"psr-4": {"App\\": "src/"}}}"#;

const COMPOSER_LOCK: &str =
    r#"{"packages": [{"name": "acme/lib", "require": {}}], "packages-dev": []}"#;

fn spawn_or_skip(test: &str) -> bool {
    match Sidecar::spawn() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("SKIP {test}: could not spawn php sidecar ({e}) — is `php` on PATH?");
            false
        }
    }
}

/// A throwaway directory under the OS temp dir, cleaned on drop.
struct TempDir {
    dir: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "steins-warm-gen-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Write the two-package fixture and return the analyzed files in
/// universe-slot order (the sorted walk's order).
fn write_fixture(root: &Path) -> Vec<PathBuf> {
    let write = |rel: &str, content: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.json", COMPOSER_JSON);
    write("composer.lock", COMPOSER_LOCK);
    write("src/app.php", APP);
    write("vendor/acme/lib/src/lib.php", VENDOR_LIB);
    let partition = steins_db::partition::discover(&composer::discover(
        &[root.to_path_buf()],
        root,
    ));
    assert_eq!(
        partition
            .universe()
            .packages()
            .iter()
            .find(|p| p.name.as_str() == "acme/lib")
            .map(|p| p.kind),
        Some(PackageKind::Vendor),
        "the lock classifies the package"
    );
    vec![root.join("src/app.php"), root.join("vendor/acme/lib/src/lib.php")]
}

/// One full generation run over the fixture: the CLI's boundary resolution
/// (layout, partition), the orchestrator, PHP on.
fn run(root: &Path, store_root: &Path, files: &[PathBuf]) -> GenerationOutcome {
    run_with(root, store_root, files, false)
}

/// [`run`] with the paranoid walk verifier forced on.
fn run_paranoid(root: &Path, store_root: &Path, files: &[PathBuf]) -> GenerationOutcome {
    run_with(root, store_root, files, true)
}

fn run_with(
    root: &Path,
    store_root: &Path,
    files: &[PathBuf],
    paranoid: bool,
) -> GenerationOutcome {
    let layout = composer::discover(&[root.to_path_buf()], root);
    let partition = steins_db::partition::discover(&layout);
    let plugins = PluginFacts::none();
    let effects = EffectsPolicy::none();
    let params = GenerationParams {
        store_root,
        capture_root: root,
        files,
        layout: &layout,
        partition: &partition,
        plugins: &plugins,
        effects: &effects,
        postures: RuntimePostures::default(),
        php: true,
        paranoid,
        progress: &Progress::off(),
    };
    let outcome = generation_check(&params).expect("the generation lifecycle runs");
    // A run that lost a sidecar answer publishes nothing (ADR-0092, #784), so
    // the assertions after it would fail as a miscount — a `Cold` where `Warm`
    // was expected, `(0, 4)` loaded where `(4, 0)` was. Name the cause instead:
    // the machine could not keep `php` answering, which is no regression of the
    // generation under test (issue #891).
    let lost: Vec<&String> =
        outcome.report.notes.iter().filter(|n| n.starts_with("the PHP sidecar lost")).collect();
    assert!(
        lost.is_empty(),
        "the PHP sidecar lost an answer on this machine, so this run published nothing and the \
         expectations below it are void; the notes say: {lost:?}"
    );
    outcome
}

/// The byte-identity comparison: every field of every finding, in the CLI's
/// own sort order — stronger than comparing a rendering of them.
fn canon(mut findings: Vec<Diagnostic>) -> Vec<Diagnostic> {
    findings.sort_by(|a, b| {
        (a.path.as_str(), a.line, a.column, a.id, a.message.as_str())
            .cmp(&(b.path.as_str(), b.line, b.column, b.id, b.message.as_str()))
    });
    findings
}

fn package<'a>(outcome: &'a GenerationOutcome, name: &str) -> &'a steins_infer::PackageReport {
    outcome
        .report
        .packages
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("package {name} missing from the report"))
}

// ---------------------------------------------------------------------------
// The oracles.
// ---------------------------------------------------------------------------

/// Oracle (a): the vendor-whitespace tripwire, mandatory per the issue-#489
/// design pin. The root package loads from artifacts, yet its propagated
/// effect finding follows the vendor origin's moved line — and warm equals a
/// FRESH cold run of the edited tree, field for field.
#[test]
fn a_vendor_whitespace_edit_warm_rebuild_equals_a_fresh_cold_run() {
    if !spawn_or_skip("a_vendor_whitespace_edit_warm_rebuild_equals_a_fresh_cold_run") {
        return;
    }
    let tmp = TempDir::new("vendor-ws");
    let files = write_fixture(&tmp.dir);
    let vendor_path = files[1].to_string_lossy().into_owned();

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert!(cold.report.generation.is_some(), "the cold build publishes");
    // The tripwire is armed: a ROOT-file finding embeds the vendor origin line.
    let names_origin = |findings: &[Diagnostic], line: u32| {
        findings.iter().any(|d| {
            d.path.ends_with("app.php")
                && d.message.contains("via echo at ")
                && d.message.contains(&format!("{vendor_path} line {line}"))
        })
    };
    assert!(
        names_origin(&cold.findings, 3),
        "expected a propagated finding naming the vendor origin, got {:#?}",
        cold.findings
    );

    // The whitespace-only edit: one blank line after `<?php` — every
    // declaration and origin in the vendor file moves down one line.
    let text = std::fs::read_to_string(&files[1]).unwrap();
    std::fs::write(&files[1], text.replacen("<?php\n", "<?php\n\n", 1)).unwrap();

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let acme = package(&warm, "acme/lib");
    assert_eq!((acme.parsed, acme.loaded), (1, 0), "the edited package reparses");
    let root_pkg = package(&warm, "__root__");
    assert_eq!((root_pkg.parsed, root_pkg.loaded), (0, 1), "the root serves from artifacts");
    assert!(
        names_origin(&warm.findings, 4),
        "the propagated origin line must move with the edit, got {:#?}",
        warm.findings
    );

    // The oracle proper: byte-identical to a FRESH cold run of the edited
    // tree (a store that never published, same source, same engine).
    let fresh_store = TempDir::new("vendor-ws-fresh");
    let fresh = run(&tmp.dir, &fresh_store.dir, &files);
    assert_eq!(fresh.report.mode, GenerationMode::Cold);
    assert_eq!(
        canon(warm.findings),
        canon(fresh.findings),
        "warm findings diverged from a fresh cold run of the edited tree"
    );
}

/// Oracle (b): a warm rebuild over an untouched tree parses zero files — the
/// orchestrator's own counters say so, package by package — reproduces the
/// findings byte-for-byte, answers every fold from the recorded table, and
/// leaves the published generation exactly where it was.
#[test]
fn an_untouched_tree_warm_rebuilds_with_zero_reparses() {
    if !spawn_or_skip("an_untouched_tree_warm_rebuilds_with_zero_reparses") {
        return;
    }
    let tmp = TempDir::new("no-change");
    let files = write_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert!(cold.report.fold.table_published, "a live engine records a publishable table");

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    for pkg in &warm.report.packages {
        assert_eq!(pkg.parsed, 0, "package {} reparsed on an untouched tree", pkg.name);
        assert_eq!(pkg.loaded, pkg.files, "package {} did not serve from artifacts", pkg.name);
        assert_eq!(pkg.disposition, "loaded", "package {}", pkg.name);
    }
    assert_eq!(canon(warm.findings), canon(cold.findings), "no-change warm diverged from cold");
    assert!(warm.report.fold.loaded_rows > 0, "the recorded fold table was loaded");
    assert_eq!(warm.report.fold.fresh_rows, 0, "no fold question went to the live engine");
    assert_eq!(
        warm.report.generation, cold.report.generation,
        "an unchanged universe keeps its generation id"
    );
}

/// The texts the orchestrator hands out are the sealed bytes, cold and warm
/// alike (issue #521). Since the capture hands its own buffers to the analysis
/// rather than re-reading them, this is the orchestrator-level statement of
/// what `SourceInventory`'s seal means: what came out of the run is what is on
/// disk, for every analyzed file and no other.
#[test]
fn the_outcome_texts_are_the_files_on_disk() {
    if !spawn_or_skip("the_outcome_texts_are_the_files_on_disk") {
        return;
    }
    let tmp = TempDir::new("texts");
    let files = write_fixture(&tmp.dir);
    let expected: Vec<(String, String)> = files
        .iter()
        .map(|f| {
            let bytes = std::fs::read(f).expect("the fixture file is readable");
            (f.to_string_lossy().into_owned(), String::from_utf8_lossy(&bytes).into_owned())
        })
        .collect();

    for (temperature, outcome) in
        [("cold", run(&tmp.dir, &tmp.dir, &files)), ("warm", run(&tmp.dir, &tmp.dir, &files))]
    {
        assert_eq!(outcome.texts.len(), expected.len(), "{temperature}: extra or missing texts");
        for (path, text) in &expected {
            assert_eq!(
                outcome.texts.get(path).map(|t| &**t),
                Some(text.as_str()),
                "{temperature}: the text for {path} is not the file on disk"
            );
        }
    }
}

/// Oracle (c): doctored artifact bytes degrade exactly that package to
/// reparse — the counter shows it, the sibling package still loads, and the
/// findings stay byte-identical. Under the unchanged identity the store keeps
/// its published copy, so the next warm run pays the same reparse — cost,
/// never meaning, deterministically.
#[test]
fn a_poisoned_package_artifact_degrades_that_package_alone() {
    if !spawn_or_skip("a_poisoned_package_artifact_degrades_that_package_alone") {
        return;
    }
    let tmp = TempDir::new("poison");
    let files = write_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    let hex = cold.report.generation.clone().expect("the cold build publishes");

    // Doctor the vendor package's artifact wholesale (the mangled file name is
    // the store's own percent-encoding of `acme/lib`).
    let artifact = tmp.dir.join(".steins").join("gen").join(&hex).join("acme%2Flib.pkg");
    let len = std::fs::metadata(&artifact).expect("the vendor artifact is on disk").len();
    std::fs::write(&artifact, vec![0xFF; len as usize]).unwrap();

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let acme = package(&warm, "acme/lib");
    assert_eq!((acme.parsed, acme.loaded), (1, 0), "the poisoned package reparses");
    assert_eq!(acme.disposition, "parsed (artifact miss)");
    let root_pkg = package(&warm, "__root__");
    assert_eq!((root_pkg.parsed, root_pkg.loaded), (0, 1), "the intact package still loads");
    let cold_canon = canon(cold.findings);
    assert_eq!(canon(warm.findings), cold_canon, "a miss changed meaning, not just cost");

    // Same identity, same verdict on the next run: the store kept its
    // published copy, so the degradation is stable rather than flaky.
    let warm_again = run(&tmp.dir, &tmp.dir, &files);
    let acme_again = package(&warm_again, "acme/lib");
    assert_eq!((acme_again.parsed, acme_again.loaded), (1, 0));
    assert_eq!(canon(warm_again.findings), cold_canon);
}

// ---------------------------------------------------------------------------
// Slice B: the walk-skipping oracles.
//
// The fixture is deliberately wider than slice A's: three first-party files in
// ONE package — so the package-granular fingerprint and the file-granular
// content hash disagree, which is exactly the case a per-file row exists for —
// plus the vendor package. `leaf.php` names nothing any other file declares,
// so it is what every scenario expects to see replayed; `app.php` calls
// `helper()`, so it is what every scenario expects to see walked.
// ---------------------------------------------------------------------------

/// Carries a finding of its own — a pure envelope violated transitively
/// through the vendor package — so the replayed blocks are not all empty and
/// the verifier has something to grade.
const SKIP_APP: &str = "<?php\n\
    namespace App;\n\
    #[\\Steins\\Pure]\n\
    function appMain(): string { return \\Acme\\emit(helper(\"x\")); }\n\
    lateBound();\n";

const SKIP_HELPER: &str = "<?php\n\
    namespace App;\n\
    function helper(string $s): string { return strtoupper($s); }\n";

/// Self-contained on purpose: no reference to any name the project declares,
/// and no comment, so its footprint cannot intersect a first-party delta.
const SKIP_LEAF: &str = "<?php\n\
    namespace Leaf;\n\
    function leafOnly(): int { return 41 + 1; }\n";

const SKIP_COMPOSER_JSON: &str =
    r#"{"name": "fixture/skip", "require": {"acme/lib": "^1.0"}, "autoload": {"psr-4": {"App\\": "src/"}}}"#;

/// Write the walk-skipping fixture; returns the files in universe-slot order.
fn write_skip_fixture(root: &Path) -> Vec<PathBuf> {
    let write = |rel: &str, content: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.json", SKIP_COMPOSER_JSON);
    write("composer.lock", COMPOSER_LOCK);
    write("src/app.php", SKIP_APP);
    write("src/helper.php", SKIP_HELPER);
    write("src/leaf.php", SKIP_LEAF);
    write("vendor/acme/lib/src/lib.php", VENDOR_LIB);
    vec![
        root.join("src/app.php"),
        root.join("src/helper.php"),
        root.join("src/leaf.php"),
        root.join("vendor/acme/lib/src/lib.php"),
    ]
}

fn rewrite(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
}

/// A first-party edit walks what could have seen it and replays the rest —
/// including the *unchanged files of the changed package*, which is what a
/// per-file content hash buys over the package fingerprint.
#[test]
fn a_first_party_edit_replays_an_unrelated_file_and_walks_the_caller() {
    if !spawn_or_skip("a_first_party_edit_replays_an_unrelated_file_and_walks_the_caller") {
        return;
    }
    let tmp = TempDir::new("skip-first-party");
    let files = write_skip_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert_eq!(cold.report.walk.replayed, 0, "a cold build replays nothing");
    assert_eq!(cold.report.walk.walked, files.len());

    // Change `helper.php`'s body only: the root package's fingerprint moves,
    // so the package is no longer reusable whole — but only helper.php's bytes
    // moved, so only helper.php re-parses (issue #512) and only helper.php is
    // "changed" for the delta.
    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n",
    );

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let (walked, replayed) = (warm.report.walk.walked, warm.report.walk.replayed);
    assert!(replayed > 0, "nothing was replayed: {:#?}", warm.report.notes);
    assert_eq!(walked + replayed, files.len());
    // leaf.php and the untouched vendor file replay; helper.php (changed) and
    // app.php (its footprint names the changed `helper`) walk.
    assert_eq!((walked, replayed), (2, 2), "notes: {:#?}", warm.report.notes);

    let fresh_store = TempDir::new("skip-first-party-fresh");
    let fresh = run(&tmp.dir, &fresh_store.dir, &files);
    assert_eq!(fresh.report.mode, GenerationMode::Cold);
    assert_eq!(
        canon(warm.findings),
        canon(fresh.findings),
        "a replayed file diverged from a fresh cold run"
    );
}

/// The `delta_names` leg: a symbol **added** in one file moves an *untouched*
/// file's absence finding. Nothing about app.php changed — only the name space
/// under it — so a run without this leg would replay app.php's stale finding,
/// which is the zero-FP violation walk skipping is capable of.
#[test]
fn a_symbol_addition_moves_an_untouched_files_absence_finding() {
    if !spawn_or_skip("a_symbol_addition_moves_an_untouched_files_absence_finding") {
        return;
    }
    let tmp = TempDir::new("skip-delta");
    let files = write_skip_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    let claims_absent = |findings: &[Diagnostic]| {
        findings
            .iter()
            .any(|d| d.path.ends_with("app.php") && d.message.contains("lateBound"))
    };
    assert!(claims_absent(&cold.findings), "the tripwire is armed: {:#?}", cold.findings);

    // Define the missing function — in a *different* file, leaving app.php's
    // own bytes untouched.
    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { return strtoupper($s); }\nfunction lateBound(): void {}\n",
    );

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert!(
        !claims_absent(&warm.findings),
        "the absence finding survived the symbol that refutes it: {:#?}",
        warm.findings
    );
    assert!(warm.report.walk.replayed > 0, "the run degraded to walking everything");

    let fresh_store = TempDir::new("skip-delta-fresh");
    let fresh = run(&tmp.dir, &fresh_store.dir, &files);
    assert_eq!(canon(warm.findings), canon(fresh.findings));
}

/// The delta's OLD side, isolated. A symbol **removed** leaves no call edge
/// behind — nothing resolves to the file any more — so only the old shard's
/// key set can pull the caller back in. Asserted through the walk counters,
/// because "which file walked" is what the leg decides.
#[test]
fn a_removed_symbol_walks_its_caller_through_the_old_shards_names() {
    if !spawn_or_skip("a_removed_symbol_walks_its_caller_through_the_old_shards_names") {
        return;
    }
    let tmp = TempDir::new("skip-delta-old");
    let files = write_skip_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);

    // helper.php keeps nothing: after this, no name resolves to it at all.
    rewrite(&files[1], "<?php\nnamespace App;\n");

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    // helper.php walks because it changed; app.php walks because `f:app\helper`
    // — a key only the OLD shard still carries — is in its footprint.
    assert_eq!(
        (warm.report.walk.walked, warm.report.walk.replayed),
        (2, 2),
        "notes: {:#?}",
        warm.report.notes
    );
    let fresh_store = TempDir::new("skip-delta-old-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// One edit under a file that asks a question over a class's descendants (the table in
/// `affected.rs`, *Inheritance*).
struct Row {
    name: &'static str,
    /// Every file before the edit, as `(path, body)`; a body with no opening tag is put in
    /// `namespace App`.
    files: Vec<(&'static str, &'static str)>,
    /// What the edit writes, or deletes with `None`.
    edit: Vec<(&'static str, Option<&'static str>)>,
    /// How many findings `src/ask.php` has before the edit and after it.
    asks: (usize, usize),
}

/// The asker every row has unless it brings its own.
const ASK: (&str, &str) = ("src/ask.php", "function ask(Base $b): void { $b->extra(); }");
const BASE: (&str, &str) = ("src/base.php", "class Base { function own(): void {} }");
/// The type asked about, as an interface: a class can reach it and extend another.
const IBASE: (&str, &str) = ("src/base.php", "interface Base {}");

fn row(
    name: &'static str,
    asks: (usize, usize),
    files: &[(&'static str, &'static str)],
    edit: &[(&'static str, Option<&'static str>)],
) -> Row {
    Row { name, files: files.to_vec(), edit: edit.to_vec(), asks }
}

/// Run every row's edit, and the edit back, each over a store of its own: the warm run must
/// report what a fresh store reports, `src/ask.php` must hold the findings the row says, and
/// some file must still replay (unless the edit is to the lock file). Every row runs
/// whatever the others did, so a failure names them all.
fn warm_equals_fresh(test: &str, rows: &[Row]) {
    if !spawn_or_skip(test) {
        return;
    }
    let mut failed: Vec<String> = Vec::new();
    for row in rows {
        let lock = r#"{"packages": [{"name": "acme/lib"}, {"name": "acme/plug"}], "packages-dev": []}"#;
        let mut before: Tree = [
            ("composer.json", COMPOSER_JSON),
            ("composer.lock", lock),
            // Names nothing and is named by nothing, so only a run that walks everything
            // walks it.
            ("src/leaf.php", SKIP_LEAF),
        ]
        .into();
        before.extend(row.files.iter().copied());
        let mut after = before.clone();
        for (path, body) in &row.edit {
            match body {
                Some(body) => after.insert(path, body),
                None => after.remove(path),
            };
        }
        failed.extend(warm_after(row, "there", (&before, row.asks.0), (&after, row.asks.1)));
        failed.extend(warm_after(row, "back", (&after, row.asks.1), (&before, row.asks.0)));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The files of one side of a [`Row`], by path.
type Tree = std::collections::BTreeMap<&'static str, &'static str>;

/// One step of [`warm_equals_fresh`]: a cold run over `from`, the edit, a warm run over
/// `to`. Each side comes with the findings `src/ask.php` has there.
fn warm_after(row: &Row, way: &str, from: (&Tree, usize), to: (&Tree, usize)) -> Vec<String> {
    let mut failed: Vec<String> = Vec::new();
    let tmp = TempDir::new("row");
    let write = |tree: &Tree| -> Vec<PathBuf> {
        for (path, body) in tree {
            let path = tmp.dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if body.starts_with("<?php") || body.starts_with('{') {
                rewrite(&path, body);
            } else {
                rewrite(&path, &format!("<?php\nnamespace App;\n{body}\n"));
            }
        }
        tree.keys().filter(|path| path.ends_with(".php")).map(|p| tmp.dir.join(p)).collect()
    };
    let asks = |findings: &[Diagnostic]| {
        findings.iter().filter(|d| d.path.ends_with("src/ask.php")).count()
    };
    let cold = run(&tmp.dir, &tmp.dir, &write(from.0));
    if asks(&cold.findings) != from.1 {
        failed.push(format!("{} ({way}): cold {:#?}", row.name, cold.findings));
    }
    for path in from.0.keys().filter(|path| !to.0.contains_key(*path)) {
        std::fs::remove_file(tmp.dir.join(path)).unwrap();
    }
    let files = write(to.0);
    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let store = TempDir::new("row-fresh");
    let fresh = run(&tmp.dir, &store.dir, &files);
    let (warm_asks, fresh_asks) = (asks(&warm.findings), asks(&fresh.findings));
    if fresh_asks != to.1 {
        failed.push(format!("{} ({way}): a fresh run has {fresh_asks}", row.name));
    }
    // The dependency graph is the layout's, which the replay stamp holds.
    let same_lock = from.0.get("composer.lock") == to.0.get("composer.lock");
    if same_lock && warm.report.walk.replayed == 0 {
        failed.push(format!("{} ({way}): nothing replayed", row.name));
    }
    if canon(warm.findings) != canon(fresh.findings) {
        failed.push(format!(
            "{} ({way}): STALE, {warm_asks} in ask.php against {fresh_asks} fresh",
            row.name
        ));
    }
    failed
}

/// An edge of a class below the type asked about goes away, or comes back: only the
/// published generation knows the class was below it (issue #1312).
#[test]
fn an_edge_that_leaves_walks_the_file_asking_about_the_base() {
    const BELOW: (&str, &str) =
        ("src/below.php", "class Below extends Base { function extra(): void {} }");
    const LOST: Option<&str> = Some("class Below { function extra(): void {} }");
    let mid = ("src/mid.php", "class Mid extends Base {}");
    let below_mid = ("src/below.php", "class Below extends Mid { function extra(): void {} }");
    let other = ("src/other.php", "<?php\nnamespace Oth;\nclass Base {}\n");
    warm_equals_fresh(
        "an_edge_that_leaves_walks_the_file_asking_about_the_base",
        &[
            row("extends", (0, 1), &[ASK, BASE, BELOW], &[("src/below.php", LOST)]),
            row("file deleted", (0, 1), &[ASK, BASE, BELOW], &[("src/below.php", None)]),
            row(
                "implements",
                (0, 1),
                &[ASK, IBASE, ("src/below.php", "class Below implements Base { function extra(): void {} }")],
                &[("src/below.php", LOST)],
            ),
            row(
                "interface extends",
                (0, 1),
                &[ASK, IBASE, ("src/below.php", "interface J {} interface K extends J, Base { function extra(): void; }")],
                &[("src/below.php", Some("interface J {} interface K extends J { function extra(): void; }"))],
            ),
            row(
                "enum",
                (0, 1),
                &[ASK, IBASE, ("src/below.php", "enum Below implements Base { case A; function extra(): void {} }")],
                &[("src/below.php", Some("enum Below { case A; function extra(): void {} }"))],
            ),
            row(
                "anonymous class",
                (0, 1),
                &[ASK, BASE, ("src/below.php", "function mk(): object { return new class extends Base { function extra(): void {} }; }")],
                &[("src/below.php", Some("function mk(): object { return new class { function extra(): void {} }; }"))],
            ),
            row(
                "import retargeted",
                (0, 1),
                &[ASK, BASE, other, ("src/below.php", "<?php\nnamespace App;\nuse App\\Base;\nclass Below extends Base { function extra(): void {} }\n")],
                &[("src/below.php", Some("<?php\nnamespace App;\nuse Oth\\Base;\nclass Below extends Base { function extra(): void {} }\n"))],
            ),
            row(
                "namespace retargeted",
                (0, 1),
                &[ASK, BASE, other, BELOW],
                &[("src/below.php", Some("<?php\nnamespace Oth;\nclass Below extends Base { function extra(): void {} }\n"))],
            ),
            row(
                "alias retargeted",
                (0, 1),
                &[
                    ASK,
                    BASE,
                    ("src/other.php", "class Other {}"),
                    ("src/al.php", "<?php\nclass_alias('App\\Base', 'App\\Al');\n"),
                    ("src/below.php", "class Below extends Al { function extra(): void {} }"),
                ],
                &[("src/al.php", Some("<?php\nclass_alias('App\\Other', 'App\\Al');\n"))],
            ),
            row(
                "alias edge dropped",
                (0, 1),
                &[
                    ASK,
                    BASE,
                    ("src/al.php", "<?php\nclass_alias('App\\Base', 'App\\Al');\n"),
                    ("src/below.php", "class Below extends Al { function extra(): void {} }"),
                ],
                &[("src/below.php", LOST)],
            ),
            row(
                "class moved to another file without its edge",
                (0, 1),
                &[ASK, BASE, BELOW],
                &[("src/below.php", None), ("src/moved.php", LOST)],
            ),
            row("middle class loses it", (0, 1), &[ASK, BASE, mid, below_mid], &[("src/mid.php", Some("class Mid {}"))]),
            row("lowest of three loses it", (0, 1), &[ASK, BASE, mid, below_mid], &[("src/below.php", LOST)]),
            row(
                "middle and lowest go together",
                (0, 1),
                &[ASK, BASE, mid, below_mid],
                &[("src/mid.php", None), ("src/below.php", LOST)],
            ),
            row(
                "one of two declarations of the class",
                (0, 1),
                &[ASK, BASE, BELOW, ("src/below2.php", "class Below {}")],
                &[("src/below.php", LOST)],
            ),
        ],
    );
}

/// The same with the class in a package of its own: the last file of a package takes the
/// package out of the run, with the lock file or without it.
#[test]
fn a_package_that_leaves_walks_the_file_asking_about_the_base() {
    const PLUG: &str = "vendor/acme/plug/src/below.php";
    const BELOW: (&str, &str) = (PLUG, "class Below extends Base { function extra(): void {} }");
    let vendor_base = ("vendor/acme/lib/src/base.php", "class Base { function own(): void {} }");
    let lock = Some(r#"{"packages": [{"name": "acme/lib"}], "packages-dev": []}"#);
    warm_equals_fresh(
        "a_package_that_leaves_walks_the_file_asking_about_the_base",
        &[
            row("its last file", (0, 1), &[ASK, vendor_base, BELOW], &[(PLUG, None)]),
            row("its last file, under a root class", (0, 1), &[ASK, BASE, BELOW], &[(PLUG, None)]),
            row(
                "one file of two",
                (0, 1),
                &[ASK, vendor_base, BELOW, ("vendor/acme/plug/src/k.php", "class K {}")],
                &[(PLUG, None)],
            ),
            row(
                "a package no lock lists",
                (0, 1),
                &[ASK, BASE, ("vendor/foo/bar/x.php", BELOW.1)],
                &[("vendor/foo/bar/x.php", None)],
            ),
            row(
                "the class comes to the project without its edge",
                (0, 1),
                &[ASK, vendor_base, BELOW],
                &[(PLUG, None), ("src/below.php", Some("class Below { function extra(): void {} }"))],
            ),
            row(
                "the lock file too",
                (0, 1),
                &[ASK, vendor_base, BELOW],
                &[(PLUG, None), ("composer.lock", lock)],
            ),
        ],
    );
}

/// The class reaches the type asked about by one edge and the member by another, so the
/// edit is to a class with no edge to that type at all: a parent, a trait, a trait's trait.
#[test]
fn a_second_path_that_moves_walks_the_file_asking_about_the_first() {
    let via_parent = ("src/below.php", "class Below extends P implements Base {}");
    let via_trait = ("src/below.php", "class Below extends Base { use T; }");
    let g = ("src/g.php", "class G { function extra(): void {} }");
    let u = ("src/u.php", "trait U { function extra(): void {} }");
    let p = "src/p.php";
    let t = "src/t.php";
    warm_equals_fresh(
        "a_second_path_that_moves_walks_the_file_asking_about_the_first",
        &[
            row("parent loses its edge", (0, 1), &[ASK, IBASE, g, (p, "class P extends G {}"), via_parent], &[(p, Some("class P {}"))]),
            row("trait loses its edge", (0, 1), &[ASK, BASE, u, (t, "trait T { use U; }"), via_trait], &[(t, Some("trait T {}"))]),
            row("parent loses the method", (0, 1), &[ASK, IBASE, (p, "class P { function extra(): void {} }"), via_parent], &[(p, Some("class P {}"))]),
            row("trait loses the method", (0, 1), &[ASK, BASE, (t, "trait T { function extra(): void {} }"), via_trait], &[(t, Some("trait T {}"))]),
            row("parent's parent loses it", (0, 1), &[ASK, IBASE, g, (p, "class P extends G {}"), via_parent], &[("src/g.php", Some("class G {}"))]),
            row("trait's trait loses it", (0, 1), &[ASK, BASE, u, (t, "trait T { use U; }"), via_trait], &[("src/u.php", Some("trait U {}"))]),
            row("method renamed", (0, 1), &[ASK, IBASE, (p, "class P { function extra(): void {} }"), via_parent], &[(p, Some("class P { function other(): void {} }"))]),
            row("interface of the parent", (0, 1), &[ASK, IBASE, (p, "class P implements Base {}"), ("src/below.php", "class Below extends P { function extra(): void {} }")], &[(p, Some("class P {}"))]),
            row("tag on the parent", (0, 1), &[ASK, IBASE, (p, "/** @method void extra() */ class P {}"), via_parent], &[(p, Some("class P {}"))]),
            row("property tag on the parent", (0, 1), &[ASK, IBASE, (p, "/** @property int $q */ class P {}"), via_parent], &[(p, Some("class P {}"))]),
            row("magic method of the parent", (0, 1), &[ASK, IBASE, (p, "class P { function __call(string $n, array $a): mixed { return 1; } }"), via_parent], &[(p, Some("class P {}"))]),
            row("magic method of the trait", (0, 1), &[ASK, BASE, (t, "trait T { function __call(string $n, array $a): mixed { return 1; } }"), via_trait], &[(t, Some("trait T {}"))]),
            row(
                "property of the trait",
                (0, 1),
                &[
                    ("src/ask.php", "function ask(Base $b): mixed { return $b->q; }"),
                    BASE,
                    (t, "trait T { public int $q = 1; }"),
                    via_trait,
                ],
                &[(t, Some("trait T {}"))],
            ),
            row("parent declared under a condition", (1, 1), &[ASK, IBASE, (p, "class P {}"), via_parent], &[(p, Some("if (PHP_VERSION_ID > 80000) { class P {} }"))]),
            row("parent's name imported from elsewhere", (0, 1), &[ASK, IBASE, g, ("src/g2.php", "<?php\nnamespace Oth;\nclass G {}\n"), (p, "<?php\nnamespace App;\nuse App\\G;\nclass P extends G {}\n"), via_parent], &[(p, Some("<?php\nnamespace App;\nuse Oth\\G;\nclass P extends G {}\n"))]),
        ],
    );
}

/// The second path moves because a name on it does: the parent or the trait is deleted or
/// added, declared twice, or an alias of it moves. No class says a different thing.
#[test]
fn a_name_on_the_second_path_that_moves_walks_the_file_asking_about_the_first() {
    let via_parent = ("src/below.php", "class Below extends P implements Base {}");
    let via_trait = ("src/below.php", "class Below extends Base { use T; }");
    let p = ("src/p.php", "class P {}");
    let t = ("src/t.php", "trait T {}");
    let alias = ("src/al.php", "<?php\nclass_alias('App\\P', 'App\\Al');\n");
    let via_alias = ("src/below.php", "class Below extends Al implements Base {}");
    warm_equals_fresh(
        "a_name_on_the_second_path_that_moves_walks_the_file_asking_about_the_first",
        &[
            row("parent deleted", (1, 0), &[ASK, IBASE, p, via_parent], &[("src/p.php", None)]),
            row("trait deleted", (1, 0), &[ASK, BASE, t, via_trait], &[("src/t.php", None)]),
            row("parent renamed", (1, 0), &[ASK, IBASE, p, via_parent], &[("src/p.php", Some("class Q {}"))]),
            row("parent declared twice", (1, 0), &[ASK, IBASE, p, via_parent], &[("src/p2.php", Some("class P {}"))]),
            row("trait declared twice", (1, 0), &[ASK, BASE, t, via_trait], &[("src/t2.php", Some("trait T {}"))]),
            row("the class itself declared twice", (1, 1), &[ASK, IBASE, p, via_parent], &[("src/below2.php", Some("class Below {}"))]),
            row("parent in a package that goes", (1, 0), &[ASK, IBASE, ("vendor/acme/plug/src/p.php", "class P {}"), via_parent], &[("vendor/acme/plug/src/p.php", None)]),
            row("alias of the parent, target deleted", (1, 0), &[ASK, IBASE, p, alias, via_alias], &[("src/p.php", None)]),
            row("alias of the parent, its call deleted", (1, 0), &[ASK, IBASE, p, alias, via_alias], &[("src/al.php", None)]),
        ],
    );
}

/// The type asked about, and a class straight below it, move under every kind of member
/// question: the legs that name the edited file, kept as they were.
#[test]
fn a_member_that_moves_on_the_first_path_walks_the_file_asking() {
    let below = |body| ("src/below.php", body);
    let plain = "class Below extends Base {}";
    let property = ("src/ask.php", "function ask(Base $b): mixed { return $b->q; }");
    let constant = ("src/ask.php", "function ask(): mixed { return Below::EXTRA; }");
    warm_equals_fresh(
        "a_member_that_moves_on_the_first_path_walks_the_file_asking",
        &[
            row("asked class loses it", (0, 1), &[ASK, ("src/base.php", "class Base { function extra(): void {} }")], &[("src/base.php", Some(BASE.1))]),
            row("method below", (0, 1), &[ASK, BASE, below("class Below extends Base { function extra(): void {} }")], &[("src/below.php", Some(plain))]),
            row("signature below", (0, 0), &[ASK, BASE, below("class Below extends Base { function extra(): void {} }")], &[("src/below.php", Some("class Below extends Base { protected static function extra(int $n): int { return $n; } }"))]),
            row("property below", (0, 1), &[property, BASE, below("class Below extends Base { public int $q = 1; }")], &[("src/below.php", Some(plain))]),
            row("tag below", (0, 1), &[ASK, BASE, below("/** @method void extra() */ class Below extends Base {}")], &[("src/below.php", Some(plain))]),
            row("magic method below", (0, 1), &[ASK, BASE, below("class Below extends Base { function __call(string $n, array $a): mixed { return 1; } }")], &[("src/below.php", Some(plain))]),
            row("constant of a trait", (0, 1), &[constant, BASE, ("src/t.php", "trait T { const EXTRA = 1; }"), below("class Below extends Base { use T; }")], &[("src/t.php", Some("trait T {}"))]),
            row("constant above", (0, 1), &[constant, ("src/base.php", "class Base { const EXTRA = 1; }"), below(plain)], &[("src/base.php", Some(BASE.1))]),
            row("asked class deleted", (0, 1), &[ASK, BASE, below("class Below extends Base { function extra(): void {} }")], &[("src/base.php", None)]),
            row("asked class declared twice", (1, 0), &[ASK, BASE, below(plain)], &[("src/base2.php", Some("class Base {}"))]),
            row("asked class renamed", (1, 1), &[ASK, BASE, below(plain)], &[("src/base.php", Some("class Base2 { function own(): void {} }"))]),
        ],
    );
}

/// A class whose hierarchy leaves the project may be below anything, so while one stands no
/// class can be enumerated: the class appears or goes away, and the file asking shares no
/// name with it (issue #1314).
#[test]
fn a_class_that_obstructs_enumeration_walks_the_file_asking() {
    let x = |body| ("src/x.php", body);
    let missing = x("class X extends \\Vendor\\Missing {}");
    let closed = Some("class X {}");
    let child = x("class X extends Y {}");
    let property = ("src/ask.php", "function ask(Base $b): mixed { return $b->q; }");
    warm_equals_fresh(
        "a_class_that_obstructs_enumeration_walks_the_file_asking",
        &[
            row("unknown parent", (0, 1), &[ASK, BASE, missing], &[("src/x.php", closed)]),
            row("its file deleted", (0, 1), &[ASK, BASE, missing], &[("src/x.php", None)]),
            row("unknown interface", (0, 1), &[ASK, BASE, x("class X implements \\Vendor\\Missing {}")], &[("src/x.php", closed)]),
            row("interface with an unknown parent", (0, 1), &[ASK, BASE, x("interface X extends \\Vendor\\Missing {}")], &[("src/x.php", Some("interface X {}"))]),
            row("anonymous class, unknown parent", (0, 1), &[ASK, BASE, x("function mk(): object { return new class extends \\Vendor\\Missing {}; }")], &[("src/x.php", Some("function mk(): object { return new class {}; }"))]),
            row("anonymous class, unknown interface", (0, 1), &[ASK, BASE, x("function mk(): object { return new class implements \\Vendor\\Missing {}; }")], &[("src/x.php", Some("function mk(): object { return new class {}; }"))]),
            row("the unknown name declared", (0, 1), &[ASK, BASE, missing], &[("src/m.php", Some("<?php\nnamespace Vendor;\nclass Missing {}\n"))]),
            row("the parent's file deleted", (1, 0), &[ASK, BASE, child, ("src/y.php", "class Y {}")], &[("src/y.php", None)]),
            row("the parent renamed", (1, 0), &[ASK, BASE, child, ("src/y.php", "class Y {}")], &[("src/y.php", Some("class Z {}"))]),
            row("the parent's package gone", (1, 0), &[ASK, BASE, child, ("vendor/acme/plug/src/y.php", "class Y {}")], &[("vendor/acme/plug/src/y.php", None)]),
            row("the parent declared twice", (1, 0), &[ASK, BASE, child, ("src/y.php", "class Y {}")], &[("src/y2.php", Some("class Y {}"))]),
            row("the parent's parent goes unknown", (1, 0), &[ASK, BASE, child, ("src/y.php", "class Y {}")], &[("src/y.php", Some("class Y extends \\Vendor\\Missing {}"))]),
            row("the parent is an alias that goes", (1, 0), &[ASK, BASE, x("class X extends Al {}"), ("src/y.php", "class Y {}"), ("src/al.php", "<?php\nclass_alias('App\\Y', 'App\\Al');\n")], &[("src/al.php", None)]),
            row(
                "the only one stops being below the base",
                (1, 0),
                &[ASK, BASE, ("src/below.php", "class Below extends Base {}"), child, ("src/y.php", "class Y extends Base {}")],
                &[("src/y.php", Some("class Y extends \\Vendor\\Missing {}"))],
            ),
            row("a property", (0, 1), &[property, BASE, missing], &[("src/x.php", closed)]),
            row("one of two that stand", (0, 0), &[ASK, BASE, missing, ("src/w.php", "class W extends \\Vendor\\Gone {}")], &[("src/x.php", closed)]),
        ],
    );
}

/// A class composes a property of two traits, each in a file of its own (issue #545). What
/// makes the two one property or not moves in a trait, in a trait of a trait, in the `use`
/// list, or in the class a hint names.
#[test]
fn a_trait_property_that_moves_walks_the_file_composing_it() {
    const C: (&str, &str) = ("src/ask.php", "final class C { use A; use B; }");
    const A: (&str, &str) = ("src/a.php", "trait A { public string $p; }");
    const B: (&str, &str) = ("src/b.php", "trait B { public int $p; }");
    let to = |path, body| (path, Some(body));
    let s = |body| ("src/s.php", body);
    let union = ("src/b.php", "trait B { public K|S $p; }");
    let plain = ("src/a.php", "trait A { public K $p; }");
    let k = ("src/k.php", "class K {}");
    let through = ("src/ask.php", "final class C { use M; use B; }");
    let m = ("src/m.php", "trait M { use A; }");
    warm_equals_fresh(
        "a_trait_property_that_moves_walks_the_file_composing_it",
        &[
            row("type", (1, 0), &[C, A, B], &[to("src/b.php", "trait B { public string $p; }")]),
            row("visibility", (0, 1), &[C, A, ("src/b.php", "trait B { public string $p; }")], &[to("src/b.php", "trait B { protected string $p; }")]),
            row("property removed", (1, 0), &[C, A, B], &[to("src/b.php", "trait B {}")]),
            row("property renamed", (1, 0), &[C, A, B], &[to("src/b.php", "trait B { public int $q; }")]),
            row("default", (0, 1), &[C, ("src/a.php", "trait A { public int $p; }"), B], &[to("src/a.php", "trait A { public int $p = 1; }")]),
            row("a hook", (0, 1), &[C, ("src/a.php", "trait A { public int $p; }"), B], &[to("src/a.php", "trait A { public int $p { get => 1; } }")]),
            row("second trait of the list", (0, 1), &[("src/ask.php", "final class C { use A; }"), A, B], &[to("src/ask.php", C.1)]),
            row("own declaration", (0, 1), &[("src/ask.php", "final class C { use A; }"), A], &[to("src/ask.php", "final class C { use A; public int $p; }")]),
            // `class.undefined` takes its place.
            row("trait file deleted", (1, 1), &[C, A, B], &[("src/b.php", None)]),
            row("trait declared twice", (1, 0), &[C, A, B], &[to("src/b2.php", "trait B {}")]),
            row("a trait of a trait: type", (1, 0), &[through, m, A, B], &[to("src/a.php", "trait A { public int $p; }")]),
            row("a trait of a trait: its use", (1, 0), &[through, m, A, B], &[to("src/m.php", "trait M {}")]),
            row("a trait of a trait: shadowed", (1, 0), &[through, m, A, B], &[to("src/m.php", "trait M { use A; public int $p; }")]),
            row("a hint's class", (0, 1), &[C, plain, union, k, s("class S extends K {}")], &[to("src/s.php", "class S {}")]),
            row("a hint's class goes", (1, 0), &[C, plain, union, k, s("class S {}")], &[("src/s.php", None)]),
            row("an anonymous class", (1, 0), &[("src/ask.php", "function f(): object { return new class { use A; use B; }; }"), A, B], &[to("src/b.php", "trait B { public string $p; }")]),
        ],
    );
}

/// A computed member name's class is declared in another file (issue #1190): its
/// `__toString`, its `final`, its parent and its kind decide whether the name converts.
#[test]
fn a_class_that_gains_or_loses_to_string_walks_the_file_naming_a_property_by_it() {
    const ASK: (&str, &str) = ("src/ask.php", "function ask(\\stdClass $o, N $n): mixed { return $o->{$n}; }");
    const CALL: (&str, &str) = ("src/ask.php", "function ask(\\stdClass $o, N $n): mixed { return $o->{$n}(); }");
    const N: (&str, &str) = ("src/n.php", "final class N {}");
    const STR: (&str, &str) = ("src/n.php", "final class N { function __toString(): string { return ''; } }");
    let to = |body| [("src/n.php", Some(body))];
    let below = ("src/n.php", "final class N extends P {}");
    let p = ("src/p.php", "class P {}");
    warm_equals_fresh(
        "a_class_that_gains_or_loses_to_string_walks_the_file_naming_a_property_by_it",
        &[
            row("gains __toString", (1, 0), &[ASK, N], &to(STR.1)),
            row("loses __toString", (0, 1), &[ASK, STR], &to(N.1)),
            row("a method name does not care", (1, 1), &[CALL, N], &to(STR.1)),
            row("opened", (1, 0), &[ASK, N], &to("class N {}")),
            row("becomes an enum", (0, 1), &[ASK, STR], &to("enum N { case A; }")),
            row("the parent gains it", (1, 0), &[ASK, below, p], &[("src/p.php", Some("class P { function __toString(): string { return ''; } }"))]),
            row("the parent goes", (1, 0), &[ASK, below, p], &[("src/p.php", None)]),
            row("a trait of it gains it", (1, 0), &[ASK, ("src/n.php", "final class N { use U; }"), ("src/u.php", "trait U {}")], &[("src/u.php", Some("trait U { function __toString(): string { return ''; } }"))]),
            // `class.undefined` takes its place.
            row("the class a static name is asked of goes", (1, 1), &[("src/ask.php", "function ask(N $n): mixed { return X::{$n}(); }"), N, ("src/x.php", "class X {}")], &[("src/x.php", None)]),
        ],
    );
}

/// The file asking never names the class: it comes to it through what another file declares
/// (issue #1316). Every row edits the class, or a name on the way, and not the file between.
#[test]
fn a_class_reached_through_another_file_walks_the_file_asking() {
    const RUN: (&str, &str) = ("src/ask.php", "function ask(): void { $o = mk(); $o->extra(); }");
    const K: (&str, &str) = ("src/k.php", "final class K { function extra(): void {} }");
    const MK: (&str, &str) = ("src/mk.php", "function mk(): K { return new K(); }");
    const GONE: &[(&str, Option<&str>)] = &[("src/k.php", Some("final class K {}"))];
    let mk = |body| ("src/mk.php", body);
    let method = ("src/ask.php", "function ask(F $f): void { $o = $f->mk(); $o->extra(); }");
    let strict = |body| ("src/ask.php", body);
    warm_equals_fresh(
        "a_class_reached_through_another_file_walks_the_file_asking",
        &[
            row("function return", (0, 1), &[RUN, MK, K], GONE),
            row("nullable return", (0, 1), &[RUN, mk("function mk(): ?K { return new K(); }"), K], GONE),
            row("docblock return", (0, 1), &[RUN, mk("/** @return K */ function mk() { return u(); }"), K], GONE),
            row("method return", (0, 1), &[method, mk("final class F { function mk(): K { return new K(); } }"), K], GONE),
            row(
                "static method return",
                (0, 1),
                &[("src/ask.php", "function ask(): void { $o = F::mk(); $o->extra(); }"), mk("final class F { static function mk(): K { return new K(); } }"), K],
                GONE,
            ),
            row(
                "two calls deep",
                (0, 1),
                &[RUN, mk("function mk(): K { return mk2(); }"), ("src/mk2.php", "function mk2(): K { return new K(); }"), K],
                GONE,
            ),
            row(
                "static return in a parent",
                (0, 1),
                &[("src/ask.php", "function ask(): void { $o = K::mk(); $o->extra(); }"), mk("class P { static function mk(): static { return new static(); } function extra(): void {} }"), ("src/k.php", "final class K extends P {}")],
                &[("src/mk.php", Some("class P { static function mk(): static { return new static(); } }"))],
            ),
            row("the class loses its parent", (0, 1), &[RUN, MK, ("src/p.php", "class P { function extra(): void {} }"), ("src/k.php", "final class K extends P {}")], GONE),
            row("the parent loses it", (0, 1), &[RUN, MK, ("src/p.php", "class P { function extra(): void {} }"), ("src/k.php", "final class K extends P {}")], &[("src/p.php", Some("class P {}"))]),
            row("the class appears", (0, 1), &[RUN, MK, ("src/k.php", "final class K0 {}")], GONE),
            row("the class declared twice", (1, 0), &[RUN, MK, ("src/k.php", "final class K {}")], &[("src/k2.php", Some("class K {}"))]),
            row("the class declared twice under a condition", (1, 0), &[RUN, MK, ("src/k.php", "final class K {}")], &[("src/k2.php", Some("if (rand()) { class K {} }"))]),
            row(
                "alias retargeted",
                (0, 1),
                &[RUN, MK, ("src/k.php", "<?php\nclass_alias('App\\R1', 'App\\K');\n"), ("src/r.php", "final class R1 { function extra(): void {} } final class R2 {}")],
                &[("src/k.php", Some("<?php\nclass_alias('App\\R2', 'App\\K');\n"))],
            ),
            row(
                "the file between says another class",
                (0, 1),
                &[RUN, MK, K, ("src/j.php", "final class J {}")],
                &[("src/mk.php", Some("function mk(): J { return new J(); }"))],
            ),
            row(
                "a trait of a descendant, behind the return",
                (0, 1),
                &[("src/ask.php", "function ask(): void { $o = mk(); $o->extra(); }"), mk("function mk(): Base { return b(); }"), BASE, ("src/below.php", "class Below extends Base { use T; }"), ("src/t.php", "trait T { function extra(): void {} }")],
                &[("src/t.php", Some("trait T {}"))],
            ),
            row(
                "a class that obstructs, behind the return",
                (0, 1),
                &[RUN, mk("function mk(): Base { return b(); }"), BASE, ("src/x.php", "class X extends \\Vendor\\Missing {}")],
                &[("src/x.php", Some("class X {}"))],
            ),
            row(
                "a signature two calls down",
                (0, 0),
                &[
                    strict("<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction ask(): void { outer(1); }\n"),
                    ("src/outer.php", "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction outer($x) { inner($x); }\n"),
                    ("src/inner.php", "function inner(int $x): void {}"),
                ],
                &[("src/inner.php", Some("function inner(string $x): void {}"))],
            ),
            row(
                "strict_types of a body two calls down",
                (0, 0),
                &[strict("<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction ask(): void { outer(1); }\n"), ("src/outer.php", "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction outer($x) { return inner($x); }\n"), ("src/inner.php", "<?php /* a comment here... */ namespace App; function inner($x) { return \\strlen($x); }\n")],
                &[("src/inner.php", Some("<?php declare(strict_types=1); namespace App; function inner($x) { return \\strlen($x); }\n"))],
            ),
            row(
                "function import of a body two calls down",
                (0, 0),
                &[strict("<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction ask(): void { outer(1); }\n"), ("src/outer.php", "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction outer($x) { return inner($x); }\n"), ("src/lib.php", "<?php\nnamespace Lib;\nfunction one(int $x) {} function two(string $x) {}\n"), ("src/inner.php", "<?php declare(strict_types=1);\nnamespace App;\nuse function Lib\\one as f;\nfunction inner($x) { f($x); }\n")],
                &[("src/inner.php", Some("<?php declare(strict_types=1);\nnamespace App;\nuse function Lib\\two as f;\nfunction inner($x) { f($x); }\n"))],
            ),
            row(
                "class import of a body two calls down",
                (0, 0),
                &[strict("<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction ask(): void { outer(1); }\n"), ("src/outer.php", "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction outer($x) { return inner($x); }\n"), ("src/lib.php", "<?php\nnamespace Lib;\nfinal class One { static function f(int $x) {} } final class Two { static function f(string $x) {} }\n"), ("src/inner.php", "<?php declare(strict_types=1);\nnamespace App;\nuse Lib\\One as C;\nfunction inner($x) { C::f($x); }\n")],
                &[("src/inner.php", Some("<?php declare(strict_types=1);\nnamespace App;\nuse Lib\\Two as C;\nfunction inner($x) { C::f($x); }\n"))],
            ),
            row(
                "a function two calls down declared twice",
                (0, 0),
                &[
                    strict("<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction ask(): void { outer(1); }\n"),
                    ("src/outer.php", "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction outer($x) { inner($x); }\n"),
                    ("src/inner.php", "function inner(string $x): void {}"),
                ],
                &[("src/i2.php", Some("if (rand()) { function inner(int $x): void {} }"))],
            ),
        ],
    );
}

/// A descent makes eight calls, and the last body it walks reads the signature of a ninth
/// function: the file that starts the chain is walked when that signature moves.
#[test]
fn a_signature_at_the_end_of_the_deepest_descent_walks_the_file_asking() {
    const HEAD: &str = "<?php\ndeclare(strict_types=1);\nnamespace App;\n";
    if !spawn_or_skip("a_signature_at_the_end_of_the_deepest_descent_walks_the_file_asking") {
        return;
    }
    for calls in steins_infer::MAX_BINDING_DEPTH - 1..=steins_infer::MAX_BINDING_DEPTH + 1 {
        let tmp = TempDir::new("deepest");
        let mut files = write_skip_fixture(&tmp.dir);
        let dir = files[0].parent().expect("a fixture file has a directory").to_owned();
        let mut put = |name: String, body: String| {
            rewrite(&dir.join(&name), &format!("{HEAD}{body}\n"));
            if !files.contains(&dir.join(&name)) {
                files.push(dir.join(&name));
            }
        };
        put("ask.php".to_owned(), "function ask(): void { c1(1); }".to_owned());
        for i in 1..=calls {
            let next = if i == calls { "last".to_owned() } else { format!("c{}", i + 1) };
            put(format!("c{i}.php"), format!("function c{i}($x) {{ {next}($x); }}"));
        }
        put("last.php".to_owned(), "function last(int $x): void {}".to_owned());
        run(&tmp.dir, &tmp.dir, &files);
        rewrite(&dir.join("last.php"), &format!("{HEAD}function last(string $x): void {{}}\n"));
        let warm = run(&tmp.dir, &tmp.dir, &files);
        let bound = warm.findings.iter().filter(|d| d.path.ends_with(&format!("c{calls}.php")));
        let bound = bound.filter(|d| d.id == steins_infer::ID).count();
        let deepest = calls <= steins_infer::MAX_BINDING_DEPTH;
        assert_eq!(bound, usize::from(deepest), "{calls}: {:#?}", warm.findings);
        assert!(warm.report.walk.replayed > 0, "{calls}: {:#?}", warm.report.notes);
        let fresh = TempDir::new("deepest-fresh");
        assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh.dir, &files).findings));
    }
}

/// Calls that follow one another in one body each start from its depth, so a chain of
/// factories puts a class any number of files away from the file that comes to hold it.
#[test]
fn a_class_behind_a_chain_of_factories_walks_the_file_asking() {
    const HEAD: &str = "<?php\ndeclare(strict_types=1);\nnamespace App;\n";
    if !spawn_or_skip("a_class_behind_a_chain_of_factories_walks_the_file_asking") {
        return;
    }
    let mut failed: Vec<String> = Vec::new();
    for (calls, factories) in [(7, 1), (7, 3), (1, 9), (0, 10), (0, 20)] {
        for (edit, class, id) in [
            ("signature", "final class K { function s(string $x): void {} }", steins_infer::ID),
            ("lost member", "final class K {}", "call.undefined-method"),
        ] {
            let tmp = TempDir::new("factories");
            let mut files = write_skip_fixture(&tmp.dir);
            let dir = files[0].parent().expect("a fixture file has a directory").to_owned();
            let mut put = |name: String, body: String| {
                rewrite(&dir.join(&name), &format!("{HEAD}{body}\n"));
                files.push(dir.join(&name));
            };
            let mut last = "$v1 = new F1;".to_owned();
            for i in 1..=factories {
                let next = if i == factories { "K".to_owned() } else { format!("F{}", i + 1) };
                let mk = format!("function mk(): {next} {{ return new {next}; }}");
                put(format!("f{i}.php"), format!("final class F{i} {{ {mk} }}"));
                last.push_str(&format!(" $v{} = $v{i}->mk();", i + 1));
            }
            last.push_str(&format!(" $v{}->s($x);", factories + 1));
            for i in 1..=calls {
                let body = if i == calls { last.clone() } else { format!("c{}($x);", i + 1) };
                put(format!("c{i}.php"), format!("function c{i}($x) {{ {body} }}"));
            }
            let ask = if calls == 0 { format!("$x = 1; {last}") } else { "c1(1);".to_owned() };
            put("ask.php".to_owned(), format!("function ask(): void {{ {ask} }}"));
            put("k.php".to_owned(), "final class K { function s(int $x): void {} }".to_owned());
            let count = |findings: &[Diagnostic]| findings.iter().filter(|d| d.id == id).count();
            let before = count(&run(&tmp.dir, &tmp.dir, &files).findings);
            rewrite(&dir.join("k.php"), &format!("{HEAD}{class}\n"));
            let warm = run(&tmp.dir, &tmp.dir, &files);
            let store = TempDir::new("factories-fresh");
            let fresh = run(&tmp.dir, &store.dir, &files);
            let row = format!("{calls} calls, {factories} factories, {edit}");
            if count(&fresh.findings) <= before {
                failed.push(format!("{row}: a fresh run has no finding for the edit"));
            }
            if warm.report.walk.replayed == 0 {
                failed.push(format!("{row}: nothing replayed"));
            }
            if canon(warm.findings) != canon(fresh.findings) {
                failed.push(format!("{row}: STALE"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The cost side of the same: with one class that obstructs already there, as a project
/// with a vendor tree mostly has, an edit that brings another or edits the first walks no
/// file that asks.
#[test]
fn an_edit_that_leaves_enumeration_obstructed_replays_the_file_asking() {
    if !spawn_or_skip("an_edit_that_leaves_enumeration_obstructed_replays_the_file_asking") {
        return;
    }
    let tmp = TempDir::new("obstructed");
    let mut files = write_skip_fixture(&tmp.dir);
    let dir = files[0].parent().expect("a fixture file has a directory").to_owned();
    for (name, body) in [
        ("ask.php", ASK.1),
        ("base.php", BASE.1),
        ("v.php", "class V extends \\Vendor\\Missing {}"),
        ("w.php", "class W extends \\Vendor\\Gone {}"),
        ("x.php", "class X {}"),
    ] {
        files.push(dir.join(name));
        rewrite(&dir.join(name), &format!("<?php\nnamespace App;\n{body}\n"));
    }
    run(&tmp.dir, &tmp.dir, &files);
    for body in [
        "class X extends \\Vendor\\Missing {}",
        "class X extends \\Vendor\\Other { function f(): int { return 1; } }",
        "class X {}",
    ] {
        rewrite(&dir.join("x.php"), &format!("<?php\nnamespace App;\n{body}\n"));
        let warm = run(&tmp.dir, &tmp.dir, &files);
        assert_eq!(warm.report.walk.walked, 1, "{body}: {:#?}", warm.report.notes);
        let fresh_store = TempDir::new("obstructed-fresh");
        assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
    }
}

/// That anything of the project says `never` is a fact every file's marks may rest on, for a
/// callee it cannot name (ADR-0109 §2.1): the first one another file declares, and the last
/// one it drops, walk the asking file again.
#[test]
fn the_first_never_of_the_project_walks_the_file_calling_a_value() {
    if !spawn_or_skip("the_first_never_of_the_project_walks_the_file_calling_a_value") {
        return;
    }
    let tmp = TempDir::new("skip-first-never");
    let mut files = write_skip_fixture(&tmp.dir);
    let dir = files[0].parent().expect("a fixture file has a directory").to_owned();
    files.push(dir.join("value.php"));
    rewrite(
        &dir.join("value.php"),
        "<?php\ndeclare(strict_types=1);\nnamespace App;\nfunction needs(string $s): void {}\n\
         function calls(int $v, callable $f): void { $f(); needs($v); }\n",
    );
    files.push(dir.join("other.php"));
    let without = "<?php\nnamespace App;\n";
    for (step, never) in [without, "<?php\nnamespace App;\n$z = fn (): never => exit;\n", without]
        .into_iter()
        .enumerate()
    {
        rewrite(&dir.join("other.php"), never);
        let found = run(&tmp.dir, &tmp.dir, &files).findings;
        let definite =
            found.iter().any(|d| d.path.ends_with("value.php") && d.id == steins_infer::ID);
        assert_eq!(definite, step != 1, "step {step}: {found:#?}");
        let fresh_store = TempDir::new("skip-first-never-fresh");
        assert_eq!(canon(found), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
    }
}

/// A class with a `@mixin` tag is not followed to what the tag names (ADR-0109 §2.1): the
/// names answer for it, so an edit of the target's class leaves the caller as a cold run has it.
#[test]
fn a_mixin_target_that_turns_never_replays_nothing_stale() {
    if !spawn_or_skip("a_mixin_target_that_turns_never_replays_nothing_stale") {
        return;
    }
    for tag in ["@mixin", "@phpstan-mixin", "@psalm-mixin"] {
        let tmp = TempDir::new("skip-mixin");
        let mut files = write_skip_fixture(&tmp.dir);
        let dir = files[0].parent().expect("a fixture file has a directory").to_owned();
        let php = |body: &str| format!("<?php\ndeclare(strict_types=1);\nnamespace App;\n{body}\n");
        let mut write = |name: &str, body: &str| {
            let path = dir.join(name);
            rewrite(&path, &php(body));
            if !files.contains(&path) {
                files.push(path);
            }
        };
        write(
            "caller.php",
            "function needs(string $s): void {}\n\
             function calls(int $v): void { (new M)->doc(); needs($v); }",
        );
        write(
            "mixed.php",
            &format!(
                "/** {tag} Target */ class M {{\n\
                 function __call($n, $a) {{ (new Target)->$n(); }} }}"
            ),
        );
        write("other.php", "class Other { function doc(): never { exit; } }");
        write("target.php", "class Target { function doc() {} }");
        let run_all = |files: &[_]| {
            let found = run(&tmp.dir, &tmp.dir, files).findings;
            let fresh = TempDir::new("skip-mixin-fresh");
            assert_eq!(canon(found.clone()), canon(run(&tmp.dir, &fresh.dir, files).findings));
            let of_caller = found.iter().filter(|d| d.path.ends_with("caller.php"));
            of_caller.map(|d| d.id).collect::<Vec<_>>()
        };
        let marked = vec![steins_infer::TYPE_MAYBE_ARGUMENT_MISMATCH_ID];
        assert_eq!(run_all(&files), marked, "{tag}");
        for target in ["function doc(): never { exit; }", "function doc() {}"] {
            rewrite(&dir.join("target.php"), &php(&format!("class Target {{ {target} }}")));
            assert_eq!(run_all(&files), marked, "{tag}: {target}");
        }
    }
}

/// Change is file-level, not semantic: a callee edit that moves only line
/// numbers still walks its caller, and the caller's descent-provenance message
/// follows the callee's new line. This is slice A's vendor-whitespace oracle,
/// re-asserted with skipping active.
#[test]
fn a_line_only_callee_edit_still_walks_the_caller() {
    if !spawn_or_skip("a_line_only_callee_edit_still_walks_the_caller") {
        return;
    }
    let tmp = TempDir::new("skip-provenance");
    let files = write_fixture(&tmp.dir);
    let vendor_path = files[1].to_string_lossy().into_owned();
    let names_origin = |findings: &[Diagnostic], line: u32| {
        findings.iter().any(|d| {
            d.path.ends_with("app.php")
                && d.message.contains("via echo at ")
                && d.message.contains(&format!("{vendor_path} line {line}"))
        })
    };

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert!(names_origin(&cold.findings, 3), "{:#?}", cold.findings);

    // Whitespace only: every declaration and origin in the callee moves down a
    // line, and nothing means anything different.
    let text = std::fs::read_to_string(&files[1]).unwrap();
    rewrite(&files[1], &text.replacen("<?php\n", "<?php\n\n", 1));

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert!(
        names_origin(&warm.findings, 4),
        "the caller replayed a message naming the callee's old line: {:#?}",
        warm.findings
    );
    let fresh_store = TempDir::new("skip-provenance-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// A whole-universe verdict moving walks everything — priced coarsely on
/// purpose. An `eval` appearing anywhere flips the dam's names-clear bit, which
/// every absence ladder in every file reads.
#[test]
fn a_dam_flip_walks_every_file() {
    if !spawn_or_skip("a_dam_flip_walks_every_file") {
        return;
    }
    let tmp = TempDir::new("skip-dam");
    let files = write_skip_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert!(cold.report.generation.is_some());

    // Prove the fixture would otherwise skip: an untouched warm run replays.
    let untouched = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(untouched.report.walk.replayed, files.len(), "the baseline must skip everything");

    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { eval($s); return $s; }\n",
    );
    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(warm.report.walk.replayed, 0, "a dam flip must walk everything");
    assert_eq!(warm.report.walk.walked, files.len());

    let fresh_store = TempDir::new("skip-dam-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// An untouched tree skips every walk — the shape the M5 target is aimed at —
/// and still produces the cold findings byte for byte.
#[test]
fn an_untouched_tree_replays_every_walk() {
    if !spawn_or_skip("an_untouched_tree_replays_every_walk") {
        return;
    }
    let tmp = TempDir::new("skip-no-change");
    let files = write_skip_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(warm.report.walk.walked, 0, "notes: {:#?}", warm.report.notes);
    assert_eq!(warm.report.walk.replayed, files.len());
    assert_eq!(canon(warm.findings), canon(cold.findings));
}

// ---------------------------------------------------------------------------
// Issue #510: the delta is file-granular, not package-granular.
//
// One package, four files, no vendor tree — the ordinary shape of a
// first-party repo, and the shape where a package-granular delta degenerates:
// any edit puts every name the package declares into the delta, so every file
// that names anything at all is affected. `sibling.php` is the discriminator.
// It names `otherFn` — a declaration of its own package, in a file that did
// not move — so a package-granular delta walks it and a file-granular one does
// not.
// ---------------------------------------------------------------------------

const DELTA_APP: &str = "<?php\n\
    namespace App;\n\
    function appMain(): string { return helper(\"x\"); }\n";

const DELTA_HELPER: &str = "<?php\n\
    namespace App;\n\
    function helper(string $s): string { return strtoupper($s); }\n";

/// Names `otherFn`, whose declaration is in another file of this same package
/// and never moves — and `missingHere`, which nothing declares, so the block
/// this file replays carries a real absence finding rather than nothing.
const DELTA_SIBLING: &str = "<?php\n\
    namespace App;\n\
    function siblingMain(): int { missingHere(); return otherFn(); }\n";

const DELTA_OTHER: &str = "<?php\n\
    namespace App;\n\
    function otherFn(): int { return 1; }\n";

const DELTA_COMPOSER_JSON: &str =
    r#"{"name": "fixture/delta", "autoload": {"psr-4": {"App\\": "src/"}}}"#;

const DELTA_COMPOSER_LOCK: &str = r#"{"packages": [], "packages-dev": []}"#;

/// Write the one-package fixture; returns the files in universe-slot order.
fn write_delta_fixture(root: &Path) -> Vec<PathBuf> {
    let write = |rel: &str, content: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.json", DELTA_COMPOSER_JSON);
    write("composer.lock", DELTA_COMPOSER_LOCK);
    write("src/app.php", DELTA_APP);
    write("src/helper.php", DELTA_HELPER);
    write("src/other.php", DELTA_OTHER);
    write("src/sibling.php", DELTA_SIBLING);
    vec![
        root.join("src/app.php"),
        root.join("src/helper.php"),
        root.join("src/other.php"),
        root.join("src/sibling.php"),
    ]
}

/// The tightening (issue #510). An edit to `helper.php` walks the file that
/// changed and the file that names it — and **replays the two files of the
/// same package that name only declarations which did not move**. That last
/// clause is what a package-granular delta cannot do: `sibling.php` names
/// `otherFn`, so the whole package's key set pulls it in, and in a one-package
/// project the whole universe with it.
#[test]
fn an_edit_replays_a_sibling_naming_only_unmoved_declarations() {
    if !spawn_or_skip("an_edit_replays_a_sibling_naming_only_unmoved_declarations") {
        return;
    }
    let tmp = TempDir::new("delta-per-file");
    let files = write_delta_fixture(&tmp.dir);
    assert_eq!(files.len(), 4);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert_eq!(cold.report.packages.len(), 1, "one package is the point of this fixture");
    assert_eq!(cold.report.walk.walked, files.len());

    // The whole universe is one package, so the fingerprint of every file's
    // package moves; only helper.php's bytes do.
    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n",
    );

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    // helper.php walks because it changed, app.php because `f:app\helper` — a
    // name the changed file sites — is in its footprint. other.php names
    // nothing and sibling.php names only `otherFn` and `missingHere`, neither
    // of which any changed file declares in either generation.
    assert_eq!(
        (warm.report.walk.walked, warm.report.walk.replayed),
        (2, 2),
        "notes: {:#?}",
        warm.report.notes
    );

    let fresh_store = TempDir::new("delta-per-file-fresh");
    assert_eq!(
        canon(warm.findings),
        canon(run(&tmp.dir, &fresh_store.dir, &files).findings),
        "a replayed file diverged from a fresh cold run"
    );
}

/// Issue #512: the provenance gate is per **file**, so an edit to one file of
/// a package leaves its siblings *loaded* while the edited file parses. Before
/// the gate moved down a level this package reported `parsed == files` — one
/// changed file refused the whole artifact and every file of the package
/// re-parsed, which in a one-package project is the whole universe.
#[test]
fn an_edit_parses_the_edited_file_and_loads_its_siblings() {
    if !spawn_or_skip("an_edit_parses_the_edited_file_and_loads_its_siblings") {
        return;
    }
    let tmp = TempDir::new("per-file-load");
    let files = write_delta_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert_eq!(cold.report.packages.len(), 1, "one package is the point of this fixture");
    assert_eq!(cold.report.packages[0].parsed, files.len(), "a cold build parses everything");

    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n",
    );

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let pkg = &warm.report.packages[0];
    assert_eq!(
        (pkg.loaded, pkg.parsed),
        (3, 1),
        "only the edited file may re-parse; notes: {:#?}",
        warm.report.notes
    );
    assert_eq!(pkg.loaded + pkg.parsed, pkg.files, "the counts must still tile the package");
    assert!(pkg.is_mixed(), "a package that both loaded and parsed reports as mixed");
    assert_eq!(pkg.disposition, "mixed (changed files reparsed)");
    // And #511's tightening is undisturbed: the walk is still proportional to
    // the edit, not to the package.
    assert_eq!(
        (warm.report.walk.walked, warm.report.walk.replayed),
        (2, 2),
        "notes: {:#?}",
        warm.report.notes
    );

    let fresh_store = TempDir::new("per-file-load-fresh");
    assert_eq!(
        canon(warm.findings),
        canon(run(&tmp.dir, &fresh_store.dir, &files).findings),
        "a per-file load diverged from a fresh cold run"
    );
}

/// A file **removed** from a package: every survivor loads (its own bytes did
/// not move) and the package parses nothing at all — so the name delta cannot
/// key on "this package parsed something". It keys on the package's own source
/// fingerprint, which the removal moved, and the caller of the removed
/// declaration is walked and loses its resolution.
#[test]
fn a_removed_file_walks_the_caller_though_the_package_parses_nothing() {
    if !spawn_or_skip("a_removed_file_walks_the_caller_though_the_package_parses_nothing") {
        return;
    }
    let tmp = TempDir::new("per-file-removal");
    let all = write_delta_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &all);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    let names_absent = |findings: &[Diagnostic], needle: &str| {
        findings.iter().any(|d| d.path.ends_with("sibling.php") && d.message.contains(needle))
    };
    assert!(!names_absent(&cold.findings, "otherFn"), "the tripwire is armed: {:#?}", cold.findings);

    // `other.php` leaves the universe; `sibling.php`, which calls `otherFn()`,
    // does not change a byte.
    std::fs::remove_file(&all[2]).unwrap();
    let files: Vec<PathBuf> = [&all[0], &all[1], &all[3]].into_iter().cloned().collect();

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    let pkg = &warm.report.packages[0];
    assert_eq!(
        (pkg.loaded, pkg.parsed),
        (3, 0),
        "every surviving file's own bytes are unmoved: {:#?}",
        warm.report.notes
    );
    assert!(
        names_absent(&warm.findings, "otherFn"),
        "the removed declaration's caller replayed a stale resolution: {:#?}",
        warm.findings
    );
    let fresh_store = TempDir::new("per-file-removal-fresh");
    assert_eq!(
        canon(warm.findings),
        canon(run(&tmp.dir, &fresh_store.dir, &files).findings),
        "a removal diverged from a fresh cold run"
    );
}

/// The mixed package publishes an artifact the *next* run can load whole: the
/// rebuilt shard, trace and provenance record describe the trees in hand, not
/// the ones the edit invalidated. A second warm run over the settled tree is
/// the check that a mixed publish left nothing stale behind.
#[test]
fn a_mixed_package_republishes_an_artifact_that_loads_whole() {
    if !spawn_or_skip("a_mixed_package_republishes_an_artifact_that_loads_whole") {
        return;
    }
    let tmp = TempDir::new("per-file-republish");
    let files = write_delta_fixture(&tmp.dir);
    run(&tmp.dir, &tmp.dir, &files);
    rewrite(
        &files[1],
        "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n",
    );
    let mixed = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!((mixed.report.packages[0].loaded, mixed.report.packages[0].parsed), (3, 1));

    let settled = run(&tmp.dir, &tmp.dir, &files);
    let pkg = &settled.report.packages[0];
    assert_eq!(
        (pkg.loaded, pkg.parsed),
        (pkg.files, 0),
        "the mixed run's artifact did not serve the next run: {:#?}",
        settled.report.notes
    );
    assert_eq!(pkg.disposition, "loaded");
    assert_eq!(settled.report.walk.walked, 0, "notes: {:#?}", settled.report.notes);
    let fresh_store = TempDir::new("per-file-republish-fresh");
    assert_eq!(canon(settled.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// The other direction: an edit to a file **nothing names** walks that file
/// alone. Under a package-granular delta the edit still moved every name the
/// package declares, so `app.php` was walked for naming `helper` — a
/// declaration in a file that did not move.
#[test]
fn an_edit_nothing_names_walks_only_the_edited_file() {
    if !spawn_or_skip("an_edit_nothing_names_walks_only_the_edited_file") {
        return;
    }
    let tmp = TempDir::new("delta-unnamed");
    let files = write_delta_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);

    // `siblingMain` is called by nothing, so no footprint and no call edge
    // reaches this file.
    rewrite(
        &files[3],
        "<?php\nnamespace App;\nfunction siblingMain(): int { missingHere(); return otherFn() + 1; }\n",
    );

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(
        (warm.report.walk.walked, warm.report.walk.replayed),
        (1, 3),
        "notes: {:#?}",
        warm.report.notes
    );
    let fresh_store = TempDir::new("delta-unnamed-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// The two members that had no site when #510 was filed — the constants and
/// the `class_alias` edges — have one now, because measurement asked. So a
/// file that names an alias and a constant replays through an edit elsewhere
/// in their package, and still walks when the file that *writes* them moves.
#[test]
fn an_alias_and_a_constant_answer_for_the_file_that_writes_them() {
    if !spawn_or_skip("an_alias_and_a_constant_answer_for_the_file_that_writes_them") {
        return;
    }
    let tmp = TempDir::new("delta-sited-aliases");
    let write = |rel: &str, content: &str| {
        let path = tmp.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.json", DELTA_COMPOSER_JSON);
    write("composer.lock", DELTA_COMPOSER_LOCK);
    write("src/edited.php", "<?php\nnamespace App;\nfunction unrelated(): int { return 1; }\n");
    write(
        "src/legacy.php",
        "<?php\nnamespace App;\nconst SIZE = 2;\nclass_alias('App\\\\Thing', 'App\\\\LegacyThing');\n",
    );
    write("src/thing.php", "<?php\nnamespace App;\nclass Thing { public int $n = 1; }\n");
    write(
        "src/user.php",
        "<?php\nnamespace App;\nfunction useIt(\\App\\LegacyThing $t): int { return $t->n + SIZE; }\n",
    );
    let files: Vec<PathBuf> = ["edited", "legacy", "thing", "user"]
        .iter()
        .map(|name| tmp.dir.join(format!("src/{name}.php")))
        .collect();

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);

    // The positive control: the file that writes the alias and the constant
    // moves, so the file that names them is walked.
    rewrite(
        &files[1],
        "<?php\nnamespace App;\nconst SIZE = 3;\nclass_alias('App\\\\Thing', 'App\\\\LegacyThing');\n",
    );
    let moved = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(
        (moved.report.walk.walked, moved.report.walk.replayed),
        (2, 2),
        "notes: {:#?}",
        moved.report.notes
    );

    // And the tightening: an edit elsewhere in the same package leaves that
    // file replaying. Site-less, both the alias ends and `k:App\SIZE` would be
    // in every edit's delta and user.php would walk with them.
    rewrite(&files[0], "<?php\nnamespace App;\nfunction unrelated(): int { return 2; }\n");
    let elsewhere = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(
        (elsewhere.report.walk.walked, elsewhere.report.walk.replayed),
        (1, 3),
        "notes: {:#?}",
        elsewhere.report.notes
    );

    let fresh_store = TempDir::new("delta-sited-aliases-fresh");
    assert_eq!(canon(elsewhere.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

/// The tightened leg under the verifier: both edits re-run with every file
/// walked anyway, every would-be skip graded against its fresh walk. A
/// tightening is only worth having if this is what it grades to.
#[test]
fn the_paranoid_verifier_grades_the_tightened_delta_clean() {
    if !spawn_or_skip("the_paranoid_verifier_grades_the_tightened_delta_clean") {
        return;
    }
    let scenarios: [(&str, usize, &str); 3] = [
        ("no-change", 1, DELTA_HELPER),
        (
            "named-callee",
            1,
            "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n",
        ),
        (
            "unnamed-file",
            3,
            "<?php\nnamespace App;\nfunction siblingMain(): int { missingHere(); return otherFn() + 1; }\n",
        ),
    ];
    for (tag, slot, content) in scenarios {
        let tmp = TempDir::new(&format!("delta-paranoid-{tag}"));
        let files = write_delta_fixture(&tmp.dir);
        let cold = run_paranoid(&tmp.dir, &tmp.dir, &files);
        assert!(cold.report.walk.divergences.is_empty(), "{tag}: cold");

        rewrite(&files[slot], content);
        let warm = run_paranoid(&tmp.dir, &tmp.dir, &files);
        assert_eq!(warm.report.mode, GenerationMode::Warm, "{tag}");
        assert_eq!(warm.report.walk.walked, files.len(), "{tag}: paranoid walks everything");
        assert!(
            warm.report.walk.divergences.is_empty(),
            "{tag}: the tightened delta let a stale block through: {:#?}",
            warm.report.walk.divergences
        );
        assert!(warm.report.walk.would_skip > 0, "{tag}: nothing was graded");
        let fresh_store = TempDir::new(&format!("delta-paranoid-{tag}-fresh"));
        assert_eq!(
            canon(warm.findings),
            canon(run(&tmp.dir, &fresh_store.dir, &files).findings),
            "{tag}"
        );
    }
}

// ---------------------------------------------------------------------------
// The paranoid verifier, over the same fixtures.
// ---------------------------------------------------------------------------

/// Every skipping scenario re-run with the verifier on: every file is walked
/// anyway, every would-be skip is graded against its fresh walk, and no
/// divergence is found. This is the instrument a corpus run uses, exercised at
/// fixture scale in CI — and the assertion that it *graded* something is as
/// load bearing as the assertion that it found nothing.
#[test]
fn the_paranoid_verifier_grades_every_scenario_clean() {
    if !spawn_or_skip("the_paranoid_verifier_grades_every_scenario_clean") {
        return;
    }
    let scenarios: Vec<(&str, Option<(usize, &str)>)> = vec![
        ("no-change", None),
        (
            "first-party-edit",
            Some((1, "<?php\nnamespace App;\nfunction helper(string $s): string { return strtolower($s); }\n")),
        ),
        ("removed-symbol", Some((1, "<?php\nnamespace App;\n"))),
        (
            "line-shift",
            Some((1, "<?php\n\nnamespace App;\nfunction helper(string $s): string { return strtoupper($s); }\n")),
        ),
        (
            "new-symbol",
            Some((2, "<?php\nnamespace Leaf;\nfunction leafOnly(): int { return 41 + 1; }\nfunction extra(): int { return 1; }\n")),
        ),
        (
            "dam-flip",
            Some((1, "<?php\nnamespace App;\nfunction helper(string $s): string { eval($s); return $s; }\n")),
        ),
    ];
    for (tag, edit) in scenarios {
        let tmp = TempDir::new(&format!("paranoid-{tag}"));
        let files = write_skip_fixture(&tmp.dir);
        let cold = run_paranoid(&tmp.dir, &tmp.dir, &files);
        assert!(cold.report.walk.paranoid, "{tag}: the verifier did not run");
        assert!(
            cold.report.walk.divergences.is_empty(),
            "{tag}: cold: {:#?}",
            cold.report.walk.divergences
        );

        if let Some((slot, content)) = edit {
            rewrite(&files[slot], content);
        }
        let warm = run_paranoid(&tmp.dir, &tmp.dir, &files);
        assert_eq!(warm.report.mode, GenerationMode::Warm, "{tag}");
        assert_eq!(warm.report.walk.walked, files.len(), "{tag}: paranoid walks everything");
        assert_eq!(warm.report.walk.replayed, 0, "{tag}: paranoid keeps the walked answer");
        assert!(
            warm.report.walk.divergences.is_empty(),
            "{tag}: the affected set let a stale block through: {:#?}",
            warm.report.walk.divergences
        );
        // A verifier that graded nothing proved nothing about this scenario.
        // The dam flip is the one shape where zero is the right answer: the
        // whole-universe leg refuses every row before the affected set is
        // consulted at all.
        if tag == "dam-flip" {
            assert_eq!(warm.report.walk.would_skip, 0, "{tag}");
        } else {
            assert!(warm.report.walk.would_skip > 0, "{tag}: nothing was graded");
        }

        // And a paranoid run's findings are still a cold run's findings.
        let fresh_store = TempDir::new(&format!("paranoid-{tag}-fresh"));
        assert_eq!(
            canon(warm.findings),
            canon(run(&tmp.dir, &fresh_store.dir, &files).findings),
            "{tag}"
        );
    }
}

/// The verifier catches what it exists to catch. A persisted block doctored to
/// carry a message the walk does not produce is exactly the shape a missing
/// affected-set leg would have; paranoid mode names the file and the finding
/// instead of shipping it, and the run's own findings stay the walked ones.
#[test]
fn the_paranoid_verifier_names_a_planted_divergence() {
    if !spawn_or_skip("the_paranoid_verifier_names_a_planted_divergence") {
        return;
    }
    let tmp = TempDir::new("paranoid-planted");
    let files = write_skip_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    let hex = cold.report.generation.clone().expect("the cold build publishes");
    assert!(!cold.findings.is_empty(), "the fixture must produce a finding to doctor");

    // The walk blocks live in the generation's `summaries` sidecar (issue
    // #519), one container holding one section, so planting a divergence is a
    // byte patch of a message string — no writer needed, and nothing any
    // *artifact* holds moves. Patching an artifact's own trace or contract
    // payload instead would move the walk and the replay together and prove
    // nothing. The word comes from app.php's `call.undefined-function`
    // message — a *walk* finding, and so one a block actually holds (the effect
    // and throw passes are whole-universe and are never persisted).
    let artifact = tmp.dir.join(".steins").join("gen").join(&hex).join("summaries");
    let bytes = std::fs::read(&artifact).expect("the generation sidecar is on disk");
    let needle = b"lateBound";
    let at = bytes
        .windows(needle.len())
        .rposition(|w| w == needle)
        .expect("the persisted blocks carry the absence finding's message");
    let mut doctored = bytes.clone();
    doctored[at..at + needle.len()].copy_from_slice(b"lateBounD");
    std::fs::write(&artifact, doctored).unwrap();

    let warm = run_paranoid(&tmp.dir, &tmp.dir, &files);
    assert!(
        !warm.report.walk.divergences.is_empty(),
        "the planted divergence went unnoticed: {:#?}",
        warm.report.notes
    );
    let named = warm.report.walk.divergences[0].to_string();
    assert!(named.contains("app.php"), "the divergence must name the file: {named}");
    assert!(named.contains("lateBoun"), "the divergence must name the finding: {named}");
    // The walked answer is what the run reports, so a poisoned block is a loud
    // note and never a wrong finding.
    let fresh_store = TempDir::new("paranoid-planted-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh_store.dir, &files).findings));
}

// ---------------------------------------------------------------------------
// Issue #516: a warm run decodes a tree only for a file something reaches.
//
// The fixture is deliberately free of the three things whose *reporting* pass
// cannot be summarized — no `@throws`, no effect envelope, no purity-bearing
// docblock — because those passes emit from a declaration's own docblock and
// are therefore gated per file rather than answered from a summary. What it
// does carry is a walk finding in every file, so the replay path has something
// to replay and the counters are not trivially zero.
// ---------------------------------------------------------------------------

const QUIET_APP: &str = "<?php\n\
    namespace App;\n\
    function width(int $w): int { return $w; }\n\
    function callIt(): int { return width(\"nope\"); }\n";

const QUIET_HELPER: &str = "<?php\n\
    namespace App;\n\
    function helper(string $s): string { return \\strtoupper($s); }\n\
    function alsoWrong(): int { return width(\"nope\"); }\n";

const QUIET_LEAF: &str = "<?php\n\
    namespace Leaf;\n\
    function leafOnly(): int { return \\intdiv(41, \"1\"); }\n";

fn write_quiet_fixture(root: &Path) -> Vec<PathBuf> {
    let write = |rel: &str, content: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.json", SKIP_COMPOSER_JSON);
    write("composer.lock", COMPOSER_LOCK);
    write("src/app.php", QUIET_APP);
    write("src/helper.php", QUIET_HELPER);
    write("src/leaf.php", QUIET_LEAF);
    write("vendor/acme/lib/src/lib.php", VENDOR_LIB);
    vec![
        root.join("src/app.php"),
        root.join("src/helper.php"),
        root.join("src/leaf.php"),
        root.join("vendor/acme/lib/src/lib.php"),
    ]
}

fn decoded(outcome: &GenerationOutcome) -> usize {
    outcome.report.packages.iter().map(|pkg| pkg.decoded).sum()
}

/// **The point of the slice.** A warm rebuild over an untouched tree decodes
/// ZERO trees: every whole-universe phase reads the persisted per-file facts
/// instead, and no walk runs to reach one. The counters that already existed
/// keep their meaning — every file is still "loaded", none is "parsed" — and
/// `decoded` is what says the load never actually happened.
#[test]
fn a_warm_no_change_run_decodes_no_tree_at_all() {
    if !spawn_or_skip("a_warm_no_change_run_decodes_no_tree_at_all") {
        return;
    }
    let tmp = TempDir::new("no-decode");
    let files = write_quiet_fixture(&tmp.dir);

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    assert!(!cold.findings.is_empty(), "the fixture must produce walk findings");

    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(warm.report.walk.walked, 0, "notes: {:#?}", warm.report.notes);
    assert_eq!(warm.report.walk.replayed, files.len());
    for pkg in &warm.report.packages {
        assert_eq!(pkg.parsed, 0, "package {} reparsed", pkg.name);
        assert_eq!(pkg.loaded, pkg.files, "package {} did not serve from artifacts", pkg.name);
    }
    assert_eq!(decoded(&warm), 0, "a tree was decoded: {:#?}", warm.report.notes);
    assert_eq!(canon(warm.findings), canon(cold.findings));
}

/// And an edit decodes only what it reaches: the edited file, and the files
/// the affected set walks because of it. `leaf.php` names nothing any other
/// file declares, so nothing else is affected — and the two untouched
/// first-party files plus the vendor one keep their trees on disk.
#[test]
fn a_leaf_edit_decodes_only_the_files_it_reaches() {
    if !spawn_or_skip("a_leaf_edit_decodes_only_the_files_it_reaches") {
        return;
    }
    let tmp = TempDir::new("leaf-decode");
    let files = write_quiet_fixture(&tmp.dir);
    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);

    rewrite(
        &files[2],
        "<?php\nnamespace Leaf;\nfunction leafOnly(): int { return \\intdiv(42, \"1\"); }\n",
    );
    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(warm.report.walk.walked, 1, "notes: {:#?}", warm.report.notes);
    assert_eq!(warm.report.walk.replayed, files.len() - 1);
    // The edited file is re-parsed rather than decoded (its bytes moved), so
    // the decode counter stays at zero even here.
    assert_eq!(decoded(&warm), 0, "a tree was decoded: {:#?}", warm.report.notes);

    let fresh = TempDir::new("leaf-decode-fresh");
    assert_eq!(canon(warm.findings), canon(run(&tmp.dir, &fresh.dir, &files).findings));
}

/// A file whose docblock spells `@throws` is the one shape a summary cannot
/// answer for: the throw reporting pass emits from that docblock, so its tree
/// is decoded — and only its tree. Pinned so the gate's cost stays visible and
/// a later widening of it is a deliberate change.
#[test]
fn only_a_throws_declaring_file_costs_its_tree() {
    if !spawn_or_skip("only_a_throws_declaring_file_costs_its_tree") {
        return;
    }
    let tmp = TempDir::new("throws-decode");
    let files = write_quiet_fixture(&tmp.dir);
    std::fs::write(
        &files[1],
        "<?php\nnamespace App;\n/** @throws \\RuntimeException */\nfunction helper(string $s): string { throw new \\RuntimeException($s); }\n",
    )
    .unwrap();

    let cold = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(cold.report.mode, GenerationMode::Cold);
    let warm = run(&tmp.dir, &tmp.dir, &files);
    assert_eq!(warm.report.mode, GenerationMode::Warm);
    assert_eq!(warm.report.walk.walked, 0, "notes: {:#?}", warm.report.notes);
    assert_eq!(decoded(&warm), 1, "exactly the `@throws` file: {:#?}", warm.report.notes);
    assert_eq!(canon(warm.findings), canon(cold.findings));
}

/// The catalog's verified window (issue #1160): a `call.undefined-method` whose deletion
/// rides a catalog row every window minor declares. It reports when the declared floor
/// is a window minor and is demoted when it lies below the window.
const WINDOW_APP: &str = "<?php\n\
    namespace App;\n\
    class AppError extends \\RuntimeException {}\n\
    final class Plain {}\n\
    function k(AppError|Plain $x): void {\n\
    if ($x instanceof \\Throwable) { return; }\n\
    $x->ctx();\n\
    }\n";

fn window_composer_json(php: &str) -> String {
    format!(
        r#"{{"name": "fixture/window", "require": {{"php": "{php}", "acme/lib": "^1.0"}}, "autoload": {{"psr-4": {{"App\\": "src/"}}}}}}"#
    )
}

/// Moving the declared floor between two runs over one store moves the finding, and
/// each run equals a fresh cold run of the same tree (the A11 verdict and the walk
/// plan both read the analysis floor).
#[test]
fn a_declared_floor_change_between_runs_equals_a_fresh_cold_run() {
    if !spawn_or_skip("a_declared_floor_change_between_runs_equals_a_fresh_cold_run") {
        return;
    }
    let tmp = TempDir::new("window-floor");
    let write = |rel: &str, content: &str| {
        let path = tmp.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("composer.lock", COMPOSER_LOCK);
    write("src/app.php", WINDOW_APP);
    write("vendor/acme/lib/src/lib.php", VENDOR_LIB);
    let files = vec![tmp.dir.join("src/app.php"), tmp.dir.join("vendor/acme/lib/src/lib.php")];
    let undefined = |o: &GenerationOutcome| {
        o.findings.iter().filter(|d| d.id == steins_infer::CALL_UNDEFINED_METHOD_ID).count()
    };
    // A floor of 8.3 holds every runtime a test machine has, so the engine stays a
    // witness of the declared range in all three runs.
    let mut reported = Vec::new();
    for php in [">=8.4", ">=8.3", ">=8.4"] {
        write("composer.json", &window_composer_json(php));
        let warm = run(&tmp.dir, &tmp.dir, &files);
        let fresh = TempDir::new("window-floor-fresh");
        let cold = run(&tmp.dir, &fresh.dir, &files);
        reported.push(undefined(&warm));
        assert_eq!(canon(warm.findings), canon(cold.findings), "`{php}`");
    }
    let mut folder = steins_infer::SidecarFolder::enabled();
    let Some(minor) = steins_infer::Folder::php_minor(&mut folder) else { return };
    if steins_catalog::in_verified_window(minor, Some(minor)) {
        assert_eq!(reported, [1, 0, 1], "the window floor reports, a floor below it does not");
    }
}

/// How the asker reaches the callee of [`pipe_form`]'s rows.
struct Form {
    name: &'static str,
    /// The callee: `ff` the function, `st` the static method or `go` the instance method.
    callee: &'static str,
    /// What `ask` runs ahead of the call.
    before: &'static str,
    /// The written call and the pipe that is the same call.
    written: &'static str,
    pipe: &'static str,
}

const FORMS: &[Form] = &[
    Form { name: "function", callee: "ff", before: "", written: "ff('a')", pipe: "'a' |> ff(...)" },
    Form { name: "static", callee: "st", before: "", written: "Lib::st('a')", pipe: "'a' |> Lib::st(...)" },
    Form { name: "new", callee: "go", before: "", written: "(new Lib)->go('a')", pipe: "'a' |> (new Lib)->go(...)" },
    Form { name: "local", callee: "go", before: "$o = new Lib; ", written: "$o->go('a')", pipe: "'a' |> $o->go(...)" },
    Form { name: "parameter", callee: "go", before: "", written: "$o->go('a')", pipe: "'a' |> $o->go(...)" },
    Form { name: "function result", callee: "go", before: "", written: "mk()->go('a')", pipe: "'a' |> mk()->go(...)" },
    Form { name: "static result", callee: "go", before: "", written: "Made::mk()->go('a')", pipe: "'a' |> Made::mk()->go(...)" },
    Form { name: "parent", callee: "st", before: "", written: "parent::st('a')", pipe: "'a' |> parent::st(...)" },
    Form { name: "callable value", callee: "st", before: "$f = Lib::st(...); ", written: "$f('a')", pipe: "'a' |> $f" },
];

/// What an edit leaves of the callee: its signature, return type, throws, or nothing.
const DECLARED: &[(&str, Option<&str>)] = &[
    ("signature", Some("(int $s): int { return 1; }")),
    ("return type", Some("(string $s): string { return 'a'; }")),
    ("throws", Some("(string $s): int { throw new \\Exception(); }")),
    ("deleted, and added back", None),
    // The signature moves to another file.
    ("moved", Some("(int $s): int { return 1; }")),
];

const BEFORE_EDIT: &str = "(string $s): int { return 1; }";


/// A declaration file of one form's: the callee as `sig`, on `Lib` or on the class it
/// inherits from.
fn declare(form: &Form, inherited: bool, sig: Option<&str>) -> String {
    if form.callee == "ff" {
        return sig.map_or(String::new(), |sig| format!("function ff{sig}"));
    }
    let stat = if form.callee == "st" { "static " } else { "" };
    let member =
        sig.map_or(String::new(), |sig| format!("public {stat}function {}{sig}", form.callee));
    format!("class {} {{ {member} }}", if inherited { "Base" } else { "Lib" })
}

/// One project holding every form, each in a namespace of its own, so none names another's
/// callee: `ask<i>w.php` writes the call and `ask<i>p.php` pipes it, the callee declared in
/// `lib<i>.php` (`moved<i>.php` once it moves). The forms with no method to inherit are
/// left out where `inherited`.
fn pipe_project(inherited: bool, edit: &str, sig: Option<&str>) -> Tree {
    let mut tree: Tree = [("composer.json", COMPOSER_JSON), ("composer.lock", COMPOSER_LOCK)].into();
    tree.insert("src/leaf.php", SKIP_LEAF);
    for (i, form) in FORMS.iter().enumerate() {
        if inherited && form.callee == "ff" {
            continue;
        }
        let file = |name: &str, body: &str| {
            let path: &'static str = format!("src/{name}.php").leak();
            let source: &'static str =
                format!("<?php\ndeclare(strict_types=1);\nnamespace App\\F{i};\n{body}\n").leak();
            (path, source)
        };
        let moved = edit == "moved";
        let decl = declare(form, inherited, sig);
        tree.extend([file(&format!("{}{i}", if moved { "moved" } else { "lib" }), &decl)]);
        if inherited {
            tree.extend([file(&format!("sub{i}"), "class Lib extends Base {}")]);
        }
        if form.name == "function result" {
            tree.extend([file(&format!("mk{i}"), "function mk(): Lib { return new Lib; }")]);
        }
        if form.name == "static result" {
            let made = "class Made { static function mk(): Lib { return new Lib; } }";
            tree.extend([file(&format!("mk{i}"), made)]);
        }
        tree.extend([file(&format!("sq{i}"), "function sq(int $x): void {}")]);
        for (side, call) in [("w", form.written), ("p", form.pipe)] {
            let body = format!("{}$r = {call}; sq($r);", form.before);
            let param = if form.name == "parameter" { "Lib $o" } else { "" };
            let name = format!("ask{i}{side}");
            let function =
                format!("/** @throws void */ function {name}({param}): void {{ {body} }}");
            let asker = if form.name == "parent" {
                format!("final class K{side} extends Lib {{ public {function} }}")
            } else {
                function
            };
            tree.extend([file(&format!("ask{i}{side}"), &asker)]);
        }
    }
    tree
}

/// A pipe's call is followed by a replay as the written call is: for each form of right
/// operand and each edit of its callee, there and back, the warm run reports what a fresh
/// one does, with some file replayed, and each pipe reports as many findings as the written
/// call. `C::m(...)` named its class to nothing, so a file whose only mention of `C` it was
/// replayed, piped or not.
#[test]
fn a_replay_follows_a_pipes_call_as_it_follows_the_written_one() {
    if !spawn_or_skip("a_replay_follows_a_pipes_call_as_it_follows_the_written_one") {
        return;
    }
    let mut failed: Vec<String> = Vec::new();
    let mut moved: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for inherited in [false, true] {
        for (edit, sig) in DECLARED {
            let (before, after) =
                (pipe_project(inherited, "", Some(BEFORE_EDIT)), pipe_project(inherited, edit, *sig));
            for (way, from, to) in [("there", &before, &after), ("back", &after, &before)] {
                let name = format!("inherited={inherited} {edit} {way}");
                let counts = replayed(&name, from, to, &mut failed);
                for (i, form) in FORMS.iter().enumerate() {
                    let of = |side: &str| counts.get(&format!("ask{i}{side}.php")).copied();
                    let (written, pipe) = (of("w"), of("p"));
                    if written.is_some_and(|(a, b)| a != b) {
                        moved.insert(edit);
                    }
                    if written != pipe {
                        failed.push(format!(
                            "{name} {}: written {written:?}, pipe {pipe:?}",
                            form.name
                        ));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    // No edit is vacuous: each moves what some asker reports.
    assert_eq!(moved.len(), DECLARED.len(), "{moved:?}");
}

/// A cold run over `from`, the edit, a warm run over `to`: how many findings each asking
/// file has on each side. A warm run that differs from a fresh one, or replays nothing, is
/// pushed onto `failed`.
fn replayed(
    name: &str,
    from: &Tree,
    to: &Tree,
    failed: &mut Vec<String>,
) -> std::collections::BTreeMap<String, (usize, usize)> {
    let tmp = TempDir::new("pipe-row");
    let write = |tree: &Tree| -> Vec<PathBuf> {
        for (path, body) in tree {
            let path = tmp.dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            rewrite(&path, body);
        }
        tree.keys().filter(|path| path.ends_with(".php")).map(|p| tmp.dir.join(p)).collect()
    };
    let cold = run(&tmp.dir, &tmp.dir, &write(from));
    for path in from.keys().filter(|path| !to.contains_key(*path)) {
        std::fs::remove_file(tmp.dir.join(path)).unwrap();
    }
    let files = write(to);
    let warm = run(&tmp.dir, &tmp.dir, &files);
    let store = TempDir::new("pipe-row-fresh");
    let fresh = run(&tmp.dir, &store.dir, &files);
    let mut counts = std::collections::BTreeMap::new();
    for path in from.keys().filter(|path| path.starts_with("src/ask")) {
        let at = |findings: &[Diagnostic]| {
            // An escaping throw is reported at its origin, naming the asker.
            let asker = format!("{}()", &path["src/".len()..path.len() - ".php".len()]);
            let of = |d: &&Diagnostic| {
                (d.path.ends_with(*path) || d.message.contains(&asker))
                    && !d.id.starts_with("untyped.")
            };
            findings.iter().filter(of).count()
        };
        counts.insert(path["src/".len()..].to_owned(), (at(&cold.findings), at(&fresh.findings)));
    }
    if warm.report.walk.replayed == 0 {
        failed.push(format!("{name}: nothing replayed"));
    }
    if canon(warm.findings) != canon(fresh.findings) {
        failed.push(format!("{name}: STALE, fresh {counts:?}"));
    }
    counts
}

/// What an edit leaves of the class `phpdoc.undefined-class` asks for (issue #542).
const NAMED_CLASS: &[(&str, &str)] = &[
    ("declared", "namespace Lib; class Named {}"),
    ("deleted", "namespace Lib;"),
    ("renamed", "namespace Lib; class Renamed {}"),
    ("moved to another namespace", "namespace Other; class Named {}"),
    ("an alias of another class", "namespace Lib; class Real {} class_alias('Lib\\Real', 'Lib\\Named');"),
    ("declared twice", "namespace Lib; if (mt_rand()) { class Named {} } else { class Named { public $p; } }"),
];

/// A member tag's class is followed by a replay whichever way its file spells it: for each
/// edit of its declaration in another file, there and back, the warm run reports what a
/// fresh one does.
#[test]
fn a_replay_follows_the_class_a_member_tag_names() {
    if !spawn_or_skip("a_replay_follows_the_class_a_member_tag_names") {
        return;
    }
    let asks = [
        ("src/ask0.php", "<?php\nnamespace Lib;\n/** @mixin Named */\nclass A0 {}\n"),
        ("src/ask1.php", "<?php\nnamespace App;\nuse Lib\\Named;\n/** @mixin Named */\nclass A1 {}\n"),
        ("src/ask2.php", "<?php\nnamespace App;\nuse Lib\\Named as Same;\n/** @property list<Same> $p */\nclass A2 {}\n"),
        ("src/ask3.php", "<?php\nnamespace App;\n/** @method int m(?\\Lib\\Named $x) */\ninterface A3 {}\n"),
        ("src/ask4.php", "<?php\nnamespace App;\nuse Lib;\n/** @property Lib\\Named::KEY_* $p */\ntrait A4 {}\n"),
    ];
    let tree = |lib: &str| -> Tree {
        let mut tree: Tree = [("composer.json", COMPOSER_JSON), ("composer.lock", COMPOSER_LOCK)].into();
        tree.insert("src/leaf.php", SKIP_LEAF);
        tree.insert("src/lib.php", format!("<?php\n{lib}\n").leak());
        tree.extend(asks);
        tree
    };
    let mut failed: Vec<String> = Vec::new();
    for (from, before) in NAMED_CLASS {
        for (to, after) in NAMED_CLASS {
            if from == to {
                continue;
            }
            let name = format!("{from} -> {to}");
            let absent = |edit: &str| {
                usize::from(["deleted", "renamed", "moved to another namespace"].contains(&edit))
            };
            for (ask, got) in replayed(&name, &tree(before), &tree(after), &mut failed) {
                if got != (absent(from), absent(to)) {
                    failed.push(format!("{name} {ask}: {got:?}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// What a native return type leaves of a value (`descent/return_boundary.rs`) is read from the
/// callee, the classes it names and the engine. A string returned under `callable` names a
/// function or a method no reference records, so the answer may not ask whether it is there.
#[test]
fn what_a_return_type_leaves_of_a_value_replays_nothing_stale() {
    const ASK_ONE: (&str, &str) = (
        "src/ask.php",
        "<?php\nfunction int(int $i): void {}\nfunction ask(): void { int(f()); int(g()); }\n",
    );
    const ASK_INT: (&str, &str) = (
        "src/ask.php",
        "<?php\nfunction int(int $i): void {}\nfunction ask(): void { int(F::m(1)); }\n",
    );
    // The first crosses whoever declares the name, and the second is told neither the string
    // nor what the rest of the type makes of it.
    const ASK_ON: (&str, &str) = ("src/ask.php", "<?php\nfunction ask(): void { f()->missing(); }\n");
    const FOO: (&str, &str) = (
        "src/f.php",
        "<?php\nfunction f(): callable { return 'foo'; }\nfunction g(): callable|bool { return 'foo'; }\n",
    );
    const PAIR: (&str, &str) = (
        "src/f.php",
        "<?php\nfunction f(): callable|false { return 'K::m'; }\nfunction g(): callable|string { return 'K::m'; }\n",
    );
    const DECLARED: (&str, &str) = ("src/z.php", "<?php\nfunction foo(): void {}\n");
    const KM: (&str, &str) = ("src/z.php", "<?php\nclass K { static function m(): void {} }\n");
    const INVOKED: (&str, &str) = (
        "src/f.php",
        "<?php\nclass F { static function m(int $q): callable|string { $r = new O(); return $r; } }\n",
    );
    const CALLED_ON: (&str, &str) = (
        "src/f.php",
        "<?php\nclass F { static function m(int $q): static|string { $r = new O(); return $r; } }\n",
    );
    warm_equals_fresh(
        "what_a_return_type_leaves_of_a_value_replays_nothing_stale",
        &[
            row("function renamed", (1, 1), &[ASK_ONE, FOO, DECLARED], &[("src/z.php", Some("<?php\nfunction bar(): void {}\n"))]),
            row("function deleted", (1, 1), &[ASK_ONE, FOO, DECLARED], &[("src/z.php", None)]),
            row("function conditional", (1, 1), &[ASK_ONE, FOO, DECLARED], &[("src/z.php", Some("<?php\nif (rand()) { function foo(): void {} }\n"))]),
            row("function renamed, as a receiver", (1, 1), &[ASK_ON, FOO, DECLARED], &[("src/z.php", Some("<?php\nfunction bar(): void {}\n"))]),
            row("method renamed, as a receiver", (1, 1), &[ASK_ON, PAIR, KM], &[("src/z.php", Some("<?php\nclass K { static function n(): void {} }\n"))]),
            row(
                "a class of the return type gains the object, as a receiver",
                (1, 1),
                &[
                    ASK_ON,
                    ("src/f.php", "<?php\nfunction f(): I|string { $r = new O(); return $r; }\n"),
                    ("src/z.php", "<?php\ninterface I {} final class O { function __toString(): string { return '1'; } }\n"),
                ],
                &[("src/z.php", Some("<?php\ninterface I {} final class O implements I {}\n"))],
            ),
            row(
                "the factory of the receiver returns another class",
                (0, 1),
                &[
                    ASK_ON,
                    ("src/f.php", "<?php\nfunction f() { return new A(); }\n"),
                    ("src/z.php", "<?php\nclass A { function missing(): void {} } class B {}\n"),
                ],
                &[("src/f.php", Some("<?php\nfunction f() { return new B(); }\n"))],
            ),
            row("method renamed", (2, 2), &[ASK_ONE, PAIR, KM], &[("src/z.php", Some("<?php\nclass K { static function n(): void {} }\n"))]),
            row("method no longer static", (2, 2), &[ASK_ONE, PAIR, KM], &[("src/z.php", Some("<?php\nclass K { function m(): void {} }\n"))]),
            row("class deleted", (2, 2), &[ASK_ONE, PAIR, KM], &[("src/z.php", None)]),
            row(
                "__invoke removed",
                (1, 0),
                &[ASK_INT, INVOKED, ("src/z.php", "<?php\nfinal class O { function __invoke(): void {} }\n")],
                &[("src/z.php", Some("<?php\nfinal class O {}\n"))],
            ),
            row(
                "__invoke removed from the parent",
                (1, 0),
                &[
                    ASK_INT,
                    INVOKED,
                    ("src/o.php", "<?php\nfinal class O extends P {}\n"),
                    ("src/z.php", "<?php\nclass P { function __invoke(): void {} }\n"),
                ],
                &[("src/z.php", Some("<?php\nclass P {}\n"))],
            ),
            row(
                "the called class no longer the parent",
                (0, 0),
                &[ASK_INT, CALLED_ON, ("src/z.php", "<?php\nfinal class O extends F {}\n")],
                &[("src/z.php", Some("<?php\nfinal class O {}\n"))],
            ),
            row(
                "a class of the return type gains the object",
                (0, 1),
                &[
                    ASK_INT,
                    ("src/f.php", "<?php\nclass F { static function m(int $q): I|string { $r = new O(); return $r; } }\n"),
                    ("src/z.php", "<?php\ninterface I {} final class O { function __toString(): string { return '1'; } }\n"),
                ],
                &[("src/z.php", Some("<?php\ninterface I {} final class O implements I {}\n"))],
            ),
        ],
    );
}

/// A callable value's call is answered from the function, method or closure it names, wherever
/// that is declared, and a file can name one in a string, in `C::class` or in `f(...)` alone
/// (issues #1178, #633).
#[test]
fn a_replay_follows_what_a_callable_value_names() {
    const USER: (&str, &str) = ("src/user.php", "final class User { function name(): int { return 1; } }");
    const REPO: &str = "class Repo { function find() { return 1; } static function sf() { return 1; } }";
    const REPO2: &str =
        "class Repo { function find() { return new User(); } static function sf() { return new User(); } }";
    let asked: &[(&'static str, &'static str)] = &[
        ("$r->find(...)", "$r = new Repo(); $f = $r->find(...);"),
        ("[$r, 'find']", "$r = new Repo(); $f = [$r, 'find'];"),
        ("Repo::sf(...)", "$f = Repo::sf(...);"),
        ("[Repo::class, 'sf']", "$f = [Repo::class, 'sf'];"),
        ("a class name in a string", "$f = ['App\\Repo', 'sf'];"),
        ("'Repo::sf'", "$f = '\\App\\Repo::sf';"),
        ("f(...)", "$f = make(...);"),
        ("'f'", "$f = 'app\\make';"),
    ];
    let mut rows = Vec::new();
    for (name, made) in asked {
        let ask: &'static str = format!("function ask(): void {{ {made} $f()->name(); }}").leak();
        let files = [
            ("src/ask.php", ask),
            USER,
            ("src/repo.php", REPO),
            ("src/make.php", "function make() { return 1; }"),
        ];
        let edit = [
            ("src/repo.php", Some(REPO2)),
            ("src/make.php", Some("function make() { return new User(); }")),
        ];
        rows.push(row(name, (1, 0), &files, &edit));
    }
    rows.push(row(
        "a closure called in place, in the callee",
        (1, 0),
        &[
            ("src/ask.php", "function ask(): void { $x = make(); $x->name(); }"),
            USER,
            ("src/make.php", "function make() { return (fn () => 1)(); }"),
        ],
        &[("src/make.php", Some("function make() { return (fn () => new User())(); }"))],
    ));
    warm_equals_fresh("a_replay_follows_what_a_callable_value_names", &rows);
}

/// What the class of a `new` leaves without a value is read off its whole chain (issue
/// #1290), so an edit to any file of the chain re-judges the read.
#[test]
fn a_replay_follows_the_class_an_uninitialized_read_was_built_from() {
    const ASK_NEW: (&str, &str) =
        ("src/ask.php", "function ask(): string { $u = new Sub(); return $u->name; }");
    const SUB: (&str, &str) = ("src/sub.php", "class Sub extends P {}");
    const PARENT: (&str, &str) = ("src/z.php", "class P { public string $name; }");
    let to = |body: &'static str| [("src/z.php", Some(body))];
    // The first write of a name moves a verdict of the whole universe, and nothing replays:
    // the name is written elsewhere already.
    const WRITER: (&str, &str) = ("src/w.php", "function w(object $o): void { $o->name = 'w'; }");
    warm_equals_fresh(
        "a_replay_follows_the_class_an_uninitialized_read_was_built_from",
        &[
            row(
                "a constructor",
                (1, 0),
                &[ASK_NEW, SUB, WRITER, PARENT],
                &to("class P { public string $name; function __construct() { $this->name = 'a'; } }"),
            ),
            row(
                "a default",
                (1, 0),
                &[ASK_NEW, SUB, PARENT],
                &to("class P { public string $name = 'a'; }"),
            ),
            row("the type dropped", (1, 0), &[ASK_NEW, SUB, PARENT], &to("class P { public $name; }")),
            row(
                "a hook",
                (1, 0),
                &[ASK_NEW, SUB, PARENT],
                &to("class P { public string $name { get => 'a'; } }"),
            ),
            row(
                "a trait's constructor",
                (1, 0),
                &[ASK_NEW, SUB, WRITER, ("src/p.php", "class P { use T; public string $name; }"), ("src/z.php", "trait T {}")],
                &to("trait T { function __construct() { $this->name = 'a'; } }"),
            ),
            row(
                "the parent of the parent",
                (1, 0),
                &[ASK_NEW, SUB, WRITER, ("src/p.php", "class P extends Q { public string $name; }"), ("src/z.php", "class Q {}")],
                &to("class Q { function __construct() { $this->name = 'a'; } }"),
            ),
            row(
                "what the constructor calls",
                (0, 1),
                &[
                    ASK_NEW,
                    SUB,
                    ("src/z.php", "class P { public string $name; function __construct() { \\strlen(\\getcwd()); } }"),
                ],
                &to("class P { public string $name; function __construct() { \\strlen('a'); } }"),
            ),
        ],
    );
}
