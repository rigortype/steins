# Frozen generations: cross-run persistence by eager per-package artifacts, not a finer query graph

> Pointer 2026-12-10, ADR-0108 (#1276): the own row carries each edge's bindings (since #1275)
> and a write finding its parameter; both are facts-payload fields read past the analyzer gate, a
> row is still a function of its file's tree and the names it resolves, and no `SCHEMA_VERSION`
> bump follows.

**Status: proposed (2026-08-25), PENDING ratification.** Drafted under the
owner's standing delegation, ahead of the slices it governs. This ADR
supersedes the *mechanism* half of ADR-0009 — the salsa-style demand-driven
query graph as the road to incrementality and LSP — restates ADR-0028's
revisit trigger, and replaces ADR-0048 §5's prerequisite list. Every
principle those ADRs state survives unchanged: budgets are first-class and
a cutoff names itself (ADR-0009), a failed fold widens and never fabricates
(ADR-0028), replay over retention with its three standing constraints
(ADR-0048 §2–§4). ROADMAP M5 is rewritten to this ADR's shape.

## 1. Context: the graph is a shell, and the evidence moved

ADR-0009 adopted a salsa-style demand-driven engine "from the first
commit", accepting a longer road to a working CLI so that a batch design
would not become a permanent shackle. A month of implementation later,
the honest inventory
(`docs/internal-spec/query-graph.md`) is: two salsa inputs, three tracked
queries at the syntax and index level, and one tracked semantic query
that no production path calls. Everything real — `check_units` in `steins-infer` — is a
hand-ordered batch pass outside the graph, and the reasons it stayed
outside are structural, not scheduling:

- **The fold seam is IPC** (ADR-0028): a fold executes the project's own
  PHP in a sidecar process, which a memoized pure function must not hide.
- **Three verdicts are whole-universe by meaning**, not by accident: the
  effect fixpoint, the throw fixpoint, and the dynamism dam. Their answers
  are properties of the entire analyzed universe; a fine-grained
  dependency graph under them buys invalidation precision below the
  granularity at which their meaning changes.
- **The measured cost is not query-shaped** (`docs/agents/profiling.md`):
  45–57% of worker CPU is re-run pure subtree scans inside CST lowering,
  work a query system would not touch.

Meanwhile there is no cross-run reuse of any kind. Every `steins check`
is a cold universe build (~200s over 90,709 corpus files, peak RSS
1.4 GB — ROADMAP gap 10, "LSP-blocking"). The MCP server re-loads the
project on every `tools/call`, so even the resident process that exists
today gets nothing from being resident. The fold memo's own comment says
"cross-run persistence is M5's problem".

The external evidence moved too. rust-glancer
(<https://rust-glancer.github.io/blog/hello-world/>,
<https://matklad.github.io/2026/08/21/rust-glancer.html>) is a working
Rust LSP built on the opposite premise: index the workspace **eagerly**,
freeze the result, persist it per package on disk, invalidate at the
granularity of a package plus its reverse-dependency closure, and answer
editor queries by re-analyzing only the edited declaration against the
frozen index. It reaches memory and restart targets the lazy
incremental in-memory model does not — and the second post is from the
rust-analyzer lineage ADR-0009 imported. PHPStan's result cache is the
nearest PHP prior art and validates the *need*: persist analysis, pay
only for what changed. Its per-file dependency lists are sound under
PHPStan's modular analysis, where a declared signature is the interface
between files; under call-site value propagation (ADR-0001) a body edit
reaches transitive callers through values, so the unit of reuse has to
close over propagation — which summaries make tractable and file-level
dependency lists do not.

The conclusion this ADR draws: the batch pass is not a shackle to be
decomposed. It is the generation builder, and what was missing is not a
finer graph but **persistence, identity, and a sound invalidation
boundary**.

## 2. Decision: analysis is a frozen generation, persisted per package

A **generation** is one validated, immutable analysis of the universe
under one fingerprinted identity. It is built by the same phased pass
`check_units` runs today, package-parallel where the phases allow;
queries — CLI rendering, MCP tools, and later the LSP — read only
published generations.

**Identity.** The generation fingerprint covers every input that can
change a finding and nothing that only changes its rendering: per-package
source fingerprints, `composer.lock`, the catalog pin, the plugin set,
the engine posture (the boot surface's own identity fields — PHP version,
`PHP_INT_SIZE`, extension set, fold lane — or "engine off"), and the
analyzer's own version. A new Steins is a new universe: artifacts carry a
schema version, a mismatch is a miss, and there is no migration path by
design. Fingerprints are content hashes with explicit field tags,
independent of any `Hash`/serialization byte layout.

**Publication.** A build constructs a private candidate and publishes
atomically on success; a half-written candidate is discarded wholesale at
the next startup, never partially salvaged. Sources are captured once
behind a single boundary, sealed, and re-validated immediately before the
candidate replaces the published generation, so a concurrent edit rejects
the candidate rather than tearing it.

*2026-08-26 amendment (issue #519).* Publication needs **atomicity**, which
`rename(2)` gives, and not **durability**, which a cache cannot spend
anything on: a generation lost to a power cut costs one cold rebuild, the
same thing a schema bump costs by design. The store therefore takes exactly
one durability barrier per artifact it *writes* — section bytes are the only
thing in a generation whose loss could be undetectable, because a payload of
stale blocks might decode to a value rather than to a miss. The manifest,
`CURRENT`, the in-progress marker and the directory entries take none: every
one of them is strictly parsed and names its own generation, so a torn or
missing one is a `Miss` and a rebuild, which is the standing invariant
working rather than a hole in it. Measured on nikic/PHP-Parser, that cut a
warm edit's publish phase by roughly half on its own; the barriers, not the
bytes, were the phase.

*2026-08-26 amendment (issue #525): the store is the default posture, not an
experiment.* The lifecycle reached `steins check` behind
`STEINS_EXPERIMENTAL_GENERATIONS=1`; that gate is gone, the lifecycle is how a
check runs, and `--no-cache` is the opt-out (the surface decision is ADR-0020's
amendment). Three consequences belong here rather than there, because they are
this ADR's invariant doing the work:

- **The store writes `.steins/.gitignore` holding `*` when it creates the
  layout.** A generation is multi-megabyte, specific to one analyzer version
  and one machine's engine posture, and worthless in anyone else's checkout.
- **Every degradation is silent.** §2's standing invariant — a miss changes
  cost, never meaning — is exactly the argument: a complaint about an
  unopenable store, a corrupt artifact or a lost publish would be a complaint
  the reader can do nothing with, on a run whose answer is already right. A
  read-only project therefore builds nothing, says nothing, and reports what it
  always reported. The dispositions worth looking at deliberately are in
  `steins doctor`'s store section.
- **The zero-FP gate runs through the orchestrator.** `cargo xtask fp-gate`
  called `check_project` directly and so had never once exercised the
  generation path. It now builds each corpus project cold into a scratch store
  and re-checks it warm, and a disagreement is RED — §5's warm ≡ cold oracle
  promoted from a fixture property to a release gate over the whole corpus.
  Measured on the 10-package pinned corpus (6,670 files, debug build, an M-series
  laptop): 16.1s → 18.3s wall, of which the warm pass is 4.4s of summed
  per-project time against the cold pass's 44.5s. The strong shape costs about
  9% more than running the corpus through the generation path cold and nothing
  else, which is not a price worth trading the property for.

*2026-08-26 amendment (issue #521).* "Captured once" is now literal. The
capture hands each file's bytes to the analysis at the instant it hashes
them, rather than hashing them, dropping them, and reading the universe a
second time through the seal. This is not a relaxation of the seal but a
strengthening of it: what is analyzed and what is fingerprinted are the
same bytes *by construction*, where before they were the same bytes by a
re-read that re-verified. The checked route survives for everything the
capture did not hand back — a file wanted after the capture has moved on,
a path the seal does not hold — and revalidation before publication is
unchanged, so a concurrent edit still rejects the whole candidate. The
memory question this raises is answered by the shape rather than by a
budget: the bytes are handed back one file at a time, so a caller that
keeps every text pays what it was already paying for its text map and one
file's contents beyond it.

*2026-08-27 amendment (issue #529): the store keeps `CURRENT` and nothing
else.* Publication said nothing about what happens to the generation it
replaces, and the answer was "nothing" — so a store grew by a full artifact
set per distinct source state, measured at ~6 MB an invocation over a 1.26 MB
tree, without limit, inside the user's project. The bound is **one
generation**: a publish sweeps every other one once the rename *and* the
`CURRENT` swap have both succeeded, and `Store::open` sweeps whatever
`CURRENT` does not name, which is what collects a generation orphaned by a
crash between those two steps or left by a schema bump. Concurrency does not
argue for keeping more. A reader holds an open descriptor for an artifact's
whole life and POSIX unlinking does not disturb it, so a reader that has
already opened one is untouched by a sweep; one that has not yet opened one
gets a `Miss`, which is a rebuild — the standing invariant working rather
than being bent, and a run whose generation is swept mid-flight reports the
same findings for more work. Keeping the *previous* generation as well was
considered and rejected: it doubles the store to buy less wasted work in a
race, not correctness. Two rules bound the deletion itself, because it
happens inside someone's project: it is last, so a failed publish removes
nothing; and it takes only directories whose name is a generation id this
crate would write, leaving anything it does not recognize alone. Candidate
sweeping is untouched — its concurrent-process hazard is issue #491's, and a
published generation, having no owner, is a different question.

**Sharing an artifact between generations.** An artifact whose package did
not move is byte-identical to the published generation's, so the new
generation *shares* it — a reflink where the filesystem offers one (macOS
`clonefile`, Linux `FICLONE`), a hard link where it does not, a copy as the
floor — instead of rewriting it. In the shape §3 is built for that is every
package but the edited one, vendor included. Two properties keep the alias
safe, and the first is structural: the only writer of an artifact opens with
`O_CREAT | O_EXCL`, so no write can truncate a name that already exists; and
unlinking is therefore all that ever happens to shared bytes, so removing one
generation leaves the other whole. This is what fixes the *unit* of a
republish, and it is why the run-dependent walk blocks of §5 moved out of the
package artifacts into one generation-level sidecar: while they sat inside a
container, no artifact was ever equal to its predecessor and nothing could be
shared.

**Per-package artifacts.** Each package persists: its symbol shard, its
declared contracts, its per-declaration summaries (canonical entry state
per ADR-0048 §3, own-effect row, own-throw row, per-file dam facts), its
recorded fold table (§4), and its trace IR in per-file shards behind a
seekable directory, so a binding descent into one vendor function loads
one shard and a metadata query loads none. Loaded shards are owned by the
reading operation and dropped with it; residency (what stays in memory)
is a policy axis independent of what is persisted, with "first-party
resident, vendor offloadable" as the intended default.

**The standing invariant, imported verbatim: a cache miss may change
cost, never meaning.** Its corollary under the zero-FP contract
(ADR-0002): staleness never serves. A generation is valid under its
fingerprint or it is rebuilt; a decode failure of any artifact degrades
to rebuild-from-source, never to a partial answer. Serialization is a
cache, not an interchange format — nothing outside Steins may consume
the artifacts, so their layout is free to change with the schema
version.

## 3. Decision: the unit is the Composer package; global tables are merged per generation, never persisted

The universe partitions into Composer packages — vendor per
`composer.lock`, first-party as its own package (or packages, where the
ADR-0047 partition vocabulary applies). Invalidation is a changed
package plus its reverse-dependency closure: the workspace depends on
all of vendor, vendor's own edges come from `composer.lock`, and a
`composer.lock` change rebuilds exactly the packages it touches. Vendor
almost never changes between edits, so after the first build the vendor
universe is effectively free — which is most of gap 10.

PHP's symbol space forces one deliberate deviation from the package
model: autoloading is not a module system, so a symbol added in one
package can render a name in another package ambiguous, and
`class_alias` edges cross packages freely. Therefore **shards persist
per package, and every global table is recomputed per generation from
the shards**: the merged project index, the ambiguity sets, the literal
`class_alias` folding (already order-independent by construction), the
never-returning veto set, and the dam's universe verdict (per-file dam
facts union monotonically, so the merge is cheap). Reverse-closure
invalidation bounds *which shards rebuild*; the per-generation merge is
what keeps `Resolve::Ambiguous` and userland-shadows-builtin sound
across package boundaries.

This also retires the duplicated symbol table: the shard builder becomes
the one implementation, `steins_db::ProjectIndex` and
`steins_infer::project::Index` both becoming views of merged shards.

## 4. Decision: fold results are generation inputs, recorded through the replay table

ADR-0028's revisit trigger is hereby restated. Fold results do not
become a salsa input layer; they become **recorded rows in the package
artifact**, written through the seam ADR-0066 already built. During a
generation build the process engine answers and the policy records
`(method, params) → result` rows — the replay table's own key shape,
promoted from a browser transport to the persistence protocol. A later
build whose engine identity matches replays the rows through
`TableEngine` semantics and asks the live engine only what the table
cannot answer; one whose identity differs (a different PHP minor, a
different width, a different extension set) asks everything again,
because the rows are keyed under the generation's engine identity and a
mismatched identity is a miss.

Failure semantics are unchanged and load-bearing: an unanswerable
request widens, never fabricates, and a recorded row can never outlive
the fingerprint that scopes it. The differential fixpoint oracle
(`replay_fold.rs`) already pins that replay-from-table means exactly
what ask-the-engine means; it becomes the acceptance pin that
replay-from-disk does too.

## 5. Decision: summaries are the incremental currency; warm ≡ cold is the oracle

The warm path after an edit: reparse the changed files; rebuild the
owning package's shards; recompute the global merges (§3); re-run the
effect and throw fixpoints seeded from persisted summaries, recomputing
only summaries reachable from the changed declarations (both fixpoints
are monotone over the resolved call graph, which is what makes the
seeded re-run equal to a cold one); re-emit diagnostics for the affected
set. No keystroke-level incrementality is promised anywhere in this ADR:
the invalidation floor is the saved file, and interactivity above it is
the replay lane's job (§6).

ADR-0048's three standing constraints — scope-walk replayability, one
canonical entry state per declaration, no global-ordering dependence —
were adopted to keep position queries reachable. They now do double
duty as this ADR's soundness argument: they are exactly the properties
under which a walk re-run from persisted state produces what the cold
walk produced.

The acceptance oracle for every slice of this ADR: **a warm generation's
findings are byte-identical to a cold build of the same tree.** The perf
harness carries it as a differential gate, the same pattern ADR-0066
uses for the replay transport. A slice that cannot meet it does not
land.

## 6. The LSP inherits a dirty-buffer contract, not an invalidation problem

ADR-0048 §1 (replay over retention) is unchanged: position facts are
answered by re-walking the enclosing scope from its entry state — now
read from the published generation. What M6 gains from this ADR is the
contract for unsaved buffers, taken from the same prior art:

- **Request-only re-analysis.** A dirty buffer never mutates the
  generation. The enclosing declaration is re-lowered and re-walked
  against the frozen universe for the duration of one request, and the
  result is discarded. A declaration the buffer adds is visible to its
  own body only; nothing else can discover unsaved code.
- **Header anchoring.** A dirty declaration is matched to its saved
  identity by its declaration header and enclosing headers, and only
  when the anchor is unique on both sides; an ambiguous match is a
  refusal to associate, never a guess.
- **Named staleness.** A cross-file query that would read unsaved state
  it cannot have (references, rename) answers "save required" as a
  first-class result — a refusal with a name, in the ADR-0046 posture,
  rather than an answer that might be wrong.

## 7. Rejected alternatives

- **Completing the salsa decomposition** (M5 as previously written:
  per-declaration entry states as tracked queries, per-symbol
  `project_index` sharding, folds as salsa inputs). Rejected on the
  grounds of §1: the whole-universe verdicts do not decompose into it,
  the fold seam fights it, the measured cost lives elsewhere, and the
  parallel-query machinery would force `Send + Sync` across a walk that
  threads `&mut` state by design. The granularity it buys — sub-file
  invalidation precision — serves keystroke incrementality, which §5
  deliberately does not promise and §6 replaces with request-only
  replay.
- **PHPStan's result-cache shape** (per-file dependency lists driving
  re-analysis). The need is real and this ADR serves it; the shape
  assumes modular analysis. Under ADR-0001 the interface between files
  is not the declared signature but the propagated value, so file-level
  dependency lists either over-invalidate to uselessness or
  under-invalidate to unsoundness. The package closure plus
  per-generation merges is the coarsening that stays sound.
- **Retained position-fact tables** — rejected in ADR-0048 §1;
  unchanged.
- **A resident daemon without disk artifacts.** Keeps the warm path but
  loses free restart, ties the warm state to one process lifetime (the
  MCP server's, today), and caps at memory. The artifacts are what make
  warmth survive the process, which is the agent-workflow case: CI
  steps, MCP calls, and editor sessions arrive as separate processes.

## 8. Consequences

- ROADMAP M5 is rewritten to this ADR's work items and gains the
  warm ≡ cold exit criterion; M6 gains §6. Gap 10's arrow is unchanged.
- ADR-0009, ADR-0028, and ADR-0048 carry amendments pointing here; no
  clause of ADR-0048 §2–§4 moves, which is why existing inference code
  is already held to the properties this design needs.
- `steins-db`'s role shrinks to inputs and the in-run parse memo. No
  new tracked semantic query is planned; whether the crate keeps salsa
  at all becomes an implementation decision this ADR frees but does not
  require.
- The generation builder is package-parallel by construction (one
  sidecar per worker, as the fp-gate already runs; per-package
  diagnostic sinks merged at the end), and parallelism is a memory knob
  as much as a speed knob: peak RSS during a build is bounded by
  workers × the largest package, not by the universe.
- New failure surface, priced deliberately: artifact decode is bounded
  (size limits, schema check) and every failure path is
  rebuild-from-source. The recovery story is deliberately unclever —
  throw the cache away; §2's invariant makes that always correct.

## Amendment (2026-08-25): the fold table is one generation-level artifact

§4's letter puts the recorded rows "in the package artifact".
Implementation (issue #488) corrects the placement, not the mechanism:
the rows persist as **one** generation-level artifact beside the package
artifacts, under the reserved package name `__fold__`. The ADR-0066
table seam, the wire key, and the engine-identity gating stand exactly
as §4 states them.

A single table follows from that mechanism. ADR-0066's replay loop
drives exactly one table; a warm run rebuilding one package folds
through calls that can name anything, so per-package attribution would
only duplicate rows; and a row's validity is scoped by the engine
identity alone, never by source location, so packages add no
invalidation axis. Growth control is mark-and-sweep by construction — a
published table holds exactly the rows its run consumed or newly asked.

## Amendment (2026-09-27): a run that lost a fold answer publishes nothing

§2 publishes a candidate "on success", and the implementation read success
as "no artifact degraded" — which left out the one input that is neither an
artifact nor an identity field: whether the fold surface answered. A child
that dies mid-run (ADR-0024: the lost reply widens and is never retried)
leaves every file walked after it with the sound subset's findings, while
the replay stamp still carries the engine identity the child reported before
it died. Published, those walk blocks replayed on every later run under that
stamp, silently, and kept doing so after whatever killed the child was gone
(issue #784).

So a run whose fold posture records a loss publishes **nothing** and leaves
`CURRENT` where it was. The next run starts from a generation built by a run
that lost nothing, or cold, and walks again what it cannot replay. That is
§2's standing invariant applied to the fold seam: the loss costs a rebuild,
never a finding. Two narrower shapes were weighed and not taken. Publishing
the package and fold-table artifacts while refusing the run's walk blocks
keeps the parse cache, but a same-identity rerun then keeps a `CURRENT` with
nothing to replay until the sources move, and needs its own exception to the
reuse rule to repair that. Refusing only the blocks walked after the first
loss needs a loss position per walk worker. A lossy run is already
exceptional and already announced on stderr, so neither economy is worth its
rule.

The gate is the loss count, not "sidecar-backed throughout": a warm run that
answers every question from the recorded table never engages a child, and a
`--no-php` run never asks one, and both publish blocks that are exactly what
their stamp says.

## Amendment (2026-09-27): the runner is in both identities

§2's identity covers "the analyzer's own version", which issue #563 made a
content hash of `crates/*/src`, and §4 scopes fold rows by the engine
identity the boot surface reports: PHP version, `PHP_INT_SIZE`, extension
set, fold lane. Both left out the one input that is neither Rust source nor
PHP's own: `runner.php`, the program every fold runs, which `steins-sidecar`
compiles in with `include_str!`. A runner edit moved neither identity, and
one can move an answer on an unchanged PHP (issue #813 rebuilt array
arguments from `null` rather than `[]`, which changes a fold on 8.1 and 8.2).
A warm run then replayed walk blocks the old runner had folded. With the
analyzer fingerprint fixed alone, the fold table still served the old
runner's rows under the unmoved engine identity and republished them, so the
stale answer outlived every rebuild — and that half reached a release
upgrade too, since the fold table never keys on the analyzer version.

So the runner is in both. The analyzer fingerprint follows every `include!`,
`include_str!` and `include_bytes!` target the sources name, and the build
fails on one it cannot follow, or on a walk that finds nothing. The fold
table's identity gains a `runner` field, a content hash of the embedded
runner: `env` describes the PHP that answers and not the program answering
on it, so the analyzer stamps what it compiled in. A table recorded before
the field existed reads as a whole-table miss. Neither half suffices alone:
the fingerprint refuses the walk blocks, and the runner axis refuses the
rows those blocks would be recomputed from.

The same fingerprint now also hashes `Cargo.lock`, the root manifest and
every crate's manifest. The analyzer is also what its dependencies make it:
a Mago bump moves the parser's rev in those two files, changes the syntax
lowering, and touches no source, and a manifest can switch a feature or a
profile setting the same way. What this cannot pin is a build that does not
use the lockfile the fingerprint hashed, or dependency code no hashed file
describes: `cargo install` without `--locked` (from `--git` or `--path`)
resolves afresh, and a `[patch]` onto a local checkout of a dependency
changes its code without moving any hashed file.

## Amendment (2026-09-27): what the schema number covers

§2 has artifacts carry a schema version whose mismatch is a miss, and leaves
their layout "free to change with the schema version". The rule for when the
number moves, the doc comment on `SCHEMA_VERSION`, read that as every payload:
a bump whenever a binary would read a stored payload otherwise than it was
written. That put every change to the trace IR or its lowering behind a bump,
nineteen of them from schema 4 to 22, and when two such changes were open at
once the second to merge had to renumber.

Since issue #563 and the amendment above, §2's other identity field already
does that work. The analyzer version is a content hash of `crates/*/src`, the
files they embed, `Cargo.lock` and the manifests, and the load refuses a
package whose `sources` record names another analyzer version before it
decodes a trace or facts payload. A publish copies a stored payload only for a
file whose load succeeded, so a moved analyzer refuses the whole generation.
Issue #828 proved that before the rule moved: no reader decodes those payloads
ahead of the gate, and a binary with an unbumped trace-IR change rebuilt every
package warm as `parsed (analyzer moved)`, with output byte-identical to its
cold run. There the bump bought nothing but a discarded fold table.

So the schema number covers what is read before the analyzer gate, or read
across analyzer versions. That is steins-gen's framing (the container header
and directory, the manifest, `CURRENT`, how artifacts and the sidecar are
named), the `sources` record that is the gate's own input, and the layouts of
the `symbols` shard, the `summaries` sidecar and the payload directories. Each
of those is decoded before the gate or before the replay licence, and staying
under the number keeps every such decoder meeting an old file as a miss, never
a misdecode. It is also the fold table's identity, row format, `request_key`
spelling and `parse_*_result` readers. The fold table is the one read across
versions whose content reaches findings: §4 scopes its rows by the engine
identity and the runner, never by the analyzer, so only the schema number, or
a new axis of the table's own identity as `strict_keyed` was, refuses a row
this binary would ask or read differently. The trace, facts and contracts
payloads take no bump.

§2's invariant does not move: an artifact of another schema is still a miss,
and so is an artifact of another analyzer. What moves is which of the two
refuses a given change. The narrowed rule is exactly as sound as the analyzer
fingerprint, whose limits the amendment above names, and a bump never covered
those either, since a bump made in the tree edits `crates/*/src` and moves the
fingerprint too. A test in `steins-infer` (`src/generation/gate_order.rs`)
pins the gate order, because output equality cannot see a decode that runs
before the gate and is then thrown away. The record of every bump, and of
which the narrowed rule would still require, is
`docs/internal-spec/generation-schema.md`.

## Amendment (2026-10-02): a run whose walk panicked publishes nothing (issue #895 D3) — PENDING ratification

Since ADR-0050's 2026-10-02 amendment, a panic in one file's walk is that
file's `internal.panic` finding, and the run goes on. The walk block such a
file leaves behind is that one finding. Published, it would replay on every
later run whose stamp and universe verdict still license it: the panic
reported forever, and the file never walked again, after whatever caused it
is fixed.

So the 2026-09-27 rule for a lost fold answer extends to it: a run that
reports any `internal.panic` publishes **nothing** and leaves `CURRENT`
where it was. The next run walks the file again, from a generation built by
a run that neither lost an answer nor panicked, or cold. The cost is a
rebuild; the panic stays a property of the run that hit it.

The consequence, accepted plainly: a panic is deterministic, so while it
persists **no run publishes**. Every run starts from the last generation
published before the panic began and walks again everything changed since
— or, with no such generation (a fresh checkout, a CI cache miss), **every
run is cold**, the whole project paying the cold price and not just the
panicking file. The remedy is the bug report; until the fix ships, leaving
the file out of the paths passed to `check` lets runs publish again. The narrower
shape, publishing everything but the panicked file's block, would need a
"walk, never replay" marker in the summaries section for one exceptional
case, and a panicked run is already exceptional and already exits `2`.
