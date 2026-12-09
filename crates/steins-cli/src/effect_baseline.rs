//! The `steins-effects-baseline.json` channel (issue #69, ADR-0067): the effect
//! summaries a project had at capture time, and the delta a later run reports
//! against them.
//!
//! Deliberately NOT the `.steins-baseline.jsonl` diagnostic channel (ADR-0022),
//! sharing nothing with it but file-IO idioms: that file records *findings to
//! suppress*, this one records *facts to compare* — no suppression, no exit-code
//! gating, and a different rewrite lifecycle (debt-paydown vs. new review "before").
//!
//! **Format:** one JSON object, a `version` field, then a `functions` array
//! sorted by `(file, symbol)` for diff stability. Each entry carries sorted
//! `proven` labels, sorted `declared` bounds (normalized: a bound `proven`
//! already subsumes is not stored, as it is not rendered), and `exhaustive`,
//! then the throw lane's `throws_exhaustive` and the kinds of coverage gap behind
//! each lane's `…?` (`gaps`, `throws_gaps`, ADR-0099 §5). `file` is relative to
//! the baseline file's directory, forward slashes; `symbol` is
//! namespace-qualified (`App\Checkout::confirm`).
//!
//! **Comparison universe:** only a function present on **both** sides is
//! compared. A key on one side alone is silent — a rename/delete must never
//! manufacture a "removed effect" claim, since the effects didn't go anywhere,
//! the name did (issue #69's acceptance criterion). Those keys are counted in a
//! one-line footer, never itemized.
//!
//! **Categories (ADR-0067 §2.6):**
//! * A **proven** label appearing is always confident (the headline event).
//! * A **proven** label vanishing is confident only when the *current* summary
//!   is exhaustive — non-exhaustive means "these, and possibly more", so it
//!   cannot prove an absence and is reported hedged.
//! * A label leaving **declared** and appearing in **proven** is a
//!   *materialization*: one event, not a removal plus an addition.
//! * Declared-lane additions/removals are bound changes and say so.
//! * Exhaustiveness transitions are their own category, never folded into a
//!   label event. Every transition names the gap kinds behind it: the current
//!   summary's when it narrowed, the baseline's when it completed. The entry
//!   also stores the throw lane's exhaustiveness and gap kinds, which this
//!   report does not compare.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The default effect-baseline filename, resolved like the diagnostic baseline's
/// (relative to the working directory unless `--baseline` names another path).
pub const DEFAULT_FILE: &str = "steins-effects-baseline.json";

/// The on-disk format version. Bumped when the entry shape changes; a file whose
/// version this build does not know is refused rather than misread.
///
/// Version 2 added the throw lane's `throws_exhaustive` and the kinds of coverage
/// gap behind both lanes' `…?` (`gaps`, `throws_gaps`, ADR-0099 §5), so a coverage
/// event can name its cause. A version-1 file is refused like any other unknown
/// one: re-capture it with `--set-baseline`.
///
/// Version 3 respelled every label to PHPStan 2.4's names (ADR-0107). The entry shape did
/// not move, but a version-2 file holds the old vocabulary and would diff as one removal and
/// one addition per label per function, so it is refused the same way.
pub const VERSION: u32 = 3;

/// One captured function summary. Field order is the on-disk key order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Path relative to the baseline file's directory, forward slashes.
    pub file: String,
    /// The namespace-qualified symbol: `App\Checkout::confirm`, `App\render_page`.
    pub symbol: String,
    /// Sorted proven labels — occurrences.
    pub proven: Vec<String>,
    /// Sorted declared labels — bounds, already normalized against `proven`.
    pub declared: Vec<String>,
    pub exhaustive: bool,
    /// Sorted-by-codec-order kinds of gap behind `exhaustive == false`; empty
    /// exactly when `exhaustive`.
    pub gaps: Vec<String>,
    /// Whether the function's inferred throw set is exhaustive.
    pub throws_exhaustive: bool,
    /// The kinds of gap behind `throws_exhaustive == false`; empty exactly when
    /// `throws_exhaustive`.
    pub throws_gaps: Vec<String>,
}

/// The whole file: a version and the sorted entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    #[serde(rename = "steins-effects-baseline")]
    pub version: u32,
    pub functions: Vec<Entry>,
}

