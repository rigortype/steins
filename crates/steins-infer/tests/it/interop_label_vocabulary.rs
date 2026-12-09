//! The interop stratum's **vocabulary** check (`effect.interop-unknown-label`, issue
//! #311): tells a typo'd effect label from a human's prose, where PHPStan reads neither.
//!
//! ADR-0082 settled the *bound*: an unrecognized label makes the whole tag unspecified
//! (matching upstream), so a genuine typo silently checks nothing. This id is the
//! interop spec's fail-open visibility for that cost — suppressible, unlike the
//! attribute stratum's `effect.unknown-label`.
//!
//! The hard half is what stays silent, so that is what most of this file pins: only a
//! near miss, a recognized sibling label, a dot-path shape, or a retired spelling
//! reports — never a lone far-off word.

use std::collections::BTreeMap;

use steins_infer::profile::ProfileConfigs;
use steins_infer::{
    Diagnostic, EFFECT_ID, Floor, INTEROP_UNKNOWN_LABEL_ID, Layer, UNKNOWN_LABEL_ID, check, layer,
    surface_floor,
};
use steins_syntax::SourceTree;

/// Parse + check inline PHP, keeping only the diagnostics with `id`.
fn of_id(src: &str, id: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "test.php").into_iter().filter(|d| d.id == id).collect()
}

/// The one vocabulary finding `src` earns, or a failure naming what came instead.
fn one_vocabulary(src: &str) -> Diagnostic {
    let f = of_id(src, INTEROP_UNKNOWN_LABEL_ID);
    assert_eq!(f.len(), 1, "expected exactly one vocabulary finding, got: {f:#?}");
    f.into_iter().next().unwrap()
}

/// Whether the built-in profile `name` shows `d`.
fn surfaced(name: &str, d: &Diagnostic) -> bool {
    ProfileConfigs(BTreeMap::new()).resolve(Some(name)).unwrap().is_surfaced(d)
}

// THE GUARANTEE: prose is never read as a fumbled label.

#[test]
fn a_one_word_note_is_silent_on_every_profile_forever() {
    // The motivating shape: `database` is far from every label, has no dot, is
    // alone in its list, and was never retired — nothing says "label" over "note".
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure database */\n",
        "function save(string $row): void { file_put_contents('/x', $row); }\n",
    );
    let tree = SourceTree::parse(src);
    let all = check(&tree, tree.functions(), "test.php");
    let effectful: Vec<&Diagnostic> = all.iter().filter(|d| d.id.starts_with("effect.")).collect();
    assert!(effectful.is_empty(), "prose earns no effect finding at all: {effectful:#?}");
    // Off every built-in surface — no profile a user can opt into turns this into a finding.
    for name in ["default", "contracts", "strict", "pedantic"] {
        let shown: Vec<&Diagnostic> =
            all.iter().filter(|d| surfaced(name, d) && d.id == INTEROP_UNKNOWN_LABEL_ID).collect();
        assert!(shown.is_empty(), "`{name}` must stay silent on prose: {shown:#?}");
    }
}

// Signal (a): near a known label.

#[test]
fn a_near_miss_reports_with_the_registry_suggestion() {
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure io.netwrok */\n",
        "function fetch(): string { return file_get_contents('/x'); }\n",
    );
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'io.netwrok' in @phpstan-impure on fetch() — the whole tag reads as \
         unspecified and bounds nothing; did you mean 'io.network'?"
    );
    assert_eq!(d.line, 3, "anchored at the declaration, like the attribute-side finding");
}

#[test]
fn the_near_miss_is_off_the_default_surface_and_on_at_contracts() {
    // A bare `steins check` cannot start failing over pre-existing docblocks; enabling
    // envelope enforcement is what turns on the check that keeps enforcement honest.
    let d = one_vocabulary(concat!(
        "<?php\n",
        "/** @phpstan-impure io.netwrok */\n",
        "function fetch(): string { return file_get_contents('/x'); }\n",
    ));
    assert!(!surfaced("default", &d), "a bare check stays quiet");
    assert!(surfaced("contracts", &d), "it rides with the other envelope findings");
    assert!(surfaced("strict", &d), "and the ladder is cumulative");
}

