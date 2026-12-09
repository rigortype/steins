# The Verification Apparatus

**Status: implemented** (`xtask`, `harness/phpdoc-oracle`, `spike/lean-domain`;
ADR-0013, ADR-0021, ADR-0026, ADR-0029, ADR-0059).

The zero-FP bar is a claim, and a claim without an instrument is a slogan. This
is the instrument.

Every command here that walks a tree for `.php` files walks it with
`steins_db::walk` — the walk the `steins` binary itself does. That is a rule,
not a coincidence: the harness had its own collector until issue #524, when the
two were found to disagree about how many files a corpus even holds (6,670
against 220,110, over a tree containing a symlink to itself), and an instrument
that measures a universe the product would never analyze cannot inform the
decisions it exists for. A directory symlink is not followed out of the target
tree or back into it, and `perf` prints how many it refused.

## `cargo xtask` commands

| Command | Role |
| --- | --- |
| `fp-gate` | run the proof layer over the pinned corpus; **red on any finding** |
| `corpus-sync` | clone/refresh the pinned corpus (`--update` re-resolves to latest stable) |
| `phpdoc-oracle` | differential the PHPDoc parser against the real `phpstan/phpdoc-parser` |
| `lean-check` | build the Lean 4 spec of the value domain and verify the committed differential vectors are still what it prints (`--bless` to rewrite) |
| `gen-catalog` | regenerate the committed catalog tables from the mining TOML; `--check` verifies instead of writing |
| `mine-function-map` | mine phpstan-src's `functionMap` into the declared-return TOML, countersigned by the real engine (ADR-0069) |
| `mine-param-facts` | mine the **resident engine's own arginfo** into the parameter-facts TOML (issue #382) |
| `fold-probe` | the ADR-0066 differential width probe: 32-bit against 64-bit over the folding allowlist; **red on a divergence a `Portable` row denies** |
| `freq` | builtin frequency mining (catalog seeding input) |
| `nsrt` | the `assertType` harness (oracle idea B): five-verdict measurement of dump renderings against PHPStan's own `nsrt/` fixtures, `assertType` recognized **harness-only** |

## `fp-gate`

**One proof-layer diagnostic on working code is a release blocker** (ADR-0013),
so the gate exits nonzero the moment any proof-layer finding fires on a
clean-parsing corpus file. That is exactly the triage material worth surfacing —
never hidden behind a threshold.

**Whole-project mode.** Each corpus package is analyzed as *one* project — a
single salsa DB holding all its `.php` files — so cross-file calls, class
chains, and effects resolve. Packages run in parallel (rayon); within a package
the analysis is one project run.

**Parse errors.** Files that fail to parse are still *included in the project*,
so resolution stays complete — a partial tree can only silence, never add a false
positive. But any diagnostic landing *in* a parse-error file is excluded from the
gate count.

**Layer-driven partitioning.** The counter partition is decided in exactly one
place: `gate_bucket` routes each finding by its registry **layer** through a
`GateBucket` match that is *exhaustive on `Layer`* — proof and mechanics (and
any unregistered id, conservatively) are `RedOnSight`; contract is
`Measurement`; debug is `Excluded` from every counter (a dump is not a
finding). A new `Layer` variant is a compile error here until its gate posture
is stated.

**Measurement mode.** Contract-layer families (`phpdoc.*`, `throw.*`,
`effect.*`) are held separately: they are true findings that legitimately abound
in released code, so they gate as **per-package increase tripwires**, not
red-on-sight (ADR-0050 §9). The seeded expectations are hand-maintained tables:
`PHPDOC_EXPECTED`, `THROW_EXPECTED` (including the 20 `throw.undeclared` TRUEs
seeded for phpstan-src at its registration), `EFFECT_EXPECTED`, and
`POSSIBLY_EXPECTED` for the possibly-grade proof ids; the tables' own triage
comments are the authority on every move. Each table is a TOML file under
`xtask/fp-gate/` named after it (`PHPDOC_EXPECTED` is `phpdoc_expected.toml`),
built into the xtask binary so a malformed one stops the gate before it runs,
and a row's triage note is the comment block directly above it. Moving a count
is a conscious, comment-triaged act, never a drive-by.

