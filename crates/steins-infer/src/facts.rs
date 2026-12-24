//! The per-file **facts** (issue #516): the projection of one file's tree that
//! every whole-universe phase reads, and the `facts` section that persists it.
//!
//! ## Why this exists
//!
//! With the walk proportional to the edit (#510, #512, #513), a warm no-change
//! rebuild's remaining cost was not: on a 341-file target, capture 14 ms +
//! **trees 40 ms** + analyze 9 ms. The 40 ms was every file's lowered tree
//! being decoded on every run, and it was decoded because a handful of phases
//! that run over the *whole* universe needed something only the tree carried:
//!
//! | phase | what it read off every tree |
//! |---|---|
//! | [`crate::dam::dam_facts`] | the first parse error, the dynamism sites |
//! | `never_returning_names` | every `: never` function's FQN and method's name |
//! | [`crate::declared_never`] | the names of the functions and methods declared `never`, by hint or docblock |
//! | the PHP-view guard | whether the file declares `PHP_VERSION_ID` |
//! | the parse-failure sweep | the first error and how many followed |
//! | [`crate::affected`] | the footprint, the declared names, the inheritance refs |
//! | the two fixpoints | every declaration's own row |
//! | the shard rebuild | every declaration, for `PackageShard::add_file` |
//! | the three reporting gates | whether any docblock spells `@throws` / purity / an envelope |
//!
//! Every one of those is a *summary* of a tree, orders of magnitude smaller
//! than the tree. Persisting the summaries is what lets a tree be decoded only
//! for a file that will actually be walked — which is what
//! [`crate::project::LazyTree`] then makes true.
//!
//! ## Resolved or unresolved?
//!
//! Issue #489's pinned design said the own rows' edges must persist
//! **unresolved** and be re-resolved at merge time, because an edge's existence
//! is a function of the merged universe. That is true of the edges and *also*
//! of everything else in an own row — whether a call contributes a builtin's
//! findings or an edge, whether a conditional-purity contract discharges, which
//! interface envelope the declared lane imports — so "persist the row
//! unresolved" would mean persisting the origins themselves, which is a slice
//! of the tree, plus the file's namespace contexts and its line table. It would
//! also need a second implementation of the classifier reading that form.
//!
//! This slice persists the rows **resolved**, and the licence is the affected
//! set the run has already computed. The argument:
//!
//! * An own row of a declaration in file F is a function of F's origins and of
//!   how the merged index resolves the names F *references*. Nothing else: the
//!   classifier runs on a bare [`crate::cx::Cx`] with no dam, no purity oracle
//!   and no PHP view.
//! * `affected` already over-approximates "some resolution F makes could have
//!   moved" — that is precisely what its delta leg and its one-hop call-graph
//!   leg exist for, and a *walk* of F resolves a superset of what the
//!   classifier resolves (the walk resolves the same call sites and then
//!   descends). So `F ∉ affected` implies F's row is what it was.
//! * The run is already willing to replay F's whole diagnostic block on that
//!   same judgement, and replaying a finding is the strictly stronger claim.
//!
//! So: the tree-derived half of a file's facts is licensed by the file's
//! content fingerprint alone; the own rows additionally need `F ∉ affected`.
//! The orchestrator drops the rows of an affected file and recomputes them —
//! from a tree it is loading anyway, because an affected file is walked.
//!
//! ## What the row does *not* cover, stated
//!
//! Two whole-universe reporting passes — `effect_diagnostics` and
//! `throw_diagnostics` — emit from a declaration's own docblock and cannot be
//! summarized, because what they emit depends on the propagated fixpoint. They
//! are gated per file instead ([`FileFacts::spells_throws`],
//! [`FileFacts::spells_envelope`]): a file whose declarations spell no
//! `@throws` produces nothing from the throw pass, so its tree is not touched.
//! The effects pass is coarser — its Liskov leg reads a class's *ancestors'*
//! envelopes, so a file declaring no envelope can still emit — and it therefore
//! loads every tree in a project that declares an envelope anywhere. That is
//! recorded rather than hidden: `#[\Steins\Pure]` is this analyzer's own
//! annotation and the phpstan interop tags are uncommon, so the measured
//! corpus pays nothing for it; narrowing it needs a persisted
//! class → envelope table and belongs with a later slice.
//!
//! ## Codec
//!
//! [`steins_db::wire`] inside a per-file payload of `steins-db`'s `facts`
//! section, the same framing and the same codec as `trace` (issue #504):
//! strict inverses, every decode failure a [`Miss`] the caller degrades to
//! reading the tree. The name keys travel as 64-bit hashes rather than strings
//! — the footprint is the bulk of the payload and a string table would undo
//! the point (measured: 19,766 deduplicated keys over `nikic/PHP-Parser`,
//! 158 KB as hashes). A hash collision is one-sided: it can make two distinct
//! names look like one, which adds an edge or a delta hit and walks a file that
//! need not have been. It cannot hide one.
//!
//! The hashes travel as **packed little-endian bytes**, not as a sequence of
//! integers: a key is uniformly random, so a varint spends nine bytes on it,
//! and the key vectors are the payload's bulk. They were hex under the JSON
//! codec for the same reason — one string beat an array of numbers — and hex
//! is exactly half as good as bytes.