#[test]
fn nondet_tyme_reports_through_the_near_miss_signal_not_the_shape_one() {
    // Pins WHICH signal fires: `tyme` → `time` is one edit, so signal (a) wins over
    // the dot-path shape (signal (c)) — evidence is weighed in order.
    let d = one_vocabulary(concat!(
        "<?php\n",
        "/** @phpstan-impure nondeterministic.tyme */\n",
        "function now(): int { return time(); }\n",
    ));
    assert_eq!(
        d.message,
        "unknown effect label 'nondeterministic.tyme' in @phpstan-impure on now() — the whole tag \
         reads as unspecified and bounds nothing; did you mean 'nondeterministic.time'?"
    );
}

// Signal (b): a recognized sibling in the same list.

#[test]
fn a_recognized_sibling_makes_even_a_prose_shaped_token_report() {
    // The deliberately aggressive edge: `database` is the very token the guarantee
    // above protects, but here it reports because `io.db` sits beside it in the list.
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure io.db, database */\n",
        "function save(string $row): void { file_put_contents('/x', $row); }\n",
    );
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'database' in @phpstan-impure on save() — the whole tag reads as \
         unspecified and bounds nothing"
    );
    // No suggestion: nothing in the vocabulary is close enough to name.
    assert!(!d.message.contains("did you mean"));
    // The recognized member is not itself reported.
    assert_eq!(of_id(src, INTEROP_UNKNOWN_LABEL_ID).len(), 1);
    // And the bound is still ⊤: the hygiene rule has no vote on the reading.
    assert!(of_id(src, EFFECT_ID).is_empty(), "an inert tag checks nothing, typo or not");
}

// Signal (c): dot-path shape.

#[test]
fn a_dot_path_reports_though_nothing_is_near_it() {
    // `cache.warmup` is far from every entry and alone in its list — only its shape speaks.
    let d = one_vocabulary(concat!(
        "<?php\n",
        "/** @phpstan-impure cache.warmup */\n",
        "function warm(): void { file_put_contents('/x', 'y'); }\n",
    ));
    assert_eq!(
        d.message,
        "unknown effect label 'cache.warmup' in @phpstan-impure on warm() — the whole tag reads \
         as unspecified and bounds nothing"
    );
}

// Signal (d): a spelling this project retired.

#[test]
fn the_retired_output_root_gets_the_d_v2_migration_and_no_phantom_bound() {
    // `output` → `io.output` is distance 3, past the suggestion cap, hence the
    // retirement table; the tag stays inert regardless (no resurrected bound).
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure output */\n",
        "function render(): void { echo 'hi'; header('X: 1'); }\n",
    );
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'output' in @phpstan-impure on render() — the whole tag reads as \
         unspecified and bounds nothing; 'output' was retired, so write io.output.buffer for \
         echo-shaped code, writes-global.headers for header()/setcookie(), or the umbrella \
         io.output"
    );
    assert!(
        of_id(src, EFFECT_ID).is_empty(),
        "no envelope-exceeded from a phantom bound — the tag reads as ⊤, not as `output`"
    );
}

#[test]
fn the_exactly_replaceable_retirement_names_its_one_replacement() {
    let d = one_vocabulary(concat!(
        "<?php\n",
        "/** @phpstan-impure output.header */\n",
        "function send(): void { header('X: 1'); }\n",
    ));
    assert_eq!(
        d.message,
        "unknown effect label 'output.header' in @phpstan-impure on send() — the whole tag reads \
         as unspecified and bounds nothing; 'output.header' was retired, so write \
         writes-global.headers"
    );
}

// Class-level tags.

