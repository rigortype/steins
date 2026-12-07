# Narrowing and subtraction: stratified guard facts, arm-wise subtraction, the extracted normalizer

Closes the design half of the roadmap's gap 2 (issue #9) and discharges two
standing commitments at once: ADR-0030 deferred "narrowing details
(co-evolving with the branch analysis ratchet)" and subtraction types as an
inseparable pair, and its no-type-combinator amendment commits that when
they land, the type-side normalizer is **extracted from the honesty
renderer's** dedup/subsumption-collapse/precision-ladder logic — never
built as a fresh TypeCombinator layer. Everything below extends the landed
ADR-0031 machinery (`CondExpr` → `eval_cond` verdicts → `Refine` collection
→ `apply_refinements`) in place; nothing replaces it.

1. **Three carriers, one stratum axis — the narrowing fact language.** What
   a guard may bind decomposes by *what kind of knowledge* it is, and each
   carrier already has (or gains) exactly one home:

   - **Value facts** — the four-layer domain (ADR-0035), env-carried
     `Known.fact`, as today. Guards refine them (`Exact`, `NotNull`,
     `Exclude`, `IntRange`, `Truthy` — landed) and this ADR adds the
     subtraction semantics of point 2.
   - **Contract facts** (NEW) — a variable's *declared* type as a lowered,
     syntactic **arm list** (`ContractTy` members), seeded from the
     declaration's envelopes at scope entry and narrowed by guards
     **arm-wise**. This is ADR-0030's sentence made operational: "types
     stay syntactic lists judged arm-wise through the single acceptance
     relation" — subtraction over a declared `User|Guest` is arm deletion,
     not a new union algebra. The four-layer domain stays object-free and
     union-of-bases-free (ADR-0035/0038/0043 §4); the arm list is where
     `int|string` and `A|B` live.
   - **Class facts** (NEW) — guard-derived is-a bounds on an object-holding
     variable: `Member { yes: [Fqn], no: [Fqn] }` ("is-a every class in
     `yes`, provably-not-is-a every class in `no`"), env-carried beside the
     heap's exact class. The heap's `class` stays exactness (allocation-
     proven, ADR-0036); `Member` is deliberately weaker — the fact kind
     ADR-0043 refused to fake with exact-class. Membership is extensional
     (the runtime class of a value is a property of the value), so it
     passes the ADR-0038 bar; what stays banned is provenance, not
     negation or membership.

   Every bound fact carries a **stratum**: `Verified` (a runtime-executed
   test on the live branch, or a native declaration) or `Asserted`
   (docblock claims — ADR-0037's third tier). The stratum is the trust
   design of point 5. Rejected: a single merged carrier ("everything is a
   type") — that is precisely PHPStan's accessory/intersection shape whose
   costs ADR-0035 already declined.

2. **Subtraction over the four layers — layer by layer, committed.** A
   guard's negative information (`!== v`, `!is_int`, `!== null`,
   `notinstanceof`) subtracts a set from a fact. The rule per layer, with
   its soundness argument:

   - **Singleton**: never subtracted — a subtrahend covering the singleton
     makes the *verdict* decide (`eval_cond` → No → the branch is dead and
     pruned). Facts never signal death; the verdict owns death. This
     division of labor is the existing documented choice, restated as law.
   - **OneOf**: exact member removal (landed `exclude_member`), result
     re-canonicalized through `Fact::from_vals` (one survivor collapses to
     Singleton). Subtraction on this layer is lossless by construction.
   - **Refined**: the complement is absorbed **only where the predicate
     vocabulary can spell it**: `null` → the nullable bit; `!== ''` →
     `NON_EMPTY`; falsy-exclusion → `NON_FALSY`; ordering guards →
     interval intersection (all landed); NEW: `!== k` where `k` is an
     endpoint of the current `IntRange` shrinks the interval by one
     (exact); an *interior* point subtraction is a no-op — a sound
     over-approximation, documented. Rationale: intervals minus interior
     points are not intervals, and the canonical-by-construction property
     of ADR-0035 (bitsets and intervals, no normalization pass) is worth
     more than the dead precision.
   - **General**: has **no point-complement representation, and gets
     none**. Base-level subtraction happens one carrier up: `!is_int($x)`
     on a declared `int|string` deletes the `int` *arm* of the contract
     fact (an arm dies when the subtrahend subsumes it with Certainty
     Yes; Maybe keeps it — the silence side). The single **partial**
     deletion on the arm carrier is the `Refined` clause's endpoint rule
     one carrier up: an `int<lo, hi>` arm minus one of its own endpoints
     shrinks by one (a two-point interval collapses to the surviving
     literal; the point interval dies), and an interior point leaves the
     arm whole — an interval minus an interior point is not an interval,
     and the gap has no arm spelling. Null subtracts via the nullable
     bit as everywhere. Rejected: a bounded excluded-value set on
     the abstract layers (`General{base, not: [Val]}`) — for a proof-layer
     tool its yield is a definite-No only when the exclusion removes the
     *last* admissible value of a literal contract, a shape the finite
     layers already cover; revisit precondition: a triaged corpus or
     conformance case whose finding needs an interior-point complement.
   - **Class arms** (contract-fact arms of `Instance` members, and the
     `Member` fact's sets): the polarity asymmetry is the is-a discipline
     (ADR-0043 §3) applied to subtraction. On the **negative** branch
     (`!($v instanceof T)`): arm `M` dies iff `is_a(M, T) = Yes` — is-a is
     inherited, so *every* possible value of arm `M` (any descendant) is a
     `T`, and none survives the negation. Clean, closure-free. On the
     **positive** branch (`$v instanceof T`): arm `M` dies only when `M`
     is `final` (or an enum) **and** `is_a(M, T) = No` — an open class
     could have a descendant that also implements `T`, so non-final arms
     survive Yes-side subtraction. `Unknown` is-a keeps the arm in both
     polarities (FP-safe). The surviving positive branch additionally
     binds `Member{yes: [T]}` at the Verified stratum — the runtime
     executed the test.
   - **Emptied carrier**: an arm list or finite fact that subtraction
     would empty **drops to no-fact** (the landed fallback) — never a
     death signal, per the Singleton rule above.

3. **What class facts feed — membership is still not exactness.**
   Enumerated consumers, nothing more in v1: (a) contract-arm filtering
   (point 2); (b) `eval_instanceof` implication — a later `instanceof T2`
   on a variable holding `Member{yes:[T1]}` answers Yes when
   `is_a(T1, T2) = Yes`, and No when some `T1' ∈ no` satisfies
   `is_a(T2, T1') = Yes` — a `T2` instance would be a `T1'`, which the
   guard excluded (guard-implication precision);
   (c) `catch`-arm matching (same oracle, already migrated by ADR-0043);
   (d) the **declared-receiver lane**: a narrowed arm list feeds
   `phpdoc.undefined-method` (ADR-0049 §8) — contract-layer, descendant-
   closure-laddered there, not here. Explicitly NOT fed: `call.on-null`
   receiver proofs, arity (unsound on declared receivers — ADR-0049 §6),
   `call.undefined-method` (requires exactness, ADR-0049 §4a), and
   binding descent (which impl runs is unknown under mere membership
   unless the membership class is final — deferred one line: a final
   `Member` class is exactness-equivalent and may later unlock descent).
   The heap learns nothing from instanceof on an allocation-bound
   variable: its exact class already answers the oracle.

4. **The extraction — what moves, where to, and the API.** The embryonic
   normalizer is `render_value_domain`/`render_string_group` in
   `crates/steins-edit/src/common.rs`. It currently interleaves two
   concerns; the cut is between them:

   - **Moves out** (to a new `steins_contract::normalize` module —
     steins-contract already owns `ContractTy` and the `admits_*`
     acceptance relation, and both steins-edit and steins-infer already
     depend on it): (i) value-set canonicalization — sort, dedup, the
     computed collapse of literal groups into their predicate class
     (numeric literals → numeric-string, the bool pair → bool, null-fold);
     (ii) the **precision ladder** as data — literal → literal-union →
     `NUMERIC` → `NON_FALSY` → `NON_EMPTY` → base, each step judged by
     the predicate summary, never guessed; (iii) **pairwise subsumption**:
     `subsumes(a, b) -> Certainty` over arms via the single acceptance
     relation, and `dedup_arms(&mut Vec<ContractTy>)` removing Yes-subsumed
     arms with stable surviving order. The narrowing engine's arm deletion
     (point 2) and the renderer's collapse become the same three calls.
   - **Stays in steins-edit** (rendering policy, not semantics): docblock
     literal-safety (`*/`, raw newlines), the CAP-bounded literal-union
     *spelling* decision, quoting/escaping, member spelling order. The
     extraction slice must reproduce today's rendered output
     **byte-identically** (the existing honesty tests are the oracle) and
     leave the fp-gate unmoved.
   - **API surface**, complete: `subsumes(&ContractTy, &ContractTy) ->
     Certainty`; `arm_eq(a, b) -> bool` (mutual subsumption Yes/Yes);
     `dedup_arms(&mut Vec<ContractTy>)`; `summarize_vals(&[Val]) ->
     Option<Vec<ContractTy>>` (the value-set → normal-form half);
     `subtract(&mut Vec<ContractTy>, &Subtrahend)` with `Subtrahend ∈
     { Null, Value(Val), Base(Base), Class { fqn, polarity } }`, judged
     trinary arm-wise per point 2. Nothing else — no `union(A,B)`, no
     generic `remove(T,S)`: joins stay the value domain's job (ADR-0030).

   **Divergence registry amendment (ADR-0030, entry 5 — registered now, as
   the amendment requires):** *semantic type equality in Steins is defined
   only as mutual subsumption (Yes/Yes) over extensional arms.
   Provenance-flavored types (`literal-string` and kin, ADR-0038) are
   undecidable for equality by construction and are barred from the
   normalizer's arm vocabulary — the `ContractTy` arm type carries no
   provenance slot, so the bar is enforced by the type system, not by
   review.* Upstream note: this is the recorded reason Steins has no
   `Type::equals` beside a separate `isSuperTypeOf`.

5. **Guard sources and trust — the stratum discipline.** Three sources,
   two strata, one consumption rule:

   - **Native conditions** (`===`, `!==`, ordering, truthiness, `is_int`
     family via the foldable catalog, `instanceof`): **Verified** — the
     branch executes only if the runtime test passed; the refinement is a
     fact about the live path, fit for the proof layer. Unchanged.
   - **Assert tags** (`@phpstan-assert`, `-if-true`, `-if-false`, negated
     forms — parsed since ADR-0029, `Always` consumed in statement
     position today): **Asserted**, always. A docblock is a claim
     (ADR-0037); a lying `@phpstan-assert-if-true` must not be able to
     forge a proof. Consumption: `-if-true` specs apply on the guard's
     true branch, `-if-false` on the false branch, `Always` on both plus
     statement position (as landed); negated types route through point 2's
     subtraction.
   - **`assert($expr)`**: **Asserted by default** *(amended 2026-07-25 —
     owner ruling: assert() reads as a throw-guard, Verified
     unconditionally, and the `[runtime] zend-assertions` pseudo-constant
     is abolished; see the second amendment below — this bullet is kept
     for the record of the original reasoning)* — verified PHP
     semantics: under `zend.assertions=-1` (production default) the
     expression is *never evaluated*, so the fall-through carries no
     runtime guarantee; trusting it would forge proofs in exactly the
     deployment where the guarded break ships. A `[runtime]
     zend-assertions = "enabled"` pseudo-constant in steins.toml (the
     ADR-0037 §2 PDO precedent; sidecar `env()` can confirm the ini)
     promotes assert()-derived narrowing to Verified — declare the boot
     truth, don't guess it. The lowering models the assert argument as a
     `CondExpr` and applies `then_refinements` to the fall-through env
     (a failed enabled assertion throws).
   - **The consumption rule (binding): a finding's premise stratum is the
     minimum stratum of every fact it consumed; proof-layer ids require
     all-Verified premises; `phpdoc.*` contract-layer ids accept Asserted
     premises** (their claim is conditional on the contract by
     definition — ADR-0050's taxonomy). Asserted facts therefore buy:
     silence (narrowing away a would-be report is always safe), and
     contract-layer findings (`phpdoc.undefined-method` on an
     assert-narrowed union is coherent: same stratum end to end). They
     never premise `type.*`/`call.*`/`offset.*`. This **tightens the
     landed code**: today `apply_assert_to_var` binds an Always-asserted
     fact that is indistinguishable from a proven one downstream (the
     `"asserted"` provenance string is prose, not consulted) — the
     stratum bit becomes a checked attribute of `Known`, and the
     replace-if-weaker rule gains its missing half: an Asserted fact
     never overwrites a Verified one of any layer.
   - Rejected: PHPStan's posture (assert() and assert tags trusted as
     certain) — `treatPhpDocTypesAsCertain` by another door, refused for
     the same reason as in ADR-0037/0050.

6. **Short-circuit refinement — env threading inside `eval_cond`.** Today
   every operand of `&&`/`||` evaluates in the same pre-branch env
   (documented stage-2 deferral). Committed: `And(a, b)` evaluates `b`
   under `entry + then_refinements(a)`; `Or(a, b)` evaluates `b` under
   `entry + else_refinements(a)` (De Morgan: `b` runs only when `a` was
   falsy). The composed verdict stays the trinary `and`/`or`; only the
   operand-evaluation env threads left to right. Refinement *collection*
   (`collect_refine`) is already polarity-correct and needs no change.

   **Guard calls are retained**, not opaqued: `CondExpr` gains a
   `Call(CallExpr)` guard form (today a call in a condition lowers to
   `Opaque { reads }`). Three payoffs, one obligation: (i) receiver checks
   run *inside* the threaded env — the `$x !== null && $x->foo()` shape
   stops seeing a possibly-null receiver (the named regression test of
   issue #9), and the direct env-free pass stands down on spans covered
   here exactly as `mark_dead` already models; (ii) the callee's
   `-if-true`/`-if-false` assert envelopes finally have a consumption
   point, on the matching polarity (the conformance-recorded
   `isNonEmpty($s)` shape); (iii) foldable predicate calls (`is_int` …)
   evaluate to verdicts where the catalog licenses it. The obligation: the
   call's effect semantics survive — by-ref argument invalidation and
   escaped-object sweeps apply at the call's position in the left-to-right
   evaluation order, exactly as the old `cond_invalidations` conservatism
   did, now sequenced instead of blanket.

   **Ternary and `??`**: a ternary's arms evaluate under the guard's
   then/else refinements respectively (the arm-selection verdict logic is
   landed; the arm *envs* join the refinements once guard calls are
   retained). `$a ?? $b` yields `clear_null(fact($a)) join fact($b)`; in
   guard position it refines like `$a !== null ? $a : $b` lowered by the
   same rule. No new machinery beyond the threading.

7. **Property chains and static properties — heap-resolved, explicitly
   scoped.** `CondOperand` gains `Prop { var, prop }`, **depth exactly
   one** (`$x->p`, `$this->p` — the acceptance criterion demands a stated
   scope, and this is it). Resolution rides the allocation-keyed heap
   (ADR-0036): the refinement reads and writes
   `heap[refs[var]].props[prop]`, so alias visibility is correct by
   construction and every existing invalidation stays load-bearing —
   escape sweeps, `$this` pre-escape, readonly immunity. A chain beyond
   depth one has no home today (a prop's `Fact` cannot hold an `ObjRef`);
   deferred-with-design, one line: property values holding allocation ids
   is the object-graph extension ADR-0036 already queued beside
   objects-in-arrays, and narrowing adopts it unchanged when it lands.

   **Static properties** (`self::$p` / `Foo::$p`) are global mutable
   state (their exclusion from ADR-0036 stage 1 was deliberate). Committed
   v1: a scope-local channel keyed `(class FQN, prop)`, populated only by
   guards, **invalidated by every call — resolved or not — and every
   loop/try boundary**, never seeded into any entry state. This closes
   exactly the guard-then-immediate-use shape and nothing more; the
   posture is printed in the fact's provenance so `annotate` shows why it
   died. Rejected: full deferral (the issue's criterion asks for a stated
   scope, and this fits in a page); rejected: treating resolved calls as
   non-invalidating (any callee path may write a static — enumerating
   static-write sets is a later precision axis, not v1).

8. **Loops beyond write-sets — structuring, not fixpoints.** Loops are
   still `Opaque` constructs (write-set ∪ read-set forgotten; `try` is
   the other remaining opaque family and is the throw-damming lane's
   concern, not this ADR's). Committed:
   `While`/`DoWhile`/`For`/`Foreach` become recursive trace constructs
   (the ADR-0031 ratchet, one family), walked **once**, with the
   write-set havoc moved from "forget at the construct" to "forget at
   body entry":

   - Body entry env = scope env minus the body's write-set (computed at
     lowering, including by-ref and invalidation channels), plus the
     guard's `then_refinements` **restricted to unwritten variables**.
     Soundness: any iteration's body sees facts only for variables no
     iteration can write, plus facts established earlier in the same
     straight-line body — both iteration-invariant, so one walk checks
     all iterations. No back edge is ever walked; termination is
     syntactic, not a fixpoint argument.
   - Exit env = join of the normal exit (entry-minus-writes plus
     `else_refinements(cond)` on unwritten variables) and every `break`
     env (without the negated-guard refinements — a break exits with the
     guard still true). `continue` ends its iteration walk and
     contributes nothing further. `while (true)` with no break
     contributes no fall-through — the successor is unreachable
     (the ADR-0031 early-exit discipline extended to loops).
   - `do…while` uses the same havoc discipline (the body must be safe for
     iterations ≥ 2); the tempting first-iteration precision (walking
     iteration 1 under the full entry env) is rejected v1 — two walks of
     one body double the check surface for a shape the corpus has not
     asked for.
   - `foreach` puts the key/value variables in the write-set by
     construction; element facts from a `list<T>`/`array<K,V>` contract
     arrive through the contract-fact lane (Asserted) for free once
     seeding lands — no special case.
   - **Invariant discovery is deferred-with-design**: facts on *written*
     variables (`$i` staying in an interval) need a bounded re-walk to a
     fixpoint, which terminates structurally over the finite-height
     domain (ADR-0035's computed layer descent is the widening).
     Precondition: a measured corpus demand; the local-CFG escape hatch
     of ADR-0031 remains the fallback if recursion ever fails a loop
     shape. Nothing in the one-walk design blocks either.

9. **Entry state and replayability — the ADR-0048 compliance argument,
   explicit.** §2 (scope-walk replayability): every narrowing carrier is
   created at scope entry from the declaration's envelopes and dies at
   scope exit; guards mutate walk-local clones (`benv`/`bclasses`, as
   landed); every oracle consulted mid-walk is a query answer — the is-a
   hierarchy, the callee's parsed docblock envelopes (assert tags), the
   foldable catalog, the `[runtime]` pseudo-constants. Re-running one
   scope's walk later reproduces identical facts from (CST, entry state,
   query answers, fold memo) — no mid-walk cross-scope coupling is
   introduced anywhere above. §3 (canonical entry state): the **contract-
   fact seeding is this ADR's entry-state contribution, defined at
   landing, not retrofitted** — per declaration: native member list
   (Verified) refined by the declared phpdoc envelope (Asserted), the
   ADR-0037 trust order verbatim; observed-caller evidence joins only
   under the exhaustive-enumeration rule ADR-0048 §3 already states. The
   other narrowing kinds contribute *nothing* to entry states (guard
   facts, short-circuit threading, static-prop channels, and loop havoc
   are scope-local by construction) — a deliberately boring answer, which
   is the point. §4 (no global ordering): arm lists are declaration-
   ordered (a CST property), normalization is order-stable, joins
   commute; no whole-project iteration order enters any fact.

10. **Conformance targets and their joint dependencies.** Of the current
    13 automated fails, exactly two are narrowing-owned, and **each needs
    ADR-0049 machinery too — neither ADR closes them alone**:

    - `assertions_instanceof_narrowing`: the else-branch of
      `$value instanceof User` over a declared `User|Guest` leaves
      `{Guest}` by point 2's negative-branch arm deletion (User is-a User
      = Yes); the finding at the `$value->name()` site is
      `phpdoc.undefined-method` — ADR-0049 §8/S6 supplies the id and its
      descendant-closure ladder (both classes final here, trivially
      closed). Sequencing is free: whichever lands second closes the
      case.
    - `assertions_assert_non_empty_list`: the expected finding is the
      `=== []` branch's `$values[0]` — `offset.missing` on the
      `Singleton([])` the landed `Exact` refinement already binds
      (ADR-0049 §7/S3 supplies the id). This ADR's contribution is the
      *other* function: `assert($values !== [])` must narrow at the
      Asserted stratum and stay silent on the fall-through read —
      which the stratum rule gives by construction.
    - Guard on regressions: `regressions_string_narrowing_assert_if_true`
      passes today (the bare `@assert-if-true` is not a recognized tag —
      ADR-0029 prefix rule — and Maybe is silent); consuming *prefixed*
      tags adds only silence, so it must keep passing — a pinned
      regression fixture in the assert slice.
    - No other current fail is narrowing-owned (callables/generics belong
      to issues #1–4 and the in-flight ADR-0051; the rest are registered
      silences or other queues). If ADR-0051's template work makes assert
      tags carry template types (`@phpstan-assert-if-true T $x`), those
      arms lower unrepresentable and are skipped silent — no dependency
      taken in either direction.

11. **Slices for issue #9** — each Opus-sized (one construct family, one
    crate region), each gate-verified (workspace tests, clippy zero,
    fp-gate with verbatim 5-sample triage on any tripwire movement,
    conformance rerun; corpus triage discipline wherever checker behavior
    can move):

    - **N1 — the extraction, zero behavior**: `steins_contract::normalize`
      (subsumes / arm_eq / dedup_arms / summarize_vals / subtract);
      renderer rewired to it with byte-identical output asserted against
      the existing honesty tests; ADR-0030 registry entry 5 recorded.
      Gate must be byte-identical.
    - **N2 — stratum + the assert family**: the checked stratum bit on
      `Known` (Asserted never overwrites Verified; premise-stratum rule
      wired into emitters); statement `assert($expr)` narrowing;
      `[runtime] zend-assertions`; guard-position `-if-true`/`-if-false`
      via the `CondExpr::Call` form; one integration test per tag per
      polarity plus the regression fixture of point 10.
    - **N3 — short-circuit threading**: env-threaded `And`/`Or`, retained
      guard calls with sequenced invalidation, ternary/`??`; the
      `$x !== null && $x->foo()` regression shape pinned. The FP-risk
      hotspot of the wave — measurement-mode corpus run before the slice
      merges.
    - **N4 — class facts and instanceof subtraction**: contract-fact
      seeding (the entry-state contribution), both-polarity arm deletion,
      `Member` bounds and their enumerated consumers; joint-closes
      `assertions_instanceof_narrowing` with ADR-0049 S6.
    - **N5 — property chains (depth 1) and static props**: the `Prop`
      operand over the heap; the every-call-invalidated static channel.
    - **N6 — structured loops**: the four constructs, entry-havoc walk,
      break/continue exit joins, unreachable-after-`while(true)`.

    N1 must land first (N4 consumes its API); *amended 2026-07-24: N2
    lands second — it is a hard prerequisite of every ADR-0049 absence
    slice (S2–S6), not order-free; see the amendment below*; N3–N6 are
    order-free after N2, N3 before N4 preferred (guard calls give
    instanceof guards their call-bearing neighbors). Every slice states
    its ADR-0048 §2 argument
    and §3 contribution in the PR description, per issue #9's acceptance
    criteria.

12. **Refusals** (each one line, each anchored):
    - **A TypeCombinator/TypeUtils layer** — the normalizer is extracted
      from the rendering boundary, never built up front (ADR-0030
      amendment, discharged by N1).
    - **Point-complements on the abstract layers** — near-zero proof
      yield (point 2); revisit only with a triaged case in hand.
    - **Trusting assert()/assert tags as certain** — forged proofs in
      production-disabled deployments; the stratum rule is the whole
      answer (point 5).
    - **Exactness from instanceof** — membership is not exactness;
      ADR-0043's note survives this ADR unchanged (point 3).
    - **A CFG migration for loops** — the recursive-construct ratchet
      covers the demand; ADR-0031's local-CFG escape hatch remains the
      recorded fallback.
    - **Loop fixpoints in v1** — havoc is sound and one-pass; invariant
      discovery is demand-gated with its termination argument already on
      file (point 8).
    - **Negative facts as a provenance-style label channel** — negation
      is extensional and lives in the carriers; ADR-0038's label registry
      stays reserved for provenance, not complements.

## Amendment (2026-07-24): the derivation clause, and N2's place in the order

Source: the pre-implementation soundness audit
(`docs/notes/20260724-adr0049-0052-soundness-audit.md`, G8). Both
points are normative.

1. **Point 5 gains its missing half — the derivation clause.** The
   consumption rule as written is an *emission-time* check: it inspects
   the facts a finding consumed, not the facts those facts were made
   from — necessary but **not sufficient**. Binding now: **a derived
   fact's stratum is the minimum stratum over every fact consumed in
   its derivation**, propagated through every fact constructor — fold
   results over an Asserted operand, composed arrays (an array literal
   containing an Asserted element), heap property writes from an
   Asserted value, and branch **joins** (a Verified arm joined with an
   Asserted arm yields Asserted) — so Asserted can never launder into
   Verified across one derivation step. Counterexample closed (the
   audit's G8 snippet): a lying `@phpstan-assert-if-true int $x`
   narrows `$x` at the Asserted stratum; `$pair = [$x, 99];` composes
   a Singleton array that would otherwise forget its element's
   stratum; `takes_string($pair[0])` then premises a proof-layer
   definite-No — an offset proof plus acceptance definite-No — on an
   Asserted-derived value. Fixtures pinned with N2: that snippet stays
   silent, plus the join fixture (Verified ⊔ Asserted ⇒ Asserted).

2. **Point 11 reordered — N2 is a hard prerequisite of every ADR-0049
   absence slice (S2–S6).** The leakage is live, not prospective:
   `apply_assert_to_var` binds an assert-tag fact whose `"asserted"`
   provenance is prose, and the landed proof-layer definite-No
   emitters consume it indistinguishably — a lying assert tag can
   already premise a `type.*` finding. N2 therefore stops being
   order-free: it lands immediately after N1 and **before any absence
   id fires** — every S-slice consumes env facts, and shipping any
   absence id against the un-stratified `Known` re-opens the hole
   point 5 exists to close. ADR-0049 §10's stage list inherits the
   prerequisite by reference (its amendment's sequencing point states
   the same order from the other side).

## Amendment (2026-07-25): assert() reads as a throw-guard

Source: owner ruling (2026-07-25), verbatim intent: **`assert()` is
treated as always equivalent to `if (!cond) throw` — Verified,
unconditionally. Steins does not consult `zend.assertions`** ("考慮
しません" — the setting is not read at all, not merely defaulted). The
operator who runs production with assertions compiled out or disabled
accepts that risk at the runtime level; static analysis reads
`assert($expr)` at face value as a type assertion, exactly as it reads
an unconditional throw-guard.

This **reverses point 5's assert() bullet**:

1. **`assert($expr)` narrows the fall-through env at the `Verified`
   stratum, always.** The lowering is unchanged (the argument is a
   `CondExpr`; `then_refinements` apply on the fall-through); only the
   stratum assignment moves. Assert-derived facts now premise
   proof-layer findings under the ordinary all-Verified consumption
   rule — the derivation clause (first amendment) applies to them
   unchanged, as it does to any Verified input.
2. **The `[runtime] zend-assertions` pseudo-constant is ABOLISHED.**
   Not demoted to an optional override — the key is removed from the
   `[runtime]` vocabulary; a config carrying it is an unknown-key
   config error like any other. The pseudo-constant *pattern*
   (ADR-0037 §2 — declare the boot truth, don't guess it) is untouched
   and remains the shape for `warning-handler`, `sapi`,
   `pdo-stringify-fetches`, and future boot truths; what the ruling
   decides is that assert() semantics are not a boot truth Steins
   models, but part of the source language's assertion vocabulary.
3. **The honest epistemic note, on the record**: for assert-derived
   facts the proof layer's claim is "proven under the assert-enabled
   reading". Under `zend.assertions=-1` the expression is never
   evaluated and the fall-through carries no runtime guarantee — the
   original bullet's observation stays true as a matter of PHP
   semantics. The ruling assigns that residual risk to the operator
   (the same party who chose to disable the runtime check), not to the
   analysis. ADR-0002's zero-FP identity is read accordingly: a
   finding premised on an assert-derived fact is not a false positive
   when the assertion would have caught the value; it is the runtime
   check the operator turned off, reported statically.
4. **Boundary: the ruling covers the `assert()` CONSTRUCT only.** The
   `@phpstan-assert` / `-if-true` / `-if-false` tag family stays
   **Asserted** — a docblock is a claim (ADR-0037), and a lying tag
   must still be unable to forge a proof. The Verified path for
   annotation-free assertion helpers is descent-proven postcondition
   extraction (ADR-0058), not tag trust.

**Status: implemented (slice I0).** The `StmtKind::Assert` narrowing now
binds `Verified` unconditionally; the `Cx::zend_assertions` flag, the
`[runtime] zend-assertions` config key, and their plumbing are deleted
(a `steins.toml` still carrying the key hits the `deny_unknown_fields`
exit-2 path — the intended hard-config-error outcome); the assert
fixtures are re-pinned at Verified. The `@phpstan-assert` tag family is
unchanged (Asserted). The type specification now describes the
Verified-always behavior.

## Amendment (2026-08-01): a dispatch rung may read the contract lane where the value lane holds only the envelope

Landed with the string-predicate transfer slice (issue #77) as a flagged
deviation; recorded here for ratification. Point 1 splits the carriers —
scalar declarations live in the **contract arm lane**, the value lane
holds proven values and guard refinements — and point 9 seeds entry
states accordingly: a native `string $s` contributes `Fact::General` to
the value lane, and the `@param non-empty-string` refinement exists only
as an `Asserted` arm beside it. The argument-dependent return rung
(ADR-0061) dispatched on the value lane alone, so a transfer rule that
asks "what do we know about the subject string?" was blind to the
declared refinement even though the checker carried it.

The amendment: **at a dispatch site, where the value-lane fact is only
the envelope (`Fact::General`), the rung may read the variable's
declared contract arm lane instead** — lowered to ONE fact
(`steins_contract::to_fact` over every arm; any arm that does not lower,
or a multi-fact list, declines), carrying the **weakest stratum any arm
holds**. A refinement the docblock merely claims therefore enters the
transfer `Asserted` and can never premise a proof-layer finding; a
value-lane fact stronger than the envelope still wins outright.

What this does **not** open, on purpose:

- **No second seeding.** Entry states are untouched; the read is
  dispatch-site-local and read-only, so point 9's replayability argument
  carries over verbatim (the arm lane consulted is walk-local state).
- **The carriers stay split.** The value lane gains no union-of-bases
  layer and no scalar-refinement copy of the arm lane; the read
  *projects* the arm lane at one consumption point. The union-fold seam
  (ADR-0028's 2026-08-01 amendment) deliberately declined the same
  projection for scalar `@param` unions — a projection is justified
  per-consumer, not granted globally.
- **The stratum rule is load-bearing, not decorative:** the projected
  fact's grade is what keeps a lying docblock unable to forge a proof
  through a transfer rule's output (point 5, ADR-0037).

## Note (2026-08-01): the `Value` subtrahend is wired to the arm lane

Completion of point 2, not new design. `Subtrahend::Value(Val)` has been
part of the point-2 API since the normalizer slice, and
`normalize::subtrahend_covers` has judged it arm-wise and soundly since
then; what was missing was the **wire** from the walk. Guard subtraction
on the contract arm lane reached it only for `instanceof`
(`Subtrahend::Class`) and `!== null` (`Subtrahend::Null`), so an
identity guard over a scalar arm list — `if (strpos($h, $n) !== false)`,
the single most recognizable PHPStan narrowing there is — left the
declared arm list wholly untouched.

`Refine::Exclude` now subtracts `Subtrahend::Value(v)` from the
variable's lane on the branch that establishes it. The judgment is the
one point 2 already states: **an arm dies iff the subtrahend covers it
with `Yes`; `Maybe` keeps it.** Nothing about the relation moved. What
made this worth doing now is the ADR-0069 / issue #79 declared-return
floor and the #81 line: 1,708 mined functionMap rows now enter the arm
lane, hundreds of them `T|false`, and every one of them was previously
un-narrowable at exactly the guard PHP code writes.

The rule's two sides are one rule, and both are pinned: `!== false`
deletes a `false` arm, and ~~does **not** delete a general `bool` arm —
`bool` has an interior point (`true`) the guard says nothing about, so
the coverage is `Maybe`. The interior-point discipline of point 2's
`Refined` clause is the same discipline here, one carrier up.~~
**Superseded 2026-08-19 (issue #443) — see the note below.** The claim
of an interior point was the bug: `bool` is a *two*-point domain, and
`true` is the domain's other endpoint, not a gap between two others. The
interior-point discipline this paragraph borrowed from the `Refined`
clause governs an *interval*, where a middle point really does have no
arm spelling; `bool` has no middle at all, so nothing here should have
answered `Maybe`, and the note below answers `Narrows` instead.

Deliberately **not** landed:

- **`Refine::Truthy` reaches nothing.** `if ($pos)` over `int|false`
  excludes `0` as well as `false`, so it is not a value subtraction at
  all. Wiring it as one would silently narrow to `int` on a branch where
  the value cannot be `0` — PHPStan's classic `strpos` footgun, mirrored.
  It needs its own designed subtrahend and its own measured slice.
- **No keep-only narrowing on the positive branch.** `if ($x === false)`
  does not intersect the arm lane down to `{false}`; the value lane's
  `Refine::Exact` already owns that branch, and the arm lane is a
  subtraction carrier by construction — every mutation on it removes
  arms it can prove dead.

Fixtures: `crates/steins-infer/tests/it/false_arm_strip.rs` (the mechanism,
both directions, all four identity spellings, the two refusals);
`crates/steins-infer/tests/it/declared_return_floor.rs` (the floor-row /
hand-written-row parity pins, re-pinned by this change).

## Note (2026-08-02): adjacent int arms absorb, and an int range spells as PHPStan spells it

Two rulings from issue #90, on either side of the point-4 cut, which is
why they are recorded together.

**Semantics.** `positive-int|0` and `int<0, max>` are one denotation
spelled two ways, and the point-4 dedup could not see it: neither arm
subsumes the other, so both survive. `dedup_arms` therefore gains an
**interval absorption** — a literal adjacent to an interval extends it,
and two touching or overlapping intervals become their hull. This is a
*computed collapse* in exactly the sense point 4 already grants the
normalizer for literal groups (numeric literals → `numeric-string`, the
bool pair → `bool`), not a widening: the merge is refused wherever the
union is not itself an interval, so a gap is never bridged, and it never
narrows because both inputs stay inside the result.

The interior-point discipline holds here as it does for the `Value`
subtrahend: `5` beside `int<1, max>` is not an absorption case at all —
subsumption has already deleted it — and the merge refuses it besides.

The absorption's one known cost — an endpoint swallowed into the
interval could no longer be subtracted, so `!== 0` over the absorbed
`int<0, max>` narrowed nothing where `positive-int|0` would have lost
its `0` arm — is discharged by the follow-up slice: `subtract` gains
the absorption's mirror, the point-2 endpoint rule on the arm carrier
(`subtract_arm`, the per-arm judgment stratified carriers map with).
An `int<lo, hi>` arm minus one of its own endpoints shrinks by one, a
two-point interval collapses to the surviving literal, the point
interval dies, and an interior point keeps the arm whole. Merge and
clip are one refusal read in both directions: arms combine only where
the union IS a single arm, and an arm partially deletes only where the
remainder IS a single arm.

This adds one name to the point-4 API, `merge_int_arms(a, b) ->
Option<ContractTy>`, which is the pairwise primitive the fixpoint runs
and the only way a stratified carrier can reuse the rule without
reimplementing it. The arm lane in steins-infer does exactly that: it
keeps its own stratified dedup (arms carry strata, arm lists do not), and
a merged arm takes the **min** stratum of the pair, for the derivation
clause's reason — it is only as strongly held as the weaker of the two
claims it replaces.

**Spelling.** Separately, and on the renderer's side of the cut where
point 4 puts it: an int range now spells as `int<lo, hi>` with `min`/`max`
for the domain ends, never as `positive-int` / `non-negative-int` /
`negative-int`. Those three remain phpdoc **input** sugar that
`lower_identifier` accepts; they are not output, because PHPStan folds
each into an integer range and describes every range as the interval — no
nsrt fixture asserts a keyword form anywhere. Spelling the sugar back out
was the dump disagreeing with PHPStan about a set the two agreed on.
`describe_fact`'s diagnostic prose is unaffected: a finding message is not
the dump surface.

Because the collapse is semantic rather than rendered, the mined
functionMap canon is undisturbed by it — `floor_row` lowers and flattens
without deduping, and its round-trip check compares that pre-dedup arm
multiset — so the canon still states `int<1, max>|0` and the consumer
absorbs it when the row enters the lane. Had the collapse been renderer
policy instead, every such row would have re-lowered to one arm against a
countersigned two and silently fallen back to functionMap's own string.

Fixtures: `crates/steins-contract/src/normalize.rs` (the rule, its
fixpoint, the gap and interior-point refusals, the boundary
denotation-preservation and the `min`/`max` overflow guards — and, for
the clip, both endpoints, the literal collapse, the point-interval
death, and the i64 domain ends); `crates/steins-infer/tests/`
`false_arm_strip.rs` (`strpos` reads `int<0, max>|false`,
`int<0, max>` under the `!== false` guard, `int<1, max>|false` under
`!== 0`, and the interior-point refusal under `!== 5`).

## Note (2026-08-09): §6's stand-down clause, implemented (issue #266 slice 1) — ratified 2026-08-09

Completion of point 6, not new design. The clause was written into §6 with
the guard-call retention — "the direct env-free pass stands down on spans
covered here exactly as `mark_dead` already models" — and N3 landed the
verdict half (env-threaded `&&`/`||`, threaded ternary arm envs) without
it. The residue was a live false-positive class, because the two passes
disagreed about what runs: the walk knew `$x === 2 && f("bad")` never
evaluates its right operand, and the env-free direct pass reported inside
it anyway. Four shapes, all measured firing before this note:

* `a && b` with `a` decided **No** — `b` is unevaluated;
* `a || b` with `a` decided **Yes** — `b` is unevaluated (De Morgan mirror);
* `$c ? A : B` with `$c` decided — the untaken arm is unevaluated;
* `$a ?? $b` with `$a` proven set-and-non-null — `$b` is unevaluated.

Each is recorded through the same `dead` channel a decided `if` already
uses, and therefore inherits its whole discipline unchanged: only a
**decided** verdict records anything, and only the plain per-scope walk's
regions escape (a binding descent's regions are dead for that caller's
bindings alone, and are discarded as they always were).

Two boundaries are load-bearing:

* **Reachability stays proof-only.** A `??` left operand whose presence is
  only `Asserted` does **not** stand the direct pass down. Marking a span
  dead is a reachability claim, and §5's rule that a docblock claim buys
  silence applies to *narrowing*, never to declaring live code unreachable
  — the same line `eval_cond` already draws at `Isset`. Pinned as a
  fixture.
* **Spans, not calls.** A condition operand is a lowered `CondExpr` with no
  span of its own, so the record is per **call span** there; the ternary
  and `??` arms carry real CST extents (`ArgValue::Ternary`'s
  `then_span`/`else_span`, `ArgValue::Coalesce`'s third field — outside the
  `Hash` impl, since position is not denotation). A non-call site inside an
  unevaluated operand (a class reference, a constant fetch) filters on its
  own offset and is **not** covered; recorded as a known residue.

Direction of movement: **finding-removing only**. Nothing here mints a
verdict, a fact, or an id; php-typing-conformance is unmoved (206/214
before and after, same eight fails).

Fixtures: `crates/steins-infer/tests/it/short_circuit_dead_operands.rs` —
every shape as a decided/undecided pair, the Asserted-presence stratum pin,
the short-circuiting chain, and the per-span (not per-call) proof that an
identical call on a live path keeps firing.

## Note (2026-08-09): a class-typed assert tag reaches the arm lane (issue #266 slice 2) — ratified 2026-08-09

Completion of point 5's consumption rule for the one type shape it could not
carry, plus the §3(d) consumer it was always meant to feed. Not new design.

The state of the family before this note: `@phpstan-assert Guest $v`,
`-if-true`, `-if-false` and their negations parsed, resolved to a caller
variable, and then established **nothing at all**. The value lane is the
only carrier `apply_assert_to_var` wrote, and that lane is object-free by
construction (ADR-0035, ADR-0043 §4) — so `assert_fact_of` declined every
`Class` arm and the whole road ended in a silent `return false`. The same
claim written as `if ($v instanceof Guest)` narrowed the declared arm lane
and fed `phpdoc.undefined-method`; written as a tag it did not.

**What lands.** A class-typed spec narrows the **contract arm lane**,
arm-wise, through `normalize::subtract_arm` — the same single judgment the
`instanceof` guard uses, with the same polarity asymmetry (point 2's
class-arm rule): a positive spec deletes an arm only when it is final/enum
and provably not a `T`; a negated spec (`@phpstan-assert !Guest`) deletes an
arm iff it is-a `T`; an `Unknown` is-a keeps the arm either way. The class
name resolves in the **callee's** namespace context, which is where it was
written. Surviving arms keep their own strata, and the declared-receiver
lane already routes by minimum stratum (issue #196) — so the tag buys the
contract-layer finding it is entitled to under point 5, and no proof.

**The `Member` carrier is refused, and this is the slice's one deferral.**
`Member` has no stratum slot — point 2 binds it at `Verified` because a
runtime `instanceof` executed — and its consumers include point 3(b)'s
`eval_instanceof` implication, which decides verdicts, prunes branches and
marks regions dead. Routing a docblock claim into a *reachability* decision
is exactly the laundering point 5 exists to prevent. The precondition for
lifting this is a stratum on `Member` and a demand for it, not a quiet
insertion.

**One conservatism lifted, minimally.** A guard call's read set is dropped
wholesale before the branch clones, which erased the very lane a
`-if-true` tag exists to narrow. The arm lane the tag names is now taken
before that drop and restored after it — the statement-position rule
verbatim (an assertion tag's contract is a stronger statement about the
argument than "the call may have mutated this by reference"). Three gates
keep it narrow: class-typed specs only; the callee's parameter at the
asserted position must be **by value** (ADR-0070 — a separate zval cannot
reach the caller's binding); and the variable must occur nowhere else among
the condition's calls. The **arm lane only** is carried: the value lane and
the `Member` sets still drop, so no *fact* survives a guard here that did
not survive one before, and `collect_call_opaque_reads`'s standing refusal
to lift the general case stands.

Direction of movement: this **adds** contract-layer `phpdoc.*` findings
where a docblock claim narrows a declared union, and adds nothing on the
proof layer. php-typing-conformance is unmoved (206/214 before and after,
same eight fails — none narrowing-owned;
`regressions_string_narrowing_assert_if_true` keeps passing, as point 10
requires).

Fixtures: `crates/steins-infer/tests/it/assert_tag_class_lane.rs` — the
`instanceof` reference narrowing beside the tag forms, both polarities of
both guard kinds, the negated spec, and four pins: the proof-layer absence
id stays silent (exactness is not membership), a Verified null is not
overwritten, no value fact is minted, and ADR-0029's prefix rule still gates
the family.


## Note (2026-08-09): a count comparison narrows the shape it counts (issue #272) — ratified 2026-08-09

New **narrowing vocabulary**, not a new carrier and not a return rung. The
argument-dependent `count()` rung has read `ShapeFact::count_range` since
ADR-0062 S4; what was missing was the other direction — a `count($x)`
comparison in *guard* position telling the shape something. `collect_refine`
and `collect_shape_guards` dispatched on `Var`/`Literal` operands and a fixed
predicate name set, so `if (count($x) > 0)` narrowed nothing at all.

**The shape accessory.** `ShapeFact` gains one field, `count_bound: IntRange`,
whose default (`int<0, max>`) is "nothing learned". It is an accessory in the
S4 sense — a claim about the whole array, like `non_empty` and `is_list`, not
about a key — and its algebra is fixed by three rules, all inside
`normalize_counted` so no caller can restate them:

* **Meet** (the narrowing, `ShapeFact::narrow_count`) is interval
  intersection. An empty intersection **widens back to the receiver** rather
  than bottoming: a count claim that contradicts the structure is not a death
  signal (§2), and the shape lane has no bottom to signal it with.
* **Join** is the interval **hull**, and a side that learned nothing absorbs
  the other — the join of "at least 3 entries" with "no idea" is "no idea".
  This is the same shape as `non_empty`'s `&&` in the join, generalized from
  a floor of one to a floor of *n*, and it is why the two flags cannot
  disagree: `non_empty` is *derived* from a floor of 1 or more, in `normalize`.
* **Reading** it is `count_range()`, which meets the accessory with the
  structural interval (one entry per `Required` field; a `Sealed` tail's
  declared key set as the ceiling). The accessory is never read alone, so a
  declaration and a guard can only sharpen each other.

**The sealed/unsealed split, as the issue framed it.** An unsealed shape can
gain a floor and a ceiling, and that is all it can gain: a floor over an
unsealed tail says how many entries exist, never which keys they are. A
**sealed** shape whose declared key set the floor exhausts additionally pins
every declared key **present** — `array{0: string, 1?: string}` under
`count($x) > 1` has no room for key `1` to be absent. That discharge happens
in `normalize_counted`, at presence stratum `witnessed: false` (A-G9): the
evidence is a count comparison, not an observation of the key itself.

**Invalidation follows the accessory's two halves separately**, because the
two events are asymmetric. An offset write can only add an entry, so the
ceiling does not survive it (`relax_count_ceiling` at the write site) and the
floor does. An `unset` can only remove one, so the floor goes (with
`non_empty`, which `mark_absent` already dropped for the same reason) and the
ceiling stays.

**Where the dispatcher gained the operand.** `collect_shape_guards`'s `Cmp`
arm tries `count_guard` first: it recognizes `count($x)`/`sizeof($x)` on
either side (`count_subject`), bounds the other side to an `IntRange`
(`operand_int_bound` — a literal int, or a binding carrying an int interval,
so `count($x) === $n` with `$n` an `int<3, 5>` bounds as a literal would),
normalizes the operator to read left-to-right, negates it on the false branch,
and reads the weakest claim true over the whole bound interval. Both
polarities record. `assert(count($x) >= 1)` needs no plumbing: assert lowers
its argument to the same `CondExpr` and runs the same walk at its own stratum
(the 2026-07-25 amendment), and a docblock-only claim stays `Asserted` through
`apply_helper_guard` exactly as every other shape guard does.

One **lowering** change was required and is deliberately narrow. An ordering
comparison with an opaque operand lowered to `CondExpr::Opaque`, which
discarded the comparison before any consumer saw it. That fallback is now
lifted for a `count`/`sizeof` operand **only**, matched syntactically in
steins-syntax (which has no project view); whether the name denotes the global
builtin is still settled on the consuming side. Lifting it generally would let
`preg_match($re, $s, $m) > 0` reach the out-parameter seed, which is a
precision change of its own and is not taken here.

**Value-lane coherence, and why this guard needs it.** Every other guard here
narrows `Fact::Shape` and says nothing about a *proven*
`Fact::Singleton(Val::Array(…))` — it cannot, because presence and list-ness
are already decided on a literal. A count comparison can contradict one:
`count($x) > 0` on a binding the walk proved to be `[]` names a branch that
literal cannot reach.
The lowering lift is what makes this reachable at all — before it, such a
comparison lowered to `CondExpr::Opaque` and the opaque path dropped the guard
call's read set, so the stale literal was forgotten rather than narrowed. So the
count guard narrows **both** lanes in one place: a proven array whose entry
count the branch's interval excludes is replaced by the honest floor, "an array
whose entry count lies in the interval". Not by a lifted-and-narrowed shape —
the entries are exactly what the branch refutes, so neither their keys nor
their value types survive as proof — and not by a dead region, which is the
verdict's business (§2). A literal *inside* the interval is kept untouched: it
is sharper than any shape. A `OneOf` of arrays filters member-wise; a `OneOf`
with a non-array member is left alone, since `count()` accepts a `Countable`
too. Measured on the private corpus this is not optional: without it the
sharpened branch convicts on the stale literal, and with it four *pre-existing*
false positives of the same class (a `[]` from a defaulted parameter or a
call-site descent, reported inside the arm a count guard refutes) go away.

**Four refusals**, each a soundness or scope requirement: the mode argument
(`count($x, COUNT_RECURSIVE)` counts a different number, and the named
spelling refuses with it); a project function shadowing the simple name
(`global_function_callee`, the rule every builtin recognizer opens with); a
bound the engine cannot pin to an interval; and `count($a) === count($b)`,
which relates two bindings and bounds neither. `!==` narrows only against the
point `0`, where the complement is the domain's own floor — an interior point
exclusion has no interval spelling.

ADR-0048's three constraints hold unchanged: the guard is decided from the
condition's own syntax and applied in the scope walk that built the env it
reads (walk-local, replayable), it introduces no new fact kind — the accessory
rides `Fact::Shape` — and it carries no global ordering.

Direction of movement: **both**. It *adds* precision to `count()` readings and
to sealed-shape key presence, which can discharge an absence finding
(finding-removing) and can equally let a downstream check that needed a key's
presence now fire (finding-adding). Nothing here mints a verdict or marks a
region dead — `Fact::Shape` still does not decide guard verdicts, and
`shape_facts_do_not_decide_guard_verdicts` is still the tripwire that says so.

Measured on the private corpus, `phpdoc.*` moves 508 → 507: **four removed**,
all the value-lane class above; **three added**, all triaged TRUE against the
source — two `@param` declarations that omit a key the `@return` feeding them
declares (`Order::_capture`/`_refund`, missing `payment_policy_version`), and
one that omits two (`ActionHelper::_changeToCancelInTransaction`). The third
is the sharpening at work rather than a new claim: an `array<X>` whose element
type violates the contract still admits `[]`, which the contract accepts, so
the verdict was `Maybe`; a proven non-empty floor makes it a definite `No`. One
further site keeps its finding with a sharpened rendering for the same reason
(`array<array>` → `non-empty-array<array>`).

**Ratified 2026-08-09, and four judgment calls inside it confirmed as ruled
rather than left as implementation residue.** Each stays exactly as implemented:

* The exhausted-key-set discharge on a sealed shape writes
  `Presence::Required { witnessed: false }` and nothing stronger. `witnessed`
  means the key was *observed*; a count comparison is arithmetic evidence about
  how many entries exist, so the presence it forces is derived, not seen. A
  consumer that needs an observation must keep asking for one.
* ~~A count guard does not clear `nullable`.~~ **Superseded 2026-08-09 (issue
  #289) — see the note below.** The reasoning recorded here at ratification
  was backwards: it read `count(null)`'s TypeError as `array_key_exists`'s
  null-base answer, when the two are opposites (a raised exception is not an
  answer at all). The conservative reading itself was sound — it only
  withheld precision — but the ground it stood on was not §2 reachability
  the way the text claimed; issue #289 corrects both the ground and the
  behavior.
* **The lane-emptying refusal is scoped to `Count`, and the general rule is
  untouched.** `subtract_shape_arms` still removes a binding from the
  contract lane when every arm dies — an emptied lane under a structural
  guard means the binding is out of vocabulary, which is the honest outcome.
  A count guard refutes on arithmetic, so an emptied lane would instead
  assert that the branch is unreachable, and that claim belongs to the
  verdict, not to a subtraction — besides which the erasure would outlive
  the branch and reach the join. Only the `Count` arm therefore leaves the
  lane whole; no other guard's behaviour moves with it.
* **A refuted `Singleton` widens to `plain_array()` narrowed by the interval,
  not to a summary of the tail it lost.** The branch refutes the entry count,
  which is precisely what the literal's keys and value types were evidence of,
  so none of them survive as proof. "An array whose entry count lies in this
  interval" is the whole of what is left, and it is still a narrowing. A literal
  inside the interval keeps its proven value untouched, being sharper than any
  shape.

Fixtures: `crates/steins-infer/tests/it/count_guards.rs` — both polarities of the
floor, the Yoda spelling, `sizeof`, the ceiling, the identity pin, the bounded
variable, the sealed exact-count pin beside its unsealed complement, the
assert lane, conjunction distribution and negation, the four refusals, the
write/unset invalidation pair, and the value-lane trio (both corpus shapes
pinned silent, the unguarded literal still convicting, and a surviving literal
keeping its proven value); `crates/steins-domain/src/shape.rs` — the
accessory's meet, join, clamp and contradiction-widening, and its extensional
reading in `admits`.

## Note (2026-08-09): a type may be read as a value only when it denotes exactly one value (issue #260) — ratified 2026-08-09

The comparison-operand slice reads a declared contract arm as a *value*:
`cmp_operand_candidates` falls back to the arm lane when the proven lane has
no candidates, and `contract_literal_value` turns each arm into an
`ArgValue`. The literal arms are unremarkable — `ContractTy::LitInt(1)`
denotes `1` and there is nothing to argue about. One row is not: a `Shape`
that is sealed, field-less, not `non_empty` and carries no unsealed tail is
read as the value `[]`. That is the only place in the engine where a *type*
is read as a *value*, and the owner ratified it together with the boundary
that explains why it is not an exception.

**The rule, general.** The projection from a type to a value is admissible
exactly when the type's denotation is a **singleton set** — when the type
admits one value and no other. `array{}` qualifies: sealed says no key
beyond the declared ones, field-less says there are no declared ones, and
not-`non-empty` is the third condition rather than a redundancy, so the set
of admitted arrays has exactly one member. `int<1, 1>` would qualify for the
same reason and may be added when a consumer wants it. `non-empty-string`
and `array<int>` do not, and no amount of narrowness makes them: a set with
two members has no value to project to, and picking a representative would
be a guess of the kind "silence over guess" exists to refuse. This is why
the rule is stated as a denotational test and not as a list of accepted
`ContractTy` constructors — a future constructor is admitted by proving its
denotation is a singleton, which is an argument someone has to make, not a
pattern someone can add.

**Why this note lives here and not in ADR-0061.** ADR-0061 governs the
argument-dependent return ladder — what a *builtin call* computes from its
arguments — and this projection is not a rung on it: no builtin is involved,
the consumer is a comparison operand, and the result is a candidate set for
a verdict rather than a return fact. The governing precedent is this ADR's
2026-08-01 amendment, which established that a consumer may read the
declared arm lane where the value lane holds nothing sharper, at the
declaration's own stratum, and said in the same breath that **a projection
is justified per-consumer, not granted globally**. Issue #260 is the second
consumer to claim it, and the singleton-denotation test is the general form
of the licence: the 2026-08-01 amendment projects an arm list to *one fact*,
this one projects an arm to *one value*, and both refuse where the
projection would have to choose.

**Two limits, both load-bearing.** The projection stays at the **fact
seam**: the candidates enter at the arms' own (minimum) stratum, so a
declaration-backed comparison is `Asserted` and can premise a contract-layer
finding and nothing more. `resolve_literal` — the proof-layer seam — must
not see it, and does not: the arm lane is read in `cmp_operand_candidates`
alone, and a value that reached the proof layer through this road would be a
docblock forging a proof (point 5, ADR-0037). And the forthcoming
**family-lift** slice — the one that takes the operator-value node past
comparisons to the arithmetic and bitwise operators issue #260 left
declining — **may not widen this projection without a new ruling**. Lifting
it to more `ContractTy` constructors, to more consumers, or past the fact
seam is each a separate decision, and the singleton-denotation test is the
bar every one of them has to clear.

## Note (2026-08-09): a value-position comparison's undecided `bool` is Verified (issue #260)

Owner ruling, binding, and recorded here rather than in ADR-0061 because what
it settles is an application of **§5's derivation clause** — ADR-0061 §3
consumes that clause for the builtin-return rung and explicitly adds no tier
and forks no join, so it is a reader of this rule, not its home.

`eval_binary_fact` (issue #260) evaluates a value-position comparison through
`eval_cmp` and maps the three verdicts onto `Yes → true`, `No → false`,
`Maybe → bool`. As it shipped it gave all three the **minimum** stratum over
its operands, so `bool (asserted)` appeared whenever an operand's value came
from the declared arm lane (§1) — a docblock. That is now split, because the
three verdicts do not make the same **kind** of claim:

* **`Maybe → bool` is Verified, always.** A PHP comparison operator evaluates
  to a `bool` whatever it is handed; that is the operator's own language
  guarantee, owed to nobody's docblock, and not a claim inherited from any
  operand. In this arm no operand refinement survived into the fact at all —
  the verdict is undecided precisely because nothing about the operands was
  usable — so an inherited `Asserted` marker records a premise the conclusion
  never consumed. The derivation clause is a rule about facts a derivation
  *consumed*; a vestigial marker is not conservatism, it is noise. This is the
  same shape as ADR-0061 §3's closing line, "the envelope floor is Verified
  always".
* **`Yes → true` / `No → false` keep the operand-derived minimum.** These are
  claims about **which** bool, and that claim genuinely rests on the operands
  — it is `eval_cmp`'s verdict over candidate values the declared arm lane may
  have supplied. A lying `@param 1 $one` must never launder into the proof
  lane through `$b = ($one === 1)`, and it still cannot.

So the stratum here is a function of the verdict, not of the operands alone.
The split lands in `eval_binary_fact`'s final `match`: the `Yes`/`No` arms
carry `derived` (the unchanged `min` computation), the `Maybe` arm carries
`Stratum::Verified` unconditionally.

**What it buys, stated honestly.** A Verified `bool` may premise a proof-layer
finding where an Asserted one may not (the all-Verified premise rule), and it
is not held off the Verified envelope by N2's replace-if-weaker half. That is
latent headroom rather than banked recall: **measured, this slice adds no
finding.** nsrt is unmoved (2411 headline / 2817 admissible / 11042 differ,
identical before and after), and the private corpus gate is unmoved on every
grade (`phpdoc.*` 556, `throw.*` 44107, possibly-grade 150, proof-layer
diagnostics 0 — identical before and after; the `phpdoc.*` RED against its 549
baseline is pre-existing drift on master, not this change).

Two independent reasons account for the flat measurement, and both are worth
recording because the ruling was framed around a recall example that does not
hold:

1. **`bool` into `int` is not a definite No at all.** In coercive mode PHP
   accepts it, and `is_type_error` says so — a *proven* `true` passed to
   `f(int $i)` is silent today and should be. Only a class-typed parameter
   makes a bool a proven `TypeError`, which is what the new fixture pair uses.
2. **No `Fact::General` premises the native `type.argument-mismatch`,
   whatever its stratum.** That emitter resolves its argument to a concrete
   value and consumes only `Fact::Singleton`; a `bool` with no known value has
   nothing to resolve. Widening it to convict on a base-type envelope is a
   separate slice with its own FP surface, and is not taken here.

The consequence for the ruling is that it is correct and worth landing on its
own terms — it removes a marker that was never earned — but it is a
**precision** change on the dump surface, not a recall change, until a
consumer of abstract facts exists. Recorded so the next reader does not
mistake the flat gate for a failed measurement.

Fixtures: `crates/steins-infer/tests/it/comparison_value.rs` pins the split from
both sides so a refactor cannot collapse it in either direction —
`a_union_operand_decides_only_when_every_pair_agrees` (declared operands: the
decided verdict keeps `(asserted)`, the undecided one drops it),
`the_undecided_bool_is_verified_even_from_declared_operands` (the same two
operands, three dumps, one marker), and
`a_decided_comparison_over_declared_operands_stays_out_of_the_proof_lane`
(the Asserted decided verdict stays silent against a class-typed parameter
while its Verified twin convicts — the stratum, not the verdict, is the gate).

## Note (2026-08-09): the count guard clears `nullable` on both arms (issue #289) — ratified 2026-08-09

Recorded during this same ratification pass, and lifted the same day: the
2026-08-09 count note's "**A count guard does not clear `nullable`**" bullet
argued its conservatism backwards, and issue #289 corrects the argument and
the behavior together.

**The argument.** `count(null)` raises a `TypeError` under PHP 8.1+ — it does
not answer `false`, it does not fall through, it never reaches either side of
the `if`. So if a branch was taken **at all**, the subject provably was not
null on entry to `count()`: the exception reaches neither arm, and both arms
therefore prove non-null. This is the same §2 reachability shape as everything
else on this page, not an exception to it — the mistake in the original note
was reading a *raised exception* as if it were `array_key_exists`'s *false
answer*, and the two are opposites. `array_key_exists($k, null)` also raises a
`TypeError`, so `array_key_exists`'s existing conservatism (`Present` in
`refine_shape_fact`, `shape_arm_survives`) was never the right analogy either
— but that guard's true/false split narrows key presence, not nullness, so
its own conservatism is untouched here; only the *nullness* reading, and only
`count()`'s, moves.

**Where it lands.** Two sites, the fact lane and the arm lane, matching the
`Present`/`array_key_exists` precedent's own two-lane shape:

* `refine_shape_fact`'s `ShapeGuard::Count` arm now returns
  `nullable: false` unconditionally (was: `nullable` carried through
  unchanged) — the fact lane's own claim, for a binding already narrowed to
  one `Fact::Shape`.
* `shape_arm_survives`'s `ShapeGuard::Count` arm now kills the `Null` arm
  outright, before `to_shape_fact` is even consulted — the arm lane's claim,
  for a still-disjunctive contract (a declared `?array`, `?Countable`, or any
  union with a `Null` member). This is what makes the lift reach a
  `Countable` receiver identically to an array one: the argument is about
  `count()`'s own null case, not about arrays, and `shape_arm_survives`
  already treats a non-array arm (a `Class("Countable")` arm, say) as
  surviving the count comparison on its own — killing `Null` is orthogonal to
  that and applies whether the surviving arm is an array shape or not.

**The one place it does *not* reach: a catch that could have caught the
guard's own failure.** `try`/`catch` stays `StmtKind::Opaque` in this engine
(ADR-0027's one-construct-at-a-time ratchet — the trace does not model try's
control flow at all, so a catch body never inherits a preceding guard's
narrowed env; the whole construct forgets what it reads and writes on entry).
A `count($x) <op> N` guard therefore cannot narrow anything a
`catch (\TypeError $e)` body downstream can see, by construction — not
because of a special case added here, but because the surrounding
`try`/`catch` was never structured enough to carry the narrowing across the
boundary in the first place. `crates/steins-infer/tests/it/count_guards.rs`
pins this as a regression: a `count($x)` guard immediately followed by a
`catch (\TypeError)` that could plausibly have caught the guard's own call
failing must not see `$x` proven non-null.

**Direction of movement: both**, same as the parent note. Clearing `nullable`
removes null from what the branch admits, which can discharge a
`call.on-null`/non-object finding downstream (finding-removing) and can
equally let a definite verdict fire where the nullable arm was previously
absorbing it to `Maybe` (finding-adding) — exactly the class ADR-0052 §2
reserves for the verdict layer to decide, not this narrowing.

Fixtures: `crates/steins-infer/tests/it/count_guards.rs` — both arms clearing
`nullable` on a declared-nullable array, the `Countable` receiver reading
identically, the sealed/unsealed cases unaffected, an expression `count()`
cannot bind to a subject still doing nothing, and the catch-arm regression
above.

## Note (2026-08-18): the enum case set is a finite Verified domain, and an emptied Verified lane is readable (issue #429)

Completion of point 1 and an **amendment to point 2's emptied-carrier
rule**, recorded together because the second exists for the first.

**The domain.** A PHP enum is the one place the runtime-enforced type is
*finite*, so it is the one place an exhaustiveness question is answerable on
Verified premises alone. A case is an object with exactly one inhabitant, and
the value domain is object-free (ADR-0035/0038/0043), so the singleton has no
`Val` and no `Fact`. Point 1 already says where declared alternatives live,
and that is where it goes: `ContractTy::EnumCase { enum_fqn, case }` is one
arm, and a native `Suit $s` seeds one arm per declared case at `Verified`.
`normalize::Subtrahend::EnumCase` subtracts them, mirroring
`Subtrahend::Class`'s polarity pair.

Two judgments differ from the class subtrahend's, both because the subtrahend
is a single **value** rather than a class extent:

* **No finality question.** The positive branch deletes a `Class(M)` arm iff
  `is_a(E, M) = No`. Whether `M` has unseen descendants cannot change whether
  `E::C` is one of `M`'s instances, so point 2's `final`-gate — which exists
  because a subtrahend covering a class extent must reason about the whole
  extent — has nothing to gate here.
* **The positive branch narrows.** The 2026-08-01 note refused keep-only
  narrowing on the arm lane because "the value lane's `Refine::Exact` already
  owns that branch". For an enum case the value lane cannot own it — there is
  no `Val` to be exact about. Rather than add an intersection operator, the
  positive branch is spelled as the subtraction it is: `$s === Suit::Hearts`
  removes every value that is not `Suit::Hearts`. The lane stays what point 2
  built, a carrier every mutation removes provably-dead arms from.

**The amendment.** Point 2's last bullet says an emptied carrier "**drops to
no-fact** … never a death signal". The drop is what makes the finite domain
unusable: a chain that covers every case produces exactly the emptiness a
consumer needs to read, and dropping it makes that outcome indistinguishable
from a variable with no lane at all — which is the *absence* answer, and the
opposite claim. Amended: **an emptied lane whose every arm was `Verified` is
kept, empty**, and a new accessor reads it. A lane holding any `Asserted` arm
keeps the landed drop, because emptying a docblock's claim proves nothing.

The rest of the bullet is untouched and load-bearing: an empty lane is still
**not a death signal**. No branch is pruned by it, `eval_cond` is taught
nothing about enum identity, and the verdict keeps owning death. What the
empty lane buys is a consumer's *silence* — the direction that cannot
manufacture a finding.

**The absence discipline decides where the domain exists** (ADR-0049,
ADR-0002 outranking coverage). The case set is complete only when one
declaration can be read whole: a uniquely-resolved, unconditionally declared
enum in a file that parsed, with at least one case. Anything else keeps its
`Class` arm — which no identity guard can subtract to empty, so nothing
downstream can claim an exhaustion the declaration never proved. The guard
side asks the same gate as the seed, so a lane that was never expanded is
never subtracted from as though it had been. And only a `Verified` arm
expands: `@param Suit` over an untyped parameter is a claim, and a claim may
not mint a finite domain (ADR-0037).

**Rendering** stays on the point-4 cut's far side. The expansion is semantics;
`Suit` and `Suit::Hearts|Suit::Spades|Suit::Clubs` denote one set, so an enum
whose whole case set survives collapses back to the enum's name before it is
spelled, and only a narrowed domain shows its cases. An emptied domain dumps
as PHPStan's own `*NEVER*`.

**Deliberately not landed**, each its own question:

* **`match`/`switch`.** Value-position `match` is not analyzed at all, and
  statement-position structuring still refuses a class-constant arm outright,
  exactly as it did when the operand had no variant of its own — issues
  #430/#431 inherit this domain when they land.
* **Backed-enum `->value` / `->name`.** Narrowing is on case identity;
  the backing slot is a separate question and claims nothing today.
* **Loose `==`.** PHP decides `==` between two cases through their own
  `name`/`value` slots — a different question with a different proof.
* **The property carrier.** A declared enum-typed *property* has no arm lane:
  heap property slots hold a `Fact`, and a `Fact` cannot hold an object. The
  parameter and declared-return legs land; the property leg needs the
  object-graph extension ADR-0036 already queues.
* **Return through a body summary.** A callee that summarizes hands its caller
  a heap object, which has no arm lane to narrow; the declared-return floor is
  where this leg lands today.

Fixtures: `crates/steins-infer/tests/it/enum_case_domain.rs` (both directions,
the accumulating chain and the two chain outcomes, the backed/pure split, the
five absence shapes, the out-of-scope pins); `crates/steins-contract/src/`
`normalize.rs` (the arm's subsumption, both polarities of the subtrahend, the
no-finality rule, the unknown-hierarchy keep).

## Note (2026-08-18): the no-match path of a `match`/`switch` subtracts the arms (issue #439)

Completion of point 2, not new design: the subtraction machinery was already
built, and the `match` construct simply never called it. `walk_match` refined the
subject *inside* a conditional arm and refined **nothing** on the path reached
because every arm failed, so a `default` read the subject exactly as it arrived.
The negated-guard reasoning an `elseif` chain has done since ADR-0031 stopped at
the `match` keyword.

**The rule.** Reaching the no-match path — a `default` body, or the fall-through
of a `default`-less `switch` — means every arm was tried and every arm failed, so
the path carries the **conjunction** of the negated conditions. Each condition is
therefore subtracted on its own, and an arm mixing a subtractable literal with an
unrepresentable operand still contributes the literal. That is the mirror image of
the positive side, where an arm's conditions are a *disjunction* and one
unrepresentable operand voids the whole arm's refinement. Both ADR-0052 carriers
are subtracted, through the guard path's own machinery: the value lane via the
`NotNull`/`Exclude` refinements at the `Verified` stratum, the arm lane via
`Subtrahend::Null` / `Subtrahend::Value`, plus `Subtrahend::EnumCase` for an
`Enum::Case` arm condition — the one subtrahend the value lane cannot carry.

**`switch` subtracts the same set, and its residue is not evidence.** `switch`
compares loosely, so its no-match path proves `$s != c`, and `$s === c` implies
`$s == c`, so the failure of the loose test carries the failure of the strict one.
Subtracting the exact literal is sound — the same one-directional reading the
2026-08-18 `$x == null` carve-out (issue #391) already applies to the failing
branch of a loose comparison, one construct up. What does not carry over is the
converse: `case 0` also consumes `"0"`, `false` and `0.0`, and the loose-equal set
of a literal is infinite, so it has no finite subtrahend spelling. A `switch`'s
modelled residue is therefore an **over-approximation** where a `match`'s is
exact, and that decides what may be read off it. An *empty* residue still proves
emptiness — an over-approximation that is empty leaves nothing underneath — but a
*non-empty* one proves nothing, because what it still holds may be precisely what
a loose comparison consumed. So a `switch` subtraction narrows the lane (buying
silence, the direction that cannot manufacture a finding) and never sets the
proven-narrowing mark ADR-0088 §4 reads.

**A partially-landed chain claims nothing.** ADR-0088 §4's proven-narrowing rule
was designed against a single guard, where "a subtraction landed" and "this path's
narrowing is modelled" are the same statement. A `match` is a whole chain at once
and the mark is one bit, so a chain where some conditions landed and others did
not would set it and hand the consumer a residue that is ignorance about the arms
it could not model. Measured: `match ($b) { null => …, true => …, false => … }`
over a `?bool` kills the `null` arm and leaves the general `bool` arm standing
(point 2's interior-point rule — neither literal covers it), so the residue reads
`bool` on a chain that is in fact exhaustive. Amended, therefore: **the mark
survives a no-match subtraction only when every condition's subtraction landed.**
The narrowing itself is kept either way; it is only the claim that is withheld.
The same `?bool` shape spelled as an `if`/`elseif` chain reports today and is
untouched by this — it is the bool-literal gap ADR-0088 §4's note names, and it
closes when `Base::Bool` learns point 2's endpoint clip (its two-point domain is
the interval rule's one other finite base), not here.

**Deliberately not landed:** the class-constant arm condition still keeps the
whole construct opaque (`usable_operand`), so a `match`/`switch` over an enum is
not structured and the `EnumCase` subtrahend wired here has nothing to run on yet.
The refusal was lifted experimentally to check the wiring: an enum `match` covering
every case goes silent and one missing a case reports exactly the missing case, and
the 6670-file public corpus answers identically with the lift and without it,
across its 184 `case X::C:` labels and 463 `X::C =>` arms. It is still not this
slice's to land, and the reason is not caution about the subtraction. Structuring
turns on the rest of the construct's modelling too, and the idiomatic exhaustive
enum `match` has **no `default`** — so the day class-constant arms structure, every
one of them starts surfacing an `\UnhandledMatchError` it cannot throw. ADR-0088 §5
gates that origin on *Verified* coverage, which is the exhaustion check nothing has
built yet, so the lift needs that check beside it. Issue #433 owns the pair — it is
the `\UnhandledMatchError` origin, and the enum-arm lift ships with its gate or not
at all.

Fixtures: `crates/steins-infer/tests/it/match_no_match_subtraction.rs` (the
reproducer in both positions and its `if` twin, the `switch` pair, the loose
weakness, the two evidence refusals, the inexpressible condition, the arm-local
rebinding); `crates/steins-infer/tests/it/match_value_position.rs` (the residue
fixture this closes, and the two `assertNever` tripwires whose silence now comes
from an emptied domain rather than an untouched lane).

## Note (2026-08-18): a `match (true)` chain is an `if`/`elseif` chain, and subtracts like one (issue #431)

`match (true) { is_string($foo) => …, is_int($foo) => … }` is how a case
analysis over a union is written when the author prefers `match` syntax.
Nothing in this ADR was missing for it — the arm-wise subtraction the
`if`/`elseif` chain performs is exactly the subtraction its arms want — and
what was missing was the lowering: arm conditions had to be a variable or a
literal, so a guard opaqued the construct.

**The decision is a desugaring, not a second narrowing path.** A `match` the
by-value shape refuses, whose subject is the literal `true` or `false`, lowers
to `StmtKind::If`: the arms in source order are the links, the `default` is the
`else`, and each arm condition goes through the same `lower_cond` an `if`
condition does. First-match order *is* `elseif` order and PHP consults the
`default` only when nothing matched, so the two constructs denote the same
control flow; giving them one IR node is what guarantees they can never answer
differently. Everything this ADR says about a chain therefore reaches the
`match` spelling with no clause of its own: the positive refinement inside an
arm, the negation every later arm and the `default` inherit, the enum case
domain of the note above, the derivation clause, the stand-down clause.

**The `===` gate is the one thing the desugaring has to prove.** `match`
compares with `===`, so an arm runs on `<cond> === true` and the arms below it
inherit `<cond> !== true`. That is the condition's truth and its negation only
where the condition is **boolean-valued**. `!`, `&&`, `||`, the comparisons,
`instanceof` and `isset` are unconditionally so; a condition the lowering
could not model at all is inert on both sides and therefore safe under either
reading. A bare truthiness test is not: `match (true) { $n => … }` with `$n =
5` matches no arm, and reading the residue as "`$n` is falsy" would hand every
arm below it a narrowing PHP never made. So a truthiness-shaped arm condition
refuses the whole construct, on the standing all-or-nothing rule.

A **call** in arm position is accepted, and it is the one judgment rather than
a proof. A callee returning anything but `bool` matches no arm at all, so the
shape is not written; and refusing calls would refuse `is_string($foo)`, which
is the whole idiom. The residual exposure is a non-`bool` callee that also
carries `@phpstan-assert-if-false` or an out-parameter, where the no-match path
would read a tag at a polarity PHP did not prove. Measured at zero occurrences
across the public corpus; if it ever appears, the gate to add is the callee's
declared return type, which the walk has and the lowering does not.

**The no-match subtraction of the note above does not reach this shape, and
does not need to.** Issue #439 taught `walk_match` to subtract every arm's
conditions on the no-match path; a desugared guard chain never enters
`walk_match`, and its `default` has been reading the accumulated negation since
ADR-0031, because that is what an `else` is. Measured: every fixture of this
slice answers identically with #439 beneath it and without it. The two notes
close the same gap for the two different IR nodes the two `match` shapes lower
to, and neither is a prerequisite for the other.

**What the desugaring does not reach**, and deliberately: the no-match path of a
`default`-less chain *terminating*. A by-value `match` with no `default` raises
`\UnhandledMatchError`, so its successor is unreachable; the desugared chain has
no `else` and falls through to it instead. Falling through only widens the join
— it costs precision and cannot manufacture a claim — and inventing a
`StmtKind::Throw` here would feed the throw accounting a contribution ADR-0088
§5 has not ruled on. Likewise `switch (true)`, whose loose `== true` is exactly
truthiness and would therefore admit the arm conditions this note refuses:
sound, unbuilt, and not asked for.

**One inherited gap became reachable through the new spelling**, and was pinned
here as a false positive before the note below fixed it: a later guard's
*positive* refinement replaced the lane instead of intersecting it with what the
guards above it left, so a chain whose second arm re-narrowed what the first
subtracted ended with a lane that was never proved. Measured at the time: the
`if`/`elseif` spelling of the same shape reported the identical finding, at the
identical wording — the desugaring inheriting the gap exactly rather than
introducing it, which is the `the_if_chain_of_the_same_shape_answers_identically`
property doing its job. That is why the fix landed one layer down, in the guard
vocabulary, and every spelling went quiet at once. See the note of 2026-08-19
(issue #445).

Fixtures: `crates/steins-infer/tests/it/match_true_guards.rs` (the worked
example's cells, the accumulated subtraction, `match (false)`, the three
refusals, the inexpressible guard, the pair that proves the subtraction
landed, and the re-narrowing chain above, now pinned silent in both spellings).

## Note (2026-08-19): guards compose by intersection, and an emptied intersection is the empty domain (issue #445)

§2 said what one subtraction does to one lane and never said what a *second*
guard does to the residue the first one left. The unwritten answer the code gave
was "the last guard wins": a **positive** refinement — `$v === 1`, `is_string($v)`
— overwrote the carrier it found instead of meeting it. Every negative
refinement already composed correctly (`!== null`, `!== v`, an interval, a
truthiness test all narrow *the existing fact*), so the asymmetry was invisible
until a chain put a positive guard underneath a negative one:

```php
/** @param 1|2 $v */
function t(int $v): void {
	if ($v === 1) { return; }   // residue: 2
	if ($v !== 1) { return; }   // PHP reaches nothing below. Steins said: $v is 1.
}
```

and its type-predicate twin, where the seed is a base rather than a value:

```php
function t(string|int $v): void {
	if (is_string($v)) { return; }    // residue: int
	if (!is_string($v)) { return; }   // PHP reaches nothing below. Steins said: string.
}
```

**The rule.** A positive refinement is an **intersection** with what the branch
already proved, never a seed. Both carriers can hold the earlier proof and either
one alone decides it:

- the **value lane** — a fact that does not admit the refinement's value
  (`Fact::admits`, extensional membership);
- the **arm lane** — a lane every surviving arm of which provably cannot hold it
  (`admits_val` answering `No` for a value; `pred_holds_on_arm` answering `No`
  for a predicate). `Maybe` keeps the arm, so an arm the judgment cannot decide
  never refutes anything: short of proof, the refinement stands.

The arm lane is not a second opinion here, it is frequently the *only* witness. A
`@param 1|2` over a native `int` never reaches the value lane at all
(`seed_refined_scalar_fact` declines to overwrite a `General` base with a
`OneOf`), so the residue `2` lives in the arm lane and nowhere else — which is
why the composition failure survived every fixture that exercised one guard in
isolation.

**And an emptied intersection leaves the empty domain**, not the refinement's own
seed. This is the half that matters: the seed is the one answer that is certainly
wrong, because it states on a path PHP never takes precisely the value the guards
above disproved. The empty domain is spelled the way an exhausted chain already
spells it — no value fact, no arm lane — so every consumer of either carrier
answers about the position the way it answers about the `default` of a chain that
covered its subject: silence, on the ground that it knows of no value that gets
there. Consistent with §2 throughout, this is **not a death signal**: nothing is
pruned, no branch is marked unreachable, and the verdict keeps owning death.

**What the rule does not do**, and deliberately. Where the intersection is
*non-empty* nothing changes: `{v}` meets anything admitting `v` at `{v}`, so a
positive `=== v` still proves `v` at its own stratum and still unbinds the arm
lane the value lane now strictly outranks. Narrowing the arm lane to the kept
arms instead would be defensible and would *add* findings (`if ($x === 1) {
assertNever($x); }` over a `@param 1|2` would gain an arm-lane witness alongside
the value-lane one it already has), and this clause is finding-removing by
construction. Measured: an A/B of the public corpus at `--profile strict` is
exactly neutral, 8922 findings either side, none added and none removed — the
shape needs a re-narrowing guard chain over a declared finite domain, which the
corpus does not contain, so the fixtures are the whole of the evidence that the
behaviour changed at all.

The three consumers this reaches are `phpdoc.never-param-reachable` (ADR-0088 §4,
the surface that reported it), the dump surface (the second dump above now reads
`unknown`, the value lane's spelling of a domain the subtraction emptied, rather
than the guard's own answer), and every coverage verdict of ADR-0088 §2 that
rests on the same lane. Residue, recorded rather than papered over: an all-
`Verified` lane that a *predicate* subtraction empties is still dropped rather
than kept-empty, so it reads as `unknown` where the `Value`-subtrahend path of
the 2026-08-18 enum note would read `*NEVER*`. Both are silent and neither
manufactures anything; unifying the two spellings is a separate change.

Fixtures: `crates/steins-infer/tests/it/match_true_guards.rs` —
`a_chain_whose_later_arm_re_narrows_reports_where_php_reaches_nothing` and
`the_re_narrowing_is_the_guard_vocabulary_and_needs_no_match_at_all` (both
flipped from the false positive they pinned),
`the_type_predicate_vocabulary_composes_the_same_way`,
`a_positive_refinement_the_lane_still_admits_narrows_as_it_always_did`, and the
over-silencing guard `a_chain_that_leaves_a_genuine_residue_still_reports_it`.

## Note (2026-08-19): `Base::Bool` is a two-point domain too (issue #443)

Completion of point 2's endpoint clip, not new design: the 2026-08-02 note gave
the arm carrier a partial deletion for `int<lo, hi>` losing one of its own
endpoints, and `bool` is the same shape with its two points spelled `true` and
`false` rather than counted. `Base::Bool` had never been taught it.

**Why the old line said the opposite.** The 2026-08-01 note pinned "`!== false`
… does **not** delete a general `bool` arm" and gave a reason: `bool` "has an
interior point (`true`) the guard says nothing about." That reason borrowed the
`Refined` clause's interior-point discipline — sound for an *interval*, where a
middle value really does sit between two others with no arm to spell it — and
applied it to `bool` without checking the premise. `bool` has exactly two
values and no interior at all: `true` is not a point the guard "says nothing
about," it is the domain's *other endpoint*, named by exhaustion the moment
`false` is excluded. The old pin was a sound conservatism resting on a false
premise about the domain's shape, not a soundness requirement.

**The consequence, reproducible on `master` with no `match` involved:**

```php
/** @param never $value */
function assertNever(mixed $value): never { throw new LogicException(); }

function f(?bool $b): void {
	if ($b === null) { echo 1; }
	elseif ($b === true) { echo 2; }
	elseif ($b === false) { echo 3; }
	else { assertNever($b); }   // reported — the chain is exhaustive
}
```

The leading `$b === null` guard lands a real subtraction (the `Null` arm
dies), which sets the proven-narrowing mark issue #428 gates
`phpdoc.never-param-reachable` on; the two bool-literal guards below it then
touched nothing, under the old rule, so the mark stayed set while the general
`Base::Bool` arm sat un-narrowed at the `else` — reachable-looking evidence for
a residue PHP can never produce. This is a **different** wall than the one the
2026-08-18 `match`/`switch` note (issue #439) already named for the same
`?bool` shape at the value-position `match ($b) { null => …, true => …,
false => … }` spelling: "it closes when `Base::Bool` learns point 2's endpoint
clip." It does, here, and for both spellings at once — the arm-lane fix is one
function shared by every guard vocabulary that reaches `subtract_contract_lane`
(`if`/`elseif`, `assert()`, value-position `match`, and `match (true)`'s
desugaring alike), not a per-construct patch.

**The rule.** `subtract_arm` gains one clause, symmetric with
`clip_int_endpoint` but simpler, because `bool` has no point-interval-death
case and no arithmetic to overflow: `Subtrahend::Value(Val::Bool(b))` against
`ContractTy::Base(Base::Bool)` always answers `ArmFate::Narrows(LitBool(!b))`.
A second exclusion then meets the narrowed literal arm through the pre-existing
literal path (`subsumes` against a `LitBool`), which dies exactly as any other
covered literal does — so a chain excluding both literals empties the lane in
two ordinary steps, the same walk `int<0, 2>` less `0` less `1` already takes
down to its own surviving literal.

**What falls out for free, and what does not.** The emptied-lane amendment
(the 2026-08-18 enum note) is stated over *any* subtrahend that reaches
`subtract_contract_lane`, not one gated to `Subtrahend::EnumCase` — so a
native, non-nullable `bool $b` whose guards exclude both literals gets the same
**kept-empty** Verified lane an exhausted enum case set gets, with no change to
that function. One asymmetry is a recorded residue, not a defect: the dump
surface's rung order tries a *value-lane* fact before the arm-lane's
`narrowed_lane_dump`, and `bool` (unlike an enum case, which is object-free and
leaves the value lane with no `Fact` at all) always has one —
`Fact::General{Bool}`, which this ADR's point 2 leaves untouched by
base-level subtraction by design. So `\PHPStan\dumpType($b)` on the exhausted
`else` branch of a **native** `bool` still reads the declaration's own `bool`
back, where the arm lane underneath it has in fact gone to `*NEVER*` — visible
only through `phpdoc.never-param-reachable` and `Store::contract_emptied`
directly, not through the dump rung. An **Asserted**-only `bool` (a bare
docblock over an untyped native parameter) has no such competing value-lane
fact and takes the ordinary dropped-to-no-fact path instead — correctly: an
Asserted arm list must not mint a kept-empty (Verified) exhaustion, and nothing
here changes that gate.

**The premise-grade question the issue asked after.** An Asserted `bool`
narrows exactly as a Verified one does — the per-arm judgment in
`subtract_arm` does not see strata at all, only `subtract_contract_lane` does
— so a docblock-only `@param bool $x` on an untyped native parameter still
narrows `false` to `true` under `!== false`, still reports the surviving
literal when only one is excluded, and still declines to mint a Verified
emptiness when both are: the emptied lane drops to no-fact (the pre-existing
`!all_verified` branch), never the kept-empty one. No new gate was needed for
this; the stratum discipline that already existed for every other subtrahend
covers the new one without a clause of its own.

Measured: the full public corpus is byte-identical at `--profile strict` and
at `--profile contracts`, before and after (a 0-line diff each way), and the
nsrt harness is unmoved (headline 2333, admissible 2793, identical). Neither
fixture set contains a two-literal bool exhaustion feeding a proof- or
contract-layer consumer, so the integration fixtures below are the whole of
the evidence that the behavior changed.

Fixtures: `crates/steins-contract/src/normalize.rs` (`subtract_arm`'s two new
unit tests for each direction, the emptied-by-two-steps walk, and the
cross-contamination refusals — a bool subtrahend leaves an interval alone and
an int subtrahend leaves the general `bool` arm alone); re-pinned in
`crates/steins-infer/tests/it/false_arm_strip.rs`
(`a_general_bool_arm_narrows_to_the_surviving_literal`, formerly
`a_general_bool_arm_survives_the_false_exclusion` — the soundness pin this
note supersedes — plus `an_assert_narrows_the_general_bool_arm_like_every_other_guard`
and the new `excluding_both_bool_literals_in_sequence_empties_the_general_arm`);
`crates/steins-infer/tests/it/never_sentinel.rs`
(`the_nullable_bool_reproducer_of_issue_443_is_silent`, the issue's own
worked example; `a_bool_missing_one_literal_still_reports`, the
over-silencing guard; `a_bool_covered_by_both_literals_is_silent`, re-pinned
with its true reason recorded rather than the proven-narrowing gate's
fallback).

## Note (2026-08-19): the predicate vocabulary keeps its emptied lane too (issue #432)

Completion of the 2026-08-18 enum note's amendment, not new design: that note
made an emptied all-`Verified` arm lane **kept, empty** so a consumer could
read it, and wrote the rule into `subtract_contract_lane`. `subtract_pred_arms`
— the type-predicate vocabulary's own lane surgery, which does not route
through that function — was never taught it, and went on removing the lane
outright. The 2026-08-19 guard-composition note recorded the divergence as a
residue and deferred it. It is closed here, because ADR-0088 §8's whole first
row depends on it.

**What the divergence cost.** A native `string|int` exhausted by
`is_string`/`is_int` left *no lane at all*, which is the **absence** answer —
what an undeclared variable, an invalidated one, and a refused enum case set
all look like. Absence states nothing; emptiness states that no value reaches
the position. So the most idiomatic exhaustive case analysis the language has
produced the one reading that cannot be told apart from ignorance, while an
exhausted enum case set two lines away produced the readable one.
`\PHPStan\dumpType` showed it plainly: `unknown` where the sibling carrier said
`*NEVER*`.

**The rule is the one already written**, applied at the second call site: an
emptied lane is kept when every arm it held was `Verified`, and dropped to
no-fact otherwise. The soundness argument does not turn on the subtrahend's
shape. `!is_string` deletes a `string` arm because `pred_holds_on_arm` answered
`Yes` — the predicate provably holds on every value that arm admits — which is
the same warrant `!== 1` has for deleting a `1` arm. A `Verified` lane every
one of whose arms a native runtime test deleted is the statement that no value
of that variable reaches here, however the arms were spelled. The stratum gate
is untouched and still load-bearing: an `Asserted` arm in the lane still drops
it, so a docblock's exhausted claim still mints nothing.

Still not a death signal, at both call sites alike: no branch is pruned, the
verdict keeps owning death, and what the empty lane buys a consumer is silence.

**Measured.** The public corpus is byte-identical before and after (a 0-line
diff), and the nsrt harness is unmoved — headline 2333, admissible 2793,
identical either side. Two integration fixtures move, both from `unknown` to
`*NEVER*`, and both name positions PHP genuinely cannot reach: the `default` of
ADR-0088 §1's own worked example, and the `!is_string($s)` branch of a native
`string $s`. The second is worth stating, because it is the shape a reader is
most likely to think changed meaning: the *value* lane still drops there rather
than carrying the refuting fact in, which is what the type-predicate slice's
measured false-positive class needed; it is only the arm lane underneath that
now answers first, and more precisely.

Fixtures: re-pinned in `crates/steins-infer/tests/it/match_true_guards.rs`
(`guard_arms_narrow_and_the_default_sees_the_accumulated_subtraction`) and
`crates/steins-infer/tests/it/type_predicate_guards.rs`
(`the_refutation_drop_holds_on_the_false_branch_too`, whose sibling
`a_refuted_guard_drops_the_fact_because_the_verdict_owns_death` is untouched
and pins that the value lane's own behaviour did not move). New in the same
file, the stratum gate in both directions, since every pre-existing pin there
runs over a docblock-only lane and so exercises one side only:
`a_verified_lane_exhausted_by_two_predicates_is_kept_empty` and
`an_asserted_lane_exhausted_the_same_way_still_drops`.

## Note (2026-09-02): the logical family shares the comparison's floor and its stratum split (issue #625) — PENDING ratification

Recorded here for the same reason the issue #260 note above is: what it settles
is an application of **§5's derivation clause** and of **§6's stand-down
clause**, not a new rule of either.

Issue #625 brought six more operators to the value seam — `&&`, `||`, `and`,
`or`, `xor`, `!` and `<=>` — and each of them takes the two rulings already
written above verbatim.

### The floor, and why it is the strongest one in this family

`eval_binary_fact`'s doc records the discipline: a comparison "evaluates to a
`bool` whatever its operands are, so the honest floor for an undecided one is
`bool`, not silence." The logical connectives have that floor for a **stronger**
reason than a comparison does. PHP has no operator overloading for them: no
extension can make `$a && $b` return anything but a `bool`, which is exactly why
the reference corpus asserts `bool` for `Number || Number` while it asserts
`BcMath\Number` for `Number + Number`. `<=>` has a floor one layer up — `int<-1,
1>`, measured at PINNED_PHP 8.5.9 over every operand pairing PHP admits,
arrays and objects included.

Contrast `ValueOp::BitOr` (issue #615), which joined the operator node with
**no** floor at all and reaches no fact seam: a bitwise `|` really can return a
GMP object. The line between the two is whether PHP itself guarantees the result
type, and this note does not move it.

### The stratum split is the issue #260 ruling, unchanged

`Yes → true` / `No → false` say *which* bool and rest on the operands, so they
carry the operands' `min`. `Maybe → bool` is a claim about the operator,
premised on no operand, so it is Verified always. `<=>`'s `int<-1, 1>` floor is
Verified for the same reason and its decided poles carry the operands' `min`.

One refinement the connectives add, and it is §6's rule rather than a new one: a
**short-circuited** operand contributes no stratum, because PHP never evaluates
it and an expression that never runs is not evidence for the verdict. So `$a &&
$b` with `$a` proven falsy takes `$a`'s stratum alone. `xor` never
short-circuits and always takes the `min` over both.

### §6's stand-down clause reaches the value position

§6 already covers "a `&&`/`||` operand the left side short-circuits past". Until
this slice that clause was implemented only for the **condition** lowering, so
`if ($x === 2 && f("bad"))` was silent while `$y = $x === 2 && f("bad");` — the
same test one character of syntax apart — reported inside a call PHP never
makes. The value carrier now records the short-circuited operand's extent and
`mark_dead_span` takes it, closing a live false-positive class. This adds no
rule; it delivers the one §6 already stated to a position that had no
representation to deliver it to.

The ternary half of §6 gained reach the same way: `eval_ternary_fact` had
exactly one caller (the assignment ladder), so the untaken arm of a decided
guard was recorded dead only there. The dump surface and the return-exit reader
now read the same evaluator, and mark the same spans. The marking is correct at
the dump seam rather than merely tolerable — the deadness is a fact about PHP's
evaluation order, not about the seam that noticed it — and it cannot
double-mark: `emit_dumps` gates on `descent.is_none()`, and `in_dead` reads the
record through an `any()` predicate, so a duplicated span decides identically.

### What the truthiness reading may NOT assume

A measurement at PINNED_PHP 8.5.9 refuted the rung this slice was expected to
need. **An object is not always truthy**: a `BcMath\Number` built from the
string `"0"` casts to `false`, and so does a childless `SimpleXMLElement`. So no
"a proven object is `Certainty::Yes`" rung exists, an object operand answers the
`bool` floor, and the eight corpus rows that want `true` for `Number ||
<object>` are declined with that measurement as the reason. The reference
implementation disagrees on those rows; it is wrong about them, and the corpus
agrees with the decline elsewhere — it asserts `bool`, not `true`, for `Number
|| Number`.

Truthiness itself is `Fact::truthy` and nothing else, and the verdicts fold
through `Certainty::and`/`or`/`not`. No second falsiness table exists anywhere
in the family, which is the precedent `php_cast_fact` set for the `bool` cast.

Fixtures: `crates/steins-infer/tests/it/logical_value.rs` (the measured table, the
floor, the object decline, compositionality, the seams, the spaceship),
`crates/steins-infer/tests/it/ternary_value.rs` (the seam agreement leg 1
restored), and the value-position pairs appended to
`crates/steins-infer/tests/it/short_circuit_dead_operands.rs`.

## Note (2026-09-02): §6's short-circuit is one predicate, and a proven absence is a fall-through (issue #630) — PENDING ratification

Recorded here for the same reason the two notes above are: what it settles is
an application of **§6's short-circuit clause** and of **§5's derivation
clause**, not a new rule of either.

### The short-circuit is one predicate, and it decides both answers

`??` evaluates its right side only when the left is unset or null. §6 already
says so, and `coalesce_lhs_proven_present` already decided it — but only for
`mark_dead_span`, in the assignment seam. The evaluator that picks the *value*
asked a different, narrower question: it computed a `settled` flag inside its
array-projection branch and hardcoded `false` everywhere else. So the two
answers could disagree, and did: `'foo' ?? null` was recorded as never
evaluating `null` while its value was computed as `'foo'|null`.

One predicate now decides both, inside the evaluator, which is the ownership
choice issue #625's leg 1 made for `eval_ternary_fact`. The rule is general:
**where a construct's value and its deadness rest on the same proof, the
evaluator that computes the value owns the record.** A seam that reads the
evaluator inherits the marking; the record is idempotent (`in_dead` reads it
through an `any()` predicate), so a second reader can cost a `Span` and never a
verdict.

The predicate keeps its three refusals unchanged, and the third is the one that
matters here: an operand whose fact is `Asserted` never settles. A shape's word
that a key is `Required` is enough to pick a value and is **not** enough to
prove code unreached — so the projection branch's `settled`, which rests on a
shape fact, ends the chain for the value and marks nothing. Reachability stays
proof-only, which is A-G9's corollary applied to deadness rather than to
findings.

### A proven absence falls through; it is not an absence of knowledge

`ShapeRead::DeclaredAbsent` is a proof — a `Sealed` shape's non-field, or a
field the declaration marks `Absent`. PHP's `??` skips such an arm and evaluates
the next one, so the arm contributes **no value** and the chain continues.

Reading that outcome as "the domain cannot spell this arm", which is what
collapsing it into `taken_fact()`'s `None` did, let one provably-missing offset
silence an entire expression. It is the same law §5's join loop already applied
one level up to a provably-*null* arm, and the two are now spelled once:

| arm | contributes | ends the chain |
| --- | --- | --- |
| proven present, non-null | its value | yes |
| proven present, null | nothing (`clear_null` empties it) | no |
| **proven absent** | **nothing** | **no** |
| unspellable | — | the whole expression declines |

A falling-through arm contributes no fact and **still contributes its
stratum**: the absence rests on the base's own fact, so an `Asserted` shape's
word about a missing key cannot buy a `Verified` answer. That is §5's
derivation clause read exactly as written — the result is no stronger than the
weakest arm, including an arm that supplied only a proof of its own irrelevance.

### The base may be a value, not only a shape

A fully literal array binds `Fact::Singleton(Val::Array)`, never `Fact::Shape`.
The projection arm required the latter, so `$array = [1, 2, 3]; $array['string']
?? 0` declined on the base test alone — while `isset($array['string'])` on the
same binding answered `false`, because the `isset` lane reads a literal array
directly. The base is now lifted through `ShapeFact::lift`, the same call the
offset-write barrier uses (issue #327). A witnessed value is strictly more
precise than the shape it lifts to, so reading it through the shape law can only
lose precision, never invent it.

### What this note does not settle

The A-G11 premise ladder is still defined over `(var, VKey)` pairs and a
non-projection arm still drops every accumulated premise. Nothing here extends
the carrier to a path, so a depth-2 offset arm is unchanged and its soundness
argument remains unwritten.

Fixtures: `crates/steins-infer/tests/it/coalesce_value.rs` (the settled rule, the
lifted base, the fall-through, the seam agreement and every control), and the
`??` pairs appended to
`crates/steins-infer/tests/it/short_circuit_dead_operands.rs`.

## Note (2026-09-03): a cast has a floor, `(string)` included, and its stratum splits the same way (issue #626) — PENDING ratification

Recorded here for the same reason the issue #260 and #625 notes above are: what
it settles is an application of **§5's derivation clause** and of the value-seam
floor discipline those two established, not a new rule of either.

Issue #626 brought the cast expression to the value seam. The conversion
semantics were already there — `php_cast_fact` is issue #595's `settype` grid,
`php -r`-measured cell by cell at PINNED_PHP 8.5.9 — and nothing could reach
them: every cast lowered to `ArgValue::Other`, which answers `unknown`. The
slice is a lowering (`ArgValue::Cast`, `SCHEMA_VERSION` 11 → 12), an evaluator
beside `eval_binary_fact`, and the same four seams the comparison node uses.

### The ruling: every cast is total, and `(string)` is not the exception

The issue asked the slice to decide whether `(string)` has a floor, reading the
grid's declined array cell as evidence that it does not. **It has one, and it is
the same total floor the other four targets have.** A cast that produces a value
at all produces a value of its target's base; the only alternative is a thrown
`Error`, which produces no value for anything downstream to be about. Measured
at PINNED_PHP 8.5.9:

| probe | result |
| --- | --- |
| `(string)[1, 2]` | `"Array"` — an `E_WARNING`, not an error |
| `(string)$resource` | `"Resource id #5"` |
| `(string)$objectWithToString` | that method's return, which PHP forces to be a string |
| `(string)new stdClass` | **throws** `Error: Object of class stdClass could not be converted to string` |
| `(int)new ArrayObject([1])` | `1`, with a warning |
| `(bool)new stdClass` | `true` |

So `string` is sound for every `(string)` cast that completes, and `int`,
`float`, `bool` and `array` never even throw.

**The grid's array-to-string decline is untouched by this, and the distinction
is where the floor is minted.** `php_cast_fact` still answers `None` for an
array input under the string target — it refuses to state the *value* `'Array'`,
"right and useless" — so `settype($v, 'string')` on a proven array still keeps
its by-ref invalidation, bit for bit. The floor is a claim about the **operator's
base**, made by `eval_cast_fact` and by nothing in the grid, which is why the
two lanes legitimately differ here: a cast expression has an operator to make
the claim and a `settype` call does not. And the program that wrote `(string)
$arr` keeps being reported — `string.array-conversion` has owned that site since
issue #193 — so stating the base blesses nothing.

### The stratum split is the issue #260 ruling, unchanged

A result that **is** the floor is a claim about the cast operator, owed to no
operand and no docblock: Verified, always. A result the grid computed from the
operand's fact rests on that fact and carries the operand's own stratum, so
`(int)` of an `@param int<5, 10>` stays Asserted and can never premise a
proof-layer finding (ADR-0061 §3). The check is an equality against the floor,
so a grid answer that happens to land on the base — `(int)` of a `string` — is
recognized as the operator's guarantee reached the long way round.

### Two named grid refinements, both measured, both shared by `settype`

* **A string with no numeric prefix casts to the zero it is.** The grid widened
  every non-numeric string to the base, on the ground that reading a leading
  numeric *prefix* is a rule it does not author. Half of that is right. A string
  whose first non-whitespace byte cannot begin a number has an **empty** prefix,
  and PHP writes exactly `0` for it: `(int)` of `'blabla'`, `'  blabla'`,
  `"\tabc"`, `'e5'`, `'_5'`, `''` and `'   '` are all `0`. The whitespace set is
  php-src's own and wider than Rust's `trim_ascii_start` (`"\v5"` and `"\f5"`
  both cast to `5`), so it is spelled out rather than borrowed. The prefix case
  stays declined, and a leading `.` can never be claimed: `(float)'.5abc'` is
  `0.5` while `(int)'.5abc'` is `0`.
* **A narrow int interval enumerates its string spellings.** `(string)` of an
  `int<5, 10>` is one of six literals, which the finite layer holds exactly.
  Capped at `Fact`'s own `CAP` and **declining above it rather than
  truncating** — a truncated `OneOf` is a set the value is not in, which is
  unsound in the one direction that matters, while the predicate is merely
  wider. The width is counted in `i128` so `int<min, max>` cannot overflow the
  count that rejects it.

Both cells live in the grid, so both syntaxes moved: the `settype` fixtures gain
the same rows the cast expression does. That is the property the slice exists to
keep — one grid, two syntaxes.

### What this note declines, each with its reason

* **The float-printing rows.** `(string)` of a float is
  `uppercase-string&non-empty-string` and stays there. A **value**-precise answer
  is `precision`-ini dependent, which the source report for this slice denied:
  at PINNED_PHP 8.5.9, `(string)(1/3)` is `'0.33333333333333'` and
  `(string)(0.1+0.2)` is `'0.3'` — `precision=14` formatting, not
  shortest-roundtrip, which would give `'0.3333333333333333'` and
  `'0.30000000000000004'`. No Rust float→string printer is added; those rows go
  through the sidecar or nowhere.
* **`(object)`, and `(array)` of an object.** `(object)1` writes a `stdClass`,
  which the four-layer domain has no member for, so the cast is not carried at
  all and answers `unknown` rather than a wrong base. `(array)` of an object
  wants PHP's NUL-mangled private/protected key encoding across the inheritance
  chain, a second measured table over a property set that lives in the heap
  store.
* **`(bool)` of a proven object.** Objects are usually truthy but not always
  (the issue #625 note's measurement), and the knowledge that a variable holds
  one lives in `Store::is_exact`, not in a `Fact`, so `Fact::truthy` cannot be
  asked. The `bool` floor answers.
* **`decimal-int-string&non-falsy-string` from a signed int range.** The
  predicate bits exist; `preds_keyword` has no `decimal-int` rung, so a
  perfectly-computed answer spells *wider* than the assertion. That is an
  ADR-0030 vocabulary decision, not a cast one.
* **The truthiness-narrowed `mixed` rows.** `if ($m)` on an untyped parameter
  wants a truthiness refinement on a variable with no prior fact. That is the
  narrowing lane's question; a cast slice building a complement carrier for it
  would be the wrong crate.

Nothing here folds width-sensitive integer arithmetic: `(int)` of a float
truncates through the grid's own `is_finite`-gated reader, `(int)` of an int is
the identity, and `(string)` of an int prints exactly. ADR-0028 §3 is untouched.

Fixtures: `crates/steins-syntax/tests/it/cast_value.rs` (the token map and the
node's totality), `crates/steins-infer/tests/it/cast_value_position.rs` (the
one-grid-two-syntaxes property, the floors, the `(string)` ruling, the two
lanes, the stratum split), the cast-grid unit tests in `coerce.rs`, and the
`SCHEMA_VERSION` round-trip in `crates/steins-db/src/persist.rs`.

## Note (2026-09-04): concatenation has the same floor, and its predicate table is measured, not derived (issue #627) — PENDING ratification

Recorded beside the issue #626 note above, and for the same reason: what it
settles is an application of **§5's derivation clause** and of the value-seam
floor discipline, not a new rule of either.

Issue #627 brought `.` to the value seam. Unlike the cast, the carrier had been
in the IR since issue #59 — `ArgValue::Concat`, lowered structurally and
left-nested — but only `Cx::resolve_literal_under` ever read it, and only when
BOTH operands folded to a literal. One unproven operand and the expression
answered `unknown`, not even the `string` the operator guarantees. The slice is
an evaluator (`eval_concat_fact`) at the same four seams, an interpolation
lowering, and `SCHEMA_VERSION` 13 → 14.

### The floor is the cast note's ruling, unchanged

`.` is total on exactly the operands `(string)` is total on, and for the same
reason. Measured at PINNED_PHP 8.5.9:

```
$ php -r 'var_dump([1,2] . "");'          Warning: Array to string conversion
                                          string(5) "Array"
$ php -r '$f=fopen("php://memory","r"); var_dump($f . "");'
                                          string(14) "Resource id #5"
$ php -r 'echo new stdClass . "a";'       Error: Object of class stdClass could
                                          not be converted to string
```

A concatenation that completes yields a `string`; the only escape is a throw,
which yields no value for a floor to be wrong about. So `string` is the floor
and no `.` answers `unknown`. **The grid's refusal to state `'Array'` stands**:
the operand's string is read through `php_cast_fact`, which still declines an
array input, so the floor is minted by the evaluator as the *operator's* claim
and the value `'Array'` is never spoken.

### The operand columns are read from the cast grid, never restated

Each operand's contribution is `value_operand_fact` composed with
`php_cast_fact(…, CastTarget::String)` — the same table `settype($v, 'string')`
and `(string) $v` read. `int` therefore contributes `DECIMAL_INT.close()` and
`float` contributes `float_string_fact()` (`UPPERCASE ∧ NON_EMPTY`, never
`NUMERIC` because `is_numeric('NAN')` is false, and never a value because the
spelling is `precision`-ini dependent). Three syntaxes, one table, no drift.

### The predicate table, and the two rules the corpus killed

Every cell was brute-forced against the engine over a 62-string corpus — all
3,844 ordered pairs per candidate rule — rather than derived on paper. Four
rules survived:

| bit | rule |
| --- | --- |
| `NON_EMPTY` | `ne(a) ∨ ne(b)` |
| `NON_FALSY` | `nf(a) ∨ nf(b) ∨ (ne(a) ∧ ne(b))` |
| `LOWERCASE` | `lc(a) ∧ lc(b)` |
| `UPPERCASE` | `uc(a) ∧ uc(b)` |

Two did not, and the issue asserts one of them. **`NUMERIC` does not compose**:
`'0' . '-1'` is `'0-1'`, so two numeric — even two decimal-int — operands need
not concatenate to a numeric string, because a decimal-int string may carry a
sign the bitset does not record. **Neither does the array-key-cast pair**:
`'0' . '0'` is `'00'`, numeric but not decimal-int, and `'-' . '9223372036854775808'`
is a decimal-int string built from two operands that are not. phpstan-src's own
`bug-11129.php` agrees on both counts.

What is sound for `NUMERIC` is one-sided and needs the right operand's bytes:
every decimal-int string is an optional `-` then a digit run, so `a . b` scans
under PHP's numeric grammar exactly as `'1' . b` does. `dec(a)` plus
`is_numeric('1' . b)`, asked of the engine's own `is_numeric` for each member of
`b`'s finite value set, decides it. The mirror rung — `'0' . $positiveInt` is
numeric because a positive int prints unsigned — is **not** built: it needs a
sign bit `StrPreds` does not have, and adding one is issue #600's territory with
ADR-0059's Lean lockstep attached. `Refinement` and `StrPreds` are unchanged.

**A consequence worth stating rather than discovering later: the rule does not
survive re-association.** `.` is left-associative, so `$i . '5' . '5'` is
`($i . '5') . '5'`, and the inner result carries `NUMERIC` but *not*
`DECIMAL_INT` — correctly, since `'15'` is a decimal-int string but `'05'` is
not. The one-sided rule needs `dec(a)`, so it cannot fire twice and the chain
answers `non-falsy-uncased-string`. Parenthesised the other way,
`$i . ('5' . '5')`, the right operand folds to the literal `'55'` first, the rule
fires once, and the answer is `non-falsy-numeric-uncased-string`. PHP computes
the same string either way — `1 . '5' . '5'` and `1 . ('5' . '5')` are both
`'155'` — so this is a precision asymmetry, not a correctness one, and the weaker
answer is a widening. Closing it means the sign bit above, not a special case
here.

### The identity is a rung, not a cell

`'' . $x` IS `$x`'s string projection, and the table cannot say so: "empty" is
the *absence* of `NON_EMPTY`, and an implication-closed bitset of positive
literals has no negative literal to express it. So the identity sits above the
table. Without it the two spellings of one law disagree — `$i . ''` kept
`NUMERIC` through the rule above while `'' . $i` lost it.

### The union product is bounded before it is built

`CAP` is 8 and the bound is charged on the **combination count**, before any
pair is concatenated, and it **declines** above it — ADR-0028 §3's ruling for
the issue #74 fold, for the reason that carries over unchanged: a value set
missing a member is wrong, where a predicate is merely wider. Charging it on the
finished list would be a different rule, because an overlapping product collapses
under dedup: `('a'|'aa'|'aaa') . ('a'|'aa'|'aaa')` is nine combinations and five
distinct values, and a post-hoc bound would admit it.

### Interpolation is the same node, and that is what moves the schema

`"a $v"` is desugared concatenation and now lowers to the same left-nested
chain, seeded with `''` so that `"$v"` keeps the string cast `$v` alone does not
have. A heredoc (`CompositeString::Document`) and a backtick string
(`ShellExecute`) deliberately do not lower: the first applies closing-marker
indentation stripping the part values do not record, the second runs a shell
command.

A **prefixed** interpolation declines too — the arm is guarded on
`is.prefix.is_none()`, so `b"x $s"` and `B"x $s"` answer `unknown` where
`"x $s"` answers `non-falsy-string`. PHP treats the `b`/`B` prefix as a no-op
(`b"x y" === "x y"` is `true`), so this is conservative rather than necessary:
the guard exists because the prefix field is open-ended in the parser and a
future prefix that is *not* a no-op would otherwise be lowered as if it were.
Dropping the guard is a one-line change if a row ever wants it.

Legs 1 and 2 are pure inference and move no schema; this lowering is what takes
`SCHEMA_VERSION` to 14, and it is the *under-answer* kind of bump — no
`ArgValue` variant is added or re-ordered, so an old payload still decodes and
merely states something weaker. It is therefore unlike both of the bumps it
follows: #626's 12 misdecodes an old `Other` as a `Cast`, and #649's 13 shifts
every variant index after `StmtKind::While`.

### What this note declines, each with its reason

* **The nine `bcmath-number.php` rows.** Two objects concatenating through
  `__toString`; the object lane's business, and the file gates on PHP ≥ 8.4.
* **The two float literal folds** (`1.0 . 'b'`, `1.0 . 2.0`). PHP's
  float-to-string follows the `precision` ini directive — `(1/3) . ''` is
  `'0.33333333333333'` at the default 14, neither shortest-roundtrip nor
  environment-independent — so no Rust float printer is added. `coerce.rs`'s
  float row already records the same finding.
* **`decimal-int-string&non-falsy-string`.** Computed correctly, spelled wider:
  `preds_keyword` has no `decimal-int` rung, which is the ADR-0030 vocabulary
  decision the cast note routed the same rows to.
* **`literal-string`.** Provenance, not a value property; ADR-0038 excludes it
  and the floor answers the rows that mattered.
* **`.=`.** Still `ArgValue::Other`. Lowering `$s .= $x` as `$s = $s . $x` is
  right for a bare variable and wrong for a by-ref or property left-hand side;
  one nsrt row does not buy that generalization.

Nothing here folds width-sensitive arithmetic: `.` joins bytes and the int→string
direction prints exactly, so ADR-0028 §3 is untouched. The one place it could
have entered — deciding `NUMERIC` for two integers by reasoning about their
magnitude — is exactly the rule the corpus refuted.

### Adding a fact rung moves which lane a fixture observes

Worth recording because the review caught it and the diff did not show it.
`dump.rs` matches `ArgValue::Concat` **above** `Cx::resolve_literal_strat`, and
`eval_concat_fact` projects each operand through `php_cast_fact`, which declines
a float and an array by itself. So every pre-existing refusal fixture that
asserted on the dump surface silently stopped observing `concat_cast` and
started observing the cast grid instead: patching `concat_cast` to admit floats
left `tests/it/concat.rs` entirely green while `strlen("f=" . 1e100)` rendered `103`
against PHP's `10`. `concat_cast` now lives only in the literal lane — argument
position, `switch`/`match` subjects, `in_array` — so the refusals are pinned
there, through a `strlen` observer that folds only on an `ArgValue::Str`. The
general rule for the next slice in this family: when a new rung is wired above an
existing seam, re-derive which lane each existing fixture reaches; a green suite
after the wiring is not evidence that it still pins what its name says.

Fixtures: `crates/steins-infer/tests/it/concat_value_position.rs` (one test per
table cell, each pinned by a rendering only that cell decides; the identity, the
floor's stratum normalization, the cap's decline, the four seams and the
interpolation lowering), `crates/steins-infer/tests/it/concat.rs` (the refusals,
pinned in the literal lane and asserting the widened fact beside it), and the
`SCHEMA_VERSION` round-trip in `crates/steins-db/src/persist.rs`.

## Note (2026-09-27): §6's distribution stops at a later conjunct's write (issue #654) — PENDING ratification

§6 says refinement collection "is already polarity-correct and needs no change".
It is polarity-correct and not sequence-correct: `&&` distributes on the true
side as if every conjunct tested the same env, and PHP evaluates them left to
right. When a later conjunct rebinds a name an earlier one narrowed —
`$x === null && ($x = fetch()) !== null` — the branch sees the written value,
and the earlier refinement describes one that is gone. The walk forgot `$x`
before the branch, as §6's obligation asks, and the refinement then re-minted it
as `null`; `call.on-null` reported on a path PHP enters only with a `Node`.

The rule: **a conjunct whose names a later conjunct may rebind contributes
nothing to the branch.** `a && b` on its true side and `a || b` on its false
side are the two where it bites; the mask is applied on every side, since the
other two distribute nothing. It is applied once, to the condition every branch
applies (`apply_cond_side`: both sides of an `if`, a loop body's entry, a
break-free loop's exit) and to `assert()`'s fall-through, rather than in any one
consumer — the loop entry never runs the `if`'s invalidation step, so a fix
there would have missed it.
What the collectors do with an unmasked condition is unchanged, the DR2 type
vocabulary running first included.

"May rebind" is two sources, both named rather than inferred from a read set:

- **a syntactic write** — an assignment or an increment anywhere in the
  conjunct, a nested call argument included. The lowering records these as a
  `writes` field beside the read sets (`CondOperand::Other`, `CondExpr::Call`,
  `CondExpr::Opaque`), because a read set cannot say which of its names a write
  reached;
- **a reference parameter** — a variable handed to a position a resolved
  function declares `&`, from the project declaration or from either catalog
  witness (the out-parameter rows, and the mined arginfo table for a name like
  `settype` that has no row).

A call the walk cannot resolve — a method, a dynamic call, an ambiguous name —
rebinds nothing under this rule. That keeps the forget-and-re-derive answer the
guard walk always gave (`$x instanceof Node && $this->check($x)` still enters
with a `Node`), and it is a known residual, not a claim that such calls write
nothing.

The same set answers two neighbours. The declared-arm lane a guard call's
`@phpstan-assert-*` tag lifts over the invalidation is not put back over a
rebound name, and `assert()`, whose statement lowers with no invalidation set,
forgets a rebound name before it narrows.

## Note (2026-10-23): §6's "needs no change" is retracted, and the positive class-arm rule is corrected (issue #1086) — PENDING ratification

Two statements of this ADR are corrected by
[ADR-0106](0106-a-condition-narrows-along-its-paths.md), neither a reversal of
a decision.

§6 says refinement collection (`collect_refine`) "is already polarity-correct
and needs no change". The collectors are polarity-safe, not polarity-complete:
each distributes `And` on the then side and `Or` on the else side, and none
contributes anything for `Or` on the then side or `And` on the else side, so
`is_int($x) || is_float($x)` narrows nothing (#1083). That sentence is retracted;
ADR-0106 §2.1 expands such a node into paths, applies each as a conjunction and
joins them, and §4's refusal of `union(A, B)` stands.

Point 2's positive class-arm rule (an arm dies only when it is final or an enum
and is-a is `No`) is right, but `class_covers` implemented it for class, enum,
object and mixed arms only and answered `Yes` for the rest, so an intersection,
a `callable`, a non-empty-mixed or a union arm died under a positive
`instanceof`. ADR-0106 §2.8 states the rule for those arms.

## Note (2026-10-27): an Asserted subtraction records the arms it deleted (issue #1107, run #1114 slice S5) — PENDING ratification

Designed in run #1114, slice S5 (#1107), as decision 9 of #1114 records; landed when that
slice merges. A first design demoted every surviving arm to `Asserted`; the adversarial
review of it (#1125) rejected it, and this note replaces it.

§5 says a finding rests on its premise's stratum, and §2's subtraction preserves the
stratum of every arm it keeps, "so an Asserted arm never launders to Verified". The
dual was missing for one shape. A `@phpstan-assert` is a claim and not a fact the engine
established, yet after `lie($x); $x->zz()` over `TT2|OnlyB` the call was proven
undefined in the default profile although PHP runs it: the lying tag removed `OnlyB`,
which declares `zz`, for nothing. The survivors are the declared type's own arms, so
their stratum is right; what rests on the docblock is the absence of a member that the
deleted arm may hold.

The rule. `subtract_contract_lane_at` records, on each arm an `Asserted` subtraction
leaves, the arm types it deleted (`ContractArm::asserted_deleted`). The record rides on
the arm like its guards: a lane copy carries it, a rebind drops it with the lane, and a
join keeps an entry any side's copy of the arm holds (the union, unlike the meet
`meet_guards` takes: a record only weakens a finding, so a path that may have lied keeps
it). A later `Verified` subtraction that would also delete an entry
clears it, since a runtime test then holds that arm out whatever the docblock said. The
declared-receiver ladder (`judge_arm`) reads the record: an arm the member is absent
from rests on the docblock when a recorded arm may hold the member (a class-like whose
chain does not provably lack it, or an object-ish spelling the lane cannot read). A
method call then routes to the `phpdoc.*` id (`phpdoc.undefined-method`, strict only); a
property read, which has no contract-layer twin, stays silent. The negated scalar path
(`@phpstan-assert !int`) goes through the same `Asserted` entry; a scalar arm has no
members, so it records nothing a member read can hit.

What moves is exactly the finding whose member exists on a recorded asserted-deleted
arm. What keeps the proof id: a member undefined on the deleted arm too; a receiver a
runtime `instanceof` or `assert()` narrows (both stay `Verified`, and a `Verified`
deletion of the recorded arm clears it); an assert that deletes nothing; and a `!int`-style
scalar removal. A join of a side that asserted with one that did not keeps the record,
so a member the deleted arm holds still routes away from the proof id there. A dump of
the narrowed variable is unchanged, because no arm's stratum moves.

The record routes a finding and nothing else. The `method_exists` dead-arm decision and
the fold of a `method_exists`/`is_callable` test read the arms' own chains and ignore
it: "this arm lacks `zz`" is a fact about the arm, so a guard such as
`lie($x); if (method_exists($x, 'zz')) { $x->zz(); }` stays silent.

Known gap (#1144): a runtime test other than `instanceof`, such as `method_exists`
deleting arms through `delete_contract_arms`, leaves the record in place. The effect can
only keep a finding weakened (`phpdoc.*` or silent), never add one.

An `assert()` statement is unaffected: it stays `Verified` (the 2026-07-25 amendment,
#1095), and so does an `instanceof` guard. See
[ADR-0106](0106-a-condition-narrows-along-its-paths.md) §2.2, whose envelope path
(`-if-true`, `-if-false`) reaches the same subtraction.

## Note (2026-12-08): A11 is ADR-0049's (issue #1163)

Code and documents have cited the catalog version-skew demotion as "ADR-0052 amendment
A11". Its text is ADR-0049's A11 (point 8, with this ADR's §2 and N4 as the consumers it
governs), and its amendments are there: 2026-12-06 (a verdict, not a lane) and 2026-12-08
(the pin is the verified window 8.4 to 8.6). Read a citation of "ADR-0052 A11" as that one.
