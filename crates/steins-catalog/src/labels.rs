//! The hierarchical label registry (ADR-0018): the builtin label table
//! ([`known_labels`]), prefix subsumption ([`subsumes`]), the core roots a
//! plugin may only refine ([`core_roots`], ADR-0068), the retired spellings
//! ([`retired_label`]), and [`LabelRegistry`] — the registry as one run sees
//! it, builtins plus whatever the plugin channel registered.
//!
//! The table is the union of ADR-0018's taxonomy and every label the effect
//! tables can color a builtin with; the tests at the bottom check that the
//! effect rows, the stream narrowing included, never produce a label the
//! registry does not know.

/// The hierarchical **label registry** (ADR-0018): the set of known effect
/// labels. A declared envelope label outside this set (and not an ancestor of
/// any entry — see [`is_known_label`]) earns an `effect.unknown-label`
/// diagnostic.
///
/// The union of every label [`effect_labels`] can color a builtin with and the
/// core taxonomy roots/parents of ADR-0018. Ecosystem/private labels
/// (`io.redis`, `email.send`) are **not** here — a plugin opens the registry
/// beside it; see [`LabelRegistry`], what inference actually asks.
///
/// [`effect_labels`]: crate::effect_labels
#[must_use]
pub fn known_labels() -> &'static [&'static str] {
    BUILTIN_LABELS
}

/// The **core taxonomy roots** of ADR-0018 — the label roots Steins itself owns.
///
/// A plugin may register *descendants* of these (`io.redis`, `io.db.dynamo`),
/// so subsumption works with no new machinery; a **new root** must instead
/// equal the plugin's composer vendor name (ADR-0068 §2), which is what the
/// vendor-root rule checks against this list.
///
/// The roots are PHPStan 2.4's own (`io`, `nondeterministic`, `reads-global`,
/// `writes-global`, `writes-this`, `writes-args`, `sleep`, `exit`) and the Steins
/// extensions upstream has no name for (`eval`, `ffi`, `failure`; ADR-0107).
/// The roots this project retired (`global`, `mutate`, `nondet`, `output`) are **not**
/// listed, and stay reserved by their [`retired_label_under`] rows: a plugin may
/// neither refine one nor claim one as a vendor root (ADR-0068 §2).
#[must_use]
pub fn core_roots() -> &'static [&'static str] {
    &[
        "eval", "exit", "failure", "ffi", "io", "nondeterministic", "reads-global", "sleep",
        "writes-args", "writes-global", "writes-this",
    ]
}

/// Whether `label` lies under some [`core_roots`] entry — equal to a root, or a
/// dot-path descendant of one. The ADR-0068 §2 predicate a plugin registration
/// passes when it refines Steins' own taxonomy instead of opening a new root.
#[must_use]
pub fn is_core_label(label: &str) -> bool {
    core_roots().iter().any(|&r| r == label || subsumes(r, label))
}