**The local ledger.** Rows for the **private-corpus projects** — the
`corpus.local.toml` projects whose code is not public: the private monorepo's
counts, its triage pins, and the comment ledger of every reseed above them —
are not in those files. They live in `fp-gate.local.toml` at the repository
root, gitignored beside `corpus.local.toml` (in a worktree it is copied in the
same way), and the gate merges it over the built-in tables
(`xtask/src/gate/ledger.rs`). `phpstan/phpstan-src` is a `corpus.local.toml`
project too but public code, so its rows stay in the tracked tables, and a test
holds the tracked tables to the public corpus plus that one name. The ledger
takes `[[finding]]` pins and `[phpdoc]` / `[throw]` / `[effect]` / `[possibly]`
count tables, the same row shapes the tracked files use. Before any analysis the
gate refuses: a row for a package of the pinned public corpus (its baseline is
reviewed in the tracked file, not drifted in an untracked one); a project with
rows in the same table of both homes; a file that is malformed or has a pin the
built-in validation would refuse; and an **absent** ledger when
`corpus.local.toml` lists any project, since those projects would then expect
zero everywhere and read as a wall of regressions. An *empty*
`fp-gate.local.toml` is the explicit way to run with no local rows. With no
`corpus.local.toml` project (CI, a fresh clone) an absent ledger is simply the
public baselines. Rows for a name `corpus.local.toml` does not list are unused,
not errors, and are left out of the merged tables. The line under the report's
header says whether the ledger was loaded, how many rows it applied and how many
were unused; a ledger none of whose rows applies to a listed project is reported
as present but NOT applied. So a run without the private ledger cannot pass for
one that held it.

Triaged true positives in the proof layer are **fingerprint-pinned**
(`EXPECTED_PROOF_FINDINGS`, `xtask/fp-gate/expected_proof_findings.toml`),
matched at finding precision — package + id + path suffix + line + a message
substring — so a known-good finding does not re-block, and *any* drift does.
The pins for public packages are the tracked file's; those for a private-corpus
project are in the local ledger, with path suffixes deliberately shortened past the
private-corpus directory names. The discipline is staged opening:
a new family lands in measurement, its findings are triaged verbatim, and only
then are TRUEs pinned or counts seeded.

**Vendor.** Vendor findings are excluded from local projects' verdicts
(ADR-0015) and tallied separately.

## The corpus

`corpus.lock.toml` pins ten OSS packages by tag **and commit** — a shallow clone
at exactly that revision, so the gate is reproducible. Current entries include
`composer/composer`, `sebastianbergmann/phpunit`, `guzzle/guzzle`, and others
chosen for style diversity rather than size.

`corpus.local.toml` injects **live working trees** that this repo deliberately
neither checks out nor commits: a private legacy monorepo, and — registered
2026-07-24 at the v0.1.0 run — `phpstan/phpstan-src` (curated, pathological,
modern PHP; `tests/` and `e2e/` excluded as deliberately-broken fixtures, so
`src/` is the clean FP-hunting surface). Its first run: 0 proof-layer, 0
`phpdoc.*`, 20 `throw.undeclared` — all triaged TRUE and seeded into
`THROW_EXPECTED`. Total scale at the last recorded run: ~99,490 files (the
unpinned monorepo drifted +210 during the day and its tripwires were reseeded).

That asymmetry has a cost the public half does not pay. A raised count on a
pinned package can only be the analyzer, because the corpus is fixed by the
lock file; a raised count on a live tree is ambiguous between a regression and
corpus drift, and settling it after the fact means archaeology in a repository
this one cannot see. So a `[[project]]` entry may carry an optional `revision`
— the checkout state its seeded baselines were measured at. It does not *pin*
anything (nothing here checks out a private tree); it records, so the gate can
compare. On every run the gate reads what the tree is actually on (`git -C
<path> rev-parse HEAD`, degrading to "unknown" on any failure) and prints it;
when a tripwire trips it says which of three situations obtains — the revision
matches, so the increase is a genuine regression; the revision differs, so the
change may be drift and wants a re-measure before a reseed; or nothing was
recorded, so the question cannot be settled automatically and here is the value
to record. The field lives in the gitignored file and the sha is printed only
to the operator's terminal: a private repository's commit id never enters this
one. Absent is legal, and an entry without it behaves exactly as before.

A matching revision is not by itself a statement about the *files*, and these
trees are somebody's working checkout, where dirty is the normal state rather
than an edge case. So the gate also asks `git -C <path> status --porcelain`
(same degradation: unknown, never assumed clean) and only a **clean** match
issues the confident "this is a genuine regression, stop looking at the corpus"
verdict. A dirty match says the recorded commit agrees while uncommitted or
untracked content sits on top, so the measured files are not exactly that
revision; an undeterminable one says so rather than implying clean. Untracked
content counts as dirty without exception — the gate walks the filesystem, not
the index, so an untracked `.php` file is measured like any other.