impl Document {
    #[must_use]
    pub fn new(mut functions: Vec<Entry>) -> Self {
        functions.sort_by(|a, b| {
            (a.file.as_str(), a.symbol.as_str()).cmp(&(b.file.as_str(), b.symbol.as_str()))
        });
        Self { version: VERSION, functions }
    }
}

/// Serialize a capture to the file's text (pretty-printed, trailing newline): a
/// machine-managed file that still reviews cleanly in a pull request.
#[must_use]
pub fn render(functions: Vec<Entry>) -> String {
    let doc = Document::new(functions);
    // A derived-struct serialize never fails.
    let mut text = serde_json::to_string_pretty(&doc).expect("serialize effect baseline");
    text.push('\n');
    text
}

/// Parse an effect-baseline file. `Err` carries a human message for an unreadable
/// shape or unknown version — unlike the diagnostic baseline's hand-edit
/// tolerance, a dropped entry here would silently shrink the comparison universe
/// and read as "unchanged", so there is no honest partial reading.
///
/// The version is read **before** the entries, so a file of another version is
/// refused as one (with the way out) rather than failing on the first field its
/// entries lack or carry too many of.
pub fn parse(text: &str) -> Result<Document, String> {
    let raw: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("cannot parse effect baseline: {e}"))?;
    let version = raw
        .get("steins-effects-baseline")
        .and_then(serde_json::Value::as_u64)
        .ok_or("cannot parse effect baseline: no `steins-effects-baseline` version")?;
    if version != u64::from(VERSION) {
        return Err(format!(
            "effect baseline version {version} is not readable by this build (expected \
             {VERSION}); capture it again with `steins effect-diff --set-baseline`"
        ));
    }
    serde_json::from_value(raw).map_err(|e| format!("cannot parse effect baseline: {e}"))
}

/// What kind of change one event records. The order is the report's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    /// A proven label appeared: an occurrence that was not there before.
    ProvenAdded,
    /// A label left the declared lane and entered the proven one (ADR-0067 §2.6).
    Materialized,
    /// A proven label vanished, with an exhaustive current summary to prove it.
    ProvenRemoved,
    /// A proven label vanished, but the current summary is non-exhaustive.
    ProvenRemovedMaybe,
    /// A declared bound appeared.
    DeclaredAdded,
    /// A declared bound vanished.
    DeclaredRemoved,
    /// Exhaustive → non-exhaustive.
    CoverageNarrowed,
    /// Non-exhaustive → exhaustive.
    CoverageCompleted,
}

impl Category {
    /// The stable JSON spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProvenAdded => "proven-added",
            Self::Materialized => "declared-materialized",
            Self::ProvenRemoved => "proven-removed",
            Self::ProvenRemovedMaybe => "proven-removed-maybe",
            Self::DeclaredAdded => "declared-added",
            Self::DeclaredRemoved => "declared-removed",
            Self::CoverageNarrowed => "coverage-narrowed",
            Self::CoverageCompleted => "coverage-completed",
        }
    }
}

/// One reported change to one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub file: String,
    pub symbol: String,
    pub category: Category,
    /// The label the event is about; `None` for an exhaustiveness transition.
    pub label: Option<String>,
    /// The cause of an exhaustiveness transition: the gap kinds the current
    /// summary has (narrowed) or the baseline had (completed). Empty for every
    /// other category.
    pub gaps: Vec<String>,
}

impl Event {
    /// The text-format line: `<file> <symbol>: <marker> <label>`.
    #[must_use]
    pub fn line(&self) -> String {
        let label = self.label.as_deref().unwrap_or("");
        let body = match self.category {
            Category::ProvenAdded => format!("+ {label}"),
            Category::Materialized => format!("≤→ {label} (declared bound now proven)"),
            Category::ProvenRemoved => format!("- {label}"),
            Category::ProvenRemovedMaybe => {
                format!("? - {label} (possibly removed; current summary non-exhaustive)")
            }
            Category::DeclaredAdded => format!("+ ≤{label} (declared)"),
            Category::DeclaredRemoved => format!("- ≤{label} (declared)"),
            Category::CoverageNarrowed => {
                self.coverage_line("coverage narrowed", "exhaustive → non-exhaustive", "now")
            }
            Category::CoverageCompleted => {
                self.coverage_line("coverage completed", "non-exhaustive → exhaustive", "was")
            }
        };
        format!("{} {}: {body}", self.file, self.symbol)
    }

