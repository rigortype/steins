# The Transform Engine

**Status: implemented** for `EditPlan`, the refusal taxonomy, the completeness
oracle, obstacles and the vouch valve, the region model (slice A), three
transforms, and the fix-it payload behind `check --fix`. ADR-0010, ADR-0034,
ADR-0037, ADR-0040, ADR-0041, ADR-0046, ADR-0047.

## What a transform is

A **standalone semantic rewrite whose preconditions are spelled in types and
effects** — not a pattern with a replacement. It is the conceptual heir of
Rector-style codemods with the essential difference stated in ADR-0034: the
precondition is *proven against the inference engine*.

The headline example: promoting a `@param int $n` docblock to a native `int $n`
declaration requires proving that **every call site in the project flows an
`int`**. That precondition is structurally unavailable to a modular tool, which
never looks at call sites when analyzing a function.

## `EditPlan`

An atomic transaction (ADR-0034 point 1):

```rust
ByteSpan { start: u32, end: u32 }        // end-exclusive; serializable mirror of Span
Edit     { path, span, replacement }     // delete = empty replacement; insert = zero-width span
NewFile  { path, contents }
EditPlan { edits: Vec<Edit>, new_files: Vec<NewFile> }
```

Built on [span+splice](syntax-tree-contract.md): untouched regions stay
byte-identical *by construction*. Overlapping edits are rejected at **planning**
time, as an error — never a panic. Adjacency is not overlap: two edits may meet
at a point.

The plan is JSON-serializable because it is the **currency of the dry-run → diff
→ approve → apply loop**, and that loop runs over MCP: `steins mcp` returns the
plan from `plan_transform` and takes a handle to it back in `apply_plan`.

## Refusals

The Certainty discipline applied to rewriting: a site that cannot be proven is
**refused with a named reason**, never silently skipped.

```rust
SiteRef { path, line, column, label }
Refusal { site, reason, detail }
```

`reason` is a stable machine-readable name; `detail` is the human sentence an
agent reads and can act on. The taxonomy in use today includes:

| Reason | Meaning |
| --- | --- |
| `argument-not-proven` | a call site's argument value is not proven |
| `return-not-proven` | a return value is not proven |
| `no-observed-callers` | nothing calls it — promotion would be unfalsifiable |
| `dynamic-call-present` | a dynamic call could reach the target |
| `eval-present` / `dynamic-include-present` | a universe-havoc obstacle stands |
| `resolution-ambiguous` | the FQN has more than one definition |
| `named-or-spread-args` | an argument form the binder cannot account for |
| `magic-method` / `method-inheritance` | the class world cannot bound the callers |
| `function-referenced-as-value` | the function escapes as a callable |
| `type-not-natively-representable` | no native syntax spells the proven type |
| `type-not-renderable` | no faithful phpdoc spelling exists |
| `native-contradicts-proven` | the existing native type disagrees with the evidence |
| `phpdoc-finer-than-native` | promoting would *lose* information |
| `default-not-admitted-by-native` / `implicit-nullable-default` | the parameter default would break under the new type; a default PHP folds to `null` at compile time (`\null`, `true ? null : 0`, `[null][0]`) counts as `= null` |
| `escape-not-proven` | every envelope-relevant escape is Maybe — never annotated |
| `already-declared` | every proven escape is already covered (the idempotent no-op) |
| `docblock-not-round-trippable` | no lossless insertion point, or the seeded tag fails the re-parse round-trip |
| `declaration-mid-line` | the declaration head does not start its own line |
| `byte-lossy-source` | the file is not valid UTF-8, so it was analyzed through a lossy decoding and an edit would overwrite its bytes; every candidate in it refuses, after it is enumerated (ADR-0080 §3.2 interim) |

## The completeness oracle

```rust
CompletenessOracle { enumerated, transformed, refused }
is_complete() == (transformed + refused == enumerated)
```

Every enumerated candidate site is accounted for as transformed **or** refused.
A mismatch is an internal invariant violation — a bug in the transform, not a
user-facing state. This is what makes a claim like "23,148 candidates
enumerated, 0 transformed" meaningful rather than alarming: nothing was dropped
silently.

