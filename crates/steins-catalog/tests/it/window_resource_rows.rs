//! The curated resource-parameter rows, held by the engine on the PATH (issue #1162).
//!
//! Every curated bit of `resource_params.toml` is a `php -r` transcript recorded in the
//! row's `probe`. This re-runs each transcript on this engine and asks two things of it:
//!
//! * **The outcome class holds.** The transcript recorded a Throwable (`TypeError: …`,
//!   or "the same TypeError") or a normal return with dumped values; this engine gives
//!   the same class. The message is not compared: 8.4 words a closed stream
//!   "supplied resource is not a valid stream resource", and the finding does not
//!   quote PHP.
//! * **The bit holds.** A closed-handle transcript throws exactly when the row says
//!   `accepts_closed = false`; a `closes:` transcript ends on `resource (closed)` exactly
//!   when the row says `closes = true`; a `kind:` transcript, a handle of another kind,
//!   throws. Every row with a probe has a closed-handle transcript, so every
//!   `accepts_closed` on record is asked.
//!
//! A row whose extension this engine does not load, or whose function it does not
//! declare, is skipped and counted. A transcript that records "the same with
//! declare(strict_types=1)" is run again under it.
//! Below the window this fails, and that is the measurement the floor rests on: PHP 8.3's
//! `libxml_set_streams_context` accepts a closed handle.

use std::collections::BTreeMap;

use super::window_engine::{Engine, floor, php, report, rows};

/// The fewest probed rows any build of a window minor asks: the rows of the always
/// compiled-in extensions (60 of standard, 2 of Zend, 1 of hash).
const FLOORS: &[((u16, u16), usize)] = &[((8, 4), 63), ((8, 5), 63), ((8, 6), 63)];

/// What a transcript establishes, from the words before its `php -r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Claim {
    /// The call on a closed handle: throws exactly when `accepts_closed` is false.
    ClosedHandle,
    /// The call leaves its argument closed: the last dump reads `resource (closed)`
    /// exactly when `closes` is true.
    Closes,
    /// A handle of another kind: throws.
    OtherKind,
    /// A live handle answers: returns.
    Live,
}

/// One `php -r '…' → …` transcript of a probe.
#[derive(Debug)]
struct Transcript {
    claim: Claim,
    code: String,
    /// `Some(class)` for a recorded Throwable, `None` for a recorded return.
    throws: Option<String>,
    strict_too: bool,
}

/// The claim a transcript's label makes, or `None` for a label this test does not know,
/// which fails the test: a new kind of probe needs its rule written here first.
fn claim_of(label: &str) -> Option<Claim> {
    let label = label.trim().trim_start_matches(". ").trim();
    if label.starts_with("closes:") {
        Some(Claim::Closes)
    } else if label.starts_with("accepts a closed handle:")
        || label.starts_with("closed handle:")
        || label.starts_with("does NOT accept a closed handle")
    {
        Some(Claim::ClosedHandle)
    } else if label.starts_with("kind:") || label.starts_with("stream-context:") {
        Some(Claim::OtherKind)
    } else if label.starts_with("a live context answers:") {
        Some(Claim::Live)
    } else {
        None
    }
}

/// The recorded outcome class of a transcript's result text: the Throwable it names, or
/// the previous transcript's for "the same …", or `None` for a return.
fn recorded_throw(result: &str, previous: Option<&Transcript>) -> Option<String> {
    let head: String = result.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '\\').collect();
    if (head.ends_with("Error") || head.ends_with("Exception")) && result[head.len()..].starts_with(':') {
        return Some(head);
    }
    if let Some(rest) = result.strip_prefix("the same ") {
        let named: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
        if named.ends_with("Error") || named.ends_with("Exception") {
            return Some(named);
        }
        return previous.and_then(|p| p.throws.clone());
    }
    None
}

/// Split a probe into its transcripts. A transcript is `php -r '<code>' → <result>`, the
/// label before it says what it establishes, and the result runs to the next label.
fn transcripts(function: &str, probe: &str) -> Vec<Transcript> {
    let mut out: Vec<Transcript> = Vec::new();
    let pieces: Vec<&str> = probe.split("php -r '").collect();
    let mut label = pieces[0];
    for (n, piece) in pieces.iter().enumerate().skip(1) {
        let (code, rest) = piece.split_once("' → ").unwrap_or_else(|| panic!("`{function}`: unclosed `php -r` in {probe:?}"));
        // The result is everything up to the next transcript's label: the last sentence
        // of `rest` when another transcript follows.
        let (result, next_label) = if n + 1 < pieces.len() {
            rest.rsplit_once(". ").unwrap_or((rest, ""))
        } else {
            (rest, "")
        };
        let claim = claim_of(label).unwrap_or_else(|| panic!("`{function}`: unknown probe label {label:?}"));
        let throws = recorded_throw(result, out.last());
        let strict_too = result.contains("the same with declare(strict_types=1)");
        out.push(Transcript { claim, code: code.to_owned(), throws, strict_too });
        label = next_label;
    }
    out
}