    /// An exhaustiveness transition's text, with its cause: the gap kinds the
    /// current summary `now` has, or the baseline `was` carrying.
    fn coverage_line(&self, what: &str, transition: &str, which: &str) -> String {
        if self.gaps.is_empty() {
            return format!("{what} ({transition})");
        }
        format!("{what} ({transition}; {which} {})", self.gaps.join(", "))
    }
}

/// The whole comparison: the itemized events plus the footer counts for the keys
/// that were compared by nobody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub events: Vec<Event>,
    /// Functions the current run found that the baseline does not carry.
    pub not_in_baseline: usize,
    /// Baseline functions the current run did not find.
    pub no_longer_present: usize,
    /// Functions present on both sides — the comparison universe.
    pub compared: usize,
}

/// Compare a captured baseline against the current run's entries.
///
/// Subsumption is deliberately not collapsed: baseline proven `io` against
/// current proven `io.network.http` reports as an **add** of `io.network.http` and a
/// remove-candidate of `io` (subject to the exhaustive gate), not one "refined"
/// event — `io` usually came from a different call site than `io.network.http`, and
/// a wrong collapse would *hide* an addition, the one event this surface exists
/// to show. Smarter matching must be deliberate, never accidental.
#[must_use]
pub fn diff(baseline: &[Entry], current: &[Entry]) -> Diff {
    let index = |entries: &[Entry]| -> BTreeMap<(String, String), Entry> {
        let mut map = BTreeMap::new();
        for e in entries {
            // First writing wins: a duplicate qualified symbol has no honest
            // second reading.
            map.entry((e.file.clone(), e.symbol.clone())).or_insert_with(|| e.clone());
        }
        map
    };
    let base = index(baseline);
    let cur = index(current);

    let mut events = Vec::new();
    let mut compared = 0usize;
    for (key, b) in &base {
        // Rename/delete silence: a key on one side only never reaches a category.
        let Some(c) = cur.get(key) else { continue };
        compared += 1;
        events.extend(compare_one(b, c));
    }
    let not_in_baseline = cur.keys().filter(|k| !base.contains_key(*k)).count();
    let no_longer_present = base.keys().filter(|k| !cur.contains_key(*k)).count();

    events.sort_by(|a, b| {
        (a.file.as_str(), a.symbol.as_str(), a.category, a.label.as_deref()).cmp(&(
            b.file.as_str(),
            b.symbol.as_str(),
            b.category,
            b.label.as_deref(),
        ))
    });
    Diff { events, not_in_baseline, no_longer_present, compared }
}

/// Every event for one function compared against its own past.
fn compare_one(b: &Entry, c: &Entry) -> Vec<Event> {
    let bp: BTreeSet<&str> = b.proven.iter().map(String::as_str).collect();
    let cp: BTreeSet<&str> = c.proven.iter().map(String::as_str).collect();
    let bd: BTreeSet<&str> = b.declared.iter().map(String::as_str).collect();
    let cd: BTreeSet<&str> = c.declared.iter().map(String::as_str).collect();

    // Materialized set first: consumes both halves of what would otherwise read
    // as a declared removal plus a proven addition (ADR-0067 §2.6 — one event).
    let materialized: BTreeSet<&str> =
        bd.iter().copied().filter(|l| !bp.contains(l) && cp.contains(l)).collect();

    let emit = |category, label: &str| Event {
        file: c.file.clone(),
        symbol: c.symbol.clone(),
        category,
        label: Some(label.to_owned()),
        gaps: Vec::new(),
    };

    let mut events: Vec<Event> = Vec::new();
    for l in cp.difference(&bp) {
        if materialized.contains(l) {
            events.push(emit(Category::Materialized, l));
        } else {
            events.push(emit(Category::ProvenAdded, l));
        }
    }
    for l in bp.difference(&cp) {
        // Honesty gate: only an exhaustive current summary can claim an absence.
        let category =
            if c.exhaustive { Category::ProvenRemoved } else { Category::ProvenRemovedMaybe };
        events.push(emit(category, l));
    }
    for l in cd.difference(&bd) {
        events.push(emit(Category::DeclaredAdded, l));
    }
    for l in bd.difference(&cd) {
        // Already reported as materialization; must not also read as a removal.
        if !materialized.contains(l) {
            events.push(emit(Category::DeclaredRemoved, l));
        }
    }
    let coverage = |category, gaps: &[String]| Event {
        file: c.file.clone(),
        symbol: c.symbol.clone(),
        category,
        label: None,
        gaps: gaps.to_vec(),
    };
    if b.exhaustive != c.exhaustive {
        events.push(if c.exhaustive {
            coverage(Category::CoverageCompleted, &b.gaps)
        } else {
            coverage(Category::CoverageNarrowed, &c.gaps)
        });
    }
    events
}