What this cannot do is keep the two halves in sync. The counts live in tracked
TOML under `xtask/fp-gate/`; the revision lives in an untracked file no check
in this repository can read. A reseed that updates the count and forgets the
revision leaves a record that is not merely stale but actively wrong — it will
assert the confident verdict against a baseline seeded somewhere else. That is
why the revision prints on every run including green ones: putting both halves
in front of the operator at every reseed opportunity is the only available
mitigation, and it is a discipline rather than a guarantee.

Held-out projects used for adoption drills are never used for tuning; that
separation is what makes an adoption-drill number mean anything. See
`docs/notes/20260724-adoption-drill-record.md`.

## `phpdoc-oracle`

The differential harness for grammar compatibility. The same inputs run through
the *real* `phpstan/phpdoc-parser` (in `harness/phpdoc-oracle`, a small PHP
project) and through `steins-phpdoc`, and the **canonical forms** are diffed.

This is why the grammar can be called normatively compatible rather than
"close": compatibility is measured, not asserted. See
[`phpdoc-grammar.md`](../type-specification/phpdoc-grammar.md).

The reference is pinned to the `phpdoc-parser` that the current PHPStan release
ships (`composer.json` holds the exact version; PHPStan 2.4.0 ships 2.6.0). To move
the pin: `composer update` in the harness, replace
`reference-tests/TypeParserTest.php` with the new tag's
`tests/PHPStan/Parser/TypeParserTest.php` verbatim, run `extract-inputs.php` into
`reference-types.txt` and re-append the hand-added rows that follow the extracted
ones (the `unset` pins, ADR-0087), then `cargo xtask phpdoc-oracle` and `--check`.

`dump.php --tags` runs one docblock tag per line through the full `PhpDocParser`
and reports the type and the variable the tag declares (or `INVALID`). The
`doc-tags` fixtures in `crates/steins-phpdoc/tests` hold those verdicts, and the
tag scanners are checked against them: the reference reads a tag's variable from
the token after its type, so a `$name` in the description declares nothing.

## `lean-check`

The differential harness for the value domain's *algebra* (ADR-0059).
`spike/lean-domain` is a Lean 4 specification of `steins-domain` that proves what
the crate's doc comments claim — `γ(a) ∪ γ(b) ⊆ γ(join(a, b))` for every value,
not for generated samples — and then prints a deterministic vector file.

Three legs, only the first two of which need Lean:

1. `lake build` — the proofs compile. A spec that does not build proves nothing.
2. `lake exe vectors` — the spec prints 4,154 lines of `admits` / `truthy` /
   `isnull` / `satisfiesstr` / `intin` / `join` over a fixed universe, plus the
   atom tables (where the PHP-classifier assumptions the proofs rest on are
   checked against `StrPreds::of`) and an exhaustive associativity tally.
   `lean-check` verifies `crates/steins-domain/tests/fixtures/lean-vectors.expected`
   is byte-identical to that output; `--bless` rewrites it.
3. `cargo test -p steins-domain --test it lean_vectors::` — the Rust implementation
   walks the same universe in the same order and diffs the rendered results.

Leg 3 is an ordinary test, so a machine without a Lean toolchain still gets the
full Rust-side check; that is why `lean-check` **skips rather than fails** when no
toolchain is found.

In CI, legs 1–2 run in `.github/workflows/lean.yml` — a separate, path-filtered
workflow (only `spike/lean-domain/**` and `crates/steins-domain/**` trigger it)
using `leanprover/lean-action`; leg 3 runs in the ordinary `test` job on every PR.
Not part of `fp-gate` or the release gates: those are about the analyzer's output,
this is a drift guard on a committed generated artifact, exactly like the
`licenses` job's `THIRD-PARTY-LICENSES.md` check.

`spike/lean-domain/SteinsDomain/Axioms.lean` makes the "no `sorry`, no
`native_decide`" claim a build step: each headline theorem's axiom set is pinned
with `#guard_msgs`, so weakening a proof fails `lake build`.

What is *not* proved, and is checked exhaustively instead: `join` associativity
(110,592 triples, zero mismatches). It matters because `join_envs` folds
multi-branch joins left-to-right. See `spike/lean-domain/REPORT.md`.

## `nsrt`

PHPStan's `assertType` corpus read as an oracle for inference. Each observation is
given one of four verdicts, and the split between the last two is the point of
issue #47.

| verdict | meaning |
| --- | --- |
| `match` | semantically equal to the assertion after normalization |
| `unsupported` | the assertion uses vocabulary Steins deliberately does not model |
| `subsumed` | Steins is strictly **more precise**: what it renders is a proper subtype of what PHPStan asserts |
| `differ` | a genuine divergence, including `unknown` where a concrete type was asserted |

### Invocation

