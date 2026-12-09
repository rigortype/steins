//! What a generation run writes after it analyzes: nothing, when this run is
//! the published generation and nothing degraded, or when the fold surface lost
//! an answer or a walk panicked; otherwise a candidate — each unmoved package's
//! artifact shared with the published generation, every other package's
//! reassembled per file, this run's walk blocks in the one sidecar, the fold
//! table — published over `CURRENT`. A failure here is a note and never the
//! run's verdict: the findings are computed, and persistence is a cache.

use std::io;
use std::sync::Arc;

use steins_db::persist::{
    PayloadSectionWriter, contract_payload, contracts_section, facts_section, symbols_bytes,
    symbols_section, trace_payload, trace_section,
};
use steins_db::PackageShard;
use steins_gen::{
    ArtifactBuilder, ArtifactWriter, Fingerprint, Generation, GenerationId, SectionName,
    ShareKind, SourceInventory, Store,
};

use super::identity::analyzer_version;
use super::load::{Captured, Loaded, OpenArtifact, Plan};
use super::sources_section;
use crate::facts::{FileFacts, facts_payload};
use crate::fold_persist::{FoldTableArtifact, fold_package};
use crate::project::LazyTree;
use crate::summaries::{SummaryRow, write_summaries};
use crate::walk_plan::FileWalk;

fn sources_payload(fingerprint: &Fingerprint) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "analyzer": analyzer_version(),
        "fingerprint": fingerprint.to_hex(),
    }))
    .expect("a sources record serializes")
}

/// Everything a publish writes: the identity, the sealed inventories the
/// store begins the candidate from, the run's per-package and per-file
/// products, the fold table and this run's walk blocks.
pub(super) struct Publishable<'a> {
    pub(super) id: GenerationId,
    pub(super) inventories: Vec<SourceInventory>,
    pub(super) captured: &'a Captured,
    pub(super) loaded: &'a Loaded,
    pub(super) fold: Fold<'a>,
    pub(super) summaries: Summaries<'a>,
}

/// What can withhold a run's publication outright, whatever else it did.
pub(super) struct Withheld {
    /// Fold requests that ended with the transport dead or silent.
    pub(super) fold_losses: u32,
    /// Files whose walk panicked, each reported as `internal.panic`.
    pub(super) panics: usize,
}

impl Withheld {
    /// Why nothing is published, or `None` when nothing withholds it.
    fn note(&self) -> Option<String> {
        let Withheld { fold_losses, panics } = *self;
        if fold_losses > 0 {
            return Some(format!(
                "the PHP sidecar lost {fold_losses} answer(s) this run; nothing published, so no later run replays a finding computed without them"
            ));
        }
        (panics > 0).then(|| {
            format!(
                "{panics} file(s) panicked in their walk this run; nothing published, so no later run replays an internal.panic in place of a file's analysis"
            )
        })
    }
}

/// Publish — or keep CURRENT when this run *is* the published generation
/// and nothing degraded (a degradation republishes to repair the artifact).
/// Returns the published (or confirmed-current) generation id, lowercase hex,
/// or `None` when publication failed or was withheld, which is a note; and how
/// many artifacts the publish shared rather than wrote.
///
/// **A run that lost a fold answer publishes nothing** (issue #784). Its walk
/// blocks are findings computed without replies the run asked for and never
/// received (ADR-0024: a lost reply is widened, never retried), yet their
/// replay stamp carries only the engine's *identity*, which a child that died
/// mid-run shares with one that answered everything. Published, they would
/// replay on every later run under that stamp — the sound subset served as if
/// the engine had answered, silently, after whatever killed the child is gone.
/// Withholding the whole candidate rather than only its blocks is the simple
/// half of the choice: the next run starts from whatever `CURRENT` already
/// held, built by a run that lost nothing, and pays for the files it walks
/// again — cost, never meaning. The gate is the loss count rather than
/// [`FoldPosture::sidecar_backed_throughout`], which a warm run answering
/// from the fold table alone, or a `--no-php` run, fails without having lost
/// anything: their blocks are exactly what their stamp says.
///
/// **A run whose walk panicked publishes nothing either** (issue #895 D3), by
/// the same reasoning one step further: the panicked file's block is its
/// `internal.panic` finding, and published it would replay on every later run
/// — the panic reported forever, and the file never analyzed again, after
/// whatever caused it is fixed. Withholding the candidate keeps the panic a
/// property of this run.
///
/// [`FoldPosture::sidecar_backed_throughout`]: crate::FoldPosture::sidecar_backed_throughout
pub(super) fn publish_or_reuse(
    store: &Store,
    current: Option<&Generation>,
    run: Publishable<'_>,
    fold_degraded: bool,
    withheld: Withheld,
    notes: &mut Vec<String>,
) -> (Option<String>, usize) {
    if let Some(note) = withheld.note() {
        notes.push(note);
        return (None, 0);
    }
    let states = &run.loaded.states;
    let total_parsed: usize = states.iter().map(|s| s.parsed).sum();
    let any_degraded = states.iter().any(|s| s.degraded) || fold_degraded;
    let reuse = current.is_some_and(|g| g.id() == &run.id) && total_parsed == 0 && !any_degraded;
    if reuse {
        notes.push("generation already current; nothing republished".to_owned());
        return (Some(run.id.to_hex()), 0);
    }
    match publish(store, current, run) {
        Ok((hex, shared)) => {
            notes.extend(shared.note());
            (Some(hex), shared.total())
        }
        Err(detail) => {
            notes.push(format!("publish failed ({detail}); this run's findings are unaffected"));
            (None, 0)
        }
    }
}