## Dual verification

ADR-0034's safety net, wired in by the CLI:

1. **Post-check** — after `--apply`, the project must produce **zero new
   diagnostics**. `--apply` is gated on it.
2. **Oracle** — every site transformed or refused.

Dry-run is the default. `--apply` is explicit.

### Which surface the post-check measures

"Zero new diagnostics" needs a *set* of diagnostics to be zero on, and the
answer is **not uniform across transforms**. Each one names its own surface at
its call site (`PostCheckSurface` in the CLI); the asymmetry is deliberate.

| Transform | Measured against | Because |
| --- | --- | --- |
| `phpdoc-to-native` | everything, vendor-filtered — proof, mechanics **and** contract | rewriting a type is not meant to change what the docblock promises |
| `phpdoc-honesty` | same | its most plausible regression *is* a new `phpdoc.*` finding; the contract layer is the only thing that would catch it |
| `throws-envelope` | the default surface only (proof + mechanics) | its product **is** a contract, so a new contract finding is the intended effect |

The rule that separates them: measure a transform against the layer it is
*supposed* to move, and it can veto its own success. Seeding an `@throws`
envelope onto an override is exactly what gives the ancestor's narrower envelope
something to be widened against — `throw.liskov-widened` appears where there was
none, and a contract-layer post-check would refuse to write a correct seed.
Seeding a parent method does the same from the other side, giving an existing
child envelope an abstraction carrier it did not have. Neither is a regression;
both are pre-existing debt the envelope makes visible under an opt-up profile.

This is pinned by the case rather than argued for: a CLI unit test runs one
seeding plan through **both** surfaces and asserts the broad one vetoes it while
the default one passes. A second test holds the other arm — a contract finding
survives the broad surface and is invisible on the default one — so unifying the
two would fail loudly instead of silently weakening the phpdoc transforms' net.

For `throws-envelope` the remaining safety net is the proof layer: the fp-gate
discipline transposed to rewriting. Note what is *not* reachable, and so not
relied on — a seed cannot newly raise `throw.undeclared` anywhere, because the
enumeration domain includes **propagated** escapes: a caller that would gain a
declared boundary to violate is itself a candidate and is seeded in the same
run, and the write set is by construction every proven escape not already
covered.

## Dynamism obstacles and the vouch valve

A **project-global caller-enumeration obstacle** (ADR-0046 §2) is a dynamic-code
construct — `eval`, or a dynamic/out-of-universe `include`/`require` — that makes
"all callers proven" unknowable for *every* candidate. It is recorded **once per
run** with the full offending-site list (text output caps the display; JSON
carries them all), and while an unvouched obstacle stands, **every candidate
refuses**.

One asymmetry is deliberate and current: the *checker-side* dam classifies
bare-relative and `./`-prefixed include literals as unproven (the amended A5
rule — runtime resolves them against `include_path` first), while the transform
obstacle detector still resolves a relative literal against the including
file's directory and treats an in-universe hit as benign. The transform side
was kept byte-identical when the checker rule was corrected; the two surfaces
do **not** share the amended rule yet.

The vouch valve (`[transform.vouch]` in [config.md](config.md)) lets a user
declare that a specific site does not mint the names in question. A run that
vouched anything **downgrades its completeness claim loudly**:

```text
DOWNGRADE: completeness claim is conditional on 1 user-vouched dynamic-code exemption(s):
    vouched src/Legacy/Loader.php:88:1: eval
```

In JSON the same downgrade appears as a prominent top-level note beside the
`obstacles` and `vouched_exemptions` arrays. A vouch matching no obstacle is
reported as a no-op rather than silently ignored.

## Regions

`PartitionMap` (ADR-0047 slice A) is a **pure function of config and file path**:
given declared partition and observer path-sets, it answers which region a
file's declaring scope belongs to (`Partition(name)`, `Shared { vendor }`,
`Observer`). Assignment precedence and glob syntax are in
[config.md](config.md).

Slice A threads the map through to the planners; **no planner decides on it
yet**. With one region the planner is byte-identical to whole-universe behavior.
Slices B–E are the recorded precision axis: the prediction to be judged against
measurement is 3,000–4,000 additional unlocked sites (ADR-0047 §8).

