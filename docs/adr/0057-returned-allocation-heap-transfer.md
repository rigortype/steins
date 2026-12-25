# Returned-allocation heap transfer: return-object summaries, rebound by copy

The measured gap (owner probes, 2026-07-24): a callee's heap allocation
dies at the function boundary. `function createFoo(int $n): Foo { return
new Foo(n: $n); } $foo = createFoo(123);` — inside the callee the walk
holds everything (exact class `Foo`, promoted prop `n = 123` from the
bound argument, `class_exact = true`); the caller's `$foo` gets none of
it. Before the in-flight arm-seeding slice: unknown. After it: a
Verified Instance-membership arm from the declared return type — still
no exactness, no prop facts, no value precision. `createFoo(123)->n` can
never be `123`, and array-of-DTO pipelines
(`array_map(createFoo(...), $rows)` → `array_column(..., 'n')`) widen to
unknown at the first boundary. The modernization mission's flagship
idiom — build-and-return DTOs, array-shape → DTO transforms — is exactly
this flow. This ADR designs what crosses back.

**Inbound counterpart.** The other direction — an *argument's* object
crossing **into** a binding descent — is ADR-0086, which reuses this
ADR's vocabulary verbatim (copy not identity, a fresh callee-local
`AllocId`, the field-by-field table, the key naming the entry state).
Neither ADR depends on the other; ADR-0086's slices are sequenced first
(its §7), and T1 below is unchanged in content.

## 1. The mechanism: a return-object summary, rebound by copy

Three candidates, one survivor:

- **(a) Return-object summary — ADOPTED.** When the binding descent
  (ADR-0001/0027, Feature B) walks a callee and the callee returns a
  locally-held allocation, the walk records a **value-object snapshot**
  at each return site: `{ class, class_exact, props (each fact with its
  stratum), readonly set, escaped-before-return }`. The caller
  **rebinds** the joined snapshot as a **fresh allocation in its own
  heap** — a new `AllocId`, copy semantics, no shared identity. Aliasing
  questions die at the boundary: no caller-side write can be observed
  through a callee-side name, because no callee-side name survives.
- **(b) Allocation-id threading — REFUSED.** Sharing the callee's
  `AllocId` into the caller's `Store` makes the caller's heap contain an
  object another scope's walk created — mid-walk mutable coupling across
  scopes, which ADR-0048 §2 bans by name. It also makes allocation ids
  depend on which descents ran and in what order (fresh-id counters are
  walk-local), violating §4's no-global-ordering rule, and it imports
  the full aliasing problem (a callee that also stored the object into a
  static property would share mutable state with the caller's copy) for
  zero additional yield the escape bit does not already deliver.
- **(c) Nothing new (arms only) — REFUSED as the end state, KEPT as the
  floor.** The declared-return arm seeding stays: it is the sound floor
  every path below widens to whenever the summary is refused. The gap
  measured above is precisely what the floor cannot close.

**The ADR-0048 §2 lens, which decides it.** A summary is a pure function
of (the callee's CST, the entry state the descent bound, salsa query
answers, the fold memo) — exactly the inputs the callee's walk is
already a deterministic function of under the replayability constraint.
Re-running the callee's walk later, alone, reproduces the identical
summary: it is a **legitimate query answer**, the same epistemic object
as a fold result or a reflected envelope. Identity threading is not a
query answer at all — it is a live pointer into a walk that has ended.
Copy-rebind is therefore not a pragmatic compromise; it is the only
shape the position-query architecture admits.

**What rebinding means, precisely.** At the call site the caller
allocates a fresh id, builds a `HeapObj` from the summary verbatim —
`class` and `class_exact` copied (never promoted, §6), `props` copied
with each fact's stratum intact (the rebind is a derivation step whose
only inputs are the summary facts; min-stratum over a singleton input
set is the identity — ADR-0052 amendment 1), `readonly` copied
(sweep immunity persists in the caller; the language guarantee that
justified it in ADR-0036 does not stop at a `return`), established
readonly props recorded as written — and binds the call-result variable
to it. `escaped` on the fresh object: `false` when the summary says the
allocation had not escaped before the return itself (the return was its
only exit — every callee-side alias died at scope exit, so the caller
holds the sole reference); `true` (pre-escaped) when the callee let it
escape elsewhere first (§2). Hooked properties never appear in a
summary because they never appear in the callee's heap (FP class 16,
commit "Hooked properties bind no facts") — the exclusion is inherited
by construction, and a fixture pins it anyway.

## 2. When the summary is honest

The summary claims only what the callee's walk holds at the return
point. That makes most honesty questions answer themselves:

1. **Snapshot position: at the return site, after every preceding
   effect, before the return's own escape-marking.** The current walk
   marks a returned object escaped as part of lowering the return; the
   snapshot is taken one instant earlier, so `escaped-before-return`
   distinguishes "the return is the only exit" from "it already got
   out". Both are summarizable; they differ only in the rebound
   object's pre-escape bit.
2. **Mid-body escape is fine — the sweep already ran.** An object
   passed to an unresolved call before being returned has had its
   non-readonly props swept (ADR-0036 escape discipline); the summary
   carries the post-sweep state, which is sound by the same argument
   that made the sweep sound. The rebound object is born pre-escaped:
   any later unknown call in the *caller* sweeps it too, exactly as if
   the caller had leaked it itself.
3. **Origin does not matter; exactness bookkeeping does.** An object
   the callee received (a param, another call's result) and returned:
   the summary is a snapshot of the walk's knowledge, and the walk's
   knowledge about that value is sound regardless of where the value
   came from — so the summary is sound. But exactness crosses only per
   the A1 discipline (ADR-0049 amendment): a param-origin or
   `$this`-origin object carries `class_exact = false` (membership, a
   lower bound), and the summary copies the bit as-is. Chaining
   composes correctly: a callee that itself rebound an exact summary
   from a deeper factory holds `class_exact = true`, and passes it up.
4. **Multiple return paths join.** Per-prop: the existing `Fact` join,
   strata min (ADR-0052 amendment 1 — a Verified arm joined with an
   Asserted arm yields Asserted); a prop survives only if present on
   every object-returning path. `escaped-before-return` ORs. Class: if
   every path returns the same class, it survives; `class_exact` only
   if every path is exact **and** the classes agree. **Differing
   classes ⇒ no summary** (v1) — a joined "one of Foo or Bar" object is
   the `Member`-fact shape, not the heap's exactness shape, and the
   declared-return arms already carry the membership floor; inventing a
   weaker heap object buys nothing the floor lacks.
5. **Any non-allocation return path kills the summary.** A path
   returning `null`, a scalar, an unresolved expression, or falling off
   the end (implicit `return null`) means the call result is not always
   this object; the summary would be a partial lie. No summary — the
   arm floor (which for a `?Foo` declaration honestly carries the
   nullable) stands. Nullable factories are the arm lane's business.
6. **The summary never intersects the declared return type.** The
   declaration is a claim (ADR-0037); the summary is what the walk
   proved runs. A conflict between them is the callee's
   `type.return-mismatch` / `phpdoc.return-mismatch` finding, emitted
   where it belongs; the caller consumes the walk truth. When there is
   no summary, the declaration's arms are the floor — refinement within
   an envelope when both exist is automatic, because the walk itself
   ran under the callee's declared param seeds (ADR-0001's
   envelope-refinement posture end to end).

## 3. Budget, memo, and the descent it rides

**No second walk.** The summary is computed during the same descent the
checker already performs: `analyze_scope` gains a summary out-channel in
the established optional-out-param pattern (`facts`, `dead_out`), filled
at return sites when a descent requests it. Cost is a snapshot per
return site — noise against the walk itself.

**Depth exhaustion widens, never lies.** A call at
`next_depth > MAX_BINDING_DEPTH` (= 8) does not descend, so it produces
no summary; the caller keeps the arm floor. There is no partial
summary — the rule is the ADR-0027 ratchet's: silence over guess.