/// Assemble and publish the candidate. Every failure is one string for the
/// caller's note — publication is a cache write, never the run's verdict.
///
/// Returns the published hex and how many packages were **shared** rather than
/// written (issue #519): an artifact whose bytes this run would have
/// reproduced exactly is taken from the published generation by reflink or
/// hard link, which costs a directory entry instead of the package's bytes and
/// its durability barrier. In the shape ADR-0092 §3 is built for that is every
/// package but the edited one.
fn publish(
    store: &Store,
    current: Option<&Generation>,
    run: Publishable<'_>,
) -> Result<(String, Shared), String> {
    let Publishable { id, inventories, captured, loaded, fold, summaries } = run;
    let payloads = Payloads {
        lazy: &loaded.lazy,
        facts: &loaded.facts,
        copyable: &loaded.copyable,
        artifacts: &loaded.artifacts,
        diag: &captured.diag,
    };
    let mut candidate = store.begin(id, inventories).map_err(|e| format!("begin: {e}"))?;
    let mut shared = Shared::default();
    let packages = captured.plans.iter().zip(&loaded.states).zip(&loaded.shards).enumerate();
    for (package, ((plan, state), shard)) in packages {
        // A package that parsed nothing, kept its slots, rebuilt none of its
        // per-file facts and whose whole source fingerprint still matches would
        // republish the published artifact's exact bytes — so it takes them
        // instead of rewriting them. Anything else — a mixed package included —
        // reassembles the sections per file.
        //
        // The third conjunct is issue #516's: an unmoved file whose own rows
        // this run recomputed has *different* facts, and republishing the
        // artifact wholesale would carry the rows of an older universe under
        // this generation's identity, where the next run would take them as its
        // own. The fourth is what makes the `sources` section equal too, so
        // "the same bytes" covers every section rather than four of five.
        let unmoved = state.parsed == 0
            && state.slots_stable
            && state.sources_match
            && plan.slots.iter().all(|&slot| payloads.copyable[slot]);
        let adopted = unmoved
            .then_some(current)
            .flatten()
            .and_then(|generation| candidate.adopt_artifact(&plan.name, generation).ok());
        match adopted {
            Some(kind) => shared.count(kind),
            None => {
                candidate
                    .write_artifact_streaming(&plan.name, &artifact_sections(), |writer| {
                        write_artifact(writer, plan, shard, package, &payloads)
                    })
                    .map_err(|e| format!("write {}: {e}", plan.name))?;
            }
        }
    }
    // The walk blocks are always this run's, even where every artifact was
    // shared: an artifact is a function of the sources alone, the sidecar is a
    // function of the whole run identity, and republishing a stale stamp would
    // only refuse itself on the next run. That split is exactly what leaves an
    // unmoved package's artifact shareable at all — and one sidecar for the
    // universe is one write and one barrier however many packages there are.
    let mut sidecar = ArtifactBuilder::new();
    summaries.write(&mut sidecar, &captured.plans);
    candidate.write_summaries(&sidecar).map_err(|e| format!("write summaries: {e}"))?;
    if let Some(table) = fold.table {
        // The fold table gets the same treatment on the same terms: the engine
        // says whether the table it would publish is the one it loaded, value
        // for value, and only then are the published bytes taken.
        let adopted = fold
            .unchanged
            .then_some(current)
            .flatten()
            .and_then(|generation| candidate.adopt_artifact(&fold_package(), generation).ok());
        match adopted {
            Some(kind) => shared.count(kind),
            None => candidate
                .write_artifact(&fold_package(), &table.to_builder())
                .map_err(|e| format!("write {}: {e}", fold_package()))?,
        }
    }
    let generation = candidate.publish().map_err(|e| e.to_string())?;
    Ok((generation.id().to_hex(), shared))
}