/// Run one transcript's code on the engine: the Throwable it raised, or `None` with the
/// last line it printed.
fn run(code: &str, strict: bool) -> (Option<String>, String) {
    let prelude = if strict { "declare(strict_types=1); " } else { "" };
    let script = format!(
        "{prelude}try {{ {code} }} catch (\\Throwable $e) {{ echo \"\\n@@THROW \", get_class($e), \"\\n\"; }}"
    );
    let out = php(&script, "");
    let last = out.lines().rfind(|l| !l.is_empty()).unwrap_or("").to_owned();
    match last.strip_prefix("@@THROW ") {
        Some(class) => (Some(class.to_owned()), last.clone()),
        None => (None, last),
    }
}

/// The verdict on one transcript, or the reason it fails.
fn check(row: &BTreeMap<String, String>, t: &Transcript) -> Result<(), String> {
    let (function, index) = (&row["function"], &row["index"]);
    let accepts_closed = row["accepts_closed"] == "true";
    let closes = row["closes"] == "true";
    let mut runs = vec![(false, run(&t.code, false))];
    if t.strict_too {
        runs.push((true, run(&t.code, true)));
    }
    for (strict, (thrown, last)) in runs {
        let mode = if strict { " under strict_types" } else { "" };
        if thrown != t.throws {
            return Err(format!(
                "`{function}` #{index} {:?}{mode}: recorded {:?}, this engine {thrown:?} for `{}`",
                t.claim, t.throws, t.code
            ));
        }
        let bit_holds = match t.claim {
            Claim::ClosedHandle => thrown.is_some() != accepts_closed,
            Claim::Closes => (last == "string(17) \"resource (closed)\"") == closes,
            Claim::OtherKind => thrown.is_some(),
            Claim::Live => thrown.is_none(),
        };
        if !bit_holds {
            return Err(format!(
                "`{function}` #{index} {:?}{mode}: the row says accepts_closed = {accepts_closed}, closes = {closes}, \
                 and this engine gave {thrown:?} ending `{last}` for `{}`",
                t.claim, t.code
            ));
        }
    }
    Ok(())
}

#[test]
fn every_recorded_resource_probe_holds_on_this_engine() {
    let Some(engine) = Engine::on_path() else { return };
    let rows = rows("resource_params.toml", "param");
    assert!(rows.len() >= 90, "resource_params.toml lists only {} rows", rows.len());
    let (mut asked, mut skipped, mut failures) = (0, 0, Vec::new());
    for row in &rows {
        let Some(probe) = row.get("probe") else { continue };
        let ts = transcripts(&row["function"], probe);
        assert!(
            ts.iter().any(|t| t.claim == Claim::ClosedHandle),
            "`{}` #{} has a probe and no closed-handle transcript: its accepts_closed is unasked",
            row["function"],
            row["index"]
        );
        // A row whose extension is not loaded, or whose function this minor does not
        // declare yet: the tripwire at the call site declines it on this engine too.
        if !engine.loads(&row["stub"]) || !engine.declares(&row["function"]) {
            skipped += 1;
            continue;
        }
        asked += 1;
        for t in &ts {
            if let Err(e) = check(row, t) {
                failures.push(e);
            }
        }
    }
    report(&format!(
        "window_resource_rows: PHP {}: {asked} probed rows asked, {skipped} skipped (extension not loaded or no such function), {} failures",
        engine.version,
        failures.len()
    ));
    floor(&engine, "probed resource rows", asked, FLOORS);
    assert!(failures.is_empty(), "the resource rows are not PHP {}'s: {failures:#?}", engine.version);
}

/// The splitter reads the shapes on record: a label per transcript, a result that runs to
/// the next label, and "the same TypeError" naming the class again.
#[test]
fn a_probe_splits_into_its_transcripts() {
    let probe = "closed handle: php -r '$h=fopen(\"php://memory\",\"r\"); fclose($h); fwrite($h, \"x\");' → \
                 TypeError: fwrite(): Argument #1 ($stream) must be an open stream resource. stream-context: \
                 php -r '$c=stream_context_create([]); fwrite($c, \"x\");' → the same TypeError. non-resource: fwrite(1) → …";
    let ts = transcripts("fwrite", probe);
    assert_eq!(ts.len(), 2);
    assert_eq!((ts[0].claim, ts[0].throws.as_deref()), (Claim::ClosedHandle, Some("TypeError")));
    assert_eq!((ts[1].claim, ts[1].throws.as_deref()), (Claim::OtherKind, Some("TypeError")));
    let probe = "closes: php -r 'var_dump(1);' → int(1), string(17) \"resource (closed)\" (the stub agrees). \
                 closed handle: php -r 'f();' → TypeError: f(): x; the same with declare(strict_types=1)";
    let ts = transcripts("f", probe);
    assert_eq!((ts[0].claim, ts[0].throws.as_deref()), (Claim::Closes, None));
    assert_eq!((ts[1].claim, ts[1].throws.as_deref(), ts[1].strict_too), (Claim::ClosedHandle, Some("TypeError"), true));
    let ts = transcripts("g", "accepts a closed handle: php -r 'g();' → int(5) — the id survives the close");
    assert_eq!((ts[0].claim, ts[0].throws.as_deref()), (Claim::ClosedHandle, None));
}