#[test]
fn a_class_level_tag_is_reported_once_on_the_class() {
    // One declaration, one finding — not one per method it would have covered.
    let src = concat!(
        "<?php\n",
        "/** @phpstan-all-methods-impure io.netwrok */\n",
        "class Client {\n",
        "    public function fetch(): string { return file_get_contents('/x'); }\n",
        "    public function post(): string { return file_get_contents('/y'); }\n",
        "}\n",
    );
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'io.netwrok' in @phpstan-all-methods-impure on class Client — the \
         whole tag reads as unspecified and bounds nothing; did you mean 'io.network'?"
    );
    assert_eq!(d.line, 3, "anchored at the class name");
}

#[test]
fn a_method_tag_is_reported_at_the_method() {
    let d = one_vocabulary(concat!(
        "<?php\n",
        "class Client {\n",
        "    /** @phpstan-impure io.netwrok */\n",
        "    public function fetch(): string { return file_get_contents('/x'); }\n",
        "}\n",
    ));
    assert_eq!(
        d.message,
        "unknown effect label 'io.netwrok' in @phpstan-impure on Client::fetch() — the whole tag \
         reads as unspecified and bounds nothing; did you mean 'io.network'?"
    );
    assert_eq!(d.line, 4);
}

// Shadowing: a docblock nobody read cannot mislead anybody.

#[test]
fn an_attribute_envelope_shadows_the_docblocks_vocabulary_too() {
    // ADR-0082 §1's shadowing is total: with an attribute present the docblock is
    // never consulted for the bound, so reporting its spelling would report a line
    // the analyzer deliberately did not read.
    let src = concat!(
        "<?php\n",
        "class Client {\n",
        "    /** @phpstan-impure io.netwrok */\n",
        "    #[\\Steins\\Effect('io')]\n",
        "    public function fetch(): string { return file_get_contents('/x'); }\n",
        "}\n",
    );
    let f = of_id(src, INTEROP_UNKNOWN_LABEL_ID);
    assert!(f.is_empty(), "the shadowed docblock is not vocabulary-checked: {f:#?}");
    // And the attribute stratum is unmoved — its label is known, so nothing at all.
    assert!(of_id(src, UNKNOWN_LABEL_ID).is_empty());
}

// The attribute stratum keeps its own id, layer, and floor.

#[test]
fn the_attribute_spelling_still_earns_its_own_mechanics_id() {
    let src = "<?php\n#[\\Steins\\Effect('io.netwrok')]\nfunction f(): void {}\n";
    let f = of_id(src, UNKNOWN_LABEL_ID);
    assert_eq!(f.len(), 1);
    assert_eq!(
        f[0].message,
        "unknown effect label 'io.netwrok' in #[\\Steins\\Effect] on f() — did you mean \
         'io.network'?",
        "the near-miss wording of the attribute path is untouched"
    );
    assert!(of_id(src, INTEROP_UNKNOWN_LABEL_ID).is_empty(), "one stratum, one id");
    // The two ids are different claims on different surfaces, and stay so.
    assert_eq!(layer(UNKNOWN_LABEL_ID), Some(Layer::Mechanics));
    assert_eq!(surface_floor(UNKNOWN_LABEL_ID), Some(Floor::Default));
    assert_eq!(layer(INTEROP_UNKNOWN_LABEL_ID), Some(Layer::Contract));
    assert_eq!(surface_floor(INTEROP_UNKNOWN_LABEL_ID), Some(Floor::Contracts));
}

#[test]
fn the_attribute_spelling_of_a_retired_label_now_says_what_to_write() {
    // Issue #311's one attribute-side change: before the table this stuck at 'output',
    // since edit-distance can't reach an ADR-0083 rename. Same id, layer, floor.
    let src = "<?php\n#[\\Steins\\Effect('output')]\nfunction render(): void { echo 'hi'; }\n";
    let f = of_id(src, UNKNOWN_LABEL_ID);
    assert_eq!(f.len(), 1);
    assert_eq!(
        f[0].message,
        "unknown effect label 'output' in #[\\Steins\\Effect] on render() — 'output' was retired, \
         so write io.output.buffer for echo-shaped code, writes-global.headers for \
         header()/setcookie(), or the umbrella io.output"
    );
    assert_eq!(f[0].id, UNKNOWN_LABEL_ID, "still the mechanics id it always was");
}