//! **Two halves, one file.** The *value* — the row types and the three
//! projections a run without persisted facts still takes off a tree — compiles
//! everywhere, because `dam.rs` and the fixpoints read it on every path. The
//! *codec* and the whole-file derivation are native-only, like the rest of the
//! persistence surface (ADR-0065: the wasm graph never sees the store).

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;

#[cfg(not(target_arch = "wasm32"))]
use serde::{Deserialize, Serialize};
use steins_db::PackageShard;
#[cfg(not(target_arch = "wasm32"))]
use steins_db::{EffectsPolicy, PluginFacts};
#[cfg(not(target_arch = "wasm32"))]
use steins_domain::Certainty;
#[cfg(not(target_arch = "wasm32"))]
use steins_gen::Miss;
use steins_syntax::{DynamismKind, IncludePath, RetHintKind, ScopeOwner, SourceTree};

#[cfg(not(target_arch = "wasm32"))]
use crate::affected::{alias_key_edges, declared_keys, footprint_keys, inherit_keys};
#[cfg(not(target_arch = "wasm32"))]
use crate::class_surface::{class_surface, signatures};
use crate::declared_never::declared_never_of;
#[cfg(not(target_arch = "wasm32"))]
use crate::hierarchy::Hierarchy;
use crate::purity::EffectOwnRow;
#[cfg(not(target_arch = "wasm32"))]
use crate::site::{Binding, GapKind};
#[cfg(not(target_arch = "wasm32"))]
use crate::purity::{EffectFinding, classify_effect_sites};
#[cfg(not(target_arch = "wasm32"))]
use crate::project::{FileUnit, Index};
use crate::throws::ThrowOwnRow;
#[cfg(not(target_arch = "wasm32"))]
use crate::throws::{ResolvedCatch, ThrowFact, classify_throw_sites};
use crate::Sym;
#[cfg(not(target_arch = "wasm32"))]
use crate::cx::Cx;
#[cfg(not(target_arch = "wasm32"))]
use crate::site::reach::Frame;

// ---------------------------------------------------------------------------
// The key hash.
// ---------------------------------------------------------------------------

/// The stable 64-bit hash the name keys travel as (FNV-1a).
///
/// Stability matters within a run — a file whose facts were decoded and one
/// whose facts were just derived must agree — and across runs of the same
/// analyzer version, which the replay stamp already pins. Deliberately not
/// `DefaultHasher`: its output is explicitly not stable across releases.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn key_hash(key: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// ---------------------------------------------------------------------------
// The value.
// ---------------------------------------------------------------------------