/// The builtin label table [`known_labels`] returns, shared with [`LabelRegistry`]
/// so the builtin-only and extended views cannot drift.
const BUILTIN_LABELS: &[&str] = {
    // Sorted; ADR-0018's taxonomy plus every label `effect_labels` uses, spelled as PHPStan
    // 2.4 spells them (ADR-0107).
    &[
        // Code-as-data escape hatch beside `ffi` (ADR-0046 amendment): an
        // `eval(...)` site. Its payload is unseen, so the body is also `…?`.
        "eval",
        "exit",
        // Failure-cause provenance family (ADR-0042): labels value provenance,
        // not an effect. See [`failure_arms`].
        "failure",
        "failure.environment",
        "failure.input",
        "failure.resource",
        // Opaque native boundary (FFI, effects_gaps.md §3): OO-only.
        "ffi",
        "io",
        "io.db",
        "io.files",
        "io.files.read",
        "io.files.write",
        // Ambient input channel (ADR-0083, issue #318), from
        // [`narrowed_stream_labels`]; `$_GET` reads stay `reads-global`.
        "io.input",
        "io.network",
        "io.network.http",
        // Ambient output channel (ADR-0083); children split on `ob_start()` capture.
        "io.output",
        "io.output.buffer", // OB-layer output — the only `ob_start()`-deductible.
        "io.output.stderr", // Process-fd writes, which OB cannot touch.
        "io.output.stdout",
        "io.process",
        "io.process.ipc", // System-V / shared-memory IPC (effects_gaps.md §4).
        "io.process.signal", // Signal delivery/handling (pcntl/posix; effects_gaps.md §1).
        "nondeterministic",
        "nondeterministic.random",
        "nondeterministic.time",
        "reads-global",
        // Ambient settings (ADR-0101): process-owned cells a builtin reads
        // implicitly and only the script's own calls rewrite. A cell's label is
        // registered in the slice that colours its first row, never ahead of one.
        // The default charset and the iconv entries, which the HTML and `iconv_*` readers fall
        // back to: the first row is `ini_get` of one of those names (S6-core); the `$encoding`
        // readers colour it from S6d. The `mb_*` readers moved to `mbstring` in S4.
        "reads-global.encoding",
        // The process environment block: `getenv` reads it (S6c: the first row of the cell; no
        // ini entry feeds it).
        "reads-global.env",
        "reads-global.ini", // `ini_get('include_path')`, `bcmath.scale`, `error_reporting`.
        "reads-global.locale", // LC_* as `setlocale` leaves it.
        // The mbstring extension's own state, upstream's part of the same name (ADR-0107 S4): the
        // `mb_*` readers and the mb-regex functions; the first row is `mb_strlen`.
        "reads-global.mbstring",
        // `precision`, as a `%s` of a float reads it (S3: the first row to colour it).
        "reads-global.precision",
        "reads-global.timezone", // `ini_get('date.timezone')` (S6-core).
        // Passes time and writes nothing (ADR-0107, upstream's `sleep`): `sleep`, `usleep`.
        "sleep",
        "writes-global",
        "writes-global.encoding",
        "writes-global.env", // `putenv` rewrites the block `getenv` reads (S6c).
        // The response-header list `header()`, `setcookie()` and `http_response_code()` rewrite
        // and `headers_list()` reads back (ADR-0107, upstream's name; effects_gaps.md §2).
        "writes-global.headers",
        "writes-global.ini",
        "writes-global.locale",
        "writes-global.mbstring", // `mb_internal_encoding('SJIS')`, `ini_set('mbstring.language')`.
        "writes-global.precision", // `ini_set('precision', …)` (S6-core).
        "writes-global.timezone",
        // A by-reference write through a by-ref parameter of the enclosing function: the
        // caller's binding (ADR-0063 §2.3, ADR-0107 S3; upstream's name).
        "writes-args",
        // A by-reference write into a property of `$this`, and `PDOStatement::setFetchMode`
        // (ADR-0107 S3; upstream's name).
        "writes-this",
    ]
};

/// Whether `envelope_label` **subsumes** `effect_label` under ADR-0018 prefix
/// subsumption: true iff they are equal, or `effect_label` extends
/// `envelope_label` by a dot-path segment (a declared `io` admits an inferred
/// `io.network.http`). Segment-aware, so `io` does **not** subsume `iota`.
#[must_use]
pub fn subsumes(envelope_label: &str, effect_label: &str) -> bool {
    effect_label == envelope_label
        || effect_label
            .strip_prefix(envelope_label)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Whether a declared envelope `label` is **known** to the registry: it is a
/// registry entry, or an ancestor of one (an internal taxonomy path). Since the
/// registry already lists every internal node, the ancestor clause matters only
/// for labels finer than the registry taxonomy — `io.netwrok` is neither a node nor
/// an ancestor of one, so it stays unknown (→ `effect.unknown-label`), while
/// every registry root is accepted.
#[must_use]
pub fn is_known_label(label: &str) -> bool {
    known_labels().iter().any(|&k| admits(label, k))
}

/// The registry label nearest to an unknown `label`, for a typo suggestion
/// (`io.netwrok` → `io.network`). Returns `None` when nothing is close. The metric is a
/// simple Levenshtein distance capped so only genuinely near names suggest.
#[must_use]
pub fn nearest_label(label: &str) -> Option<&'static str> {
    nearest_of(label, known_labels().iter().copied())
}

/// Whether a registry entry `entry` makes declared `label` known: `label` is the
/// entry itself, or an ancestor path of it. The one rule [`is_known_label`] and
/// [`LabelRegistry::is_known`] share, so the builtin-only and extended views
/// cannot answer differently for the same entry.
fn admits(label: &str, entry: &str) -> bool {
    entry == label || subsumes(label, entry)
}

/// The nearest of `entries` to `label` under the capped Levenshtein metric.
fn nearest_of<'a>(label: &str, entries: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    entries
        .map(|k| (levenshtein(label, k), k))
        .filter(|&(d, _)| d <= 2)
        .min_by_key(|&(d, _)| d)
        .map(|(_, k)| k)
}

/// A label spelling this project has **retired**, paired with what to write in
/// its place. Lives beside the registry, read by both the attribute check and
/// the interop one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetiredLabel {
    /// The retired spelling, as unmigrated code still writes it.
    pub spelling: &'static str,
    /// What to write instead — prose, since one retirement can fan out to
    /// several new labels.
    pub guidance: &'static str,
}