/// The one-line footer, or `None` when every key was on both sides.
#[must_use]
pub fn footer(diff: &Diff) -> Option<String> {
    (diff.not_in_baseline > 0 || diff.no_longer_present > 0).then(|| {
        format!(
            "{} functions not in baseline, {} no longer present",
            diff.not_in_baseline, diff.no_longer_present
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{Category, Entry, diff, footer, parse, render};

    fn entry(symbol: &str, proven: &[&str], declared: &[&str], exhaustive: bool) -> Entry {
        Entry {
            file: "a.php".into(),
            symbol: symbol.into(),
            proven: proven.iter().map(|s| (*s).to_owned()).collect(),
            declared: declared.iter().map(|s| (*s).to_owned()).collect(),
            exhaustive,
            gaps: if exhaustive { Vec::new() } else { vec!["unknown-function".to_owned()] },
            throws_exhaustive: true,
            throws_gaps: Vec::new(),
        }
    }

    #[test]
    fn identical_captures_produce_no_events() {
        let e = entry("Checkout::confirm", &["io.db"], &[], true);
        let d = diff(std::slice::from_ref(&e), std::slice::from_ref(&e));
        assert!(d.events.is_empty(), "got: {:?}", d.events);
        assert_eq!(d.compared, 1);
        assert_eq!(footer(&d), None);
    }

    #[test]
    fn a_proven_addition_is_the_headline() {
        let b = entry("Checkout::confirm", &[], &[], true);
        let c = entry("Checkout::confirm", &["io.network.http"], &[], true);
        let d = diff(&[b], &[c]);
        assert_eq!(d.events.len(), 1);
        assert_eq!(d.events[0].category, Category::ProvenAdded);
        assert_eq!(d.events[0].line(), "a.php Checkout::confirm: + io.network.http");
    }

    #[test]
    fn a_removal_needs_an_exhaustive_current_side() {
        let b = entry("f", &["io.db"], &[], true);
        let confident = diff(std::slice::from_ref(&b), &[entry("f", &[], &[], true)]);
        assert_eq!(confident.events[0].category, Category::ProvenRemoved);
        assert_eq!(confident.events[0].line(), "a.php f: - io.db");

        // Non-exhaustive: same candidate, hedged, plus its own coverage event.
        let hedged = diff(&[b], &[entry("f", &[], &[], false)]);
        let cats: Vec<Category> = hedged.events.iter().map(|e| e.category).collect();
        assert!(cats.contains(&Category::ProvenRemovedMaybe), "got: {cats:?}");
        assert!(cats.contains(&Category::CoverageNarrowed));
        assert!(!cats.contains(&Category::ProvenRemoved), "no confident claim, got: {cats:?}");
    }

    #[test]
    fn a_declared_bound_becoming_proven_is_one_event() {
        let b = entry("Checkout::confirm", &[], &["io.db"], true);
        let c = entry("Checkout::confirm", &["io.db"], &[], true);
        let d = diff(&[b], &[c]);
        assert_eq!(d.events.len(), 1, "one materialization, not remove+add: {:?}", d.events);
        assert_eq!(d.events[0].category, Category::Materialized);
        assert_eq!(
            d.events[0].line(),
            "a.php Checkout::confirm: ≤→ io.db (declared bound now proven)"
        );
    }

    #[test]
    fn subsumption_is_not_collapsed() {
        // See `diff`'s docs: kept literal on purpose.
        let b = entry("f", &["io"], &[], true);
        let c = entry("f", &["io.network.http"], &[], true);
        let d = diff(&[b], &[c]);
        let cats: Vec<Category> = d.events.iter().map(|e| e.category).collect();
        assert_eq!(cats, vec![Category::ProvenAdded, Category::ProvenRemoved]);
    }

    #[test]
    fn a_renamed_function_is_silent_but_counted() {
        let b = entry("oldName", &["io.db"], &[], true);
        let c = entry("newName", &["io.db"], &[], true);
        let d = diff(&[b], &[c]);
        assert!(d.events.is_empty(), "no removal noise, got: {:?}", d.events);
        assert_eq!(d.compared, 0);
        assert_eq!(footer(&d).unwrap(), "1 functions not in baseline, 1 no longer present");
    }

    #[test]
    fn the_file_round_trips() {
        let text = render(vec![entry("f", &["io.db"], &["io.output"], false)]);
        let doc = parse(&text).expect("readable");
        assert_eq!(doc.version, 3);
        assert_eq!(doc.functions.len(), 1);
        assert_eq!(doc.functions[0].declared, vec!["io.output"]);
        assert_eq!(doc.functions[0].gaps, vec!["unknown-function"]);
        assert!(text.contains("\"steins-effects-baseline\": 3"));
    }

    #[test]
    fn an_unknown_version_is_refused() {
        let text = r#"{"steins-effects-baseline": 99, "functions": []}"#;
        assert!(parse(text).unwrap_err().contains("not readable"));
    }

    /// A version-1 file has no gap kinds to compare, so it is refused like any
    /// other version this build does not read, and the message says how to move on.
    #[test]
    fn a_version_one_baseline_is_refused() {
        let text = r#"{"steins-effects-baseline": 1, "functions": []}"#;
        let err = parse(text).unwrap_err();
        assert!(err.contains("version 1 is not readable") && err.contains("expected 3"), "{err}");
        assert!(err.contains("--set-baseline"), "the way out: {err}");
    }

    /// A real version-1 file holds entries without the version-2 fields. They must
    /// not be what the refusal trips on.
    #[test]
    fn a_version_one_file_with_entries_is_refused_as_a_version() {
        let text = r#"{
  "steins-effects-baseline": 1,
  "functions": [
    { "file": "a.php", "symbol": "f", "proven": ["io"], "declared": [], "exhaustive": true }
  ]
}"#;
        let err = parse(text).unwrap_err();
        assert!(err.starts_with("effect baseline version 1 is not readable"), "{err}");
        assert!(!err.contains("missing field"), "{err}");
    }

    #[test]
    fn a_file_without_a_version_says_so() {
        let err = parse(r#"{"functions": []}"#).unwrap_err();
        assert!(err.contains("no `steins-effects-baseline` version"), "{err}");
        assert!(parse("not json").unwrap_err().starts_with("cannot parse effect baseline"));
    }

    #[test]
    fn a_coverage_event_names_its_cause_in_either_direction() {
        let mut open = entry("f", &[], &[], false);
        open.gaps = vec!["no-effect-row".to_owned(), "user-code-reach".to_owned()];
        let closed = entry("f", &[], &[], true);

        let narrowed = diff(std::slice::from_ref(&closed), std::slice::from_ref(&open));
        assert_eq!(narrowed.events.len(), 1);
        assert_eq!(narrowed.events[0].category, Category::CoverageNarrowed);
        assert_eq!(
            narrowed.events[0].line(),
            "a.php f: coverage narrowed (exhaustive → non-exhaustive; \
             now no-effect-row, user-code-reach)"
        );

        // A completion names what the baseline was missing.
        let completed = diff(&[open], &[closed]);
        assert_eq!(completed.events[0].category, Category::CoverageCompleted);
        assert_eq!(
            completed.events[0].line(),
            "a.php f: coverage completed (non-exhaustive → exhaustive; \
             was no-effect-row, user-code-reach)"
        );
    }

    /// The throw lane's data rides the entry but is not compared: this report is
    /// the effect baseline's, and its events stay the effect lane's.
    #[test]
    fn the_throw_lane_is_stored_and_not_compared() {
        let closed = entry("f", &[], &[], true);
        let mut open = closed.clone();
        open.throws_exhaustive = false;
        open.throws_gaps = vec!["no-throw-row".to_owned()];
        assert!(diff(std::slice::from_ref(&closed), std::slice::from_ref(&open)).events.is_empty());

        let text = render(vec![open]);
        let doc = parse(&text).expect("readable");
        assert!(!doc.functions[0].throws_exhaustive);
        assert_eq!(doc.functions[0].throws_gaps, vec!["no-throw-row"]);
    }
}