/// The fold table on its way to disk: what this run would publish, and whether
/// that is the published generation's table unchanged.
#[derive(Clone, Copy)]
pub(super) struct Fold<'a> {
    pub(super) table: Option<&'a FoldTableArtifact>,
    pub(super) unchanged: bool,
}

/// How many artifacts a publish shared instead of writing, by mechanism.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Shared {
    reflinked: usize,
    hard_linked: usize,
    copied: usize,
}

impl Shared {
    fn count(&mut self, kind: ShareKind) {
        match kind {
            ShareKind::Reflink => self.reflinked += 1,
            ShareKind::HardLink => self.hard_linked += 1,
            ShareKind::Copy => self.copied += 1,
        }
    }

    fn total(self) -> usize {
        self.reflinked + self.hard_linked + self.copied
    }

    /// The run note, or `None` when nothing was shared. The mechanism is worth
    /// saying: a store on a filesystem with no clone and no hard link is
    /// silently paying the old price, and only this line would show it.
    fn note(self) -> Option<String> {
        (self.total() > 0).then(|| {
            let mut how: Vec<String> = Vec::new();
            for (n, kind) in [
                (self.reflinked, ShareKind::Reflink),
                (self.hard_linked, ShareKind::HardLink),
                (self.copied, ShareKind::Copy),
            ] {
                if n > 0 {
                    how.push(format!("{n} {}", kind.verb()));
                }
            }
            format!(
                "{} artifact(s) shared with the published generation rather than rewritten ({})",
                self.total(),
                how.join(", ")
            )
        })
    }
}

/// What the republish path needs per file: the tree handle, the facts, whether
/// the published payloads may be copied, and the artifacts to copy them from.
struct Payloads<'a> {
    lazy: &'a [LazyTree<'static>],
    facts: &'a [FileFacts],
    /// Per slot: whether this run's facts equal the published ones (an unmoved
    /// file whose own rows this run did not recompute). Also what licenses
    /// copying the file's `trace` and `contracts` payloads, which are the
    /// weaker claim — a function of the bytes alone.
    copyable: &'a [bool],
    /// Per package, in plan order, the open artifact to copy from.
    artifacts: &'a [Option<Arc<OpenArtifact>>],
    diag: &'a [String],
}

/// The sections of one package's artifact, in the order [`write_artifact`]
/// writes them.
fn artifact_sections() -> [SectionName; 5] {
    [symbols_section(), contracts_section(), trace_section(), facts_section(), sources_section()]
}