// `failure.*` (issue #805): registered, but outside the interop vocabulary.
// ADR-0082 §4 takes the registry minus `failure.*`, which names value provenance
// (ADR-0042), so an interop tag naming one reads as ⊤ like any unknown label.

#[test]
fn a_failure_label_in_an_impure_tag_reads_as_unspecified_and_reports() {
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure failure.input */\n",
        "function stamp(): int { return time(); }\n",
    );
    // Before the fix this read as the bound `{failure.input}` and `time()` exceeded it.
    assert!(of_id(src, EFFECT_ID).is_empty(), "the tag bounds nothing, so nothing exceeds it");
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'failure.input' in @phpstan-impure on stamp() — the whole tag \
         reads as unspecified and bounds nothing; failure.* names value provenance, not an effect"
    );
    assert!(!surfaced("default", &d), "same floor as every other vocabulary finding");
    assert!(surfaced("contracts", &d));
}

#[test]
fn a_failure_label_in_a_class_level_tag_reads_as_unspecified_and_reports() {
    let src = concat!(
        "<?php\n",
        "/** @phpstan-all-methods-impure failure.input */\n",
        "class Stamper {\n",
        "    public function stamp(): int { return time(); }\n",
        "}\n",
    );
    assert!(of_id(src, EFFECT_ID).is_empty(), "the class tag bounds nothing either");
    assert_eq!(
        one_vocabulary(src).message,
        "unknown effect label 'failure.input' in @phpstan-all-methods-impure on class Stamper — \
         the whole tag reads as unspecified and bounds nothing; failure.* names value \
         provenance, not an effect"
    );
}

#[test]
fn a_failure_label_beside_a_real_one_still_makes_the_whole_tag_inert() {
    // ⊤ composition: `nondeterministic.time` alone would be exceeded by the file write.
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure nondeterministic.time, failure.environment */\n",
        "function save(): int { file_put_contents('/x', 'y'); return time(); }\n",
    );
    assert!(of_id(src, EFFECT_ID).is_empty(), "no narrowing to the recognized subset");
    let d = one_vocabulary(src);
    assert!(d.message.starts_with("unknown effect label 'failure.environment' "), "{}", d.message);
}

#[test]
fn a_registered_effect_label_still_bounds_where_failure_does_not() {
    // The control for the witnesses above: same body, same tags, a non-failure label.
    let own = concat!(
        "<?php\n",
        "/** @phpstan-impure nondeterministic.random */\n",
        "function stamp(): int { return time(); }\n",
    );
    let f = of_id(own, EFFECT_ID);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(
        f[0].message,
        "time() has effect nondeterministic.time, but stamp() is declared @phpstan-impure \
         nondeterministic.random — nondeterministic.time exceeds the envelope"
    );
    assert!(of_id(own, INTEROP_UNKNOWN_LABEL_ID).is_empty());
    let class = concat!(
        "<?php\n",
        "/** @phpstan-all-methods-impure nondeterministic.random */\n",
        "class Stamper {\n",
        "    public function stamp(): int { return time(); }\n",
        "}\n",
    );
    assert_eq!(of_id(class, EFFECT_ID).len(), 1, "the class-level control bounds too");
    assert!(of_id(class, INTEROP_UNKNOWN_LABEL_ID).is_empty());
}

#[test]
fn a_near_miss_of_a_failure_label_suggests_nothing() {
    // The registry's nearest entry is `failure.input`, which the tag would refuse in
    // turn — so the finding keeps the dot-path reading and names no replacement.
    let d = one_vocabulary(concat!(
        "<?php\n",
        "/** @phpstan-impure failure.inptu */\n",
        "function stamp(): int { return time(); }\n",
    ));
    assert_eq!(
        d.message,
        "unknown effect label 'failure.inptu' in @phpstan-impure on stamp() — the whole tag \
         reads as unspecified and bounds nothing"
    );
}