**The memo becomes a value memo.** Today the descent memo is a
suppression set (`HashSet<BindingKey>`: "this binding already checked,
do not re-emit"). A summary is a value, so a memo hit must *replay* it:
the memo entry for a binding key gains the computed
`Option<ReturnSummary>`. This is legitimate caching, not retention: the
key — callee identity plus the sorted `(param name, bound value)` list
plus capture snapshots — determines the entry state, and the summary is
a pure function of (CST, entry state), so the cached value is exactly
the query answer a re-walk would produce. Recursion (a key already on
the descent stack, the recursive-factory case): the walk is suppressed
and no summary exists yet — **no summary**, arm floor, terminating and
sound.

**Named arguments, reconciled with commit "Named arguments bind in the
contract lane".** The binding descent is positional-only today; named
and mixed calls never descend, so in v1 they get no summary (arm floor)
— consistent, not a new hole. The forward path is already key-safe: the
binding key is name-keyed and sorted, so when named-arg descent lands,
a named call and its positional twin canonicalize to the **same** key
and share one memoized summary — no key ambiguity to design around
later. (The owner probe's *inner* `new Foo(n: $n)` is unaffected:
named-arg constructor binding inside the callee walk already works.)

**Zero-argument factories descend for the summary only.** Today a call
with no bound args and no captures does not descend (nothing to bind,
and an unbound walk would duplicate the per-scope pass's findings).
`function make(): Foo { return new Foo(); }` is the minimal factory,
and it must not be the one shape that stays dark. Committed: a
zero-binding call may run a **summary-only walk** — emission
suppressed (its findings are byte-for-byte the per-scope pass's own,
already reported once; discarding is deduplication, not silencing) —
memoized under the empty binding key, so it runs once per callee per
run. The replayability argument is the same; the entry state is just
the native-type seeds.

**Which calls qualify: whatever the descent already reaches.** Plain
functions, static methods, and instance methods on exactness-bearing
receivers — the summary rides the existing resolution and dispatch
guards and adds no new resolution machinery. A membership-only receiver
does not descend (ADR-0052 §3's NOT-fed list), so it gets no summary;
the final-Member unlock noted there would extend this automatically.

## 4. Constructors: `new` is the depth-0 summary

`build_new_object` already does at the allocation site what this ADR
does across a boundary: bind the exact class, seed promoted props from
arguments (strata via the derivation clause), record readonly, exclude
hooked props. The unification is stated as a semantic identity, not a
code merge: **`new Foo(123)` is the degenerate factory whose summary is
assembled inline at depth 0** — the transfer generalizes it to
arbitrary factory depth, and the composition is literal: the summary
the caller rebinds from `createFoo(123)` must equal what
`build_new_object` would have produced for an inline
`new Foo(n: 123)`, because the callee's walk ran `build_new_object`
under the bound argument and the snapshot copied its output. A fixture
pins the equivalence (`$a = new Foo(123);` and `$b = createFoo(123);`
bind identical class/exactness/prop facts). `build_new_object` itself
stays as-is in v1; folding it into a shared summary constructor is an
implementation option the identity licenses, not an obligation.

## 5. What stays out (each one line, each anchored)

- **Objects in arrays** — the `array_map(createFoo(...), $rows)` →
  `array_column(..., 'n')` composition needs a `Fact` that can hold
  ObjRefs (ADR-0036's queued objects-in-arrays adjacent); it is the
  NEXT adjacent, and this ADR's summaries become its element seeds
  when it lands — designed there, not here.
- **By-ref out-params carrying objects** — the by-ref invalidation
  channel stays conservative (ADR-0031/0052 §6 obligation); an
  out-param "summary" is a write-back, a different mechanism.
- **Generators / `yield`** — the return value *is* the Generator;
  yielded objects cross a different boundary (iteration), out of scope.
- **Exceptions as values** — thrown objects travel the throw lane
  (ADR-0040 damming), never the return channel.
- **Membership-only summaries for divergent-class joins** — the
  `Member`-fact carrier could hold them, but the declared-arm floor
  already does (§2.4); revisit with a triaged case in hand.

## 6. The FP surface — the soundness legs, enumerated

A wrong summary premises proof findings: rebound prop facts feed type
checks (`type.property-mismatch`, argument acceptance), rebound
exactness feeds S2 `call.undefined-method` and the arity family. The
legs a reviewer must walk:

1. **Hooked-prop exclusion (FP-16)** — inherited by construction
   (hooked props never enter the callee heap), pinned by fixture: a
   factory returning an object with a hooked promoted param must rebind
   no fact for it.
2. **Escape-sweep honored at summary time** — the snapshot is
   post-sweep (§2.2) and the pre-escape bit is carried (§2.1), so a
   caller-side unknown call sweeps a callee-escaped object exactly as
   ADR-0036 requires.
3. **Stratum preservation** — every prop fact crosses with its stratum;
   the rebind adds no laundering step (ADR-0052 amendment 1). A
   factory whose prop fact derives from an assert-tag narrowing rebinds
   Asserted and can never premise a proof-layer finding in the caller.
4. **A1 exactness for the rebound object** — `class_exact` is copied,
   never promoted: a summary of an exact allocation rebinds exact; a
   membership-only origin (param, `$this`, inexact chain) stays
   membership, and every definite-No consumer gates on the bit as
   today.
5. **Readonly bookkeeping transfer** — the readonly set crosses and
   stays sweep-immune; established readonly props are recorded written
   (caller-side `readonly.reassigned` reasoning stays coherent).
6. **Join discipline** — per-prop join with strata min, all-paths
   presence, exactness only under class agreement, any non-allocation
   path ⇒ no summary (§2.4–5). The join is the walk's existing join;
   no new lattice.
7. **Replayability leg** — the summary depends on the caller only
   through the bound entry state; the memo key canonicalizes name-wise;
   no allocation id crosses; no global ordering enters (§1, §3).

Adversarial probes for review (each becomes a fixture):

- **Conditionally returns param-vs-fresh**
  (`function f(Foo $x, bool $b): Foo { return $b ? $x : new Foo(1); }`)
  — join: same class, exactness `false` (param arm is membership),
  props intersect; no fact survives that is not true on both paths.
- **Recursive factory** (`make()` calling `make()` on some path) —
  stack hit ⇒ inner call yields no summary ⇒ if that path's return
  expression is not itself a local allocation, the outer summary dies
  too. Arm floor; terminates.
- **Factory mutating a global then returning** — the summary describes
  only the returned allocation; caller-side static-property channels
  are already invalidated by every call (ADR-0052 §7), and superglobal
  effects are the effect system's business (ADR-0055). Nothing leaks.
- **Factory storing the object into a static property, then returning
  it** — escaped-before-return ⇒ rebound pre-escaped ⇒ the caller's
  next unknown call sweeps; the shared mutable state can never be
  observed stale through the copy.
- **`return $this`** — membership-only (unless the A1 exactness
  conditions hold), pre-escaped (`$this` is pre-escaped by
  definition); fluent-setter chains get class continuity, not forged
  exactness.
- **Lying `@return` phpdoc on the factory** — irrelevant to the
  summary (walk-derived, §2.6); the lie is the callee's contract
  finding, and where the walk proves nothing the arm floor carries the
  claim at the Asserted stratum as the arm-seeding slice already
  decided.

## 7. Slices and instruments (post-release track)

Sequenced after the v0.1.0 landing point (this ADR binds design, not
release scope). Each slice: full verification protocol, fp-gate
foreground with verbatim triage on any tripwire movement, adversarial
review against §6's probe list, corpus triage wherever checker
behavior can move.

- **T1 — the summary channel over positional descents**: snapshot at
  return sites, the join, the memo-to-value-map upgrade, rebind at
  function-call and method-call sites the descent already reaches.
  Fixtures: the owner probe shapes verbatim (`createFoo(123)->n` is
  `123`; S2/arity fire on the rebound exact class), the
  new-vs-factory equivalence pin (§4), every §6 adversarial probe,
  the FP-16 exclusion, the stratum-crossing pin.
- **T2 — zero-binding factories**: the emission-suppressed
  summary-only walk, empty-key memoization, the duplicate-findings
  non-regression pin (per-scope findings unchanged byte-for-byte).
- **T3 — measurement**: nsrt carries few object-return assertions, so
  the instruments are (i) the legacy-monorepo `annotate` margins
  (object-typed call results gaining class/prop facts, counted
  before/after), (ii) a new fixture family (object-return assertions:
  factory, chain, join, escape, nullable-refusal shapes) added to the
  conformance surface, (iii) fp-gate zero movement on the proof layer.
  Acceptance: the probe fixtures green; margin delta reported with the
  slice, not asserted in advance.

Dependency note: T1 needs nothing in flight beyond the landed heap and
descent; the arm-seeding slice is the floor it widens to and must land
first (it is in flight). The objects-in-arrays adjacent (§5) consumes
T1's summaries and is designed under ADR-0036's queue when scheduled.

## 8. Refusals (each one line, each anchored)

- **Allocation-id threading across scopes** — bans itself under
  ADR-0048 §2/§4 (§1); copy semantics is the architecture's shape.
- **Partial summaries under depth exhaustion or recursion** — a
  partial lie premises findings; widen to the arm floor (§3).
- **Summaries for named/mixed calls in v1** — the descent is
  positional-only; the key design already accommodates the extension
  (§3), so this is sequencing, not architecture.
- **Intersecting the summary with the declared return type** — claims
  do not edit proofs; conflicts are callee findings (§2.6).
- **A membership-only heap object for divergent joins** — the arm
  floor already carries membership; no consumer gains (§5).
- **Exactness promotion anywhere on the path** — A1 verbatim; the bit
  is copied, never computed at the boundary (§6.4).

## Open questions

- Should a membership-only summary also carry the callee's
  guard-derived `Member{yes}` bounds (richer than the declared arm when
  the callee narrowed before returning)? v1: no consumer demands it;
  revisit with a case.
- Provenance rendering: how `annotate`/dump spell a rebound fact's
  origin ("bound at createFoo(...) return" vs the descent's existing
  provenance string) — presentational, decided in T1.
- **Settled for T2** (E1 below; the receiver guard is the descent's own).
  Whether the summary-only walk (T2) should ever be admitted for
  membership-final receivers once the ADR-0052 §3 final-Member unlock
  lands — deferred with that unlock.

## Amendment (2026-07-25): return-FACT summaries — the value-domain generalization, and T0

The motivating example (owner, 2026-07-25, verbatim shape):

```php
function f(): int {
    $n = foo();        // foo(): int — the #33 return arm gives Verified int
    assert($n > 0);    // the assert ruling (I0, in flight) makes this a Verified ordering guard
    return $n;         // body fact at return: Refined{Int, ≥1} = positive-int, Verified
}
```

Callers of `f()` must see **`positive-int`**, not the declared `int`.
The intra-body half is I0's; the boundary crossing is this amendment's.
The body ADR built the crossing for heap objects only; the mechanism it
built is more general than the case it built it for.

### A1. The unification statement

**A return summary is the join, over all returning exits, of the
returned expression's fact** — value domain (Singleton / OneOf /
Refined / General, the ADR-0052 carriers), stratum per N2's derivation
clause (min over inputs, through the join). It is computed in the same
descent (§3's out-channel), memoized under the same `BindingKey` in the
same value-map upgrade, and justified by the same ADR-0048 §2 argument
verbatim: a pure function of (callee CST, bound entry state, query
answers) — a legitimate query answer. **The return-object summary of
§1–§6 is the heap-bearing special case**: one `ReturnSummary` with a
value component (always attempted) and a heap component (attempted only
when §2's stricter all-paths-allocation conditions hold). Everything
the body ADR decided about the heap component stands unmodified; this
amendment adds the value component beside it.

The precedent already in the tree: `resolve_const_fn`
(steins-infer) crosses a zero-arg callee's `return <literal>` body to
its callers today — literal returns DO cross the boundary. The value
summary extends that from single literals to JOINED and REFINED facts
under bound arguments; `resolve_const_fn` is its degenerate
(empty-key, single-exit, Singleton) case and is subsumed when T2's
empty-key walk lands.

**Consumption: the summary is the value floor.** At the call site the
precedence ladder is uniform across sources:

1. **caller-side proven value** — a fully-literal foldable call's fold
   result (the R1 "folding beats the return fact" pin generalizes);
2. **the summary** (user functions, from descent) / **the reflected
   envelope + curated refinement** (builtins, ADR-0056) — siblings:
   one answer from walking the body, one from asking the runtime; a
   call resolves to exactly one of the two lanes, so they never
   compete;
3. **the declared-return arms** (#33 seeding) — the floor everything
   above widens to.

From the caller's perspective the summary IS the proven value: it sits
exactly where a folded literal sits today, above the arms, below
nothing except a caller-side fold. No new consumption machinery — the
call-result binding that today takes the arm facts takes the summary
fact when one exists.

### A2. Envelope discipline: the native/phpdoc split

The summary must refine WITHIN the declared return envelope. When the
walk proves a returning exit's fact the envelope cannot cover, the
callee's own return-mismatch finding fires (landed machinery); what
the summary does then splits on what the envelope IS:

- **Native declared type, proven violation ⇒ DROP the exit's
  contribution.** A native return declaration is runtime-enforced: the
  violating return is a proven `TypeError` at the boundary — the value
  never reaches the caller, so there is nothing true to summarize for
  that exit. `type.return-mismatch` is the record; the summary is the
  join over the remaining (conforming) exits, and if none remain there
  is no summary — arm floor. Clamping was considered and refused: a
  clamped fact is a value the walk never proved flows.
- **Phpdoc-only claim, proven violation ⇒ the walk truth CROSSES.**
  Nothing enforces a phpdoc at runtime; the body fact is what actually
  flows, and the phpdoc is the lie — `phpdoc.return-mismatch` on the
  callee is the record. This is §2.6 verbatim ("claims do not edit
  proofs; the caller consumes the walk truth"), now stated for the
  value component too. Nothing is laundered: the crossing fact is
  true; the inconsistent artifact is the docblock, and it is reported
  where it lives.

The split is ADR-0037's trust order and ADR-0058's
enforcement-outranks-annotation lens applied at the boundary; it also
keeps the object §2.6 posture and this clause from contradicting each
other.

### A3. Honesty: the factless exit contributes the arm floor

The join is over ALL returning exits — no exit is skipped. A returning
exit whose expression carries no fact contributes **the declared-return
arm set** (for a simple declaration, `General{base}`; for a union, the
arms). This is honest because the value domain HAS a sound top within
the envelope: `General{int}` truthfully describes any int-returning
exit, so a join of `Refined{Int, ≥1}` with `General{Int}` is
`General{Int}` — degraded, never wrong. The no-partial-lie rule is
satisfied by degradation, not by refusal.

**The asymmetry with §2.5 is justified, not accidental.** The object
summary had no sound middle: between "this exact object with these
props" and nothing there is no heap shape that truthfully covers a
`null`-returning path — hence any non-allocation path kills the heap
component (§2.5 stands). Scalar facts join safely precisely because
General-of-the-envelope is a lattice top the heap lacks. One
consequence stated plainly: a value summary that degrades all the way
to the arm floor carries no information beyond the arms; emitting it
and emitting no summary are equivalent, and the memo may store either
(an implementation freedom, not a semantic choice — a fixture pins the
observable equivalence: no rendering difference at the call site).

### A4. Strata across the boundary

Each exit's fact carries the stratum N2's derivation clause assigns it
in the body; the join takes the min; the summary crosses with that
stratum intact (the rebind-is-identity argument of §1, unchanged). The
owner's example is Verified end-to-end: Verified arm from `foo()`, the
I0 assert ruling makes the guard Verified, `Refined{Int, ≥1}` at the
return is Verified, single exit ⇒ the summary is Verified
`positive-int`. A body refinement derived from a `@phpstan-assert` tag
yields an Asserted component ⇒ min at the join ⇒ an Asserted summary;
caller-side proof-layer usage gates on the stratum as N2 always
requires. No laundering step exists anywhere on the path.

### A5. Recursion and budget: degrade, don't die

Depth exhaustion (`> MAX_BINDING_DEPTH` = 8) means no descent ⇒ no
summary for that call ⇒ the caller keeps the arm floor — unchanged.
Recursion (BindingKey on the descent stack) differs from the object
case in outcome because A3 gives it somewhere sound to land: the
suppressed inner call's result carries the inner callee's arm floor,
so the enclosing exit contributes the floor and the OUTER summary
degrades instead of dying. Terminating (the stack suppression is
untouched) and deterministic (arm-floor-for-on-stack-calls is a rule,
so the memoized value stays a pure function of the key). The heap
component keeps §3's stricter no-summary rule.

### A6. Interaction with R1: siblings under one ladder

A builtin's reflected envelope plus curated refinement (ADR-0056) and
a user function's descent summary are the same epistemic object
arriving by different oracles — one asks the runtime, one walks the
body. The A1 ladder is the single stated precedence for both; neither
lane ever intersects with or edits the other (a call is resolved to
one lane), and both widen to the declared/reflected arm floor on any
refusal. Fixture: a user function shadowing nothing, a builtin, and a
foldable literal call in one file render per the ladder.

### A7. Sequencing: T0, the warm-up slice

The value summary is strictly simpler than the object case — no heap,
no escape bits, no readonly transfer, no exactness discipline, and a
join that cannot die (A3). Committed order: **T0 lands BEFORE T1** and
builds the shared infrastructure T1 then rides:

- **T0 — value-fact return summaries**: the summary out-channel on
  `analyze_scope`, the memo-to-value-map upgrade
  (`BindingKey → Option<ReturnSummary>` with only the value component
  populated), the exit join with A2's envelope split and A3's floor
  contribution, call-site consumption per the A1 ladder. Acceptance
  fixtures: (i) the owner's `f()` verbatim — `dumpType(f())` at the
  call site renders `positive-int` with no stratum marker (Verified);
  (ii) a mixed-strata body (one Verified exit, one tag-derived
  Asserted exit) — the call site sees the joined fact `(asserted)`;
  (iii) a factless-exit join — degrades to the declared arm,
  observably identical to no-summary; (iv) a native return-mismatch
  body — finding fires in the callee, caller sees the arm floor;
  (v) a phpdoc-mismatch body — `phpdoc.return-mismatch` fires, the
  walk truth crosses. Full verification protocol; fp-gate foreground
  (the summary premises caller-side proof findings, so zero movement
  is the bar).
- **T1–T3 unchanged** in content; T1 adds the heap component into the
  `ReturnSummary` T0 defined and reuses its memo and out-channel.
  Dependency note updated: T0 needs the arm-seeding slice (#33, the
  floor) and benefits from I0 for the flagship fixture's stratum;
  neither T2 nor T3 changes.

### Amendment refusals (one line each)

- **Clamping an out-of-native-envelope fact to the envelope** — a
  value the walk never proved (A2).
- **A summary lane for phpdoc claims themselves** — claims already
  cross as Asserted arms via #33; the summary carries proofs only.
- **Intersecting summary and builtin lanes** — a call resolves to one
  oracle; no call has both (A6).
- **Killing the value summary on factless or recursive exits** — the
  value domain has a sound top; degradation is the honest join (A3,
  A5).

### Amendment open questions

- Whether the value summary should also cross `Member{yes}` guard
  bounds on object-typed returns when no heap summary exists (the body
  ADR's first open question, now with a natural carrier — still no
  consumer demanding it; unchanged: revisit with a case).
- Rendering: whether the call site's dump spells the summary's
  provenance ("proven by f() body") — folds into the body ADR's T1
  provenance question, decided in T0/T1 together.

## Amendment (2026-08-16): T1 lands — the heap component's shape, its join, and its one consumer

**Status: PENDING ratification.** Issue #378, sequenced by ADR-0086 §7
as slice H3 (the outbound twin of the inbound legs that landed in #376
and #377). §1–§6 above are implemented as written; this amendment
records the three things the ADR could not have said — a field that
postdates it, a consumer surface that did not exist, and the shape the
implementation gave `HeapSummary` — plus the ADR-0048 obligations the
slice owes.

### B1. `HeapSummary` is a `HeapObj`, and `escaped` reads differently

The §1 field list — `{ class, class_exact, props (each fact with its
stratum), readonly set, escaped-before-return }` — is `HeapObj` minus
nothing and plus `targs`. Rather than declare a second struct with the
same six fields and a conversion between them, `HeapSummary` **wraps a
`HeapObj`**, and one field is re-read at the boundary: `escaped` means
**escaped-before-return** (§2.1), i.e. the bit the callee's object
carried one instant before the return's own escape-marking. The rebind
copies it verbatim, so the re-reading costs no conversion either: a
summary whose `escaped` is `false` rebinds an unescaped caller object
(the return was the allocation's only exit), and one whose `escaped` is
`true` rebinds pre-escaped (§2.2).

The gain is not brevity. It is that the snapshot, the join and the
rebind all operate on the *same* type the walk's heap holds, so
`join_stores`' per-object join is a literal template for the summary
join (below), and the rebind is an insert rather than a construction —
no field can be added to `HeapObj` and silently forgotten by the
crossing, which is exactly how `targs` came to be missing from the
ADR's own list.

### B2. `targs` joins the snapshot

The class-level generic carries (ADR-0032 tier 3 + the #295 binding
amendment) postdate this ADR. They cross **verbatim**, as ADR-0086 §2's
field table already decided for the inbound direction, and for the same
reason: a returned object's carry is what `Box<int>` acceptance and the
#362/#363 readers consume, and dropping it at the return would make a
factory's object weaker than the same `new` written inline — which the
§4 equivalence forbids. In the join, a carry survives only when **every**
object-returning path carries it identically (the `join_stores`
intersection rule, ADR-0048 §4's order-independence note); a
disagreement drops the carry and keeps the object.

### B3. The join, stated per field (§2.4 made concrete)

Over the object-returning exits, in walk order but order-independently:

| field | rule |
| --- | --- |
| `class` | must agree on every path; differing classes ⇒ **no heap summary** (§2.4) |
| `class_exact` | `true` only when every path is exact **and** the classes agree; copied, never promoted (§6.4) |
| `props` | a prop survives only if present on every path; facts join by the existing value-domain join, strata by `min`; an unjoinable pair drops the prop |
| `readonly` | **intersection**. The set is a function of the class, so agreement is the normal case; where it is not, the smaller set is the sound one — readonly is a *sweep-immunity* claim, and claiming immunity a path does not have is the unsound direction |
| `ro_written` | **intersection** — a write proven on every path. A write recorded from one path only would let a caller's first assignment read as a `readonly.reassigned` second write |
| `escaped` | OR (§2.4: "escaped-before-return ORs") |
| `targs` | intersection by identity (B2) |

Any **non**-object-returning exit kills the whole heap summary (§2.5),
and that includes the two exits nothing is written for: an `Opaque`
construct that `may_return` (its hidden exits contribute the value
floor, which is not an allocation), and an untyped fall-through
(`return null`). The value component is untouched in every one of these
cases — the two components live and die independently, which is why the
join is written beside `join_summary`'s value join and never inside it.

### B4. §2.6 stands for the heap; A2's drop rule is the value's alone

The T0 amendment's A2 gave the *value* component a native-envelope
oracle: an exit whose fact every native return arm rejects is a proven
boundary `TypeError`, so the exit is dropped. The heap component does
**not** consult the declared return at all — §2.6 verbatim, and it is
the older rule. Two consequences worth stating so neither reads as an
oversight:

- A factory declared `: Bar` that returns `new Foo()` rebinds `Foo`.
  The declaration is a claim, the walk is a proof, and the conflict is
  the callee's own `type.return-mismatch` — emitted where it belongs.
- A written return hint Steins cannot lower (`: object`, `: array`)
  refuses the *value* summary (ADR-0075 §2.4, because the empty oracle
  might be hiding a drop) and does not refuse the heap one, there being
  no oracle for it to hide anything from. `function make(): object {
  return new Foo(); }` therefore rebinds `Foo`, exactly as an undeclared
  return would.

Generators refuse both components (§5), unchanged.

### B5. The consumer, v1: the assignment form rebinds and nothing else

The rebind lands at the **`apply_assign` ladder**, the rung ADR-0075 put
a method's value summary on, and it lands there for free functions and
methods alike — one seam, as §7 T1 requires. `$f = createFoo(123);`
mints a fresh caller-walk `AllocId`, inserts the joined snapshot as a
`HeapObj`, and binds `refs[f]` to it. The heap rung is read **before**
the value rung: an object return has no value fact (ADR-0035 — the value
domain has no object carrier), so the two are exclusive by construction,
and the ordering only decides a case that cannot arise.

**The direct forms stay silent, deliberately.** `dumpType(createFoo(1))`
and `needFoo(createFoo(1))` have no store to rebind into — the value/
argument-position consumers (`best_dump_type`, `check_propagated_call`)
read facts, and an object is not a fact. Rendering an object there means
a second, read-only crossing shape with no allocation behind it; that is
a surface of its own, not a rung of this one. Pinned silent with the
reason, which is the same exclusion ADR-0075 §3 took for method calls in
value position and #377 re-pinned for the receiver leg: the limit is one
layer below this ADR, and naming it here is what keeps it from being
re-diagnosed as a heap-transfer gap.

*Unchanged 2026-08-16 (#386), and now load-bearing rather than
incidental.* That layer landed: a method call **is** a value-IR carrier
now (`ArgValue::MethodCall`, ADR-0075 §3 as amended), and its summary is
read in argument and dump position. This paragraph is what keeps the
**heap** component out of that reading — `project_method_summary`'s
consumers take `summary.value` and nothing else — so
`needFoo($b->makeFoo())` and `dumpType($b->makeFoo())` are as silent as
their free-function twins, for the reason stated here and not for a
missing carrier. The fence used to have the carrier limit standing in
front of it; it is now the only thing standing, and it holds.

### B6. An ADR-0086-seeded parameter copy is an ordinary snapshot source

`function id(Box $b): Box { return $b; }` returns the callee-local copy
ADR-0086 §2 seeded. §2.3 answers it without a new clause — **origin does
not matter**: the summary is a snapshot of what the walk holds, and the
walk's knowledge of that copy is sound however it arrived. Exactness is
whatever the copy carries (ADR-0086 copies it, never promotes; so does
this), and the props are the ones the inbound field table let cross.
Two corollaries, each a fixture:

- The copy is seeded `escaped = true` (ADR-0086's field table: the
  caller's object is escaped by this very call), so `$y = id($x)`
  rebinds **pre-escaped** — the caller's next unknown call sweeps `$y`.
  That is not a loss: `$x` and `$y` are two names for what the runtime
  makes one object, and `$x` is swept by the call anyway (ADR-0086 leg
  4, unchanged).
- `return $this` is the same shape under another name: pre-escaped by
  construction, membership-only unless the receiver leg proved
  exactness, so a fluent chain gets class continuity and never forged
  exactness (§6's probe).

### B7. ADR-0048 obligations

**§2 (replayable).** The heap component is a pure function of (callee
CST, the entry state the `BindingKey` names, query answers) — the §1
argument verbatim. It rides the *same* memo entry as the value
component, so a memo hit replays both; no `AllocId` enters the summary
or the key (ids are walk-local and counter-derived).

**§3 (entry-state contribution) — nothing new.** The rebound object is a
**fresh allocation in the caller's own walk**, indistinguishable in kind
from one `new` mints (§4's identity). It contributes to no scope's entry
state that `new` does not: a scope entered later with that object as an
argument or receiver contributes through ADR-0086 §3's clause, already
written. This slice adds no contributor.

**§4 (no global ordering).** The snapshot depends on the callee's own
statement order and the bound entry state; the fresh id comes from the
caller walk's own counter. The joins that could have imported an order —
props, readonly, `ro_written`, `targs` — are intersections and `min`s,
both commutative and associative.

### B8. Rendering: the annotate surface is not touched here

The rebind writes no `LineFact::ExactClass`, so `annotate` spells a
factory's result exactly as it spells a `clone`'s: not at all. This
answers the §7 provenance open question for T1 in the narrow way — the
diagnostics surface (dumps, sinks, S2/arity) reads the store and needs
no line fact, so the equivalence pin of §4 holds where it is asserted
(facts and findings), and the margins T3 was going to measure stay
un-moved by T1 itself. T3 may add the line fact as its instrument; doing
it here would move `annotate` output for a reason no fixture in this
slice is about.

### T1 refusals (each one line, each anchored)

- **A second struct mirroring `HeapObj`** — the crossing must not be a
  place a new field can be forgotten (B1).
- **Intersecting the heap summary with the declared return** — §2.6; the
  conflict is the callee's finding (B4).
- **A read-only object rendering in value/argument position** — a
  surface of its own, not a rung of this one (B5).
- **Promoting exactness for a seeded-parameter or `$this` origin** — A1
  verbatim; the bit is copied (B6).
- **A `LineFact` for the rebound class** — T3's instrument, not T1's
  behaviour (B8).

## Amendment (2026-08-16): the constructor summary — `new C(args)` is the constructor descent's `$this` snapshot

**Status: PENDING ratification.** Issue #385, the successor to #378. §4
above stated the unification as a semantic identity — "`new Foo(123)` is
the degenerate factory whose summary is assembled inline at depth 0" —
and then left `build_new_object` assembling it from the *declaration*
alone: literal defaults plus promoted parameters, the constructor's body
never read. ADR-0075 §3 recorded the descent that does walk that body as
running "for diagnostics only", and dropped its `$this` on the floor.
This amendment lifts that. The walk **is** the summary, and §4's identity
stops being an aspiration about what `build_new_object` computes and
becomes a statement about which walk computes it.

### C1. The seed: the fresh allocation, and the one copy that is not pre-escaped

The constructor descent's `$this` is a copy of the object
`new_heap_object` builds for the site — every literal property default,
every promoted parameter bound from its argument, `class_exact = true`,
the readonly bookkeeping, the carries — under ADR-0086 §2's field table
with **one field decided the other way**: `escaped` is `false`.

Every other copy ADR-0086 makes is pre-escaped, for a reason that reads
off the call: the caller's object is marked escaped by the very call that
hands it over, so a copy claiming `false` would let an unknown call
inside the callee skip the sweep it owes. **A `new` site has no
caller-side object to escape.** The allocation is minted for this
expression, no name outside the constructor's own `$this` refers to it,
and the caller does not hold it until the constructor returns.
`escaped = false` is therefore not an optimization — it is the honest
bit, and it is what lets `$b = new B(1)` survive a later unrelated
unknown call in the caller exactly as the same allocation survives one
today.

That bit says what **got out**, not what **may be written**, and the two
must not be conflated: the walk still sweeps its own `$this` at every
call that could reach the allocation without naming it (C5).

The `ctor_touched_props` gate of ADR-0086 §4 is **bypassed for the
seed**. The lexical scan exists because `build_new_object` could not read
the body, and a walked body needs no over-approximation of itself. The
gate stays exactly where the walk does not go — the decline path of C6.

### C2. The snapshot: `$this` at every exit, and only at an exit

`new` evaluates to the object the constructor body leaves behind, so the
summary is taken from the callee's `$this`, never from a returned value
(a constructor that returns one is a PHP fatal). Two exits contribute:

* every `return;` in the body, snapshotted where §2.1 takes the
  return-object snapshot — before the return statement's own effects; and
* the **fall-through** at the end of the body, which is a constructor's
  normal exit and carries the joined `$this` of the paths that reached
  it.

A `throw`, an `exit`, and every never-returning path contribute
**nothing**: they do not yield the object, so there is nothing about them
to summarize. A constructor every path of which throws therefore has no
exit at all, no heap summary, and the site keeps C6's object — which is
right, since the expression never evaluates to anything a caller reads.

Where `$this` is not in the store at an exit — a `Barrier` cleared it
(`$this->$k = …`, `$this->a->b = …`), or an `Opaque` construct that
`may_return` hides an exit this walk cannot see — the exit contributes
the value floor, which per §2.5 kills the heap summary and lands on C6.
That is the all-paths-or-nothing rule the return channel already runs
under, not a new refusal.

Implementation note: the exit is `ExitContribution::Heap`, the T1 variant
verbatim, filled from `$this` rather than from `return_heap_object`'s
source list. The `this` flavour is a property **of the descent**, carried
on the collection context — one classifier, two sources, no second
variant.

### C3. The join is `join_heap_exits`, unchanged

§2.4 and the T1 amendment's B3 table apply as written. `class` and
`class_exact` cannot disagree across one constructor's exits (the same
allocation on every path), so the two fields that can end a *return*
summary never end this one; what remains is the interesting half. A
property survives only where every exit agrees on it — a slot written on
one branch alone is dropped; `1` on one path and `2` on another joins.
`escaped` ORs, so a leak on any path yields a pre-escaped object.
`readonly`, `ro_written` and `targs` intersect.

### C4. Copy-back, and why it is sound

The caller's fresh allocation takes the snapshot's fields. `class` and
`class_exact` are unchanged by construction — the seed named them, and no
walk alters what class an allocation is — so the implementation asserts
them rather than copying a value it already knows. `props`, `readonly`,
`ro_written`, `escaped` and `targs` come from the snapshot.

The soundness argument is one sentence: **the fresh allocation had no
alias before the constructor ran**, so the constructor's `$this` is the
only name through which anything could have happened to it, and the
snapshot of that name at the exits is the whole of what happened.
Whatever route the body took — writing a property, letting `$this` out
(the callee's own escape-and-sweep ran on the copy, and the `escaped` bit
crosses), delegating (C5) — the state the walk holds at the exit is the
state the object has when `new` returns.

This is why the constructor is the one call whose effect on an object may
be **replaced** rather than widened. Every other crossing in ADR-0057 and
ADR-0086 copies knowledge across a boundary an alias can reach around;
this one cannot be reached around, because the object does not exist
until the boundary is entered.

### C5. What the walk must still sweep, and the older hole it closes

*Superseded in its first bullet 2026-08-17 (issue #420), which is why that
bullet now reads as the floor rather than as the rule: a same-`$this` call
**descends and copies `$this` back** where the descent runs, and sweeps
where it declines. The 2026-08-17 amendment below is that successor; the
enumeration here stands verbatim as its decline list (D5).*

`escaped = false` says no name outside the walk holds the allocation. It
does not say the walk executes every write through the names *inside* it,
and two routes write `$this` without this walk running the write:

* **A call that runs with the same `$this`** — `$this->m(…)`,
  `parent::m(…)`, `self::m(…)`, `static::m(…)`, and
  `parent::__construct(…)` above all. A descent into such a call seeds
  its own `$this` (ADR-0086 §3 fills `receiver_var` for an exact
  `Receiver::Var` and for nothing else), so its property writes land in
  *its* store and are invisible here; an unresolved one is a body never
  read at all. Such a call therefore sweeps the receiver's own
  non-readonly properties and value carries, **whether or not the target
  resolved**.

  This is not a constructor rule. It closes the same hole in every walk:
  a *resolved* private or final `$this->m()` swept nothing before, so a
  receiver seeded by ADR-0086 §3 could carry a property that method had
  overwritten. It is written here because the constructor is where the
  shape is common — `__construct() { $this->init(); }` and
  `parent::__construct()` are the two idioms ADR-0086 §4's
  `ThisReach::escapes` was built to over-approximate — and because C1's
  unescaped seed is what makes it load-bearing rather than merely tidy.

  *Closed symmetrically 2026-08-17 (issue #417): the four spellings above
  are not the only way PHP forwards `$this` to a same-object call — an
  explicitly named `Foo::m(…)` does too, whenever `Foo` resolves (at the
  call site) to the enclosing class-like or one of its ancestors and `m`
  is non-static. `runs_with_same_this` now resolves `Callee::Static {
  class: StaticClass::Named(n), .. }` the same way: a completely
  enumerated hierarchy that excludes `n` (the is-a oracle's `No`) is the
  one case excluded, matching a genuinely unrelated `Bar::m()`; anything
  else — an admitted class whose method is unresolvable (abstract,
  missing, private-blocked, a poisoned scope) — sweeps, the same
  "unresolved is a body never read at all" reasoning already applied to
  the keyword spellings. A *resolved* **static** method is the one
  admitted case proven not to carry `$this`, and does not sweep.
  ADR-0086 §4's lexical `ThisReach::escapes` gained the same clause over
  text, gated on the enclosing declaration's own short name and FQN
  spelling (`ctor_touched_props` already resolves both). One asymmetry is
  left standing, and it is honest rather than deferred: the WALK-side
  check resolves `n` through the project's `use`-import table like any
  other class reference, while the lexical scan is pure text and
  recognizes only the two literal spellings — a same-class call written
  through an import alias (`use self as X;` is legal PHP, if rare) drops
  no default at the floor. It costs nothing where the walk runs (which is
  every non-declined constructor now), and the floor was already
  text-only for every other clause it carries.*

* **An unknown or overridable call while an implicit alias exists** — a
  non-static closure created in the body binds `$this` without naming it,
  and is invoked through a call the walk cannot resolve. So inside a
  constructor walk the unescaped `$this` is swept by the same
  `object_passed || unknown` condition that sweeps every *escaped*
  object. The bit stays `false` (nothing got out that a caller can
  observe); the sweeping is conservative independently of it.

The consequence, stated plainly so it is not later re-diagnosed as a
regression: a constructor that writes a property and then makes any
unresolved call — a builtin, an overridable method — carries that
property no further. Write and call within one statement are fine (the
sweep runs before the statement's own effect); across statements the call
wins. That is strictly more than the nothing this site carried before,
and strictly less than an ADR-0055 Part II mutation inference would
allow.

### C6. The decline path, and its floor

The site keeps the object `new_heap_object` builds under the ADR-0086 §4
lexical gate — today's object, byte for byte — whenever no summary comes
back: no `__construct` in the chain; an abstract or unresolvable one; a
poisoned callee scope (`extract`, `$$v`, `eval`); a poisoned caller
scope; a **named or spread argument list** (the descent is
positional-only, §3 — `new C(x: 1)` declines exactly as `f(x: 1)` does);
the budget (`> MAX_BINDING_DEPTH`); a recursion pair (the key already on
the descent stack); a constructor every path of which throws; and any
exit at which `$this` is not in the store (C2).

The lexical gate is the floor **for undescended constructors only**, and
that is now its whole job. Where the walk runs, the walk answers.

### C7. One walk per `new` site

The constructor descent is not duplicated to serve the summary — it is
the descent that already ran, now seeded and read. Where the site sits
decides which seam carries it, and the two seams are disjoint by
construction:

* Wherever the lowering builds a `Callee::Construct` call — an assignment
  (`$x = new C()`), a statement (`new C();`), a property assignment, a
  `return new C()` (the #378 factory shape, which composes: the
  constructed state is what the factory's own heap summary carries) — the
  walk runs at the call rung, in step 1 of the statement walk, and hands
  its snapshot to the object build later in the same statement. The
  object is still built where it was built; only its contents now come
  from the walk.
* In **argument** position (`f(new C(1))`) no `Callee::Construct` call is
  lowered at all — the expression survives only as an `ArgValue::New`
  inside the outer call's arguments — so the walk runs where the object
  is minted, in ADR-0086 §2's call-site heap entry. That is the one
  position whose minting site is also its only site.

A **receiver**-position `new` (`(new C())->m()`) is out, and not for a
reason this ADR owns: `Receiver::New` carries the class reference and
nothing else, so the constructor's arguments are gone before any of this
runs — the value-IR limit measured in issue #374 and already recorded on
`CallTarget::receiver_carries`. When that limit lifts this leg follows
it, with no design left to do.

*Landed 2026-08-16 (#386), and it was indeed the whole of the work:
`Receiver::New` carries its arguments now, so the receiver is minted by
the same `constructed_object` argument position uses — the site's one
walk, at the **third** disjoint seam, which is the receiver's own mint.
`(new C(1))->m()` therefore dispatches on an object holding the
constructor's writes, and its carries are what a class-level `@template`
read reads. The receiver copy crosses under ADR-0086 §2's field table
like every other receiver's (pre-escaped, non-readonly props crossing
because a fresh allocation is unescaped): the C1 exemption is the
constructor descent's own seed and travels no further.*

Emission is unchanged: the descent emits what it emitted before, the memo
suppresses a re-walk under an identical key, and identical findings
collapse in the run-level dedupe. Two `new C(1)` sites report once;
`new C(1)` and `new C(2)` are two entry states and are each judged.

### C8. The memo key names the seeded `$this`

The constructor descent's key already carries the argument bindings and a
`this:` pseudo-binding. Under this amendment that component is the
**canonical rendering of the seeded object** (`object_binding_key`),
exactly as ADR-0086 §3 made it for a seeded receiver, rather than the
bare class FQN it carried while a constructor proved "an identity and no
state". It has state now: two `new C(...)` sites whose promoted
parameters or surviving defaults differ reach one body with different
entry states, and the class alone would replay one's summary for the
other and suppress the other's emission (ADR-0075 §2.1). Nothing crosses
that the rendering does not name, so the memo stays a pure function of
the key.

### C9. ADR-0048 obligations

**§2 (replayable).** The snapshot is a pure function of (the
constructor's CST, the entry state the key names, query answers) — §1's
argument verbatim — and the seed is itself a pure function of the `new`
expression and the caller's walk state at it. No `AllocId` enters the
seed, the key, or the snapshot.

**§3 (entry-state contribution).** Two clauses, one old and one new. The
constructed object is a **fresh allocation in the caller's own walk** —
the T1 amendment's B7 clause verbatim, unchanged: this slice adds no
contributor there, the object `new` yields being the same kind of thing
it always was. What is new is on the callee's side: **a constructor
descent contributes a copy of that fresh allocation as its `$this`** —
the seed IS the object — declared here as ADR-0086 §3 declares the
receiver leg's clause. At every other entry `$this` seeds as it did.

**§4 (no global ordering).** The seed depends on the caller's statement
order at the `new` and on nothing across scopes; the joins are the
intersections and `min`s B3 already established.

### C10. What this does to the proof layer

A constructor-written property is a **new premise**, and the
finding-adding shape is three lines of PHP:

```php
class B { private string $value; public function __construct(int $v) { $this->value = $v; } }
$b = new B(1);
needString($b->value);   // type.argument-mismatch, from the constructor's own write
```

Everything §6's soundness legs demand of a return summary is demanded
here and satisfied by the same code: strata cross with their facts (an
`Asserted` argument yields an `Asserted` property), exactness is copied
and never promoted, hooked properties never enter the heap so they cannot
enter the snapshot, readonly bookkeeping crosses and stays sweep-immune,
and the join is the walk's own.

### Constructor-summary refusals (each one line, each anchored)

- **Keeping the lexical default gate over a walked constructor** — the
  gate approximates a body the walk reads (C1); it stays the floor for
  the bodies the walk does not reach (C6).
- **A second walk for the summary** — the diagnostics descent IS the
  summary descent, at whichever of the two disjoint seams the site has
  (C7).
- **A `this`-flavoured `ExitContribution` variant** — the flavour belongs
  to the descent, not to the exit (C2).
- **Treating a `throw` as an exit** — it yields no object (C2).
- **Widening rather than replacing the caller's fresh allocation** — the
  allocation had no alias before the constructor ran, which is precisely
  what licenses replacement (C4).
- **Trusting an unescaped `$this` across a same-`$this` or unresolved
  call** — the bit says what got out, not what may be written (C5).
- **A receiver-position `new`** — the value-IR limit of issue #374, not a
  heap-transfer gap (C7). *No longer a refusal (#386): the limit lifted and
  the leg followed it.*

## Amendment (2026-08-17): a same-`$this` call descends and copies `$this` back — C5's precise successor

**Status: PENDING ratification.** Issue #420, the successor to #385 and
#417. C5 above made every call that runs with the same `$this` a **sweep**
— the receiver's own non-readonly properties and value carries dropped,
resolved or not — and that is why a delegating constructor
(`__construct() { $this->init(); }`), a `parent::__construct()` chain and
a fluent `$this->setX()` all yield *unknown* where the body's writes are
right there. This amendment replaces the sweep with the two mechanisms
already in the tree, composed: **seed the callee's `$this` from a copy of
the caller's, and copy the joined exit snapshot back**. The sweep does not
go away; it becomes the **decline floor** (D5), which is where it was
always right.

Nothing here is new machinery. C1's seed, C2's exit snapshot, C3's join
and C4's copy-back are the constructor's, and this amendment says only
that a constructor is not the only walk entitled to them.

### D1. The seed: the caller's own `$this`, with `escaped` crossing verbatim

A call the walk makes with the same `$this` — `$this->m(…)`, `self::m(…)`,
`parent::m(…)`, `static::m(…)`, and the by-name `Foo::m(…)` of #417 — hands
the callee a copy of the object `refs["this"]` names, built by
`copy_for_descent` under ADR-0086 §2's field table, with **one field
decided as C1 decides it**: `escaped` crosses **verbatim** rather than
being forced to `true`.

The reason reads off the call, and it is C1's reason under a different
allocation. Every ADR-0086 copy is pre-escaped because the caller's object
is marked escaped *by the very call that hands it over* — a receiver or an
argument leaves the caller's exclusive reach. **A same-`$this` call hands
nothing over.** The callee's `$this` is the caller's `$this`: the same
runtime object under the same name, and no new alias comes into existence
because the frame changed. So the bit says what it said one instant
earlier, and the field table's own prop rule then does the rest:

* inside a **constructor-summary walk** the object is unescaped (C1), so
  its non-readonly props cross and the delegate sees them;
* inside an **ordinary method** walk `$this` is pre-escaped by
  construction (`seed_this_object`, ADR-0036), so only readonly props and
  the carries cross — exactly what ADR-0086 §3 already said about a
  `$this`-origin receiver, and the reason that section could say "nothing
  changes for it".

Exactness is **copied, never promoted** (A1), and it is copied
independently of `body_this_exact`. The two are different questions: the
copy's `class_exact` is a fact about the caller's allocation, while
`body_this_exact` is whatever the *target resolution* proved — `None` for
`parent::`, `self::` and the by-name spelling, which resolve through
`resolve_static_named`/`resolve_guarded` without an exact receiver. The
callee therefore walks under the weaker `$this` dispatch its own
resolution named while holding the stronger object the caller proved.
Weaker dispatch over a stronger object is the sound pairing; the converse
would not be.

A same-`$this` call whose resolved target is **static** carries no `$this`
at all (#417's other half) and seeds nothing — the callee has no `$this`
to seed.

### D2. The receiver leg travels with it: `$o->m()` copies back too

The fluent setter `$o->setX(1); $o->getX();` is not a same-`$this` call —
it is a receiver call on `$o` — and it is in this amendment because the
mechanism is the same one. ADR-0086 §3 already seeds such a descent's
`$this` from a **copy of `$o`**; all that was missing was reading the
result. So the copy-back is applied **uniformly**, to every descent whose
`$this` was seeded from a caller object that a caller *name* still
denotes: an exact `Receiver::Var` (`$o`) and the walk's own `$this`.

The two seeds that name no caller variable get no copy-back, and neither
is a gap: a **constructor**'s snapshot is the object the `new` site yields
(C4, unchanged, the same channel under a new name), and a
**receiver-position `new`** (`(new C(1))->m()`) mints an object no name
survives to observe.

This **replaces** the #295/#377 caller-side sweep of `$o` for exactly the
calls that came back with a snapshot, and it is not the weakening ADR-0086
§2 refuses. That refusal is about *keeping the caller's own fact* on the
strength of a descent that saw no write — a non-mutation proof, whose
precondition is ADR-0055 Part II. This is the opposite move: the caller's
fact is discarded and the **callee's proven exit state** put in its place.
No non-mutation judgment is made or needed.

### D3. The `$this` snapshot is its own component

C2 made a constructor's exits snapshot `$this` *instead of* a returned
value, which was right because a constructor has no returned value. An
ordinary method has one, and this amendment must not cost it: **the return
value keeps riding the existing summary rungs, unchanged**. So the
snapshot moves to a component of its own — `ReturnSummary::this` beside
`value` and `heap` — filled at every exit of any walk whose `$this` was
seeded from a caller object, and joined by `join_heap_exits` verbatim
(C3's join, B3's table).

Which exits contribute is C2 verbatim, and the two silent ones matter as
much here as there: an `Opaque` construct that `may_return` hides an exit
this walk cannot see, and an exit at which `$this` is no longer in the
store (a `Barrier` cleared it — `$this->$k = …`, `$this->a->b = …`) both
contribute the value floor, which kills the component and lands the call
on D5's floor. A `throw` contributes nothing, and a method every path of
which throws therefore yields no snapshot — which is right, since the
caller's statement is not reached on those paths either.

The constructor's own snapshot moves to this component with everything
else. C4 is unchanged in content: `new` reads `summary.this` where it read
`summary.heap`, and a constructor's value component — which cannot be read,
an object being no value — is simply computed and ignored rather than
suppressed by a walk flavour. One classifier, one channel, no flavour.

### D4. Copy-back, per field, and the aliasing argument

At the call site, where a snapshot came back, the caller's object takes
it: `props`, `readonly`, `ro_written` and `escaped` are **replaced** from
the snapshot; `class` and `class_exact` are asserted unchanged, no walk
altering what class an allocation is.

**`targs` is the one field of C4's list this leg does not take**, and the
#295/#377 carry sweep therefore stands over every same-`$this` and
receiver call exactly as it did. The asymmetry is the modelling, not a
hedge: a property write is something the walk executes and can be believed
about, while a class-level carry is rewritten by `@phpstan-self-out
self<U>`, which the walk models not at all — the callee's copy carries in
what the caller had and hands the identical thing back, so restoring it
would resurrect precisely the stale carry the ADR-0032 binding amendment
closed, in the direction that convicts correct code. A **constructor**'s
copy-back is unaffected and still takes the carries (C4 verbatim): there
the seed was built at the `new` site from the constructor's own arguments,
and the walk is the whole story.

The copy-back runs **after** the statement's escape-and-sweep pass, not
instead of it, and the ordering is the whole of the "skip the sweep"
instruction: the sweep clears the props, the copy-back writes the walk's
truth over the result. Two guards keep that composition honest, both
statement-scoped:

* **an unresolved call anywhere in the statement declines every
  copy-back in it.** `echo $this->setA(1), unknownThing();` cannot order
  the two effects, and the unknown call may reach `$this` through a
  closure alias (C5's second bullet). The floor stands for the whole
  statement.
* **two snapshots for one target decline each other.** `echo
  $this->setA(1), $this->setB(2);` seeds both descents from the *same*
  pre-statement `$this`, so the second snapshot does not contain the
  first's write and installing it would erase a write that really
  happened. Where a statement carries two calls writing back to one name,
  neither is applied.

**The aliasing argument.** C4's is "the fresh allocation had no alias
before the constructor ran". That sentence does not hold here — `$this`
and `$o` may well be aliased — and it does not have to, because what
crosses is already gated on exactly that question. An **escaped** object
hands over **no non-readonly props** (ADR-0086 §2's aliasing rule), so the
snapshot's non-readonly props are only the ones the callee itself wrote
through its own `$this`, plus what was immune by language guarantee.
Nothing an alias could have written comes back, because nothing an alias
could have written went in. An **unescaped** object has no alias at all —
that is what the bit means — so C4's sentence applies to it verbatim.

The remaining route is a write the callee performs through an alias it
holds itself, and the callee's own walk already answers it, which is why
this amendment adds no clause for it: a depth-2 property write is a
`Barrier` that clears the store (so the exit contributes the floor), an
unresolved or overridable call inside the callee sweeps every escaped
object including its own `$this`, and a nested same-`$this` call is this
same mechanism one frame down. What the walk holds at the exit is what the
walk is entitled to hold; the snapshot claims nothing more.

### D5. The decline floor: the sweep, verbatim

Where no snapshot comes back the C5 sweep runs exactly as it does today,
and it runs for every one of these:

* an **unresolvable** target — a `static::` call (late static binding
  resolves to nothing), a dynamic or property-fetch receiver, a missing or
  abstract method, a chain leaving the project;
* a **guarded-refused** target — a non-exact `$this` calling a method that
  is neither `final` nor `private` nor declared in a `final` class
  (`resolve_guarded`), which is the standing degrade every layer trusts;
* a **poisoned** scope on either side;
* a **named or spread** argument list (the descent is positional-only, §3);
* the **budget** (`> MAX_BINDING_DEPTH`) and a **recursion pair** (the key
  already on the descent stack);
* a **generator** callee — the body does not run at the call at all
  (`join_summary`'s standing refusal, §5);
* a **static** resolved target, which carries no `$this` (#417);
* every exit shape D3 lists as killing the component; and
* the two statement-scoped guards of D4.

Because the sweep is the floor rather than the alternative, every decline
is *silence about the props*, never a stale value — the same direction C6
takes for a `new`.

### D6. One walk per call, one memo entry, one emission

The descent is the descent that already ran: `handle_method_call` resolves
the target through `resolve_call_target` and walks the body for its
diagnostics exactly as before, and this amendment reads what came back.
The memo key carries the seeded object's canonical rendering in its
`this:` component (C8's rule, ADR-0086 §3's spelling), so two different
`$this` states reach one body under two keys and neither replays the
other's snapshot nor suppresses the other's emission; two calls in one
state share one walk and report once.

**Value position stays on the floor, deliberately.** `f($this->m())` and
`dumpType($this->m())` reach the same descent through
`project_method_summary` (#386) — the same resolver, the same key, the same
one walk — and their `this` component is dropped. The reason is the seam,
not the mechanism: that road holds the caller's store by shared reference
and has no channel back to the statement walk that owns it, the same
structural limit ADR-0057 B5 records for the heap component in value
position. The call still sweeps, so a value-position same-`$this` call is
silent about props rather than stale. When that seam grows a write-back
channel this leg follows it with no design left to do.

### D7. ADR-0048 obligations

**§2 (replayable).** The snapshot is a pure function of (the callee's CST,
the entry state the `BindingKey` names, query answers) — §1's argument
verbatim, and the same one C9 makes for the constructor. The seed is a
pure function of the caller's walk state at the call. No `AllocId` enters
the seed, the key or the snapshot; the copy-back writes into an allocation
the caller's own walk already minted.

**§3 (entry-state contribution) — nothing new.** The callee's `$this` is
**the caller's object by copy**, which is the clause ADR-0086 §3 already
wrote for the receiver leg and C9 restated for the constructor. This
amendment widens *which* calls take that clause; it introduces no
contributor of a kind §3 does not already name. At every other entry
`$this` seeds from `seed_this_object` as it did.

**§4 (no global ordering).** The seed depends on the caller's statement
order and on nothing across scopes; the join is B3's intersections and
`min`s, commutative and associative; the copy-back is applied at one point
in one statement's walk.

### D8. What this does to the proof layer

A property written by a delegated call is a **new premise**, and the
finding-adding shape is four lines of PHP:

```php
class B { private string $value;
  public function __construct(int $v) { $this->init($v); }
  private function init(int $v): void { $this->value = $v; } }
$b = new B(1);
needString($b->value);   // type.argument-mismatch, from the delegate's own write
```

Everything §6's soundness legs demand is demanded here and satisfied by
the same code: strata cross with their facts, exactness is copied and
never promoted, hooked properties never enter the heap, readonly
bookkeeping crosses and stays sweep-immune, and the join is the walk's
own. The #385 private-shape guard is unmoved — a constructor computing
`$this->view` from an unknown argument still yields *unknown*, because
what crosses is the walk's knowledge and the walk knows nothing there.

### Same-`$this` refusals (each one line, each anchored)

- **Forcing the same-`$this` copy pre-escaped** — the call hands nothing
  over, so the bit crosses verbatim (D1).
- **Promoting the copy's exactness to match `body_this_exact`, or demoting
  it to match** — two different questions; weaker dispatch over a stronger
  object is the sound pairing (D1).
- **Keeping the caller's own props on a descent that saw no write** — that
  is the non-mutation proof ADR-0086 §2 refuses; this replaces the fact
  instead (D2).
- **Snapshotting `$this` on the return-value channel** — the return value
  keeps its rungs; the snapshot is its own component (D3).
- **Applying a copy-back beside an unresolved call, or two for one name**
  — neither composition can be ordered (D4).
- **Restoring the class-level carries from the snapshot** — `self-out` is
  unmodelled, so the copy hands back what it was given (D4).
- **A copy-back in value position** — the seam holds no write channel,
  ADR-0057 B5's limit one layer down (D6).

## Amendment (2026-09-01, issue #596): A8 — the binding vocabulary learns the array stratum

**Status: PENDING ratification.** Issue #596, the gate PR #591 (issue
#590) measured and pinned. #590 gave `return_value_fact` the assignment
ladder's rungs and its nsrt delta was exactly zero; the diagnosis, pinned
as `partial_array_return_still_degrades_at_the_binding`, was that the
proof crossed the *return seam* fine and died one step later, at A1's
**binding** vocabulary. This amendment lifts that step.

```php
function f(int $t, int $n) { return [1, $n]; }
$x = f(1, rand());   // before: unknown.  After: list{1, int}
```

### A8.1 What A1 decided, and what it did not

A1 said the summary "IS the proven value" and consumption is "no new
machinery — the call-result binding that today takes the arm facts takes
the summary fact when one exists". A3 then carved out the one exception
with a reason: a join that degraded to `General{base}` **is** the
declared arm floor, so emitting it and emitting nothing are "observably
equivalent" and the arms may as well stand.

The implementation spelled that pair as a layer list —
`Singleton | OneOf | Refined` binds, everything else does not — and the
list was complete when it was written, because in 2026-07 those were the
only layers a summary could carry. `Fact::Shape` arrived with ADR-0062
(the array stratum) **after** T0 landed, and `Fact::Union` with issue
#339. Neither was ever weighed against A3's test and refused; both
simply fell outside a list that meant "sharper than the arms" and said
"the layers T0 knew". **The filter was never load-bearing for the array
stratum. It was a vocabulary that stopped growing.**

A8 restates the test as its content rather than its enumeration and
admits `Shape`:

> A summary value fact binds when it is strictly sharper than what the
> caller would otherwise stand on. `Singleton`, `OneOf`, `Refined` and
> `Shape` are; a bare `General{base}` is not (A3, unchanged).

### A8.2 Why aliasing is not the objection

§1 built the heap component around **copy, not identity**: a caller
rebinds a returned allocation as a fresh `AllocId` in its own heap so no
callee-side name survives the boundary. The natural worry about letting a
composite value cross is that it repeats the question — and for arrays it
does not, because PHP arrays are **value types**. A returned array is a
copy at the language level; there is no shared mutable cell for the two
sides to disagree about, no `AllocId` to mint, and no escape bit to
carry. ADR-0036's ObjRef discipline governs objects *inside* the array's
slots, and those slots hold value-domain facts (ADR-0035), never
references — so nothing the shape carries is aliasable either.

This is why `Shape` rides the **value** component and not the heap one:
its crossing is A1's rebind argument with the hard half deleted, not a
second heap transfer.

### A8.3 The stratum crosses; the corollary holds

A4 is unchanged and is what makes the crossing safe for the finding
layers. The summary carries the stratum its join assigned (`min` over
exits, `min` over the literal's contributing elements per ADR-0061 §3),
and the binding **copies** it — it does not mint one. So:

- a shape whose elements the walk proved is `Verified` at the callee and
  `Verified` at the caller, exactly as the same literal written one
  statement later in the caller's own body already is (ADR-0062 C1: "a
  literal over native elements is therefore `Verified`, and rightly");
- a shape derived from a `@phpstan-assert`, a `@param array{…}` seed or a
  `@return` docblock is `Asserted` at the callee and `Asserted` at the
  caller, so ADR-0062 A-G9's corollary — shape facts of *declared*
  provenance never premise proof-layer findings — is preserved across the
  boundary rather than argued about at it.

No laundering step exists on the path, for the same reason A4 gave: there
is no step. The fixture is `shape_summary_keeps_the_stratum_it_was_joined_at`.

### A8.4 Bounds: the boundary adds no growth vector

The shape a summary carries is built by `array_literal_fact` under
`SHAPE_SEED_MAX_DEPTH` (= the fold seam's `FOLD_ARRAY_MAX_DEPTH`) and
canonicalized by `ShapeFact` under `SHAPE_WIDTH_LIMIT`, both **at
construction inside the callee**. The binding clones a bounded value; it
neither descends nor composes. Two checks were made rather than assumed.
An array literal's element slots are filled by `transfer_arg_known`,
which reads env facts and folded literals and **not** a nested call's
summary — so a caller cannot nest one summary's shape inside another
literal. And the one composition that does exist, `return g(…)` taking
the inner call's summary as this exit's fact (§2.3), is a copy at the
same depth, not a wrapping. A chain of summaries through memoized
descents is therefore bounded by those same two constants and by
`MAX_BINDING_DEPTH` (= 8, A5), and the memo stores one summary per
`BindingKey` as it always did. Nothing here is a new recursion.

### A8.5 `General` was measured, not inherited

The comparison rung's undecided `bool` floor (issue #590) lands on the
same filter, so #596 re-opened A3's exception and measured it instead of
assuming it. Admitting `General` is **sound** — the body did prove that
much — and it is still refused, because binding it **evicts** the arm
lane, and for that layer the arms are the richer carrier:

| witness | with `General` filtered | with `General` admitted |
| --- | --- | --- |
| nsrt `bug-3226.php:70` (`@return class-string` over a `: string` body) | `class-string` | `string` |
| nsrt `offset-access.php:34-36` (`@return T[…]`, unlowerable) | `unknown` | `int` |

Buckets moved by zero either way; the trade is one strict loss for three
content improvements that stay `differ`. A3's claim was that a `General`
summary and the arms are *equivalent*; the measurement says the arms can
be **strictly better**, which strengthens the refusal rather than
weakening it. The honest generalization — bind whichever of the two lanes
is sharper — needs a predicate that can see the other lane, which
`summary_binds` cannot; it is recorded here as the open question and left
undone. `Union` is refused for the weaker reason: no measured consumer,
and no lane of its own to be sharper than.

### A8.6 What A8 does NOT touch: the `: array` envelope

The issue's own witness is written `function f(int $n): array`, and that
spelling still yields *unknown* — because it is stopped by a **second,
independent** gate, one clause earlier. A2's oracle is the native return
arms, and `: array` lowers to no `NativeType`, so `join_value_component`
refuses the whole summary rather than rebind exits it cannot check
(ADR-0075 review, pinned by `other_unlowerable_hints_still_refuse_the_summary`).
A8 is downstream of that refusal and cannot see past it.

Lifting it was probed before being deferred. Removing the refusal outright
— the maximal, deliberately unsound upper bound over every unlowerable
hint — moves nsrt by `differ` 10236 → 10230, `subsumed` 319 → 327 and
`match` 2677 → **2674**: six rows gained, three lost, including
`generics.php:1561` answering `list{1, 2, 3}` where `array<string>` was
expected. An honest `: array` envelope is a real slice (an `ArrayAny`
oracle, a `plain_array` value floor, a `RetHintKind` that can name the
spelling), it belongs to A2 and not to A1, and the probe says it is worth
approximately nothing on nsrt. It gets its own issue: **#603**, filed
with the probe attached so the next reader inherits the measurement
rather than the intuition.

### A8 refusals (each one line, each anchored)

- **Admitting `General`** — sound but evicting; the arms are strictly
  better on the measured witness (A8.5).
- **Admitting `Union`** — no consumer, no lane to beat (A8.5).
- **Giving the crossed shape a fresh `AllocId` or an escape bit** — PHP
  arrays are values; there is nothing to alias (A8.2).
- **Promoting a declared shape's stratum at the boundary because the
  callee "proved" it** — the callee proved a docblock read; A4 copies,
  never promotes (A8.3).
- **Re-bounding the shape at the binding** — it was bounded where it was
  built; a second clamp would only hide the first (A8.4).
- **Lifting the `: array` summary refusal here** — a different clause,
  different oracle, measured at ~zero (A8.6).

### A8 open questions

- Whether `summary_binds` should become a comparison against the caller's
  fallback rather than a property of the fact — the shape A8.5's
  measurement points at, and the only form in which `General` could ever
  be admitted without a regression.
- Whether the `: array` envelope refusal (A8.6, issue #603) is worth an
  `ArrayAny`-oracle slice once a consumer measures it as more than six
  nsrt rows. `: object` is not the same question: the heap component is
  the carrier there, and A3's asymmetry says the value domain has no
  object top to degrade into.

## Amendment (2026-09-11, issue #603): A9 — the unrepresentable-but-enforced return hint

**Status: PENDING ratification.** Issue #603, filed by A8.6 above with
its probe attached, ruled by the owner on 2026-09-11 (option b). A8.6
deferred the `: array` envelope because the maximal version of it — drop
the refusal outright, check nothing — was deliberately unsound and
measured at approximately nothing. This amendment takes the other shape:
not *less* checking, but the **oracle A2 was missing**.

```php
function f(int $t): array { return [1, 2]; }
$x = f(1);            // before: unknown.  After: array{0: 1, 1: 2}

final class Box { private $items;
    public function all(int $t): array { return $this->items; } }
$y = (new Box())->all(1);   // before: unknown.  After: array
```

### A9.1 The three keywords, and why they are not `mixed`

`array`, `object` and `iterable` share one property that no other
unlowerable hint has: PHP **enforces** them at the return boundary. A
`: array` body that returns a string raises a `TypeError` on the callee's
side, so the value never crosses. "This call returned → the result is an
array" is therefore a **Verified** upper bound, read off the declaration
with no trust laundering — the same reading ADR-0049 A16 gives a native
envelope on the declaration side.

That separates them from both neighbours in the refusal list:

- `: mixed` is the TOTAL envelope (A2's exemption, issue #364). Nothing
  violates it, so its empty oracle is *correct* emptiness and the hint
  reads as no hint at all.
- `: void`, `: never` and a DNF union are genuinely unrepresentable
  *cuts*: an exit can violate them and the oracle cannot say which, so
  the A2 refusal stands verbatim. `: void` names no value at all, which
  is ADR-0075's question and not this one.

An enforced top is the third case — a real cut, statable. It is spelled
`EnforcedTop` (`steins-syntax`), recorded beside `NativeType` and never
inside it, and carried on `FunctionDecl::ret_top` / `MethodDecl::ret_top`
and on `RetHintKind::Top`.

### A9.2 Beside `NativeType`, not inside it

Folding the three keywords into `NativeType::members` would have been
fewer lines and is refused. A `NativeType` member is a type the value
domain can **decide** about a value — every consumer of the union, on
both sides of a call, reads it that way. These three only **bound** one,
and exactly one lane wants the bound: the return lane. Widening the union
would hand `array` to every parameter-side consumer in one motion, with
no measurement of any of them, and would silently reopen the gate
ADR-0049 A16 closes (A9.5).

### A9.3 Where each top lands

| Hint | A2 oracle / arm lane | Value component |
| --- | --- | --- |
| `: array` | `ContractTy::ArrayAny { non_empty: false }` | A1's, where the body proves a shape |
| `: object` | `ContractTy::ObjectAny` | **nothing, ever** |
| `: iterable` | `ArrayAny \| Class("traversable")` | A1's array half only |

`: object` reaches the contract-arm lane and stops there. The value
domain holds no object (ADR-0035/0043/0093 §3), so an object-returning
exit is an `ExitContribution::Heap` — a `Floor` on the value side — and
`native_value_floor` has no object top to degrade into, which is A3's
asymmetry stated in A8's open questions. ADR-0093 candidate B, which
would give the value domain an object, is deferred; until it lands,
`: object`'s summary value component is `None` by construction and the
`ObjectAny` arm is the whole answer.

`: iterable` is spelled as PHP defines the keyword — `array|Traversable`,
two arms — and **not** as `ContractTy::IterableOf`. That variant answers
`No` for every object, so a one-arm `IterableOf` oracle would convict the
`Traversable` half of the very keyword it is named after: A2 would drop a
`return new ArrayIterator(...)` exit as a boundary `TypeError` it is not.
The two-arm union is PHP's own definition and needs no new vocabulary.

### A9.4 What A2 and A3 do with it

A2 is the whole point: `SummaryCtx::native` is seeded from the enforced
top where the hint lowered to no `NativeType`, so a `return 'x'` under
`: array` is dropped as the boundary `TypeError` it is. **Nothing records
that exit today**: `type.return-mismatch` never learned the top, so the
drop is a gap the return check must close (issue #727) — the drop itself
stays correct, since the exit cannot return. The refusal in
`join_value_component` keeps its shape and loses only these three: the
arms it exists to require are now there.

A3 is **unchanged and still bites**. `native_value_floor` needs one
scalar base and an enforced top has none, so a factless exit still floors
the whole value summary out — exactly as under `: mixed`, and for the
same reason. This is why the second witness above binds `array` and not a
shape: the value component declined, and what the caller reads is the
declared-return arm lane (`return_envelope_arms`). "Where A1 has nothing,
the envelope alone is the answer" is that division of labour, not a new
degrade rule.

**Note (2026-12-09, issues #1217 and #727): the gap is closed.**
`type.return-mismatch` now judges a returned value against the enforced top
the walk reads from `Cx::scope_return_top_named`, through
`top_is_type_error` with a non-nullable top: the argument twin's table
(ADR-0043's 2026-10-11 amendment), unchanged. A `return 'x'` under
`: array` is reported as it is under `: int`, in a function, a method (an
enum's included), a closure, an arrow function, an abstract-parent
override and a `get` hook. The same discipline holds: a plain pass only
(a binding descent judges nothing, since a rebound value may sit under a
guard the walk does not model), a `Verified` value only, and a generator
body never (A9.7). Witness table E of #1154, 54 rows run on PHP 8.6.0,
pins it: a closure or an enum case under `: object`, a `Generator` or an
`ArrayIterator` under `: iterable`, `?array`, `callable`, a union and an
unproven value stay silent. The possibly-grade sibling (a `string`
parameter returned under `: array`) stays with #727, and a `return` that a
`finally { return }` then discards reports as `: int` does (#1145).

### A9.5 ADR-0049 A16: the gate moved, the silence did not

A16's last bullet said unrepresentable hints "lower to the same `None` an
absent hint gives" and asked for a fixture pinning *which* gate a
`: array`-returning open method hits. After this amendment the **lowering
gate no longer holds it**, so the pin is consciously updated rather than
merely kept: `CallTarget::enforced_top` withholds the top from a target
only `resolve_declaration_target` produced, and A16's silence is now its
own withholding.

Nothing in A16's covariance argument forbids the top — a child overriding
`: array` can only narrow it, so `ArrayAny` is as sound there as `: string`
is. Seeding it is simply #603's stated out-of-scope, and wants its own
slice with its own fp-gate read. The fixture
`a_bare_array_return_is_withheld_from_the_declaration_path` records which
of the two it is.

### A9.6 Only the bare keyword

`enforced_top` recognizes the bare spelling and a parenthesized one, and
nothing else. `?array` and `array|null` stay exactly as unrepresentable
as they were: the envelope has a second half `EnforcedTop` cannot spell,
and inventing a nullable flag for it would be modelling a union the
value domain would then have to join against. Pinned by
`a_nullable_array_hint_is_not_an_enforced_top`.

### A9.7 A generator has no enforced top, in either lane

A body that `yield`s hands its caller a `Generator`, and the return hint
describes *that* object rather than the values of in-body `return` (issue
#128, and the reason `Cx::scope_return` has carried an `is_generator`
guard since it was written). So `: iterable` on a generator does **not**
bound the call by `array|Traversable`: the `array` half is a claim no
generator call can satisfy, and the `return 'x'` A2 would drop as a
boundary `TypeError` is a `getReturn()` value PHP never checks.

Both lanes need the guard and they are guarded in different places, which
is the one asymmetry worth writing down. `Cx::scope_return_top` reads
`Scope::is_generator`, as its `NativeType` neighbour does, and covers
closures and arrow functions — scopes with a `ret_hint` and no
declaration. The **arm** lane reads `FunctionDecl::ret_top` /
`MethodDecl::ret_top` directly and those structs carry no generator bit,
so the guard is taken one step earlier, at the single place the top is
recorded: `declared_enforced_top` (`lower_decl`) withholds it for a body
that yields, which guards every reader of the field at once rather than
asking each to remember.

This was a live hole, not a hypothetical: with only the scope-side guard
in place, `function f(): iterable { yield 1; return 'x'; }` bound its
caller `Traversable|array` through the arm lane. Pinned from both sides
by `a_generator_is_not_bounded_by_its_iterable_hint` and
`a_generator_method_is_not_bounded_by_its_object_hint`, and the
scope-side reader gets its own pair — `a_closures_array_hint_bounds_its_
summary_too` and `a_generator_closure_is_guarded_by_its_scope` — because a
closure is the case `declared_enforced_top` cannot reach at all.

### A9.8 What it measured, including the shortfall

Against master `965a9b5`, PHP 8.5.10, phpstan-src's nsrt corpus:

| | master | branch |
| --- | --- | --- |
| nsrt rows measured | 16699 | 16698 |
| `match` | 3775 | 3771 |
| admissible (`match`+`equal`+`subsumed`) | 4507 | **4512** |
| fp-gate public half | 219 findings | 219, byte-identical |

Fifteen nsrt rows changed their answer. Nine are strictly better
(`differ`→`subsumed` ×6, `differ`→`match` ×1, and two rows whose spelling
sharpened inside an unchanged verdict), one row *disappeared* because the
slice proved its statement dead (`bug-11642.php:44` sits after
`if (count($entries) > 3) throw`, and the body returns exactly four
elements, so the throw is unconditional — PHPStan keeps the row because it
tracks no exact count), and **two are `match`→`differ`**:

- `generics.php:1561` — `arrayBound2([1, 2, 3])` under
  `@template T of array<string>`. PHPStan answers the template *bound*,
  `array<string>`, because the argument violates it; we now answer
  `list{1, 2, 3}`, which is the value the call actually returns. The
  oracle grades spelling agreement, so a more correct answer scores as a
  loss. Not repaired.
- `bug-11642.php:31` — the one real cost, and it is A9.3's asymmetry
  arriving at a call site. The callee is `findBy(array $c): array` with
  `@return object[]`; we used to answer the docblock's `list<stdClass>`
  and now answer A1's proof, `list{mixed, mixed, mixed, mixed}`. The
  length is *gained* and the element type is *lost*, because the exits are
  four `new stdClass` allocations and the value domain holds no object —
  so each element contributes `mixed`. Both answers are sound; the trade
  is a **Verified** claim displacing an `Asserted` one, which is the
  stratum order working as designed, and the same trade the other
  `match`→`differ` row makes. Closing it is ADR-0093 candidate B's job,
  not a merge rule invented here.

The **shortfall against the issue's estimate** is the other thing to
record. #603 predicted ~120 nsrt rows; 15 moved. The estimate counted
declaration sites, and two gates stand between a site and a row. Of the
254 bare enforced-top return declarations in the nsrt corpus, **183
already carry a `@return`-family docblock** — the contract lane answered
those before this slice and answers them still, now refined *within* the
envelope rather than against an empty native list — and **49 take no
parameters**, which T0 declines to descend into, so the value component
never arrives and the envelope alone answers (`array`, up from `unknown`,
which is a real gain that the oracle scores as `differ` either way). That
leaves 63 sites with arguments and no docblock, most of which are declared
in the fixtures as template or bound demonstrations and never called at an
asserted site. The estimate was not wrong about the population; it was
wrong about how much of the population this lane can reach.

### A9 refusals (each one line, each anchored)

- **A `TypeMember::ArrayTop` inside `NativeType`** — a union member is a
  decidable type, these are bounds, and one lane wants them (A9.2).
- **`ContractTy::IterableOf` for `: iterable`** — it answers `No` for
  every object, convicting the `Traversable` half (A9.3).
- **A value-domain `object` top for `: object`** — ADR-0093 candidate B,
  deferred; the arm lane carries it meanwhile (A9.3).
- **A `plain_array` value floor so a factless exit degrades to `array`** —
  A3's floor is single-base by definition and the arm lane already is
  that floor; a second one would only hide the first (A9.4).
- **Seeding the top on the declaration-only dispatch path** — sound, but
  ADR-0049 A16's scope and its own measurement (A9.5).
- **`?array` / `array|null`** — a two-half envelope `EnforcedTop` cannot
  spell (A9.6).
- **Lifting the refusal for `: void`, `: never` or a DNF union** — real
  cuts with no statable oracle; A2's refusal is verbatim (A9.1).

### A9 open questions

- Whether the declaration-only path should seed the top after all, which
  is a measurement question A9.5 leaves open rather than a soundness one.
- Whether `: object` is worth revisiting once ADR-0093 candidate B gives
  the value domain an object, at which point the value component would
  have somewhere to land — and with it `bug-11642.php:31` (A9.8), whose
  element type is lost for exactly that reason.
- Whether the arm lane and the value summary should **merge** rather than
  the second shadowing the first. `list{mixed, mixed, mixed, mixed}` and
  `list<stdClass>` are both true of the same value and the render picks
  one; nothing about #603 created that precedence, but #603 is the first
  slice to put two informative answers in front of it often enough to
  notice.

## Amendment (2026-12-25, issue #1174): T2 lands — the summary-only walk

**Status: PENDING ratification**, with ADR-0109 §6. §3 committed the walk in one paragraph;
this is what it became. The predicate, row by row, is the module comment of
`crates/steins-infer/src/descent/summary_walk.rs`, and `tests/it/zero_binding_walk.rs` runs it.

### E1. Which calls walk

Every call that reaches the binding descent with no argument, no capture and no seeded `$this`.
A call whose arguments merely fail to resolve is left as it was. Its parameter would be read as
its declared type, and that names arms the argument may not have: `mk($x)` with `string $x` over
`function mk(?string $a) { if ($a === null) { return null; } return 5; }` never returns `null`.
Walking it needs the parameter seeded from what the caller knows of the argument, which the
binding descent does not do either once another argument binds.

Four more calls are declined. A parameter without a default, wherever it stands in the list: every
one before it is required too, and PHP never enters the body. A default the lowering keeps no value
of (a constant, an enum case, `new`), and a body that asks for its argument count: unknown, either
would name both arms of a test PHP decides. A callee declared `: void` or `: never`: there is no
result.

Resolution answers with the method PHP runs and with no other (`method_php_runs` in
`crates/steins-infer/src/dispatch.rs`, `tests/it/method_php_runs.rs`). A protected method the call
cannot see used to resolve, for calls with an argument as well, although `__call` or `__callStatic`
answers it. A method that may be overridden still has no body to walk.

A closure's body, an arrow function's and a trait method's run in a class the walk cannot name.
That scope is unknown, which is not the global one, and there the answer for a protected method
depends on who asks. The checks and descents older than T2 resolve it as they did, magic method or
not. What T2 adds does not: the walk of a call that passes nothing enters no such method, and
resolves none in anything it walks; and once a walk has read one, no returned object it holds is
judged at a parameter. The split exists only because the scope is unknown. The older lanes are
wrong there in both directions: a closure in another class has `__call` answer where the walk reads
the protected method, and declining the method would lose the true findings of a closure in the
class itself. The next step replaces both columns: read such a body in the class it is written in,
telling a closure bound to another class from one that is not. It would close the first error, add
T2's findings in those bodies, and add those of a private method, which no lane resolves there.

**Each parameter holds its default**, a literal or an array of them (a variadic one, the empty
array), and the defaults are in the key. `get()` over `function get($key = null) { if ($key === null)
{ return 5; } return 's'; }` always returns `5`; walked under the seed, it would be a `5|'s'` that no
call returns. A call that binds one of its arguments still leaves the others' defaults unread.

### E2. The memo, and what bounds the walk

§3 said "once per callee per run", because the entry state is just the seeds (and now the defaults, which the key names). The answer also
depends on where the walk was cut, by `MAX_BINDING_DEPTH` or by a callee already open, so it is
kept only for the calls that would meet the same cut; one that met none is kept for every depth
it fits under. The answers live for **one file's walk**, not the run: a file is judged on its own
wherever it is replayed, and nothing of another file's walk may decide what it reports.

On a warm run a caller one descent from the edited body is right. A second descent is not
(issue #1317): a chain `t() -> a() -> b()` with `b` edited in another file, or a constructor the
factory calls. That gap was there for calls with an argument; these calls now share it.

A fold's argument and a returned expression resolve their calls with no descent threaded to
them, so each used to start again at depth 1 with an empty stack, and a function that recursed
through one (`return strtoupper(g($x));`) overflowed the analyzer's own. Such a call now begins
at the depth of what is open, and a callee that is open is not entered again.

Several roads read one such call and each asked again when none answered, so a chain through folds
cost a power of its links. A tree begun inside another is now answered once for its binding site,
key and depth, and its findings are replayed with its answer. One call tree therefore makes at most
`d(d+1)/2` descents over a chain of `d` links, `d` at most `MAX_BINDING_DEPTH`, however many folds
a link has: 36 where the walk before this amendment made 8,111 to 8,591 for twelve links
(`crates/steins-infer/src/descent/descent_count.rs`). The price is that a chain or a recursion
that only folds carry is cut at that depth too; it used to go on, exponentially.

A discarded walk has a descent memo of its own. A hit in the caller's memo means "already
reported", and a walk whose findings are discarded has reported nothing.

ADR-0110's liveness gate applies as in any walk. An answer is kept by whether the gate was on,
and a replay says again that a fact was forgotten.

### E3. What crosses

The same summary, rebound by the same rungs, with one rule more. An object the callee also handed
elsewhere crosses with its class and its `readonly` properties alone, and one whose class is only
a lower bound there (a parameter's object, or `$this`) does not cross: the caller holds it under
another name, and a copy would go on answering for a property written through that name.

**B4 and §2.6, amended: the native return type is read for the heap too.** A conflict with a
docblock still edits no proof, but the native type is not a claim: PHP converts at it or throws.
`function make(): string { $id = new Id(); return $id; }` hands the caller the string its
`__toString()` gives, and under `strict_types=1` in the callee's file it hands back nothing. So an
object crosses only where the native type leaves it as it is, a scalar only in its own type (an
int into `float` as the float), and the caller keeps the declared arms for the rest. A2 dropped a
value PHP converts as if it had thrown, so `if ($c) { return 5; } return 'a';` under `: string`
was `'a'`; such an exit now contributes the type's own range. This holds for calls with an argument,
which had both errors before T2. Two neighbours had the same hole and are closed with it, since
T2's lanes read through both: an object passed to a parameter that converts it, and a function
whose body is one `return` of a literal, read without a walk. The rows are the table of
`crates/steins-infer/src/descent/return_boundary.rs`, run on PHP by `tests/it/return_boundary.rs`.
Such a literal is known, so there the conversion itself is modelled, and its caller gets the
`'5'` PHP makes of `return 5;` under `: array|string` (`tests/it/returned_literal.rs`).
Whether a string a `callable` type is given names a function of the project is not asked: nothing
records that the caller read it, so a warm run would keep the old answer. The price is the caller of
`return 'mine';` under `: callable|bool`, which is told neither the string nor the `true`.

### E4. B5, amended: a returned object is judged at an argument

B5 left a heap summary unread at an argument position. There, an object of **proven** class is now
the `new` it stands for, in the check of a declared parameter only: `takesBool(load())` is judged
by the rows that judge `takesBool(new Query())`. This holds for a call with arguments too. A
method's argument is resolved by the function check's own resolver now; it used to read a
function call there only where the call folded. The position still rebinds nothing.

A receiver that is a call (`makeUser()->missing()`, ADR-0109 §5) is bound as an assignment binds it,
so it reads the same summary under the same rows, with nothing of its own.

A call that passes fewer arguments than its callee requires throws before the body runs, so
nothing it returns reaches a parameter: `takesBool((new K)->mk())` over `mk($q)` is the call's own
finding and no `TypeError`. What this amendment reads refuses such a call, and any call whose walk
made one: the object at an argument, the function call at a method's argument, and the summary of a
walk that binds nothing. A scalar or an assignment that read one before still does
(`crates/steins-infer/src/descent/short_call.rs`).

Only a short call of positional arguments is noted. A callee that raises for another reason before
its `return` still hands its value on, and the finding then names an error PHP does not reach: a
required argument missing beside a named one, a builtin called short, a constructor short inside the
body, a function or method that does not exist, a division by zero, `new` of an abstract class, or a
return type that itself refuses the object (one of an open class under `static`, called through a
subclass). For a scalar out of a call with arguments that is how such calls were always read; for an
object, and for the summary of a call without arguments, it is new with this amendment.

### E5. What changes id

A summary is the value floor above the declared arms (A1), and that now holds for these calls: what
was judged from the declaration is judged from the body. Under `@return array<string, int>` on a
`g()` that returns `['a' => 1]`, `$m = g(); $m[0]` was `offset.undeclared` and is `offset.missing`.
Where the value the body returns is known at `Asserted` only, it displaces arms that were
`Verified`, so a `type.maybe-*` finding becomes the `phpdoc.maybe-*` one. A finding a wrong
docblock made goes away. A one-argument call has always answered so.

One true finding is lost with it. `call.on-non-object` names one type, so where the paths of a body
under `: string|int` return `5` and `'a'`, or under `: ?int` return `null` and `5`, the value that
displaces the declared arms names none, and `$v->m()` is silent as after a one-argument call.