```
cargo xtask nsrt [DIR]
```

`DIR` defaults to a sibling checkout, `../../php/phpstan-src/tests/PHPStan/Analyser/nsrt`
resolved from the workspace root — pass it explicitly whenever `cargo xtask` runs
from anywhere else (a worktree, most obviously: its workspace root is not the
repo root the default assumes, so the default path resolves to nothing there).
**Run it on PHP 8.5.** Since the version gate below, the fixture set the harness
measures depends on the sidecar's PHP minor, so the headline is only comparable
between runs on the same one. 8.5 is the choice because the exclusion is monotonic
— every newer minor skips a strict subset of what an older one skips, so 8.5
measures the most fixtures anyone can (60 files skipped, against 71 at 8.4, 84 at
8.3, 92 at 8.2). Record the minor next to any number quoted from a run; the harness
prints it above the summary for that purpose.

There is deliberately **no `--php-version` override**. Faking the gate would not
move the sidecar: the folds still run on whatever `php` is on PATH, so an override
would score one minor's fixture set with another minor's answers — a number that
looks like a measurement and is not one. To measure another minor, install it.

`DIR` need not be that exact subdirectory; the walk is recursive over whatever
path it is given, so pointing it at the phpstan-src checkout root instead of the
`nsrt/` fixture directory also works — it just measures a much larger, mostly
irrelevant file set (phpstan-src's own `src/`, `vendor/`, `tmp/`, benches, …)
alongside the fixtures that are the actual oracle.

A plain `cargo xtask nsrt` (debug build) used to stack-overflow on that larger
walk (issue #246): phpstan-src ships a benchmark fixture,
`tests/bench/data/nullsafe-chain-walk.php`, built out of `Node` property-fetch
chains up to 1,000 `->next` accesses deep (a deliberate stress test, per that
file's own doc comment) — deeply nested but finite, not a cycle. Walking it
recurses steins-syntax's `scan_effect_origins` roughly 2,500 frames down, which
overflows a debug build's large, uninlined frames on the ~8 MiB default OS
stack while fitting easily in release's optimized ones — release was the only
workaround. `nsrt`'s entry point now runs the analysis on a worker thread with
an explicitly sized stack (256 MiB; see `WORKER_STACK_SIZE` in `xtask/src/nsrt.rs`)
specifically so a measurer does not need `--release` to get past that fixture —
a plain debug-build `cargo xtask nsrt` now completes over the whole phpstan-src
tree, not just the `nsrt/` subdirectory. The fixture is fixed depth, not a
growing one, so this is a one-time harness fix, not a budget that needs
revisiting as the corpus moves.

`nsrt` was not the only walker of that fixture, though, and the sizing is no
longer harness-only: `steins check` aborted on it too, `fp-gate` and `freq`
parse on rayon workers whose default stack is a quarter of the one that
overflowed, and the wasm playground cannot buy headroom at any price. The
per-entry-point measurements, and the ceilings each surface actually has, are in
[the deep-nesting note](../notes/20260808-deep-nesting-stack-budget.md); the
binary's own worker is `WORKER_STACK_SIZE` in `crates/steins-cli/src/main.rs`
and the pool's is `RAYON_STACK_SIZE` in `xtask/src/main.rs`.

The playground got the other answer, because it had no choice (issue #264):
`crates/steins-syntax/src/stack_guard.rs` measures how much stack the lowering
walk has actually consumed and refuses past a budget, which on wasm defaults to
half the module's 1 MiB shadow stack and everywhere else is off unless an
embedder sets it. The refusal is a recovered parse error, so it reaches the
reader as the `syntax.unparsable` a broken file already earns rather than as a
trap. Two conventions follow, and both are load-bearing for anyone adding
coverage here:

- **A test that parses a deep fixture in process must set a budget first.**
  libtest runs tests on 2 MiB threads — a quarter of the stack issue #246 found
  fatal at ~520 levels — so an unguarded in-process deep parse aborts the whole
  test binary, which holds every integration test of its crate, and a stack
  overflow is not a catchable panic.
  `crates/steins-syntax/tests/it/deep_nesting.rs` sets one;
  `crates/steins-cli/tests/it/deep_nesting.rs` takes the other route and drives
  the real binary as a subprocess.
- **The wasm module has a gate now.** `apps/playground/smoke.mjs` called itself
  "the CI gate before any artifact upload" while no workflow invoked it; the
  `wasm` job in `ci.yml` builds the module and runs it, with the deep-chain case
  among its assertions.

Before the fourth verdict existed, `subsumed` rows scored as `differ`. That made the
instrument argue against the analyzer: PHPStan asserts `bool` for
`in_array('foo', ['foo', 'bar'])` because it declines to fold a loose comparison,
Steins proves `true`, and the slice that shipped the improvement booked a
regression. Since nsrt's counts are what every inference slice is ranked by
(ADR-0056 ranked its whole programme off them, and ADR-0061's type rung is measured
the same way), a metric that falls as folding widens is worse than a wrong number —
it is a number that argues against the work.

The subtype test **reuses the acceptance relation the checker enforces**:
`steins_contract::lower_str` on both strings, then `normalize::subsumes` — the same
relation behind param contravariance / return covariance and ADR-0056's envelope
subset check. There is deliberately no harness-local definition of "narrower than";
one would drift from what the analyzer actually does, and the harness would end up
measuring something else. Anything the relation cannot decide (`Maybe`) stays
`differ`, which is the FP-safe direction for a metric.

Two asymmetries are load-bearing and pinned by unit tests:

- **Steins wider than the assertion stays a failure.** `bool` where PHPStan asserts
  `true` is a real gap. Were that laundered into `subsumed`, every widening
  regression would report as precision.
- **PHP's int→float coercion is not membership.** `admits_val(float, Int)` is `Yes`
  because PHP coerces at a declared `float` slot; PHPStan's own hierarchy answers
  `No`. So an `int` under an asserted `float` is a contradiction, not an open
  question — `bug-12393.php:40` is Steins missing a typed-property coercion — and the
  harness declines to ask the relation across that boundary.

  Issue #356 extended that veto to **nested** positions. The original guard scanned
  top-level `|`-split atoms, so a crossing buried inside an array read as one opaque
  `array-shape` atom and reached the relation anyway: `array{2.0, 3.0, 4.0, 5.0}`
  against `list{2, 3, 4, 5}` scored `subsumed`, because `admits_val` answers `Yes` for
  a `LitFloat` against an int value by the same PHP value-equality rule. The veto is
  now judged on the lowered types with *aligned* positions, so a genuine int arm
  elsewhere in a shape cannot excuse a crossing at the position that has one, and an
  undecidable alignment simply yields no pair.

  Alignment gathers `expected`'s candidate contracts at a position across **union
  arms**, which is load-bearing rather than incidental: `?list<float>` is a union
  whose `null` arm answers nothing at the element position, so an arm-blind lookup
  finds the whole expectation unalignable and never vetoes — the exact shape of the
  original bug, one level up. Judging the arms *together* is also what keeps
  `list<float>|list<int>` a membership question: an int arm among the candidates is
  not a coercion. Arm-at-a-time would get both wrong, in opposite directions. The
  relation itself is unchanged:
  `subsumes` answering `Yes` there is correct for what it models (acceptance), and the
  harness's job is to not read acceptance as precision.

### Version-gated fixtures are not measured (issue #356)

448 of the 1,617 nsrt fixtures open with a `// lint <op> <version>` marker written
*on the `<?php` line itself*, not as a standalone comment. It names the PHP range
under which PHPStan's assertions in that file hold. Steins folds through a sidecar
running whatever `php` resolves off `PATH`, so outside that range those assertions
are not an oracle at all — and the harness used to score them anyway.

`range-function-php82.php:5` is the case that surfaced it: `range(2, 5, 1.0)` is
asserted `array{2.0, 3.0, 4.0, 5.0}` behind `// lint < 8.3`, PHP 8.3 changed the
function to return ints, and on an 8.5 sidecar the fold answers `list{2, 3, 4, 5}` —
correct for the engine that ran. Scored against the 8.2 assertion it is a
disagreement about *which PHP is running*, and the nested-crossing hole above then
booked it as precision.

The harness now asks the interpreter for `PHP_MAJOR_VERSION.PHP_MINOR_VERSION` — the
same bare `php` that `steins-sidecar` spawns — and **skips an excluded fixture before
analysis**, counting it on its own report line rather than folding it into any
verdict. At PHP 8.5 that removes 59 files / 619 observations, among them 81 `match`
and 20 `equal`/`subsumed`: the headline had been carrying 81 rows of luck, where an
assertion in a gated file happened not to be version-sensitive. Agreement with a
statement that is not being claimed for your engine is not confirmation.

The gate is per *file* while only some assertions in it are version-sensitive, which
makes whole-file exclusion look blunt. **Owner ruling (2026-08-15, #356): file-level
exclusion stands — do not re-argue per slice.** It is the honest denominator: the
marker is the only statement anyone makes about which rows are sensitive, so a
finer-grained rule would be the harness inventing an oracle for itself. The 81 `match`
rows this costs were never confirmations, and buying them back with a heuristic would
trade a known-honest number for a guessed one.

Because the exclusion moves the headline, **counts are only comparable between runs
on the same PHP minor.** The sidecar version is printed above the summary for that
reason, alongside the fold-surface posture.

### Does `subsumed` count toward the headline? No. (Settled; do not re-argue.)

The headline stays `match`: oracle-**confirmed** agreement. A `subsumed` row is only
*unfalsified* — the corpus says `bool` is admissible, it never says `true` is right,
and a fold bug producing the wrong literal under a correct base type would land here
too. Merging the two would make the headline unfalsifiable and `match` would stop
meaning "we reproduce PHPStan". The 24 rows at the baseline below make the case
concretely: several are Steins narrowing for reasons that are *not* extra
precision — `array-find-key.php:59` and `bug-9293.php:27` render bare `null` where a
real value is reachable, `bug-10122.php:17` misses the string-increment fallout, and
the `bug-2600*.php` rows narrow on an `(asserted)`-stratum phpdoc fact that ignores a
`= null` default. All four are strictly narrower and all four are gaps.

What actually fixes the defect is that these rows **leave `differ`**, not that they
join `match`. A slice that converts ten divergences into subsumptions now reads as
differ falling and subsumed rising, never as a regression. The report prints
`match + equal + subsumed` as an explicit secondary *admissible* figure so that
movement is visible without unverified claims entering the headline. (`equal` —
issue #172, ADR-0062 §6 as amended — is the proven-equal-but-differently-spelled
verdict: the relation answers `Yes` in both directions while the normalized
spellings differ. It is awarded by the relation's own proof, never by a
normalization rule, and it too stays out of the headline: the headline counts
string-level reproduction of the oracle.)

Recorded baseline, post-#47 (superseded below by the S1.5 reseed):

| | count |
| --- | --- |
| match (**headline**) | 734 |
| unsupported | 6,987 |
| subsumed | 24 |
| differ | 7,768 |
| measured | 15,513 |

That baseline is superseded, not wrong: it pre-dates S1 (the speller learning the
full array vocabulary) and S1.5 (2026-07-29, ADR-0062) removing the array-vocabulary
atoms — `{`, `array<…>`/`list<…>`, bare `array`/`list`, and their `non-empty-` forms
— from `unsupported_pattern`. Before S1.5 those atoms were gated *before `got` was
ever read*, so 4,398 array-typed expectations that the speller could already answer
sat in `unsupported` unmeasured. Reseeded baseline (same phpstan-src checkout,
classify-logic change only — no analyzer code moved):

| | count |
| --- | --- |
| match (**headline**) | 845 |
| unsupported | 2,586 |
| subsumed | 25 |
| differ | 12,054 |
| measured | 15,510 |

Of the 4,398 records that left `unsupported`: 111 became `match`, 1 became
`subsumed` (`bug-10834.php:20` — Steins renders bare `null` where PHPStan asserts a
64-field shape union with `null`, the same narrowing pattern as the pre-existing
`array-find-key.php:59`/`bug-9293.php:27` rows), and the remaining 4,286 became
`differ` — the array-vocabulary gap inventory this slice exists to expose,
including the deliberately-*not*-normalized-away D4-native divergence where Steins
spells an empty or sequential array value as `list{…}` and PHPStan stable asserts
`array{…}` (e.g. `array-is-list-unset.php:9`).

Future slices are measured against the S1.5 numbers above, not against the pre-#47
pair (734 / 7,792, in which the 24 subsumptions were counted as losses) or the
post-#47/pre-S1.5 pair (734 / 6,987/24/7,768) superseded here.

### The casing-keyword reseed (2026-07-31, issue #77)

The same defect S1.5 fixed for the array atoms was still open for two scalar ones.
`steins_contract::spell::preds_keyword` has spelled `lowercase-string` and
`uppercase-string` since the casing predicates landed, but neither appeared in
`is_supported_atom`'s keyword list, so every expectation naming one was gated
**before `got` was ever read** — 88 records sitting in `unsupported`, including two
(`more-types.php:50`/`:52`) where Steins already rendered the asserted keyword
exactly. Adding the pair is a classify-logic change only; no analyzer code moves
with it.

The pair is added, their `non-empty-` intersections are not: PHPStan spells that
set `lowercase-string&non-empty-string`, which is an intersection and stays
unsupported on its own terms. A Steins answer of `non-empty-lowercase-string`
against a bare `lowercase-string` assertion therefore scores `subsumed`, not
`match` — the same discipline as everywhere else.

Reseeded baseline (at the issue-#77 slice):

| | count |
| --- | --- |
| match (**headline**) | 961 |
| unsupported | 2,488 |
| subsumed | 33 |
| differ | 12,057 |
| measured | 15,539 |

Of the 33 headline gains, 17 are rows that were already measured and became
`match` when the string-predicate transfers landed (headline 928 → 945 with that
commit alone); 2 are the `more-types.php` pair that needed no analyzer change at
all; the other 14 are transfer answers this reseed made scoreable. **Zero rows
left `match`**, verified as a per-row set diff keyed on file+line.

The phpstan-src checkout is a **live working tree** (`corpus.local.toml`), and it
moved during this slice: the measured total rose from 15,509 to 15,539 as seven
nsrt files gained 31 observations. All 31 are new `differ`/`unsupported` rows and
none is a `match`, so the headline movement above is the slice's alone — but a
future comparison against these numbers should re-measure its own baseline rather
than assume the corpus stood still.

### The foldable-allowlist reseed (2026-08-01, issue #78)

Eighteen builtins joined the portable fold subset and six more joined the
width-refused rows (which still fold on this 64-bit measuring machine). No
analyzer code moved with them — the fold lane reads the catalog — and nsrt is
where that shows up as precision.

Reseeded baseline (at the issue-#78 slice):

| | count |
| --- | --- |
| match (**headline**) | 1,003 |
| unsupported | 2,488 |
| subsumed | 37 |
| differ | 12,011 |
| measured | 15,539 |

The corpus did **not** move this time: the record set is the same 15,849 keys
(15,539 measured + 310 skipped), verified as a symmetric difference of zero on
file+line, so every movement below is the slice's.

All 42 headline gains are `differ → match`, and **zero rows left `match`** —
per-row set diff keyed on file+line. By file: `str_increment.php` 18,
`str_decrement.php` 15, `gettype.php` 3, `functions.php` 2, `str-casing.php` 2,
`version-compare-php7.php` 1, `version-compare-php8.php` 1. The four
`differ → subsumed` rows are all `functions.php:168–171`, where a folded `''`
is a proper subtype of the asserted `string`/`string|false`.

Two of these are worth naming. `version_compare` scores as a *width-refused*
row: it folds on the 64-bit measuring machine and declines in the browser, and
nsrt measures the former. And `gettype.php` moved because `gettype` returns one
word from a fixed vocabulary, which the declared `string` envelope could never
say.

## `gen-catalog`

Regenerates `steins-catalog::hierarchy_generated` from
`docs/research/phpsrc-mining/hierarchy.toml` **and
`steins-catalog::return_facts_generated` from `return_facts.toml`** (ADR-0056 R3+R4,
the eleven curated return rows). The TOML is the **source of record**; the Rust
files are `@generated` and carry the php-src commit pin and the PHP version they
were cross-checked against. Editing the Rust by hand is a defect.

The mining directory also holds `throws.toml`, `failure_arms.toml`,
`return_facts.toml`, `param_facts.toml`, `effects_gaps.md`, and a
`crosscheck.txt` — the per-arm C evidence behind the catalog's claims.

**`--check` verifies instead of writing**, and exists because a generator whose
output is committed has two sources of truth for one artefact. They drift
silently: the 2026-08-15 comment-compression pass edited three committed headers
and left the render templates behind, so the next regeneration of *any* table
rewrote three files nobody had touched. The flag renders every table and asserts
the committed file already is it, byte for byte, reporting the first differing
line and pointing at the template rather than the output.
`regenerating_the_catalog_tables_changes_nothing` runs the generator that way.

## `mine-param-facts`

Mines every internal function of the **resident engine** through
`ReflectionFunction` into `docs/research/phpsrc-mining/param_facts.toml`: per
position, by-ref / declared-callable / variadic / optional, the declared type
spelling, and the parameter's declared name.

Deliberately **not** a second pass over php-src's stubs. `out_params` (ADR-0077)
and `invocation_shape` (ADR-0033) were transcribed from those by hand, and a
second transcription would agree with them wherever they are wrong; arginfo is
what PHP dispatches on. It is the independent witness those two tables are
checked against, and the check it replaced could not fail at all — `by_value_arg`
falls back to `out_params`, so a name with no row answered "by value" everywhere
and a loop keyed on it skipped exactly the omission it was hunting.

Names carrying no hazard are recorded as bare names rather than dropped. That
list is load-bearing: a completeness test has to tell "mined, and carries
nothing" from "nobody looked", and reading absence as agreement is the vacuity
the table exists to remove.

## `fold-probe`

The ADR-0066 differential width probe as a command: every fold request runs
through the **same** `steins_handle` dispatch core on both machines — the local
64-bit `php` over the runner's NDJSON protocol, and 32-bit php-wasm over the
patched prologue — and the responses are compared.

```text
cargo xtask fold-probe [--names a,b,c] [--strict] [--json OUT]
```

`--names` probes a candidate. With no arguments it probes **every row on the
allowlist**, which is the regression mode: a `silent` or `reverse` verdict on a
name the catalog calls `Portable` fails the command. `--strict` names the other
calling convention, since a portability verdict has to hold for whichever mode
the request names (#390).

Tuple families are keyed by **declared parameter type**, read from the
`mine-param-facts` table, so the generator's specification is a property of the
signature rather than of whoever wrote a per-name tuple list. That table carries
a row for **every** builtin, not only the admitted ones, because the names worth
probing are precisely the ones not yet on the allowlist — the first candidate
batch run this way turned up a divergence nobody had looked for:

```text
json_encode("3000000000", JSON_NUMERIC_CHECK|JSON_PRESERVE_ZERO_FRACTION)
  64-bit: "3000000000"   32-bit: "3000000000.0"
```

`JSON_NUMERIC_CHECK` retypes the numeric string, the narrow engine has no int
that wide so it becomes a float, and `JSON_PRESERVE_ZERO_FRACTION` then renders
the fraction. Neither flag alone diverges. Two parameters are
keyed by NAME instead, because their hazard is entirely in the content: a PCRE
`$pattern` (the inline limit verbs one build JITs past) and a `$format` (the
conversions that render the machine word). Generation **refuses** rather than
skipping — a name with no mined row, or one whose every union arm is an
object/resource, is an error and not an empty clean run.

Four properties keep a run honest. Each, dropped, produces a **false clean** — a
run reporting an agreement it never measured:

1. **Compare the response bytes, not parsed JSON.** Array elements cross the seam
   with no per-element type tag, so an `int` on one engine and a `float` on the
   other differ only as `3000000000` versus `3000000000.0`, which JavaScript's
   single number type erases on parse.
2. **A float argument cannot be a JavaScript number** — it travels as a raw token.
3. **Refuse inadmissible tuples**: one the range guard would reject is not a probe.
4. **Name the calling convention**, and probe a row both ways.

An engine that **dies** (a size-shaped `int` at 2^31−1 is a multi-gigabyte
allocation and a PHP fatal) is a verdict of its own, and any tuple carrying it
fails the command: an unmeasured tuple is not a clean one. Requires `php` on
`PATH` and php-wasm vendored by `sh apps/playground/build.sh`.

**A probe runs the name.** There is no purity, effect or callback gate between a
name and the engine here — this harness is what those gates are tested with — so
`fold-probe --names file_put_contents` would write the file, and `unlink` and
`exec` are the same call. The catalog's own colours are the gate: a name it
knows to have effects is refused unless `--unsafe` says to mean it, and a name it
does not colour runs with a line naming it, because refusing every uncoloured
name would refuse every candidate and probing candidates is what `--names` is
for.

## Conformance

Steins runs the external `php-typing-conformance` suite. Standing at the last
recorded triage: **85/98**, with every remaining non-#14939 failure registered
in the divergence registry as a standing refusal or an honest deferral, and zero
absent-machinery failures among them at that time.

The suite adapter (`SteinsChecker` plus a `--tool` filter) exists in the
maintainer's working tree and is not committed — roadmap gate G4. It affects
measurement convenience only.

## Test discipline

~1,350 `#[test]` functions across the workspace, weighted toward
`steins-infer/tests/` (40 integration files: arity, branch analysis, effects,
throws, offsets, object acceptance, truth tables, short-circuit, match/switch,
phpdoc contracts, …).

Two structural tests deserve naming because they enforce invariants rather than
behavior:

- **`tests/it/registry.rs`** — the diagnostic id totality reconciliation. See
  [diagnostic-shape.md](diagnostic-shape.md).
- **the domain's property tests** — `γ(a) ∪ γ(b) ⊆ γ(join(a, b))` over generated
  facts. The same statement is *proved* for every value by the Lean spec
  (ADR-0059); the property tests stay because they exercise the real
  implementation, which the proofs do not.
- **`crates/steins-domain/tests/it/lean_vectors.rs`** — the Rust leg of the
  `lean-check` loop above.

The standing rule recorded in the roadmap: **zero conformance regressions,
ever.**

## Not implemented

- **A performance harness.** No cold/warm baselines are measured under `xtask`;
  the ~200s full-batch figure is an observation, not a tracked metric
  (roadmap M5).
- **Mutation testing** of the checker itself.
- **CI wiring** for the gate beyond running it locally.