#[test]
fn the_attribute_spelling_still_takes_a_failure_label() {
    // Issue #805 narrows the interop stratum only: the checked attribute keeps the
    // registry as its vocabulary, `failure.*` included, and stays a bound.
    let src = concat!(
        "<?php\n",
        "#[\\Steins\\Effect('failure.input')]\n",
        "function stamp(): int { return time(); }\n",
    );
    assert!(of_id(src, UNKNOWN_LABEL_ID).is_empty(), "a registered label, not a typo");
    assert!(of_id(src, INTEROP_UNKNOWN_LABEL_ID).is_empty(), "one stratum, one id");
    assert_eq!(of_id(src, EFFECT_ID).len(), 1, "still the bound `{{failure.input}}`");
}

// Suppression: a contract-layer id a migration can absorb.

#[test]
fn the_id_is_suppressible_by_name() {
    // Why the layer matters: a mid-migration codebase may carry many of these, and
    // the contract layer is what lets a baseline or inline ignore absorb them.
    use steins_infer::apply_inline_ignores;
    let src = concat!(
        "<?php\n",
        "/** @phpstan-impure io.netwrok */\n",
        "function fetch(): string { return file_get_contents('/x'); } ",
        "// @steins-ignore effect.interop-unknown-label\n",
    );
    let tree = SourceTree::parse(src);
    let raw = check(&tree, tree.functions(), "test.php");
    assert_eq!(raw.iter().filter(|d| d.id == INTEROP_UNKNOWN_LABEL_ID).count(), 1);
    let outcome = apply_inline_ignores(raw, &[("test.php".to_owned(), &tree)]);
    assert_eq!(
        outcome.kept.iter().filter(|d| d.id == INTEROP_UNKNOWN_LABEL_ID).count(),
        0,
        "the registry-governed inline ignore channel reaches this id"
    );
    assert_eq!(outcome.suppressed, 1);
}

// Issue #1255 (S0): a hyphen inside a segment makes a hyphenated remainder a tag. Each shape
// is a value-returning method of an `@phpstan-all-methods-pure` class whose body echoes.

/// A class-level pure tag over one method whose docblock is `method_doc` and body echoes.
fn hyphen_class(method_doc: &str) -> String {
    format!(
        "<?php\n/** @phpstan-all-methods-pure */\nclass C {{\n    /** {method_doc} */\n    \
         public function m(): string {{ echo 'x'; return 'y'; }}\n}}\n"
    )
}

fn exceeded_count(src: &str) -> usize {
    of_id(src, EFFECT_ID).len()
}

#[test]
fn a_lone_hyphenated_label_is_a_tag_that_wins_over_the_class_tag() {
    // Before S0 the remainder was prose, the method had no tag, and the class tag reported.
    let src = hyphen_class("@phpstan-impure side-effect");
    assert_eq!(exceeded_count(&src), 0, "{:#?}", of_id(&src, EFFECT_ID));
    // The unknown label in a lone list shows no label intent: silent on every profile.
    assert!(of_id(&src, INTEROP_UNKNOWN_LABEL_ID).is_empty());
}

#[test]
fn a_hyphenated_label_beside_a_known_sibling_reads_unspecified_and_reports_the_vocabulary() {
    let src = hyphen_class("@phpstan-impure io.db, side-effect");
    assert_eq!(exceeded_count(&src), 0, "one unknown member makes the list unspecified");
    let d = one_vocabulary(&src);
    assert!(d.message.contains("unknown effect label 'side-effect'"), "{}", d.message);
    assert!(surfaced("contracts", &d));
}