/// Every label spelling Steins has retired, with replacement guidance — the
/// table [`retired_label`] looks up.
///
/// **A row is appended whenever a taxonomy node moves or is renamed**: the
/// Levenshtein suggestion of [`nearest_label`] cannot reach a rename more than
/// two edits away. The first two rows are ADR-0083's move of the ambient
/// output channel under `io` (`output` → `io.output.*`, distance 3); the rest
/// are ADR-0107's respelling to PHPStan 2.4's names.
const RETIRED_LABELS: &[RetiredLabel] = &[
    // ADR-0083 split `output` over three children on one question (can
    // `ob_start()` capture this?), so there is no single replacement to name.
    RetiredLabel {
        spelling: "output",
        guidance: "io.output.buffer for echo-shaped code, writes-global.headers for \
                   header()/setcookie(), or the umbrella io.output",
    },
    RetiredLabel { spelling: "output.header", guidance: "writes-global.headers" },
    // ADR-0107: the spelling moved to PHPStan 2.4's. A row per retired node, each naming
    // what to write; the `setting` parents have no one-label successor.
    RetiredLabel {
        spelling: "global",
        guidance: "reads-global and writes-global (there is no single label for both)",
    },
    RetiredLabel { spelling: "global.read", guidance: "reads-global" },
    RetiredLabel {
        spelling: "global.read.setting",
        guidance: "reads-global, or the cells you mean: reads-global.locale, .precision, \
                   .timezone, .encoding, .mbstring, .env, .ini",
    },
    RetiredLabel {
        spelling: "global.read.setting.encoding",
        guidance: "reads-global.encoding (iconv_* and the HTML functions) or reads-global.mbstring \
                   (mb_*)",
    },
    RetiredLabel { spelling: "global.read.setting.env", guidance: "reads-global.env" },
    RetiredLabel { spelling: "global.read.setting.ini", guidance: "reads-global.ini" },
    RetiredLabel { spelling: "global.read.setting.locale", guidance: "reads-global.locale" },
    RetiredLabel {
        spelling: "global.read.setting.precision",
        guidance: "reads-global.precision",
    },
    RetiredLabel { spelling: "global.read.setting.timezone", guidance: "reads-global.timezone" },
    RetiredLabel { spelling: "global.write", guidance: "writes-global" },
    RetiredLabel {
        spelling: "global.write.setting",
        guidance: "writes-global, or the cells you mean: writes-global.locale, .precision, \
                   .timezone, .encoding, .mbstring, .env, .ini",
    },
    RetiredLabel {
        spelling: "global.write.setting.encoding",
        guidance: "writes-global.encoding (iconv_* and the HTML functions) or writes-global.mbstring \
                   (mb_*)",
    },
    RetiredLabel { spelling: "global.write.setting.env", guidance: "writes-global.env" },
    RetiredLabel { spelling: "global.write.setting.ini", guidance: "writes-global.ini" },
    RetiredLabel { spelling: "global.write.setting.locale", guidance: "writes-global.locale" },
    RetiredLabel {
        spelling: "global.write.setting.precision",
        guidance: "writes-global.precision",
    },
    RetiredLabel {
        spelling: "global.write.setting.timezone",
        guidance: "writes-global.timezone",
    },
    RetiredLabel { spelling: "io.fs", guidance: "io.files" },
    RetiredLabel { spelling: "io.fs.read", guidance: "io.files.read" },
    RetiredLabel { spelling: "io.fs.write", guidance: "io.files.write" },
    RetiredLabel { spelling: "io.ipc", guidance: "io.process.ipc" },
    RetiredLabel { spelling: "io.net", guidance: "io.network" },
    RetiredLabel { spelling: "io.net.http", guidance: "io.network.http" },
    // ADR-0107 S2: the header family crossed roots, into `writes-global`.
    RetiredLabel { spelling: "io.output.header", guidance: "writes-global.headers" },
    RetiredLabel { spelling: "io.signal", guidance: "io.process.signal" },
    // ADR-0107 S3: a by-reference write is named by its target, and one into the
    // frame's own local is no effect at all.
    RetiredLabel {
        spelling: "mutate",
        guidance: "writes-this for the object's own state, writes-args for a by-reference \
                   argument, writes-global for static or global state",
    },
    RetiredLabel {
        spelling: "mutate.local",
        guidance: "nothing: a write into the function's own local is no longer an effect",
    },
    RetiredLabel { spelling: "nondet", guidance: "nondeterministic" },
    RetiredLabel { spelling: "nondet.random", guidance: "nondeterministic.random" },
    RetiredLabel { spelling: "nondet.time", guidance: "nondeterministic.time" },
];