/// One file's whole-universe projection — see the module docs for the table of
/// what reads which field.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileFacts {
    /// The file's first parse error, when it has one: position, message, and
    /// how many followed. The vendor presumption and the dam verdict are
    /// merge-time questions and are deliberately not baked in.
    pub(crate) parse_error: Option<ParseError>,
    /// The file's dam candidates (ADR-0049 §2), each with the pre-resolved
    /// include target the universe test compares against.
    pub(crate) dynamism: Vec<DamCandidate>,
    /// The keys of this file's `: never` functions (lowercase FQN) and methods (lowercase simple name).
    pub(crate) never_returning: Vec<String>,
    /// The keys of this file's functions and methods whose hint or docblock says `never`
    /// ([`crate::declared_never::declared_never_of`]).
    pub(crate) declared_never: Vec<String>,
    /// Whether the file declares a userland `PHP_VERSION_ID` (issue #29).
    pub(crate) version_id_declared: bool,
    /// Whether a name in the file sits over a byte the UTF-8 decode replaced (issue #927,
    /// ADR-0080 §3.2 interim): its own passes make no claim.
    pub(crate) names_lossy: bool,
    /// Whether any declaration's docblock spells `@throws` — the exact gate on
    /// whether `throw_diagnostics` can emit anything for this file.
    pub(crate) spells_throws: bool,
    /// Whether any declaration spells an effect envelope or an interop one.
    pub(crate) spells_envelope: bool,
    /// Whether any declaration's docblock spells a purity-bearing callable.
    pub(crate) spells_purity: bool,
    /// The affected set's footprint, hashed and sorted.
    pub(crate) footprint: Vec<u64>,
    /// The name keys this file declares, hashed and sorted.
    pub(crate) declares: Vec<u64>,
    /// The class keys this file's class-likes inherit from, hashed and sorted.
    pub(crate) inherits: Vec<u64>,
    /// What the declarations of this file's class-likes say, hashed
    /// (`class_surface.rs`): equal on both sides of an edit that moves no member, edge or
    /// modifier.
    pub(crate) surface: u64,
    /// The same for the functions and constants it declares (`class_surface.rs`).
    pub(crate) signatures: u64,
    /// What the file says of the class hierarchy, by name (`hierarchy.rs`).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) hierarchy: Hierarchy,
    /// This file's literal `class_alias` edges as `(alias, target)` key pairs.
    pub(crate) alias_edges: Vec<(u64, u64)>,
    /// The file's own [`PackageShard`] contribution, built at the canonical
    /// slot 0 and folded in under its real slot by
    /// [`PackageShard::absorb_file`].
    pub(crate) shard: PackageShard,
    /// The file's fixpoint own rows, or `None` when this run must recompute
    /// them (a changed file, an affected one, a decode that gave everything
    /// else but not these).
    pub(crate) rows: Option<OwnRows>,
}

/// A file's first parse error, as the parse-failure finding needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(target_arch = "wasm32"),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub(crate) struct ParseError {
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) message: String,
    /// How many further errors the file has past the first.
    pub(crate) further: usize,
}

/// One dam candidate: a runtime-definition construct's position and kind, with
/// the include target already resolved against the file's own directory.
/// Whether it *stands* is a merge-time question (the vendor presumption, the
/// universe membership test), exactly as `dam.rs`'s own module doc says.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(target_arch = "wasm32"),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub(crate) struct DamCandidate {
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) kind: CandidateKind,
}

/// Which runtime-definition construct a [`DamCandidate`] records. The include
/// arm carries the *pre-resolved* normalized target — `None` for a path that
/// can never be benign (unproven, or a relative literal), `Some(p)` for one
/// that is benign exactly when the universe holds `p`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(target_arch = "wasm32"),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub(crate) enum CandidateKind {
    Eval,
    Include { target: Option<String> },
    ClassAlias,
    DefineDynamic,
    ExtensionLoad,
}

/// A file's fixpoint own rows: the declarations it contributes, in the order
/// the fixpoints enumerate them, and each one's effect and throw row.
///
/// The sym list carries duplicates and its order is load bearing — the
/// fixpoints' final collect is driven by it (ADR-0048 §4 makes the *answer*
/// order-independent; the collect's iteration order is not).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnRows {
    pub(crate) syms: Vec<Sym>,
    pub(crate) effects: Vec<(Sym, EffectOwnRow)>,
    pub(crate) throws: Vec<(Sym, ThrowOwnRow)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FileFacts {
    /// The tree-derived half: everything that is a function of the file's bytes
    /// alone. [`Self::rows`] is left `None` for [`fill_rows`] to complete,
    /// because an own row additionally needs the merged index.
    pub(crate) fn from_tree(path: &str, tree: &SourceTree) -> Self {
        let mut shard = PackageShard::default();
        shard.add_file(0, path, tree);
        let spells = |doc: Option<&String>, needle: &str| doc.is_some_and(|t| t.contains(needle));
        let mut spells_throws = false;
        let mut spells_purity = false;
        let mut spells_envelope = false;
        let own_doc = |doc: Option<&String>| {
            (
                spells(doc, "throws"),
                spells(doc, "pure-callable") || spells(doc, "pure-closure"),
                crate::purity::spells_interop_envelope(doc),
            )
        };
        for f in tree.functions() {
            let (t, p, e) = own_doc(f.docblock.as_ref());
            spells_throws |= t;
            spells_purity |= p;
            spells_envelope |= e || f.effect_envelope.is_some();
        }
        for c in tree.classes() {
            // A class-level tag is a declaration of its own (ADR-0082 §5), and
            // it is read even when no method carries anything.
            spells_envelope |= crate::purity::spells_interop_envelope(c.docblock.as_ref());
            for m in &c.methods {
                let (t, p, e) = own_doc(m.docblock.as_ref());
                spells_throws |= t;
                spells_purity |= p;
                spells_envelope |= e || m.effect_envelope.is_some();
            }
        }
        Self {
            parse_error: parse_error_of(tree),
            dynamism: dam_candidates_of(path, tree),
            never_returning: never_returning_of(tree),
            declared_never: declared_never_of(tree),
            version_id_declared: tree.php_version_id_declared(),
            names_lossy: tree.names_lossy(),
            spells_throws,
            spells_envelope,
            spells_purity,
            footprint: footprint_keys(tree),
            declares: declared_keys(tree),
            inherits: inherit_keys(tree),
            surface: class_surface(tree),
            signatures: signatures(tree),
            hierarchy: Hierarchy::from_tree(tree),
            alias_edges: alias_key_edges(tree),
            shard,
            rows: None,
        }
    }
}