#[test]
fn the_unchanged_shapes_stay_as_they_were() {
    // A lone far word was already a list; a known label still bounds; a near miss still hints.
    assert_eq!(exceeded_count(&hyphen_class("@phpstan-impure database")), 0);
    assert_eq!(exceeded_count(&hyphen_class("@phpstan-impure io.db")), 1);
    let near = hyphen_class("@phpstan-impure io.db, io.netwrok");
    assert!(one_vocabulary(&near).message.contains("did you mean 'io.network'?"));
    // Spaces still end a list: prose stays no tag, so the class tag reports (bug #1265).
    assert_eq!(exceeded_count(&hyphen_class("@phpstan-impure writes to the cache")), 1);
}

#[test]
fn a_malformed_hyphen_is_still_no_tag() {
    for tag in ["io-", "io--db", "-io"] {
        let src = hyphen_class(&format!("@phpstan-impure {tag}"));
        assert_eq!(exceeded_count(&src), 1, "`{tag}` is no tag, so the class tag reports");
    }
}

#[test]
fn a_parameter_list_is_a_trailing_comment_and_never_a_list() {
    // `writes-args($a)` is the label `writes-args` plus a comment: a tag, and since
    // ADR-0107 S3 a known one, so the echo exceeds the method's own bound.
    let src = hyphen_class("@phpstan-impure writes-args($a)");
    let ds = of_id(&src, EFFECT_ID);
    assert_eq!(ds.len(), 1, "{ds:#?}");
    assert!(ds[0].message.contains("@phpstan-impure writes-args"), "{}", ds[0].message);
    // With a following label the remainder is no list at all: bare, no tag, class tag reports.
    let bare = hyphen_class("@phpstan-impure writes-args($a), io.db");
    let ds = of_id(&bare, EFFECT_ID);
    assert_eq!(ds.len(), 1, "{ds:#?}");
    assert!(!ds[0].message.contains("writes-args"), "{}", ds[0].message);
}

// The predicate behind the finding is `label_intent`: a retired spelling, a near miss of a
// known label, a known sibling in the list, or a dot path of two or more segments. A lone
// single-segment word far from every label stays silent. The retired and sibling branches are
// pinned above; the hyphenated shapes of the other branches are below.

#[test]
fn a_lone_hyphenated_dot_path_reports_at_contracts_and_not_by_default() {
    let src = hyphen_class("@phpstan-impure reads-global.stat-cache");
    assert_eq!(exceeded_count(&src), 0, "the tag is unspecified and wins over the class tag");
    let d = one_vocabulary(&src);
    assert!(d.message.contains("unknown effect label 'reads-global.stat-cache'"), "{}", d.message);
    assert!(surfaced("contracts", &d));
    assert!(!surfaced("default", &d));
}

#[test]
fn a_hyphenated_near_miss_reports_with_the_suggestion() {
    let src = hyphen_class("@phpstan-impure io-db");
    assert_eq!(exceeded_count(&src), 0);
    let d = one_vocabulary(&src);
    assert!(d.message.contains("did you mean 'io.db'?"), "{}", d.message);
    assert!(surfaced("contracts", &d));
    assert!(!surfaced("default", &d));
}

#[test]
fn a_lone_single_segment_hyphenated_word_is_silent_on_every_profile() {
    let src = hyphen_class("@phpstan-impure side-effect");
    assert!(of_id(&src, INTEROP_UNKNOWN_LABEL_ID).is_empty());
    assert_eq!(exceeded_count(&src), 0);
}

// ADR-0107: the three edge shapes of the respelling, one per surface that reads a retired
// label differently.