/// The retirement row for `label`, if this project retired that spelling.
#[must_use]
pub fn retired_label(label: &str) -> Option<&'static RetiredLabel> {
    RETIRED_LABELS.iter().find(|r| r.spelling == label)
}

/// The retirement row for `label` **or for its nearest retired ancestor** — the
/// row of `io.fs` for `io.fs.s3`, which a plugin or a project might still write
/// under the retired node. A refinement of a retired node names nothing in the
/// new taxonomy, so a surface that refuses retired spellings (the configuration,
/// a plugin manifest) refuses it too.
#[must_use]
pub fn retired_label_under(label: &str) -> Option<&'static RetiredLabel> {
    RETIRED_LABELS
        .iter()
        .filter(|r| subsumes(r.spelling, label))
        .max_by_key(|r| r.spelling.len())
}

/// Why an unrecognized label reads as an **attempt at a label** rather than as
/// human prose ([`LabelRegistry::label_intent`]). Variants are the evidence, in
/// weighing order: the first two carry something to suggest, the last two are
/// evidence of intent with nothing to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelIntent<'a> {
    /// A spelling this project retired — the strongest signal, since Steins
    /// itself once printed that name.
    Retired(&'static RetiredLabel),
    /// Within [`LabelRegistry::nearest`]'s edit cap of a known label, which is
    /// also the suggestion to print.
    Near(&'a str),
    /// Some *other* member of the same tag's label list is a recognized label —
    /// prose does not usually sit in a comma list beside a real effect label.
    KnownSibling,
    /// Two or more dot-path segments, a shape a one-word English note can't take.
    DotPath,
}

/// The label registry **as one run sees it**: the builtin table ([`known_labels`])
/// plus whatever the ADR-0012/0039 plugin channel registered (ADR-0068).
/// Inference asks this, not the free functions, so a plugin-registered label
/// stops earning `effect.unknown-label` without the builtin table growing.
///
/// [`LabelRegistry::builtin`] is the closed default view for a caller with no
/// project in hand. Extension labels are validated *before* they arrive here —
/// the ADR-0068 §2 vendor-root rule is a load-time gate in the discovery layer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelRegistry {
    /// Registered extension labels, sorted and deduplicated so two runs that
    /// discovered the same plugins compare equal (a salsa input requirement).
    extensions: Vec<String>,
}

impl LabelRegistry {
    /// The builtin-only registry — what every caller without a plugin channel
    /// wants.
    #[must_use]
    pub fn builtin() -> Self {
        Self { extensions: Vec::new() }
    }

    /// The builtin registry extended with `labels` (already vendor-root checked).
    #[must_use]
    pub fn with_extensions<I: IntoIterator<Item = String>>(labels: I) -> Self {
        let mut extensions: Vec<String> = labels.into_iter().collect();
        extensions.sort();
        extensions.dedup();
        Self { extensions }
    }

    /// The registered extension labels, sorted.
    #[must_use]
    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }

    /// Whether this registry has no extensions.
    #[must_use]
    pub fn is_builtin_only(&self) -> bool {
        self.extensions.is_empty()
    }

    /// [`is_known_label`] over builtins **and** extensions.
    #[must_use]
    pub fn is_known(&self, label: &str) -> bool {
        is_known_label(label) || self.extensions.iter().any(|k| admits(label, k))
    }

    /// [`nearest_label`] over builtins **and** extensions — so a typo of a
    /// registered ecosystem label suggests that label, not a core one.
    #[must_use]
    pub fn nearest(&self, label: &str) -> Option<&str> {
        let builtin = known_labels().iter().copied();
        nearest_of(label, builtin.chain(self.extensions.iter().map(String::as_str)))
    }

    /// Whether an unrecognized `label`, written in a tag whose whole label list
    /// is `siblings`, carries evidence of **label intent** — and if so, which
    /// (issue #311).
    ///
    /// `None` matters: a bare word far from every known label, alone in its
    /// list, is indistinguishable from the one-word note PHPStan lets a
    /// docblock carry, and guessing "it is a label" is what ADR-0082 refuses —
    /// `None` means *stay silent*, permanently.
    ///
    /// Callers filter out already-known labels first; this checks siblings
    /// only, not `label` itself.
    #[must_use]
    pub fn label_intent<'a>(&'a self, label: &str, siblings: &[String]) -> Option<LabelIntent<'a>> {
        if let Some(r) = retired_label_under(label) {
            return Some(LabelIntent::Retired(r));
        }
        if let Some(near) = self.nearest(label) {
            return Some(LabelIntent::Near(near));
        }
        if siblings.iter().any(|s| s != label && self.is_known(s)) {
            return Some(LabelIntent::KnownSibling);
        }
        let mut segments = label.split('.');
        if segments.clone().count() >= 2 && segments.all(|s| !s.is_empty()) {
            return Some(LabelIntent::DotPath);
        }
        None
    }
}