/// One file's first parse error, as the parse-failure finding needs it.
///
/// The three projections below are the ones a run *without* persisted facts
/// still needs per file (`check_project` and every other ungated entry point),
/// so they are their own functions rather than a whole [`FileFacts`]: deriving
/// the rest — the footprint, the shard, the own rows — would be real work on a
/// path that never asks for it.
pub(crate) fn parse_error_of(tree: &SourceTree) -> Option<ParseError> {
    tree.parse_errors().first().map(|first| {
        let pos = tree.position(first.span.start);
        ParseError {
            line: pos.line,
            column: pos.column,
            message: first.message.clone(),
            further: tree.parse_errors().len() - 1,
        }
    })
}

/// One file's dam candidates, with each include's target already resolved
/// against the file's own directory.
pub(crate) fn dam_candidates_of(path: &str, tree: &SourceTree) -> Vec<DamCandidate> {
    tree.dynamism_sites()
        .iter()
        .map(|site| {
            let pos = tree.position(site.span.start);
            DamCandidate {
                line: pos.line,
                column: pos.column,
                kind: match &site.kind {
                    DynamismKind::Eval => CandidateKind::Eval,
                    DynamismKind::Include(ip) => {
                        CandidateKind::Include { target: include_target(ip, path) }
                    }
                    DynamismKind::ClassAlias => CandidateKind::ClassAlias,
                    DynamismKind::DefineDynamic => CandidateKind::DefineDynamic,
                    DynamismKind::ExtensionLoad => CandidateKind::ExtensionLoad,
                },
            }
        })
        .collect()
}

/// The never-returning keys of every `: never` function and method in one file — the
/// per-file half of the run's never-returning veto set.
///
/// A function is keyed by its lowercase **FQN**: a file of several namespaces may declare
/// `One\g(): never` beside a `Two\g(): int`, and the simple name would veto the second
/// (issue #925). A method is keyed by its lowercase simple name, as ever — a call's receiver
/// class is not known where the set is read.
pub(crate) fn never_returning_of(tree: &SourceTree) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for scope in tree.scopes() {
        if scope.ret_hint.is_none_or(|h| h.kind != RetHintKind::Never) {
            continue;
        }
        let key = match &scope.owner {
            ScopeOwner::Function { fqn, .. } => fqn,
            ScopeOwner::Method { method, .. }
            | ScopeOwner::TraitMethod { method, .. }
            | ScopeOwner::AnonMethod { method, .. } => method,
            // A hook writes no return type of its own (`get(): int` is a parse
            // error), so no hook scope can ever carry a `: never` hint.
            ScopeOwner::TopLevel
            | ScopeOwner::Closure { .. }
            | ScopeOwner::PropertyHook { .. } => continue,
        };
        let lower = key.to_ascii_lowercase();
        if !out.contains(&lower) {
            out.push(lower);
        }
    }
    out
}