## The three shipped transforms

**`phpdoc-to-native`** — promotion (ADR-0034 point 4, ADR-0037). Turns a
docblock-only type into a runtime-enforced native declaration when every call
site provably flows it. Landed through method scope (ADR-0043 stage 5) with the
full refusal taxonomy.

**`phpdoc-honesty`** — the inverse (ADR-0037 point 4, ADR-0041 point 4). Widens
a *lying* `@param`/`@return` to the proven truth from call-site and return
evidence. Where promotion tightens code toward the runtime, honesty repair makes
the documentation stop lying about it.

**`throws-envelope`** — `@throws` envelope seeding (issue #115, ADR-0040). For
every declaration with an envelope-relevant escaping throw class, writes the
**proven** escape set — exactly the classes behind `throw.undeclared` — as
`@throws \FQN` tags, creating the docblock when absent and extending it
losslessly when present (whole inserted lines; every existing line
byte-preserved, verified by a re-parse round-trip before the edit enters the
plan). A Maybe escape refuses `escape-not-proven`, never annotates (ADR-0037:
written-by-tool is declared, not proven); the second run refuses
`already-declared` (idempotence). Unlike its siblings it consults no vouch
valve: proven escapes are forward facts, so caller-enumeration obstacles have
no bearing. It is measured on the default surface alone (see above) — the
recorded surface decision, which it shares with `effects-envelope` and with
nothing else.

**`effects-envelope`** — interop-envelope emission (issue #303, ADR-0082 §7):
the same shape one system over. Where `throws-envelope` writes the proven throw
set, this writes the proven **effect bound** in upstream's own purity tags,
parameterized with a label list at upstream's own suggestion. The bound is the
union of both ADR-0067 lanes — proven ∪ declared, since a call answered only by
a declared `io` may perform any `io` — reduced by prefix subsumption and
rendered comma-space separated in the lexicographic order `annotate` prints an
effect set in. Emission is stricter than the tags require, because a written tag
is a contract the repo then owns: `@phpstan-impure <labels>` only where
inference is **exhaustive**; `@phpstan-all-methods-pure` only where every
declared method of a body-bearing class (the constructor and void-returning
methods included, upstream's read-side quirk deliberately not exploited) is
provenly and exhaustively pure, and then no method tag at all; nothing anywhere
else. The empty bound is exactly what `@phpstan-pure` means (ADR-0082 §3), and
a by-reference write into the function's own local leaves a bound empty (ADR-0107
S3), so a bound of `{}` is *pure* — and pure is never written, in either family.
A declaration carrying the checked spelling (`#[\Steins\Effect]` /
`#[\Steins\Pure]`) refuses `attribute-envelope`: that
stratum shadows this one outright (ADR-0082 §1), so a docblock twin would be
duplication. A non-exhaustive declaration refuses `effects-not-exhaustive` — a
bare `@phpstan-impure` is ⊤, which is what the absence of the tag already means.
An envelope already stating the same normalized bound refuses `already-declared`
(idempotence); one stating a different bound has its tag text corrected in
place, honesty-repair style.

Reading what is already written goes through the **live** label registry
(`steins_infer::effects::existing_envelope`, the analyzer's own classification
rather than a second opinion), which carries the owner's 2026-08-12 unknown-label
ruling into the writer: a tag with any unknown label is unspecified *whole*, and
since current PHPStan discards everything after `@phpstan-impure`, the honest
reading of `@phpstan-impure database` is a human's note. Such a site refuses
`existing-tag-unreadable` and keeps its bytes — including a pure declaration,
which is otherwise not a candidate at all, because leaving a docblock alone is a
decision the report owes. Symmetrically, a computed bound naming a label the
registry does not know refuses `bound-label-unknown`: the tag would read back as
prose, and the one way that arises — an unknown label in a *checked* attribute
envelope riding the declared lane into a caller — is already reported as
`effect.unknown-label` where it was written. A class-level claim is unaffected by
an inert method tag: provenness governs it, and upstream's nearest-wins keeps that
method's own story truthful. The claim covers what PHPStan reads as the class's
own methods, which includes a used trait's (reflection names the using class
their declaring class); trait bodies are lowered name-only (ADR-0049), so a
trait-using class refuses `uses-trait`. Inherited methods are outside it —
PHPStan reads the class tag off a method's declaring class, so a child's tag
leaves a parent's impure method `possiblyImpure` — and a parent needs no check.
The seam is `steins_infer::effects::sweep_effects`, the effect fixpoint's
per-declaration verdicts, mirroring `steins_infer::escapes::sweep_escapes`; the
docblock mechanics — create, extend, round-trip verify — are the `@throws`
sister's own code.

**`loop-to-array-map`** — ADR-0010's flagship, landed under ADR-0076. The first
transform whose precondition is an **effect** judgment: an append loop becomes
`array_map` only where the engine proves the body's effect lane empty on every
label, the exhaustiveness bit intact, and — stricter than ADR-0006 `Pure`, which
admits `throw` — the proven throw set empty, because a body throwing on element
*k* leaves the accumulator holding the first *k* results and every enclosing
`catch` can see it. Declared `≤` bounds never qualify (ADR-0067): the probe keeps
the lanes apart and the transform reads a non-empty declared lane as unproven,
which matters because the effect pass deliberately discharges the exhaustiveness
taint at a call a declared receiver answered.

The seam is `steins_infer::region_purity_project`: each pass's per-origin
classification, applied to a byte span instead of a whole unit, so the
precondition is the fixpoints' own verdict rather than a second opinion. The
subject's `array` / `is_list` facts come from `steins_infer::probe_subjects`, a
thread-local probe the walk answers from a statement's entry environment.

Candidates are **every** `foreach` in the analyzed set, so the refusal
distribution measures v1's narrowness instead of hiding it.

Measured whole-universe closing run of the first two: **23,148 / 509 candidates
enumerated, 0 transformed** — dynamic dispatch is the sound floor, and
partitioning is the recorded way past it.

## Fix-its

The same machinery reached from the other side (ADR-0010, issue #114): a
diagnostic may carry its own remedy as a payload — `Fix`, a title plus
non-overlapping `FixEdit`s whose shape mirrors `Edit` (path, `[start, end)`,
replacement), so the CLI pours them into an `EditPlan` and a JSON consumer
splices them with no translation. `steins check --fix` applies a run's fixes as
**one** atomic plan. Identical edits dedupe rather than colliding as
overlaps — a multi-argument dump emits one finding per argument and all of them
are remedied by the single statement deletion — while distinct fixes whose
edits genuinely overlap refuse the run (`overlapping-fix-edits`) instead of
guessing which to drop.

The write is gated by the post-check above, verbatim from `--apply` and
measured against `PostCheckSurface::Everything`: a fix-it deletes debug
scaffolding and is never *meant* to move the contract layer, so a new
`phpdoc.*` or `throw.*` finding after the edit is a regression and vetoes the
whole write. A refusal is named, prints the diagnostics the edits would have
surfaced, and leaves disk untouched.

One family ships: deleting a committed `\PHPStan\dumpType()` /
`\PHPStan\dumpPhpDocType()` expression-statement — `debug.type` and
`debug.phpdoc-type`, whose only remedy is the deletion ADR-0053 itself names.
It went first because it cannot actually trip the gate: a recognized dump is
transparent (ADR-0053 — it reads facts and binds nothing), so removing its
statement cannot change what the rest of the file proves. The gate is what will
let the families after it be less obviously riskless.

## Not implemented

- **New transform kinds** — DTO promotion (array-shape sprawl → class), stringly
  → enum. Queued for M7 (ADR-0034).
- **Fold- and dataflow-backed transform proofs.** v1's dominance argument is
  literal-only (`argument-not-proven`, ADR-0041 §1).
- **Further fix families** — the explicit dump pair is the whole of `check
  --fix` today. `debug.var-dump` is not among the pending ones: it ships no fix
  by decision, because a `var_dump()` is legal working PHP and deleting it is
  the author's call, not the tool's.
- **Partitioning slices B–E** and the checker-side region scoping (ADR-0047 §9).