#[test]
fn a_retired_attribute_label_is_unknown_and_admits_nothing() {
    // The v0.1.x spelling of the clock: unknown, naming the replacement, and as an envelope
    // it admits nothing, so the body that reads the clock exceeds it.
    let src = "<?php\n#[\\Steins\\Effect('nondet.time')]\nfunction f() { return time(); }\n";
    let unknown = of_id(src, UNKNOWN_LABEL_ID);
    assert_eq!(unknown.len(), 1, "{unknown:#?}");
    assert_eq!(
        unknown[0].message,
        "unknown effect label 'nondet.time' in #[\\Steins\\Effect] on f() — 'nondet.time' was \
         retired, so write nondeterministic.time"
    );
    let exceeded = of_id(src, EFFECT_ID);
    assert_eq!(exceeded.len(), 1, "{exceeded:#?}");
    let first = &exceeded[0].message;
    assert!(first.contains("time() has effect nondeterministic.time"), "{exceeded:#?}");
    assert!(surfaced("contracts", &exceeded[0]), "reported from the contracts profile up");
    // The new spelling admits it.
    let ok = concat!(
        "<?php\n#[\\Steins\\Effect('nondeterministic.time')]\n",
        "function f() { return time(); }\n"
    );
    assert!(of_id(ok, UNKNOWN_LABEL_ID).is_empty() && of_id(ok, EFFECT_ID).is_empty());
}

#[test]
fn a_refinement_of_a_retired_attribute_label_names_the_retired_ancestor() {
    let src = "<?php\n#[\\Steins\\Effect('io.fs.s3')]\nfunction f() { return 1; }\n";
    let unknown = of_id(src, UNKNOWN_LABEL_ID);
    assert_eq!(unknown.len(), 1, "{unknown:#?}");
    assert_eq!(
        unknown[0].message,
        "unknown effect label 'io.fs.s3' in #[\\Steins\\Effect] on f() — 'io.fs.s3' is under \
         'io.fs', which was retired, so write io.files"
    );
}

#[test]
fn a_declared_global_has_no_successor_and_no_longer_admits_both_verbs() {
    let src = concat!(
        "<?php\n#[\\Steins\\Effect('global')]\n",
        "function f(): void { ini_set('precision', '10'); ini_get('precision'); }\n",
    );
    let unknown = of_id(src, UNKNOWN_LABEL_ID);
    assert_eq!(unknown.len(), 1, "{unknown:#?}");
    assert_eq!(
        unknown[0].message,
        "unknown effect label 'global' in #[\\Steins\\Effect] on f() — 'global' was retired, so \
         write reads-global and writes-global (there is no single label for both)"
    );
    let both = src.replace("'global'", "'reads-global', 'writes-global'");
    assert!(of_id(&both, UNKNOWN_LABEL_ID).is_empty() && of_id(&both, EFFECT_ID).is_empty());
}

#[test]
fn a_retired_label_in_an_interop_tag_reads_unspecified_and_names_the_replacement() {
    let src = concat!(
        "<?php\n/** @phpstan-impure io.fs.read */\n",
        "function slurp(string $p): string { return file_get_contents($p); }\n",
    );
    assert!(of_id(src, UNKNOWN_LABEL_ID).is_empty(), "never effect.unknown-label on a tag");
    assert!(of_id(src, EFFECT_ID).is_empty(), "the tag bounds nothing");
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'io.fs.read' in @phpstan-impure on slurp() — the whole tag reads \
         as unspecified and bounds nothing; 'io.fs.read' was retired, so write io.files.read"
    );
    assert!(!surfaced("default", &d));
    assert!(surfaced("contracts", &d));
}

#[test]
fn a_refinement_of_a_retired_label_in_an_interop_tag_names_the_retired_ancestor() {
    // The tag stays fail-open, as for the retired node itself; only the guidance is longer.
    let src = concat!(
        "<?php\n/** @phpstan-impure io.fs.s3 */\n",
        "function slurp(string $p): string { return file_get_contents($p); }\n",
    );
    assert!(of_id(src, UNKNOWN_LABEL_ID).is_empty(), "never effect.unknown-label on a tag");
    assert!(of_id(src, EFFECT_ID).is_empty(), "the tag bounds nothing");
    let d = one_vocabulary(src);
    assert_eq!(
        d.message,
        "unknown effect label 'io.fs.s3' in @phpstan-impure on slurp() — the whole tag reads as \
         unspecified and bounds nothing; 'io.fs.s3' is under 'io.fs', which was retired, so \
         write io.files"
    );
    assert!(!surfaced("default", &d));
    assert!(surfaced("contracts", &d));
}