/// The normalized path an include's benignity test compares against the
/// universe, or `None` for a path that can never be benign.
///
/// The reading is `dam::include_is_benign`'s, moved to write time because it is
/// the half that is a function of the *file* — the universe membership test
/// that consumes it stays where it was, at merge time.
fn include_target(ip: &IncludePath, from: &str) -> Option<String> {
    match ip {
        IncludePath::Unproven => None,
        // `./x` is `Literal("./x")` — not absolute, so it stays unproven (A5:
        // `./` anchors to CWD, not the including file's directory).
        IncludePath::Literal(p) => {
            crate::dam::is_absolute(p).then(|| crate::dam::normalize_path(p))
        }
        IncludePath::DirRelative(suffix) => {
            let rel = suffix.strip_prefix('/').unwrap_or(suffix);
            Some(crate::dam::normalize_path(&crate::dam::join(crate::dam::dir_of(from), rel)))
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Fill in the own rows of every file whose facts do not carry them, from the
/// merged index this run built (issue #516).
///
/// Eager, deliberately, and only on the generation path: the fixpoints are lazy
/// everywhere else and stay so (a project spelling no envelope, no purity and
/// no `@throws` pays nothing for them). Here the rows must exist whether or not
/// a gate fires, because they are persisted — and a run that wrote facts
/// without rows would force the *next* run to decode that file's tree the
/// moment any gate started firing. The cost is bounded by what the run is
/// already doing: rows are computed only for files whose facts are being built
/// fresh, which are the files whose trees this run has in hand anyway.
pub(crate) fn fill_rows(
    facts: &mut [FileFacts],
    units: &[FileUnit<'_>],
    index: &Index,
    plugins: &PluginFacts,
    policy: &EffectsPolicy,
    floor: Option<(u16, u16)>,
) {
    for (fi, unit) in units.iter().enumerate() {
        if facts[fi].rows.is_some() {
            continue;
        }
        facts[fi].rows = Some(own_rows_of(units, index, plugins, policy, fi, unit, floor));
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// One file's own rows, in the enumeration order both fixpoints use:
/// functions, then each class's methods, then the closure/arrow bodies
/// (ADR-0033).
fn own_rows_of(
    units: &[FileUnit<'_>],
    index: &Index,
    plugins: &PluginFacts,
    policy: &EffectsPolicy,
    fi: usize,
    unit: &FileUnit<'_>,
    floor: Option<(u16, u16)>,
) -> OwnRows {
    let cx = Cx::new(units, index, fi, floor);
    let tree = unit.tree;
    let mut syms: Vec<Sym> = Vec::new();
    let mut effects: HashMap<Sym, EffectOwnRow> = HashMap::new();
    let mut throws: HashMap<Sym, ThrowOwnRow> = HashMap::new();
    let mut order: Vec<Sym> = Vec::new();
    let mut classify = |sym: Sym,
                        class_fqn: Option<&str>,
                        params: &[steins_syntax::Param],
                        sites: &[steins_syntax::SiteOrigin],
                        syms: &mut Vec<Sym>| {
        syms.push(sym.clone());
        if !effects.contains_key(&sym) {
            order.push(sym.clone());
        }
        let erow = effects.entry(sym.clone()).or_insert_with(EffectOwnRow::new);
        let frame = Frame::new(class_fqn, params, sites);
        classify_effect_sites(&cx, &frame, sites, plugins, policy, erow);
        let trow = throws.entry(sym).or_insert_with(ThrowOwnRow::new);
        classify_throw_sites(&cx, &frame, sites, trow);
    };
    for f in tree.functions() {
        classify(
            Sym::Func(f.fqn.clone()),
            None,
            &f.params,
            &f.sites,
            &mut syms,
        );
    }
    for c in tree.classes() {
        for m in &c.methods {
            classify(
                Sym::Method(c.fqn.clone(), m.name.clone()),
                // A trait method runs in its importer, an open receiver (ADR-0105).
                (!c.is_trait).then_some(&c.fqn),
                &m.params,
                &m.sites,
                &mut syms,
            );
        }
    }
    for scope in tree.scopes() {
        if let ScopeOwner::Closure { def_offset } = &scope.owner {
            classify(
                Sym::Closure(unit.path.to_owned(), *def_offset),
                None,
                &scope.params,
                &scope.sites,
                &mut syms,
            );
        }
    }
    OwnRows {
        syms,
        effects: order
            .iter()
            .map(|s| (s.clone(), effects.remove(s).expect("one row per distinct sym")))
            .collect(),
        throws: order
            .iter()
            .map(|s| (s.clone(), throws.remove(s).expect("one row per distinct sym")))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// The wire form.
// ---------------------------------------------------------------------------

/// One file's facts payload, as the `facts` section carries it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFacts {
    parse_error: Option<ParseError>,
    dynamism: Vec<DamCandidate>,
    never_returning: Vec<String>,
    declared_never: Vec<String>,
    version_id_declared: bool,
    names_lossy: bool,
    spells_throws: bool,
    spells_envelope: bool,
    spells_purity: bool,
    /// The packed little-endian key hashes — one byte string rather than a
    /// sequence of integers, which for uniformly random keys is both smaller
    /// (eight bytes each, against a varint's nine) and faster to scan.
    #[serde(with = "packed_keys")]
    footprint: Vec<u64>,
    #[serde(with = "packed_keys")]
    declares: Vec<u64>,
    #[serde(with = "packed_keys")]
    inherits: Vec<u64>,
    surface: u64,
    signatures: u64,
    hierarchy: Hierarchy,
    #[serde(with = "packed_keys")]
    alias_edges: Vec<u64>,
    shard: PackageShard,
    rows: StoredRows,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRows {
    syms: Vec<Sym>,
    effects: Vec<(Sym, StoredEffectRow)>,
    throws: Vec<(Sym, StoredThrowRow)>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEffectRow {
    findings: Vec<EffectFinding>,
    declared: Vec<String>,
    /// The gap kinds, sorted: exhaustive exactly when empty.
    gaps: Vec<GapKind>,
    edges: Vec<Sym>,
    untainting: Vec<Sym>,
    /// Each callee's bindings, in [`Sym`] order (issue #1275).
    bindings: Vec<(Sym, Vec<Binding>)>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredThrowRow {
    /// `(fact, certainty)` pairs — a JSON object cannot key on a struct.
    facts: Vec<(ThrowFact, u8)>,
    /// The gap kinds, sorted: exhaustive exactly when empty.
    gaps: Vec<GapKind>,
    edges: Vec<(Sym, Vec<Vec<ResolvedCatch>>)>,
}

#[cfg(not(target_arch = "wasm32"))]
/// The three [`Certainty`] values as their wire bytes; anything else is a
/// decode failure, so a doctored payload cannot invent a fourth.
fn certainty_byte(c: Certainty) -> u8 {
    match c {
        Certainty::No => 0,
        Certainty::Maybe => 1,
        Certainty::Yes => 2,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn certainty_of(b: u8) -> Option<Certainty> {
    match b {
        0 => Some(Certainty::No),
        1 => Some(Certainty::Maybe),
        2 => Some(Certainty::Yes),
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The key-hash vectors' codec: eight little-endian bytes per key, packed into
/// one byte string. The inverse is strict — a length that is not a whole
/// number of keys is a decode failure, which the section reader degrades to a
/// [`Miss`].
mod packed_keys {
    pub(super) fn pack(keys: &[u64]) -> Vec<u8> {
        let mut out = Vec::with_capacity(keys.len() * 8);
        for key in keys {
            out.extend_from_slice(&key.to_le_bytes());
        }
        out
    }

    pub(super) fn unpack(bytes: &[u8]) -> Option<Vec<u64>> {
        if !bytes.len().is_multiple_of(8) {
            return None;
        }
        Some(
            bytes
                .chunks_exact(8)
                .map(|c| u64::from_le_bytes(c.try_into().expect("eight bytes")))
                .collect(),
        )
    }

    pub(super) fn serialize<S: serde::Serializer>(
        keys: &[u64],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&pack(keys))
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u64>, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Vec<u64>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a whole number of packed 64-bit keys")
            }

            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Vec<u64>, E> {
                unpack(v).ok_or_else(|| E::custom("a partial packed key"))
            }
        }
        deserializer.deserialize_bytes(Visitor)
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Serialize one file's facts. Infallible: every field is plain data.
#[must_use]
pub(crate) fn facts_payload(facts: &FileFacts) -> Vec<u8> {
    let rows = facts.rows.as_ref().expect("facts are persisted with their rows filled in");
    let mut alias = Vec::with_capacity(facts.alias_edges.len() * 2);
    for (a, t) in &facts.alias_edges {
        alias.push(*a);
        alias.push(*t);
    }
    let stored = StoredFacts {
        parse_error: facts.parse_error.clone(),
        dynamism: facts.dynamism.clone(),
        never_returning: facts.never_returning.clone(),
        declared_never: facts.declared_never.clone(),
        version_id_declared: facts.version_id_declared,
        names_lossy: facts.names_lossy,
        spells_throws: facts.spells_throws,
        spells_envelope: facts.spells_envelope,
        spells_purity: facts.spells_purity,
        footprint: facts.footprint.clone(),
        declares: facts.declares.clone(),
        inherits: facts.inherits.clone(),
        surface: facts.surface,
        signatures: facts.signatures,
        hierarchy: facts.hierarchy.clone(),
        alias_edges: alias,
        shard: facts.shard.clone(),
        rows: StoredRows {
            syms: rows.syms.clone(),
            effects: rows
                .effects
                .iter()
                .map(|(sym, row)| {
                    let mut findings: Vec<EffectFinding> = row.findings.iter().cloned().collect();
                    findings.sort();
                    let mut declared: Vec<String> = row.declared.iter().cloned().collect();
                    declared.sort();
                    let mut edges: Vec<Sym> = row.edges.iter().cloned().collect();
                    edges.sort();
                    let mut untainting: Vec<Sym> = row.untainting.iter().cloned().collect();
                    untainting.sort();
                    (
                        sym.clone(),
                        StoredEffectRow {
                            findings,
                            declared,
                            gaps: row.gaps.iter().copied().collect(),
                            edges,
                            untainting,
                            bindings: row
                                .bindings
                                .iter()
                                .map(|(sym, b)| (sym.clone(), b.iter().cloned().collect()))
                                .collect(),
                        },
                    )
                })
                .collect(),
            throws: rows
                .throws
                .iter()
                .map(|(sym, row)| {
                    let mut facts: Vec<(ThrowFact, u8)> =
                        row.facts.iter().map(|(f, c)| (f.clone(), certainty_byte(*c))).collect();
                    facts.sort();
                    (
                        sym.clone(),
                        StoredThrowRow {
                            facts,
                            gaps: row.gaps.iter().copied().collect(),
                            edges: row.edges.clone(),
                        },
                    )
                })
                .collect(),
        },
    };
    steins_db::wire::to_vec(&stored).expect("a facts payload serializes")
}

#[cfg(not(target_arch = "wasm32"))]
/// Decode one file's facts. Every way the bytes can be wrong is a [`Miss`],
/// which the caller degrades to reading the file's tree.
pub(crate) fn read_facts(bytes: &[u8]) -> Result<FileFacts, Miss> {
    let corrupt = || Miss::Corrupt("facts payload is not a fact set");
    let stored: StoredFacts = steins_db::wire::from_slice(bytes).map_err(|_| corrupt())?;
    let alias = stored.alias_edges;
    if !alias.len().is_multiple_of(2) {
        return Err(corrupt());
    }
    let mut throws = Vec::with_capacity(stored.rows.throws.len());
    for (sym, row) in stored.rows.throws {
        let mut facts: HashMap<ThrowFact, Certainty> = HashMap::with_capacity(row.facts.len());
        for (fact, byte) in row.facts {
            facts.insert(fact, certainty_of(byte).ok_or_else(corrupt)?);
        }
        throws.push((sym, ThrowOwnRow { facts, gaps: row.gaps.into_iter().collect(), edges: row.edges }));
    }
    Ok(FileFacts {
        parse_error: stored.parse_error,
        dynamism: stored.dynamism,
        never_returning: stored.never_returning,
        declared_never: stored.declared_never,
        version_id_declared: stored.version_id_declared,
        names_lossy: stored.names_lossy,
        spells_throws: stored.spells_throws,
        spells_envelope: stored.spells_envelope,
        spells_purity: stored.spells_purity,
        footprint: stored.footprint,
        declares: stored.declares,
        inherits: stored.inherits,
        surface: stored.surface,
        signatures: stored.signatures,
        hierarchy: stored.hierarchy,
        alias_edges: alias.chunks(2).map(|p| (p[0], p[1])).collect(),
        shard: stored.shard,
        rows: Some(OwnRows {
            syms: stored.rows.syms,
            effects: stored
                .rows
                .effects
                .into_iter()
                .map(|(sym, row)| {
                    (
                        sym,
                        EffectOwnRow {
                            findings: row.findings.into_iter().collect(),
                            declared: row.declared.into_iter().collect(),
                            gaps: row.gaps.into_iter().collect(),
                            edges: row.edges.into_iter().collect(),
                            untainting: row.untainting.into_iter().collect(),
                            bindings: row
                                .bindings
                                .into_iter()
                                .map(|(sym, b)| (sym, b.into_iter().collect()))
                                .collect(),
                        },
                    )
                })
                .collect(),
            throws,
        }),
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The key hash is the *stable* one, not `DefaultHasher`: a run that
    /// derived a footprint and a run that decoded one must agree, and the
    /// stamp only pins the analyzer version.
    #[test]
    fn the_key_hash_is_pinned() {
        assert_eq!(key_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(key_hash("c:app\\widget"), key_hash("c:app\\widget"));
        assert_ne!(key_hash("c:a"), key_hash("c:b"));
    }

    /// The packed key form is a strict inverse, and refuses anything that is
    /// not a whole number of packed keys.
    #[test]
    fn packed_keys_round_trip_and_refuse_garbage() {
        use packed_keys::{pack, unpack};
        let keys = vec![0u64, 1, u64::MAX, key_hash("f:x")];
        assert_eq!(pack(&keys).len(), keys.len() * 8, "eight bytes a key, no more");
        assert_eq!(unpack(&pack(&keys)), Some(keys));
        assert_eq!(unpack(b""), Some(Vec::new()));
        assert_eq!(unpack(b"abc"), None);
        assert_eq!(unpack(&[0u8; 15]), None);
    }

    /// Every field of a file's facts survives the disk boundary, own rows
    /// included — and a doctored payload is a `Miss`, never a partial value.
    #[test]
    fn a_fact_set_round_trips_through_its_payload() {
        let tree = SourceTree::parse(
            "<?php\nnamespace App;\nuse RuntimeException;\n\
             /** @throws RuntimeException */\nfunction boom(): int { throw new RuntimeException('x'); }\n\
             class C extends \\App\\Base { public function m(): never { exit(1); } }\n\
             class_alias('app\\\\c', 'shortcut');\ninclude $dynamic;\n",
        );
        let lazy = crate::project::LazyTree::borrowed(&tree);
        let units = [FileUnit { path: "src/a.php", tree: &lazy }];
        let index = Index::from_units(&units);
        let mut facts = vec![FileFacts::from_tree("src/a.php", &tree)];
        fill_rows(&mut facts, &units, &index, &PluginFacts::none(), &EffectsPolicy::none(), None);
        let original = facts.pop().expect("one file");

        assert!(original.spells_throws, "the fixture must exercise the throws gate");
        assert!(!original.never_returning.is_empty(), "and the never-returning leg");
        assert!(!original.declared_never.is_empty(), "and the declared-never leg");
        assert!(!original.dynamism.is_empty(), "and the dam leg");
        assert!(!original.alias_edges.is_empty(), "and the alias leg");

        let decoded = read_facts(&facts_payload(&original)).expect("the payload decodes");
        assert_eq!(decoded, original);

        // Every way the bytes can be wrong under a length-prefixed codec:
        // empty, arbitrary, truncated, extended — a `Miss`, never a partial
        // value.
        let payload = facts_payload(&original);
        let mut truncated = payload.clone();
        truncated.truncate(payload.len() / 2);
        let mut extended = payload.clone();
        extended.push(0);
        for (tag, doctored) in [
            ("empty", Vec::new()),
            ("arbitrary", b"}".to_vec()),
            ("truncated", truncated),
            ("trailing bytes", extended),
        ] {
            assert!(read_facts(&doctored).is_err(), "{tag}: a doctored payload must miss");
        }
        // The certainty byte is the one field whose vocabulary the schema
        // cannot express, so the decoder checks it by hand and a fourth value
        // cannot be invented.
        assert!(certainty_of(3).is_none(), "the closed set is three values wide");
    }

    /// The byte-lossy name mark (issue #927) is a fact about the file's bytes and rides the
    /// payload, so a warm run that never decodes the tree still skips the file; a file that
    /// was valid UTF-8 carries no mark, a genuine U+FFFD in a name included.
    #[test]
    fn the_byte_lossy_name_mark_survives_the_payload() {
        let facts_of = |tree: &SourceTree| {
            let lazy = crate::project::LazyTree::borrowed(tree);
            let units = [FileUnit { path: "src/a.php", tree: &lazy }];
            let index = Index::from_units(&units);
            let mut facts = vec![FileFacts::from_tree("src/a.php", tree)];
            fill_rows(&mut facts, &units, &index, &PluginFacts::none(), &EffectsPolicy::none(), None);
            facts.pop().expect("one file")
        };
        let (text, loss) = steins_syntax::decode_source(b"<?php class A\xC9 {}\n".to_vec());
        let lossy = facts_of(&SourceTree::parse_with_loss(&text, loss.as_ref()));
        assert!(lossy.names_lossy);
        let decoded = read_facts(&facts_payload(&lossy)).expect("the payload decodes");
        assert!(decoded.names_lossy);
        assert_eq!(decoded, lossy);

        let valid = facts_of(&SourceTree::parse("<?php class A\u{FFFD} {}\n"));
        assert!(!valid.names_lossy);
        assert!(!read_facts(&facts_payload(&valid)).expect("decodes").names_lossy);
    }

    /// The include target is resolved at write time and the universe test is
    /// not — the split ADR-0049 A5's reading needs.
    #[test]
    fn include_targets_resolve_against_the_including_file() {
        assert_eq!(include_target(&IncludePath::Unproven, "src/a.php"), None);
        assert_eq!(include_target(&IncludePath::Literal("./x.php".to_owned()), "src/a.php"), None);
        assert_eq!(
            include_target(&IncludePath::Literal("/proj/x.php".to_owned()), "src/a.php"),
            Some("/proj/x.php".to_owned())
        );
        assert_eq!(
            include_target(&IncludePath::DirRelative("/util.php".to_owned()), "src/a.php"),
            Some("src/util.php".to_owned())
        );
    }
}