/// One package's artifact: the #503 sections, the `facts` section of issue
/// #516, and the provenance record the warm path's reuse decision reads.
///
/// **Per file, and copied where it can be.** A package that must be
/// reassembled is not a package whose every file moved: an edit in one file of
/// a 30k-file root package leaves 29,999 payloads identical, and re-encoding
/// them would need their trees — the very decode this slice exists to avoid.
/// So each of the three per-file sections takes the published payload verbatim
/// for a file that did not move, and encodes only what did.
///
/// **Streamed, one payload at a time** (issue #1208). Each payload goes to its
/// section's scratch file the moment it is produced and is dropped, so what
/// this holds is the package's directory entries, its shard's bytes and one
/// payload — not every payload of the package twice over, which on a big
/// package was the persist phase's peak. The sections are then framed into the
/// artifact in the order of [`artifact_sections`], byte for byte what the
/// in-memory builder wrote.
fn write_artifact(
    writer: &mut ArtifactWriter,
    plan: &Plan,
    shard: &PackageShard,
    package: usize,
    p: &Payloads<'_>,
) -> io::Result<()> {
    let old = p.artifacts[package].as_ref();
    let mut contracts = PayloadSectionWriter::new(writer.spill()?);
    let mut trace = PayloadSectionWriter::new(writer.spill()?);
    let mut facts = PayloadSectionWriter::new(writer.spill()?);
    for &slot in &plan.slots {
        let path = &p.diag[slot];
        let published = old.filter(|_| p.copyable[slot]);
        let payload = published
            .and_then(|open| open.copy(open.contracts.as_ref(), path))
            .unwrap_or_else(|| contract_payload(&p.lazy[slot]));
        contracts.push(path, slot, &payload)?;
        drop(payload);
        let payload = published
            .and_then(|open| {
                let mut reader = open.reader.lock().expect("the artifact lock is never poisoned");
                open.trace.payload(&mut reader, path).ok()
            })
            .unwrap_or_else(|| trace_payload(&p.lazy[slot]));
        trace.push(path, slot, &payload)?;
        drop(payload);
        let payload = published
            .and_then(|open| open.copy(open.facts.as_ref(), path))
            .unwrap_or_else(|| facts_payload(&p.facts[slot]));
        facts.push(path, slot, &payload)?;
    }
    writer.write_section(|out| out.write_all(&symbols_bytes(shard)))?;
    writer.write_section(|out| contracts.write_to(out))?;
    writer.write_section(|out| trace.write_to(out))?;
    writer.write_section(|out| facts.write_to(out))?;
    writer.write_section(|out| out.write_all(&sources_payload(&plan.fingerprint)))
}

/// This run's walk blocks on their way to disk: the two stamps that license
/// replaying them, the per-file content hashes that say which files moved, and
/// the ledger `check_units` filled in unit order.
pub(super) struct Summaries<'a> {
    pub(super) stamp: Fingerprint,
    pub(super) universe: Fingerprint,
    pub(super) diag: &'a [String],
    pub(super) contents: &'a [Fingerprint],
    pub(super) ledger: &'a [FileWalk],
}