/// Plain Levenshtein edit distance (small strings, so the quadratic DP is fine).
fn levenshtein(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use crate::StreamTarget::{Constant, Literal};
    use crate::{effect_labels, narrowed_stream_labels as narrowed};
    use super::{
        LabelIntent, is_core_label, is_known_label, nearest_label, retired_label,
        retired_label_under, subsumes,
    };

    #[test]
    fn io_db_is_a_registered_label() {
        assert!(is_known_label("io.db"));
        assert!(subsumes("io", "io.db"), "coarse io admits io.db");
        assert!(!subsumes("io.db", "io"), "and not the other way round");
        assert!(!subsumes("io.files", "io.db"), "siblings do not subsume");
    }

    #[test]
    fn subsumption_is_prefix_and_segment_aware() {
        assert!(subsumes("io", "io"), "equal labels subsume");
        assert!(subsumes("io", "io.files.write"), "coarse admits fine");
        assert!(subsumes("nondeterministic", "nondeterministic.random"));
        assert!(subsumes("io.files.read", "io.files.read"));
        assert!(!subsumes("io.files.read", "io.files.write"), "siblings do not subsume");
        assert!(!subsumes("io.network", "io"), "fine does not admit coarse");
        assert!(!subsumes("io", "iota"), "non-segment prefix is not subsumption");
        assert!(!subsumes("io.network", "io.netwrok"), "io.network does not subsume io.netwrok");
    }

    #[test]
    fn registry_roots_are_known() {
        for label in [
            "io.output", "io", "io.files", "io.files.read", "io.files.write", "io.network",
            "io.network.http", "io.db", "io.process", "reads-global", "writes-global",
            "nondeterministic", "nondeterministic.random", "nondeterministic.time", "exit",
            "writes-this", "writes-args", "eval", "reads-global.locale", "writes-global.locale",
        ] {
            assert!(is_known_label(label), "{label} should be a known registry label");
        }
    }

    #[test]
    fn typos_and_private_labels_are_unknown() {
        assert!(!is_known_label("io.netwrok"), "typo is unknown");
        assert!(!is_known_label("email.send"), "private/plugin label is unknown for now");
        assert!(!is_known_label("nondeterministic.rand"), "close typo still unknown");
    }

    #[test]
    fn nearest_label_suggests_the_obvious_typo() {
        assert_eq!(nearest_label("io.netwrok"), Some("io.network"));
        assert_eq!(nearest_label("io.outpt"), Some("io.output"));
        assert_eq!(nearest_label("completely-different"), None);
        // The retired ADR-0083 spelling is NOT a near miss (distance 3, past
        // the cap) — why `RETIRED_LABELS` exists (issue #311).
        assert_eq!(nearest_label("output"), None);
        assert_eq!(nearest_label("output.header"), None);
    }

    #[test]
    fn the_retired_table_carries_the_adr_0083_migration() {
        let out = retired_label("output").expect("the retired output root");
        assert_eq!(out.spelling, "output");
        assert_eq!(
            out.guidance,
            "io.output.buffer for echo-shaped code, writes-global.headers for \
             header()/setcookie(), or the umbrella io.output"
        );
        assert_eq!(
            retired_label("output.header").map(|r| r.guidance),
            Some("writes-global.headers")
        );
        assert_eq!(
            retired_label("io.output.header").map(|r| r.guidance),
            Some("writes-global.headers")
        );
        assert_eq!(retired_label("io.output"), None);
        assert_eq!(retired_label("io.netwrok"), None);
        assert_eq!(retired_label("database"), None);
        for label in ["io.output", "io.output.buffer", "writes-global.headers"] {
            assert!(is_known_label(label), "{label} is named as a replacement");
        }
    }

    #[test]
    fn label_intent_tells_a_typo_from_a_humans_prose() {
        let r = super::LabelRegistry::builtin();
        let alone: Vec<String> = Vec::new();

        // THE GUARANTEE (issue #311): a bare word, far from everything, alone in
        // its list, is prose as far as this predicate is concerned — forever.
        assert_eq!(r.label_intent("database", &alone), None);
        assert_eq!(r.label_intent("todo", &alone), None);
        // (a) near a known label.
        assert_eq!(r.label_intent("io.netwrok", &alone), Some(LabelIntent::Near("io.network")));
        assert_eq!(
            r.label_intent("nondeterministic.tyme", &alone),
            Some(LabelIntent::Near("nondeterministic.time"))
        );
        // (b) a recognized sibling in the same list turns even prose-shaped
        // `database` into evidence — the deliberately aggressive signal.
        let beside = vec!["io.db".to_owned(), "database".to_owned()];
        assert_eq!(r.label_intent("database", &beside), Some(LabelIntent::KnownSibling));
        // The sibling must be a *different* token: a list of one unknown label
        // repeated is not evidence of anything.
        let itself = vec!["database".to_owned(), "database".to_owned()];
        assert_eq!(r.label_intent("database", &itself), None);
        // (c) dot-path shape, with nothing near and no known sibling.
        assert_eq!(r.label_intent("cache.warmup", &alone), Some(LabelIntent::DotPath));
        // A trailing dot is not a second segment.
        assert_eq!(r.label_intent("database.", &alone), None);
        // (d) a retirement outranks the rest, and reaches where the metric cannot.
        let retired = r.label_intent("output", &alone).expect("the retired spelling reports");
        assert!(matches!(retired, LabelIntent::Retired(row) if row.spelling == "output"));
        // A refinement of a retired node reads the nearest retirement, not the dot-path shape.
        let under = r.label_intent("io.fs.s3", &alone).expect("a refinement of a retired node");
        assert!(matches!(under, LabelIntent::Retired(row) if row.spelling == "io.fs"));
        // An extension label a plugin registered makes its own typos near misses.
        let plugged = super::LabelRegistry::with_extensions(["acme.cache".to_owned()]);
        assert_eq!(plugged.label_intent("acme.cach", &alone), Some(LabelIntent::Near("acme.cache")));
    }

    #[test]
    fn the_builtin_registry_answers_exactly_as_the_free_functions_do() {
        let r = super::LabelRegistry::builtin();
        assert!(r.is_builtin_only());
        for label in ["io", "io.db", "nondeterministic.time", "exit", "writes-this"] {
            assert_eq!(r.is_known(label), is_known_label(label), "{label}");
        }
        for label in ["io.netwrok", "email.send", "acme.cache"] {
            assert!(!r.is_known(label), "{label} is not in the closed set");
        }
        assert_eq!(r.nearest("io.netwrok"), Some("io.network"));
    }

    #[test]
    fn an_extension_label_becomes_known_without_the_builtin_table_growing() {
        let r = super::LabelRegistry::with_extensions(["acme.cache".to_owned()]);
        assert!(r.is_known("acme.cache"));
        assert!(!is_known_label("acme.cache"));
        assert!(!r.is_known("acme.cach"));
        assert_eq!(r.nearest("acme.cach"), Some("acme.cache"));
        assert!(r.is_known("acme"));
        assert!(!r.is_known("acme.cache.hit"));
    }

    #[test]
    fn core_roots_are_the_ones_a_plugin_may_only_refine() {
        // ADR-0068 §2: descendants of these are open to any plugin.
        assert!(is_core_label("io.redis"));
        assert!(is_core_label("io"));
        assert!(is_core_label("writes-global"));
        assert!(!is_core_label("acme.cache"));
        assert!(!is_core_label("output"));
        assert!(is_core_label("io.output.buffer"));
        assert!(!is_core_label("email.send"));
        assert!(!is_core_label("iota.thing"));
        // ADR-0046 amendment: `eval` is Steins' own root, so a plugin may
        // refine it but never claim it as a vendor root.
        assert!(is_core_label("eval"));
        assert!(is_core_label("eval.literal"));
        assert!(!is_core_label("evaluator"));
    }

    /// ADR-0101, ADR-0107: the setting cells hang directly under the two verb
    /// roots, so a declared `reads-global` or `writes-global` admits them by
    /// prefix and nothing else does.
    #[test]
    fn the_setting_labels_are_registered_and_ride_the_global_prefixes() {
        for label in [
            "reads-global", "reads-global.locale",
            "reads-global.precision", "reads-global.timezone",
            "reads-global.encoding", "reads-global.mbstring", "reads-global.env",
            "reads-global.ini",
            "writes-global", "writes-global.locale", "writes-global.precision",
            "writes-global.timezone", "writes-global.encoding", "writes-global.mbstring",
            "writes-global.env", "writes-global.ini",
        ] {
            assert!(is_known_label(label), "{label}");
            assert!(is_core_label(label), "{label} is under a core root");
        }
        assert!(subsumes("reads-global", "reads-global.locale"));
        assert!(subsumes("writes-global", "writes-global.locale"));
        assert!(!subsumes("reads-global", "writes-global.locale"), "a write is not a read");
        assert!(!subsumes("writes-global", "reads-global.locale"), "a read is not a write");
        assert!(!subsumes("reads-global.locale", "reads-global"), "fine is not coarse");
        assert!(!is_known_label("reads-global.settings"), "a typo stays unknown");
        assert!(!is_known_label("reads-global.setting"), "the `setting` parent is retired");
        assert!(!is_known_label("writes-global.setting"), "the `setting` parent is retired");
        assert!(is_known_label("reads-global.env"), "registered with getenv (S6c)");
        assert!(is_known_label("writes-global.env"), "registered with putenv (S6c)");
        assert!(is_known_label("reads-global.precision"), "registered with its first row");
        assert!(subsumes("reads-global", "reads-global.precision"));
        assert!(!subsumes("reads-global.locale", "reads-global.precision"));
    }

    #[test]
    fn new_effect_labels_are_registered_and_subsume() {
        for label in [
            "ffi", "io.process.signal", "io.process.ipc", "writes-global.headers", "sleep",
            "io.input",
        ] {
            assert!(is_known_label(label), "{label} should be a known registry label");
        }
        assert!(subsumes("io", "io.process.signal"), "coarse io admits io.process.signal");
        assert!(subsumes("io", "io.process.ipc"), "coarse io admits io.process.ipc");
        assert!(
            subsumes("io.output", "io.output.buffer"),
            "coarse io.output admits io.output.buffer"
        );
        // ADR-0083: bare `io` is the ambient channels' ancestor too.
        assert!(subsumes("io", "io.output.buffer"), "io admits the ambient output channel");
        assert!(subsumes("io", "io.input"));
        assert!(!is_known_label("io.output.header"), "retired: the headers left `io`");
        assert!(subsumes("writes-global", "writes-global.headers"));
        assert!(!subsumes("io", "writes-global.headers"), "headers are outside `io`");
        assert!(!subsumes("io.output", "writes-global.headers"));
        assert!(!subsumes("io", "sleep"), "a sleep is not an io effect (ADR-0107)");
        assert!(!subsumes("nondeterministic", "sleep"));
        assert!(!subsumes("io.process.signal", "io.process.ipc"), "siblings do not subsume");
        assert!(!subsumes("io", "ffi"));
    }

    #[test]
    fn eval_is_a_top_level_escape_hatch_beside_ffi() {
        // ADR-0046 amendment (owner ruling 2026-09-26): a root of its own, so no
        // coarser label admits it — reading a file is `io`, running code is not.
        assert!(is_known_label("eval"));
        assert!(!subsumes("io", "eval"));
        assert!(!subsumes("ffi", "eval"));
        assert!(!subsumes("eval", "evaluate"), "segment-aware");
        assert_eq!(nearest_label("evl"), Some("eval"));
    }

    #[test]
    fn a_by_reference_write_is_named_by_its_target() {
        for root in ["writes-this", "writes-args", "writes-global"] {
            assert!(is_known_label(root) && is_core_label(root), "{root}");
        }
        assert!(!subsumes("writes-args", "writes-this"), "the split means something");
        assert!(!subsumes("writes-global", "writes-this"));
        assert!(!is_known_label("mutate") && !is_known_label("mutate.local"));
        assert!(!is_core_label("mutate"), "a retired root is reserved, not refinable");
    }

    #[test]
    fn every_narrowed_label_is_a_registry_entry() {
        let targets = [
            Literal("/tmp/x"), Literal("https://h/x"), Literal("ftp://h/x"), Literal("ssh2.exec://h/x"),
            Literal("unix:///s"), Literal("expect://ls"), Literal("data://text/plain,x"),
            Literal("php://output"), Literal("php://stdout"), Literal("php://stderr"),
            Literal("php://input"), Literal("php://memory"), Literal("php://temp"),
            Literal("phar:///a.phar/x"), Literal("php://filter/resource=https://h/x"),
            Constant("STDIN"), Constant("STDOUT"), Constant("STDERR"),
        ];
        let modes = [None, Some(Literal("r")), Some(Literal("w")), Some(Literal("r+"))];
        for name in ["file_get_contents", "file_put_contents", "fopen", "copy", "rename", "readfile",
                     "fpassthru", "fread", "fgets", "fwrite", "fputs", "unlink", "mkdir", "rmdir",
                     "touch", "scandir", "file_exists", "is_file", "is_dir"] {
            assert!(effect_labels(name).is_some(), "{name} must be catalogued");
            for &t in &targets {
                for &m in &modes {
                    let Some(labels) = narrowed(name, Some(t), m.or(Some(t))) else { continue };
                    for label in labels {
                        assert!(
                            super::is_known_label(label),
                            "{name}({t:?}) narrowed to unregistered label {label}"
                        );
                    }
                }
            }
        }
    }

    /// Every label of the registry as it stood before the respelling of ADR-0107
    /// (and the one accepted ancestor, `global`).
    const PRE_RUN_LABELS: &[&str] = &[
        "eval", "exit", "failure", "failure.environment", "failure.input", "failure.resource",
        "ffi", "global", "global.read", "global.read.setting", "global.read.setting.encoding",
        "global.read.setting.env", "global.read.setting.ini", "global.read.setting.locale",
        "global.read.setting.precision", "global.read.setting.timezone", "global.write",
        "global.write.setting", "global.write.setting.encoding", "global.write.setting.env",
        "global.write.setting.ini", "global.write.setting.locale",
        "global.write.setting.precision", "global.write.setting.timezone", "io", "io.db",
        "io.fs", "io.fs.read", "io.fs.write", "io.input", "io.ipc", "io.net", "io.net.http",
        "io.output", "io.output.buffer", "io.output.header", "io.output.stderr",
        "io.output.stdout", "io.process", "io.signal", "mutate", "mutate.local", "nondet",
        "nondet.random", "nondet.time",
    ];

    /// The label-shaped words of a retirement sentence: a first segment that is a
    /// root of the taxonomy.
    fn named_labels(guidance: &str) -> Vec<&str> {
        guidance
            .split(|c: char| !(c.is_ascii_lowercase() || c == '.' || c == '-'))
            .map(|t| t.trim_matches('.'))
            .filter(|t| !t.is_empty() && !t.starts_with('.'))
            .filter(|t| super::core_roots().contains(&t.split('.').next().unwrap_or(t)))
            .collect()
    }

    #[test]
    fn every_pre_run_label_is_still_known_or_retired_to_known_labels() {
        for &old in PRE_RUN_LABELS {
            if is_known_label(old) {
                continue;
            }
            let row = retired_label(old).unwrap_or_else(|| panic!("{old} lost without a row"));
            let named = named_labels(row.guidance);
            // One row retires a label to no label at all, and says so first.
            assert!(
                !named.is_empty() || row.guidance.starts_with("nothing:"),
                "{old}: the row names nothing to write"
            );
            for label in named {
                assert!(is_known_label(label), "{old} is retired to unknown `{label}`");
            }
        }
    }

    #[test]
    fn a_retired_spelling_is_never_a_known_label() {
        for r in super::RETIRED_LABELS {
            assert!(!is_known_label(r.spelling), "{} is both known and retired", r.spelling);
        }
    }

    #[test]
    fn the_respelling_rows_name_what_to_write() {
        let g = |l| retired_label(l).map(|r| r.guidance);
        assert_eq!(g("nondet.time"), Some("nondeterministic.time"));
        assert_eq!(g("io.fs.read"), Some("io.files.read"));
        assert_eq!(g("io.ipc"), Some("io.process.ipc"));
        assert_eq!(g("global.read.setting.timezone"), Some("reads-global.timezone"));
        assert_eq!(g("global.write"), Some("writes-global"));
        assert_eq!(
            g("global"),
            Some("reads-global and writes-global (there is no single label for both)")
        );
        assert!(g("global.read.setting").is_some_and(|s| s.starts_with("reads-global, or")));
        assert_eq!(
            g("mutate"),
            Some(
                "writes-this for the object's own state, writes-args for a by-reference \
                 argument, writes-global for static or global state"
            )
        );
        assert!(g("mutate.local").is_some_and(|s| s.starts_with("nothing:")));
    }

    #[test]
    fn a_refinement_of_a_retired_node_reads_the_nearest_retirement() {
        let under = |l| retired_label_under(l).map(|r| r.spelling);
        assert_eq!(under("io.fs"), Some("io.fs"));
        assert_eq!(under("io.fs.s3"), Some("io.fs"));
        assert_eq!(under("io.fs.read.cache"), Some("io.fs.read"));
        assert_eq!(under("output.header"), Some("output.header"));
        assert_eq!(under("io.files.s3"), None);
        assert_eq!(under("io.fsx"), None, "segment-aware");
        assert_eq!(under("nondeterministic.time"), None);
    }

    #[test]
    fn the_retired_roots_are_reserved_and_no_core_root() {
        for root in ["global", "mutate", "nondet", "output"] {
            assert!(!is_core_label(root), "{root} may not be refined by a plugin");
            assert!(retired_label_under(&format!("{root}.acme")).is_some(), "{root} is reserved");
            assert!(!is_known_label(root), "{root} is unknown, so a declaration earns a row");
        }
        assert!(!is_known_label("global"), "a declared `global` is unknown since ADR-0107");
        assert!(!is_known_label("nondet"));
    }
}