impl Summaries<'_> {
    /// Fill the generation's sidecar: every package's rows, in plan then slot
    /// order. A run whose ledger is short — which cannot happen, since
    /// `check_units` records every unit — writes the rows it has; the reader
    /// keys by path and a missing row simply cannot be replayed.
    fn write(&self, builder: &mut ArtifactBuilder, plans: &[Plan]) {
        let rows: Vec<SummaryRow<'_>> = plans
            .iter()
            .flat_map(|plan| plan.slots.iter())
            .filter_map(|&slot| {
                Some(SummaryRow {
                    path: &self.diag[slot],
                    slot,
                    content: self.contents[slot],
                    walk: self.ledger.get(slot)?,
                })
            })
            .collect();
        write_summaries(builder, &self.stamp, &self.universe, &rows);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use steins_db::persist::{build_sections, payload_section_bytes};
    use steins_gen::{ArtifactReader, DecodeBudget, PackageKind, PackageName};
    use steins_syntax::SourceTree;

    use super::*;
    use steins_db::{EffectsPolicy, PluginFacts};

    use crate::facts::{FileFacts, fill_rows};
    use crate::project::{FileUnit, Index};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "steins-publish-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The in-memory assembly the streamed one replaced, kept as the oracle:
    /// every payload of the package held, then framed whole (issue #1208).
    fn built_in_memory(
        plan: &Plan,
        shard: &PackageShard,
        package: usize,
        p: &Payloads<'_>,
    ) -> ArtifactBuilder {
        let old = p.artifacts[package].as_ref();
        let (mut contracts, mut trace, mut facts) = (Vec::new(), Vec::new(), Vec::new());
        for &slot in &plan.slots {
            let path = &p.diag[slot];
            let published = old.filter(|_| p.copyable[slot]);
            contracts.push((
                path.clone(),
                slot,
                published
                    .and_then(|open| open.copy(open.contracts.as_ref(), path))
                    .unwrap_or_else(|| contract_payload(&p.lazy[slot])),
            ));
            trace.push((
                path.clone(),
                slot,
                published
                    .and_then(|open| {
                        let mut reader = open.reader.lock().unwrap();
                        open.trace.payload(&mut reader, path).ok()
                    })
                    .unwrap_or_else(|| trace_payload(&p.lazy[slot])),
            ));
            facts.push((
                path.clone(),
                slot,
                published
                    .and_then(|open| open.copy(open.facts.as_ref(), path))
                    .unwrap_or_else(|| facts_payload(&p.facts[slot])),
            ));
        }
        let mut builder = build_sections(shard, &contracts, &trace);
        builder.section(facts_section(), payload_section_bytes(&facts)).unwrap();
        builder.section(sources_section(), sources_payload(&plan.fingerprint)).unwrap();
        builder
    }

    fn open_artifact(path: &std::path::Path) -> Arc<OpenArtifact> {
        let mut reader = ArtifactReader::open(path, DecodeBudget::default()).unwrap();
        let trace = steins_db::persist::TraceIndex::open(&mut reader).unwrap();
        let contracts =
            steins_db::persist::PayloadIndex::open(&mut reader, contracts_section()).ok();
        let facts = steins_db::persist::PayloadIndex::open(&mut reader, facts_section()).ok();
        Arc::new(OpenArtifact { reader: Mutex::new(reader), trace, contracts, facts })
    }

    /// The streamed artifact is the in-memory one, byte for byte — cold, and
    /// republished with some payloads copied from the artifact the first write
    /// left (the copied ones deliberately disagree with their trees, so a
    /// re-encode would show).
    #[test]
    fn the_streamed_artifact_is_byte_identical_to_the_in_memory_one() {
        let tmp = TempDir::new("identical");
        let sources = [
            "<?php\nclass A { public function m(): int { return 1; } }\n",
            "<?php\nfunction f(array $a) { $a[] = 1; return $a; }\n",
            "<?php\nnamespace N;\ninterface I {}\n",
            "<?php\n",
        ];
        let diag: Vec<String> = (0..sources.len()).map(|i| format!("src/{i}.php")).collect();
        let lazy: Vec<LazyTree<'static>> =
            sources.iter().map(|s| LazyTree::ready(SourceTree::parse(s))).collect();
        let units: Vec<FileUnit<'_>> =
            diag.iter().zip(&lazy).map(|(path, tree)| FileUnit { path, tree }).collect();
        let mut facts: Vec<FileFacts> = diag
            .iter()
            .zip(&lazy)
            .map(|(path, tree)| FileFacts::from_tree(path, tree))
            .collect();
        let index = Index::from_units(&units);
        fill_rows(&mut facts, &units, &index, &PluginFacts::none(), &EffectsPolicy::none(), None);
        let plan = Plan {
            name: PackageName::new("pkg").unwrap(),
            kind: PackageKind::Root,
            // A plan need not take the universe in order, nor all of it.
            slots: vec![3, 0, 2, 1],
            fingerprint: Fingerprint::of_bytes("test", b"sources"),
        };
        let shard = PackageShard::default();
        let payloads = |copyable: &'static [bool], artifacts| Payloads {
            lazy: &lazy,
            facts: &facts,
            copyable,
            artifacts,
            diag: &diag,
        };

        let none = [None];
        let cold = payloads(&[false; 4], &none);
        let first = tmp.0.join("first.pkg");
        let mut writer = ArtifactWriter::create(&first, &artifact_sections()).unwrap();
        write_artifact(&mut writer, &plan, &shard, 0, &cold).unwrap();
        writer.finish().unwrap();
        let oracle = tmp.0.join("oracle-first.pkg");
        built_in_memory(&plan, &shard, 0, &cold).write_to(&oracle).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(&oracle).unwrap());

        // Republish over the first artifact with different trees under the
        // same paths: copied slots keep the old payloads, the rest re-encode.
        let other: Vec<LazyTree<'static>> = (0..4)
            .map(|i| LazyTree::ready(SourceTree::parse(&format!("<?php // {i}\n"))))
            .collect();
        let open = [Some(open_artifact(&first))];
        let warm = Payloads { lazy: &other, ..payloads(&[true, false, true, false], &open) };
        let second = tmp.0.join("second.pkg");
        let mut writer = ArtifactWriter::create(&second, &artifact_sections()).unwrap();
        write_artifact(&mut writer, &plan, &shard, 0, &warm).unwrap();
        writer.finish().unwrap();
        let oracle = tmp.0.join("oracle-second.pkg");
        built_in_memory(&plan, &shard, 0, &warm).write_to(&oracle).unwrap();
        let streamed = std::fs::read(&second).unwrap();
        assert_eq!(streamed, std::fs::read(&oracle).unwrap());
        assert_ne!(streamed, std::fs::read(&first).unwrap(), "the re-encoded slots moved");
        // No scratch file outlives the write.
        let left = std::fs::read_dir(&tmp.0).unwrap().count();
        assert_eq!(left, 4, "first, second and their two oracles");
    }
}
