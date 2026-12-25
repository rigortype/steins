# Finding breadth: undefined symbols, arity, offset access as absence proofs

Every landed id proves a *presence*: a known value meets a known contract
and breaks it — one witness suffices. The ROADMAP gap-1 family (a checker
silent on `$foo->tyop()` is not adoptable) makes *absence* claims: a
symbol defined nowhere, a required argument never passed, a key no
execution put there. Absence inverts the evidence rule — presence needs
one fact, absence needs closure over every place a witness could hide.
This is ADR-0043's is-a discipline generalized: **definite No only under
complete enumeration**; every ladder below is that sentence applied to a
different universe. Runtime semantics were verified against PHP 8.5.8
(`php -r`), not recalled; the verified tables are normative for the
message register.

1. **Two existence oracles; the catalog is never one.** Existence closure
   draws on (a) the *textual universe*: the project index over project +
   vendor-as-source (ADR-0015), which collects declarations at any
   nesting depth — a `function_exists`-guarded polyfill body is a
   definition site, so a conditionally-defined name is never Absent, and
   duplicate FQNs are `Ambiguous` (both are silence, ADR-0046's
   definition-havoc absorption); and (b) the *runtime boot surface*: the
   sidecar asked on the project's own PHP (ADR-0004 ask-the-real-thing)
   whether a name exists among builtins and loaded extensions —
   `reflect(target)` with a structured not-found result (ADR-0024's
   surface; no new protocol method), which is also what finally closes
   the extension-symbol Unknown-silent gap for this family. The builtin
   catalog is *rejected as an absence oracle*: `foldable`/effect-label
   entries are curated seedings and the 352-entry hierarchy enumerates
   ancestry, not the function namespace — "not in catalog" proves
   nothing. Without a sidecar, the sound subset (ADR-0004) keeps
   `call.undefined-function` and `class.undefined` silent, and the
   coverage posture says so.

2. **The runtime-definition dam** (ADR-0046 applied checker-side).
   Verified: `eval` defines functions and classes at runtime; so does an
   include the analysis cannot see into. Therefore function- and
   class-absence claims are dammed by the universe's dynamism sites —
   the already-lowered `DynamismSite` set: any `eval`, any non-vendor
   include whose path is unproven or proven out-of-universe (the vendor
   presumption of ADR-0046 §2 carries over verbatim), plus a
   `class_alias` whose class names are not known at compile time — a
   runtime name mint the reference scan cannot resolve. *Amended
   (issue #36): the compile-time set is string literals **and the
   `X::class` constant**, which since PHP 8.0 is a plain compile-time
   string the compiler resolves — no autoload, no runtime lookup, and
   `X` need not exist. Reading it as a runtime mint was a defect, not a
   conservatism: because the dam fact is consumed as the universe-wide
   `is_clear()`, a single vendored `class_alias(Thing::class, 'Legacy')`
   silenced the existence family for every file in the project.
   `X::class` is resolved through the file's `use` imports and namespace
   before it becomes an edge key — unlike a literal, which PHP takes as
   a runtime FQN written out in full. `self`/`static`/`parent::class`
   and every genuinely computed name still dam.* Compile-time
   `class_alias` arguments instead contribute alias edges to the index.
   Code-generating autoloaders need no separate analysis: generating a
   class requires `eval` or an out-of-universe include, so the dam
   already catches them — one mechanism, not two. The dam is
   whole-universe in v1 (checker-side region scoping is exactly
   ADR-0047 §9's deferred promotion of the region map into engine
   config; when that lands, damming adopts nameability scoping
   unchanged). The ADR-0046 **vouch valve extends to the checker**: a
   vouched dynamism site lifts the dam, and the run's claim downgrades
   visibly — findings unlocked by vouches ride the user-assertion
   stratum (ADR-0037) and the report/doctor posture says "conditional on
   N vouched dynamic-code exemptions"; silent promotion to the proven
   stratum is rejected. **The immunity asymmetry is the design's core
   yield**: PHP cannot reopen a defined class — no runtime construct
   adds a method to a class the index resolved — so *method*-absence
   claims need no dam at all; only symbol *existence* is dammed.
   *Amended 2026-07-24 (A2): scoped, not revoked — the immunity holds
   only for chains of unconditional top-level declarations with no
   runtime-surface homonym and no alias/decl collision.* The
   family's strongest id is therefore the one legacy code needs most.

3. **`call.undefined-function`** — all four legs, or silence: (a) every
   candidate FQN the reference can denote under PHP resolution order
   (`use function` import; `NS\name`; global fallback) is `Absent` —
   not Ambiguous, not builtin-shadowed; (b) the sidecar answers
   not-found for every candidate on the project's own PHP; (c) the dam
   is clear or vouched; (d) the call is a real call (first-class
   callable syntax, `$fn()`, `call_user_func` shapes are out of scope —
   the closure-wave and value lanes own those). Verified consequence
   claimed: fatal `Error: Call to undefined function f()`.

4. **`call.undefined-method`** — the closed-world flagship, dam-free
   (point 2): (a) receiver class **proven** — heap exact class
   (ADR-0036), `new`, or proven propagation; declared-only receivers go
   to point 8 *(amended 2026-07-24, A1: proven means `class_exact`;
   `$this`-derived receivers are membership facts and route to point
   8)*; (b) hierarchy completely enumerated per ADR-0043 §3
   (every ancestor edge resolved in-project or in the builtin
   hierarchy); (c) the method absent — case-insensitively, verified —
   from every class in the chain; (d) **no `__call` anywhere in the
   chain** (verified: it swallows any name — no error); (e) **no trait
   use anywhere in the chain**: the is-a oracle rightly ignores traits
   for ancestry, but traits add *methods*, so method-absence forces
   Unknown on any `uses_traits` class until trait flattening exists
   (deferred-with-design, one line: flattening is name-set union at
   class-lowering time, conflict-resolution rules and all, and nothing
   here blocks it); (f) every chain class is project-defined — a chain
   reaching a builtin ancestor waits for the sidecar reflect slice to
   enumerate that class's method surface (M2 gap 7), Unknown-silent
   until then. Static calls `Foo::bar()` share the id and ladder with
   `__callStatic` in place of `__call`; the class is textual, so no
   receiver proof is needed; `self`/`static`/`parent` stay unlowered
   and silent (ADR-0043 §1). Verified consequence claimed: fatal
   `Error: Call to undefined method C::tyop()`. Calling an instance
   method statically (`Error`, verified) is an adjacent deferred id,
   one slice behind this machinery.

5. **`class.undefined`** — only at positions verified to hard-error:
   `new`, static method call, class-const fetch, static property fetch
   (`Error: Class "X" not found`). *The position list in this point is
   superseded by the A15 amendment (2026-08-08), which adds inheritance,
   `catch` and native type declarations; the ladder below stands.*
   Explicitly **not** findings, per the
   verified table: `instanceof` an undefined class evaluates `false`
   (feeds branch analysis as a value fact instead); `catch` of an
   undefined class matches nothing and errors nothing; `X::class` has
   been a plain string since 8.0; an undefined class in a *type
   declaration* never errors at the declaration — the call site fails
   as an ordinary `TypeError`, which the existing acceptance lane may
   some day prove, and a declaration-coherence lint here is refused
   (ADR-0030 silences §2). Ladder: index Absent (alias edges included)
   + absent from the builtin hierarchy + sidecar not-found + dam clear
   or vouched. One verified trap is a ladder leg of its own: lowering
   collects classes, interfaces, and enums but **not traits**, and a
   static method call through a *trait* name runs (deprecated, not an
   error) — so the closure set is the class-*like* name set, traits
   included; trait names enter the index (as names, not yet flattened
   members) before this id fires. Abstract-class and interface
   instantiation (both fatal
   `Error`, verified) are adjacent ids reachable trivially once this
   resolution lands — deferred one slice, not designed away. So is
   `new` on a trait name (fatal `Error: Cannot instantiate trait`,
   verified — a distinct claim, hence a distinct message, never folded
   into `class.undefined`).

6. **Arity** — the verified PHP 8.5 table is the spec, and it is
   asymmetric: *too few* to a userland function is always
   `ArgumentCountError` (strict_types-independent); *too many* to a
   userland non-variadic is **silent at runtime** (extra args are
   simply ignored) and therefore **never a finding** — the ADR-0002
   consequence pattern verbatim, whatever PHPStan reports; internal
   functions throw `ArgumentCountError` in *both* directions
   (`strlen("a","b")` verified); an unknown named argument is a fatal
   `Error` on non-variadics while a variadic silently collects it
   (verified: `fv(x: 1)` → `{"x":1}`); a named argument overwriting a
   positional is a fatal `Error` (deferred id, one line). Initial ids:
   `call.too-few-arguments`, `call.too-many-arguments` (internal
   targets only, by semantics), `call.unknown-named-argument`.
   Provability: a uniquely resolved target with ground-truth signature
   — user functions from the index; **methods only under a proven
   exact receiver**, because the declared-receiver variant is not
   merely contract-conditional but *unsound*: verified, an override may
   add optional parameters (`P::m(int $a)` / `Q::m($a = 0, …)`), so
   `$p->m()` on a declared `P` holding a `Q` satisfies the contract
   and runs — a finding there is a false positive, refused outright,
   not deferred. Static calls are textual-exact and qualify. Internal
   targets take their arity from sidecar reflection of the project's
   own PHP (version-dependent signatures are never recalled from
   memory or catalog), so the internal arm ships with the reflect
   slice. Call-site conditions: no argument unpacking (`...$args`
   makes the count unproven; counting proven `Singleton` arrays is
   deferred, one line), named-argument binding fully resolved against
   the target's parameter names. Claimed consequences: the verified
   `ArgumentCountError` / `Error` messages.

7. **Offset access** — verified severity table: reading a missing array
   key is `E_WARNING` ("Undefined array key k") yielding `null`; an
   uninitialized string offset is `E_WARNING` yielding `""`; an offset
   read on `null`/`int`/`float`/`bool` is `E_WARNING` yielding `null`;
   an offset read on a non-`ArrayAccess` object is a fatal `Error`; a
   string-typed key on a string is a fatal `TypeError`. **Decision: a
   proven `E_WARNING` is proof-layer reportable.** The zero-FP identity
   is a bar on *certainty*, not a floor on *severity*: the claim ("this
   read provably emits Undefined array key 0 and yields null") is
   exact, runtime-observable misbehavior; PHP itself promoted these
   notices to warnings in 8.0; and the poisoned `null`/`""` routinely
   chains into a fatal the engine can also prove (the conformance case
   `assertions_assert_non_empty_list` returns the `null` from an
   `: int` function). The message register
   carries the runtime consequence verbatim so severity is never
   ambiguous to a reader.
   *Amended — the warning-handler posture is a pseudo-constant setting*
   (ADR-0037 §2 family, ask-the-real-thing config edition): what a
   warning *does* is decided at bootstrap by the installed error
   handler, so `[runtime] warning-handler = "abort" | "null"` declares
   it. Default **"abort"** — the realistic-application assumption
   (owner-confirmed): handlers convert warnings to exceptions or
   terminate, so a proven `E_WARNING` is a proven runtime break and the
   proof-layer placement above needs no further argument. Under a
   declared `"null"` posture the application tolerates the warning and
   continues: the warning-backed findings leave the proof surface
   (ADR-0050 layer demotion, not deletion), and the documented
   `null`/`""` results become the propagated values
   (deferred-with-design — value-side adoption needs its own triage). Ids: `offset.missing` (key provably absent
   from a proven container value) and `offset.on-unsupported` (proven
   non-offsetable base: the object case is `Error`-grade, the
   scalar/null cases warning-grade; `call.on-null`'s discipline, same
   family shape). Provability is **value-domain evidence only** in v1:
   a `Singleton` container is the whole value, so key absence is
   definite — including `Singleton([])` produced by an `=== []` guard;
   a `OneOf` fires only when every member lacks the key; `Refined`
   non-empty-list proves offset 0 *present* (silence, never a
   finding); `General` is silent. This is what closes
   `assertions_assert_non_empty_list`: the `=== []` branch fires, the
   declared-`list<int>` read of unknown emptiness stays silent with no
   narrowing machinery required. `ArrayAccess` receivers are silent
   (`offsetGet` is arbitrary code). Writes are silent (writes create
   keys; string-offset writes pad). Declared-shape claims (`array{…}`
   as a sealed key set, ADR-0030 registry 2 / #14939) are the phpdoc
   lane and are deferred-with-design: they need the sealed/unsealed
   marker surfaced through lowering and belong with the contract
   family's tripwire discipline, not this opening.
   *Amended (2026-10-03, issue #931): the table above is the plain
   read's.* A destructuring source is a different operation with its
   own version-keyed rule — A24.

8. **The declared-receiver lane: `phpdoc.undefined-method`** (contract
   layer — the paired-id precedent of `type.property-mismatch` /
   `phpdoc.property-mismatch`, and the family prefix is what M2 layer
   separation filters on). When the receiver type is a phpdoc contract
   narrowed by branch analysis (the conformance shape: `User|Guest`
   minus `instanceof User` leaves `Guest`), the claim is conditional on
   the contract — but *conditional is not enough*: a subclass of the
   declared class also satisfies the contract and may define the
   method, and `eval` can mint such a subclass. So the ladder adds
   **descendant closure**: every remaining union member is `final`
   (immune — extending a final class is fatal), or its project-wide
   descendant set is completely enumerated *and* the dam is clear;
   plus the point-4 legs (chain closure, no `__call`, no traits,
   project-defined chain). Arity has no such lane at all (point 6's
   unsoundness). This is what closes `assertions_instanceof_narrowing`
   — its `Guest` is `final`, exactly the immune case. The id
   interlocks with the M1 narrowing queue: instanceof-subtraction over
   declared unions is what produces the narrowed receiver, and neither
   side ships without the other.

9. **Register and messages.** New ids, all `family.rule-name`
   (ADR-0022), appended to `DIAGNOSTIC_IDS`, prefix-suppressible
   (`call.*` now spans presence and absence claims — acceptable, prefix
   semantics are deliberately coarse): proof layer —
   `call.undefined-function`, `call.undefined-method`,
   `class.undefined`, `call.too-few-arguments`,
   `call.too-many-arguments`, `call.unknown-named-argument`,
   `offset.missing`, `offset.on-unsupported`; contract layer —
   `phpdoc.undefined-method`. Messages speak PHP's own verified
   phrasing first, closure evidence second, e.g.: `call to undefined
   function App\tyop() — not defined in the project, not on PHP 8.5.8
   (32 extensions)`; `call to undefined method Order::tyop() —
   hierarchy fully enumerated (Order → AbstractOrder), no __call`;
   `too few arguments to format(): 1 passed, 2 required — provable
   ArgumentCountError`; `offset 0 provably missing — $values is [] on
   this path; reads null with "Undefined array key 0"`. Familiar
   spelling is the ADR-0030 governing rule; the evidence clause is the
   Steins differentiator and doubles as the triage handle.

10. **Rollout: staged opening under the gate discipline** (ADR-0043 §5
    precedent, plus the descent guard-blindness lesson inverted for
    absence: a walk that misses one silence condition *manufactures*
    certainty, so every ladder leg ships with a fixture proving silence
    when that leg fails — the silence matrix is written before the id
    fires). Stages, each boundary fp-gate + conformance verified:
    (S1) groundwork, zero behavior: sidecar existence surface,
    checker-side dam aggregation over `DynamismSite`, literal
    `class_alias` edges, trait names into the class-like index, ids
    registered but never emitted;
    (S2) `call.undefined-method` — dam-free, the resolution and is-a
    machinery already exist — with verbatim corpus triage;
    (S3) `offset.missing`/`offset.on-unsupported` on value evidence;
    (S4) `call.undefined-function` + `class.undefined` — the FP-risk
    hotspot: opened in **measurement mode first** (counted, not
    printed), every finding class triaged verbatim (5-sample minimum),
    true positives pinned as `EXPECTED_PROOF_FINDINGS` rows before any
    promotion to firing;
    (S5) arity — userland `too-few`/`unknown-named-argument` first,
    internal arms after the reflect slice;
    (S6) `phpdoc.undefined-method` with the contract families' tripwire
    management, sequenced with the narrowing queue. Expected corpus
    impact is **unknown until measured, and saying otherwise would be
    an impression, not a number** (the M1 exit criterion demands the
    number); the falsifiable prediction to judge the design by: the
    pinned OSS packages are largely dynamism-free, so S4 fires there,
    while the legacy monorepo stays dammed for S4 until vouches or
    ADR-0047 region scoping — if S2 also yields nothing there, the
    design's core-yield claim (point 2) was wrong and gets revisited.
    Replayability (ADR-0048): every oracle here is a query answer
    (index, hierarchy, sidecar, dam state as a whole-universe input) —
    no mid-walk cross-scope coupling, no ordering dependence, and the
    dam is recomputed per run like any other fact of the universe.

11. **What stays out, anchored**: maybe-undefined method on a union
    that merely *includes* a lacking class — worst-case
    maybe-reporting, refused (ADR-0002, ROADMAP won't-build);
    possibly-missing offset on `General` maps/lists — same anchor;
    too-many arguments to userland — runs clean, never a finding
    (point 6; at most a future policy profile); undefined classes
    referenced only in phpdoc — the contract is unverifiable, so the
    contract stays closed and silent (`contract_touches_class`), a
    coverage-posture surface for `doctor`, never a finding
    (declaration-coherence refusal, ADR-0030 silences §2); the
    undefined-*property* family — verified warning-grade like offsets,
    but dynamic properties, `#[\AllowDynamicProperties]`, `__get`, and
    `stdClass` make its closure ladder a design of its own,
    deferred-with-design; `readonly`/`unset` offset-existence
    interactions with the heap — deferred until the object-shape work
    needs them.

## Amendment (2026-07-24): audit-hardened ladder legs

Source: the pre-implementation soundness audit
(`docs/notes/20260724-adr0049-0052-soundness-audit.md`; gaps G1–G7,
hardenings M1–M5, cited below by those names; line citations there are
at commit `2be9a14`). Every leg here is **normative** — it joins the
ladder it anchors to and ships under the point-10 discipline (the
silence fixture is written before the id fires). The audit's
confirmed-sound items (C1–C8) change no text; every new closure walk
specified below copies the C1 standard (the landed is-a oracle's
completeness bookkeeping: unresolvable or Ambiguous nodes taint
closure, cycles terminate via the seen-set, case folding matches the
engine).

**A1 (points 4a, 8; G1) — `$this` is membership, not exactness.**
"Receiver class proven" requires an *exactness-bearing* heap fact: the
heap object carries a `class_exact` bit — true for `new` and for
clone-of-exact; true for the `$this` seed only when the enclosing class
is `final` or the descent context carries exactness; false otherwise,
because the runtime object under `$this` may be any descendant, and
plain aliasing (`$u = $this`) or `clone $this` must not launder the
enclosing class into exactness. An inexact receiver **never** satisfies
point 4a: the claim routes to point 8's declared-receiver ladder
(descendant closure, dam included, contract layer) or stays silent. The
membership direction stays sound and usable — `is_a(lower_bound, T) =
Yes` holds for every descendant; only the No side and every
definite-No consumer require the bit. FP prevented (live — the audit's
13th FP class): the template-method shape, `$u = $this;
$u->handle();` in `Handler` reported as `undefined method
Handler::handle()` while the runtime object is a `MailHandler` that
defines it. The carrier fix (the bit plus its four `class_of`
consumers) is already queued as its own slice; the audit's first two
counterexamples join the current fp-gate independent of S2.

**A2 (points 2, 4; G2) — dam-freedom scoped to unconditional,
homonym-free, unambiguous chains.** Point 2's immunity sentence ("PHP
cannot reopen a defined class") is true of the *bound* class; the
ladder's method list comes from the indexed *textual* declaration, and
three legs now guard the identification of the two:
   (i) *Conditionality.* Lowering records `conditional: bool` on class
   declarations (true when nested under anything but a plain
   namespace/program node). A chain containing a conditional
   declaration **re-dams the claim** — dam clear or vouched required —
   because a guarded declaration leaves *which* definition bound to
   runtime load order (the fallback-stub shape: `if
   (!class_exists(…))` beside a dam-site include that defines the real
   class with the "missing" method). Dam-freedom survives only for
   chains of unconditional top-level project declarations — which
   legacy classes overwhelmingly are, so the point-2 core-yield
   prediction stands.
   (ii) *Runtime-surface homonyms.* Any chain FQN that the runtime
   boot surface also knows as a builtin/extension class-like forces
   Unknown: the textual twin (polyfill/stub packages vendored as
   source, ADR-0015) may be dead code shadowed by the loaded extension
   class — a variant with no dam site at all; points 3/5 already carry
   the builtin-shadow guard that point 4 lacked. **Divergence
   from the audit, recorded:** the audit defers this leg to the reflect
   slice and offers "FQN present in the builtin hierarchy table ⇒
   silent" as the pre-reflect approximation. Rejected as the normative
   form: the leg's load-bearing direction is permissive — firing
   requires the name be *absent from the boot surface* — and absence
   from the 352-entry hierarchy table proves nothing (point 1's own
   dictum: the catalog is never an absence oracle). The homonym
   question is an *existence* question, and the S1 sidecar existence
   surface (point 1 oracle (b)) answers it — so the leg consumes that
   surface from S2 on, one cached not-found per chain class, with no
   wait for the reflect slice's full method enumeration. Consequence,
   stated honestly: **without a sidecar, `call.undefined-method` is
   Unknown-silent like points 3/5** — the ADR-0004 sound subset now
   covers the flagship, because the homonym question has no textual
   answer. Table presence remains a valid extra silence (a subset of
   the sidecar's answer); it is never a firing license.
   (iii) *Alias/decl collision.* A compile-time `class_alias` edge colliding
   with a textual declaration of the same FQN — or two alias
   edges for one name — is `Ambiguous`: existence present, identity
   unresolved; method-absence and point-8 closure treat it as any
   Ambiguous node. Stated in S1 beside the alias-edge machinery.

**A3 (points 4, 6, 10; G3) — enums are Unknown until their methods are
lowered, and the reflect slice's gate says so.** Enum lowering today
drops method bodies *and* the trait-use marker; every enum chain
reaches the builtin `UnitEnum`, so point 4f silences by accident. Two
deferrals — enum method lowering (ADR-0043, deferred with the
method-transform stage) and builtin-ancestor enumeration (point 4f,
waiting on the reflect slice) — are individually safe and **jointly
unsound**: the reflect slice would make the enum chain "fully
enumerated" over an empty method list, and every enum method call plus
the engine-provided `cases()`/`from()`/`tryFrom()` (textless in any
source) reports undefined. Normative now: `is_enum` with
enum-methods-not-lowered (today: every enum) ⇒ Unknown for
method-absence (point 4) and arity (point 6), independent of what the
chain enumeration says; and the reflect slice's gate carries the
written precondition *complete enum lowering — method bodies, the
trait-use marker, and the engine-provided statics sourced from the
sidecar surface, never the textual index*. The bomb and the unlock
that arms it are now recorded in the same place.

**A4 (point 8; G4) — the descendant closure's enumeration legs.** The
closure enumerates over *declarations*, not the deduped index — both
halves of an Ambiguous-FQN pair count as potential descendants; parent
matching follows compile-time `class_alias` edges (`class B extends
LegacyName` beside `class_alias('T', 'LegacyName')` makes B a
descendant of T); and when the union member is an interface, the edge
set includes `implements`, interface-`extends`, and enum-`implements`.
Anonymous classes are invisible to the class index as lowered, so v1:
the presence of any anonymous class whose extends/implements edge
resolves to a union member — or is Unknown against one — is itself a
closure obstacle ⇒ Unknown. FP prevented: `new class extends Report {
public function toPlainText() … }` invisible to a "completely
enumerated" descendant set of `Report`. Recorded refinement: edge-only
lowering of anonymous classes (parent/implements refs plus member
names, no FQN), which shrinks the obstacle to actual edge matches.

**A5 (point 2; G5) — "proven to resolve in-universe" defined
strictly.** Only **absolute** literal include paths and
`__DIR__`-anchored concatenations qualify as provable-in-universe; a
bare relative literal (`include 'config.php';`) is **Unproven — a dam
site**. Runtime resolution of a relative path is `include_path` → the
including script's directory → CWD (verified on PHP 8.5.8 by
elimination; see the auto-ADR log entry of 2026-07-24), so
directory-relative belief is unsound in both directions: a same-named
in-universe neighbor makes the dam believe the universe closed while
runtime loads an out-of-universe twin defining symbols the scan never
sees. Also verified: a `./`-prefixed literal resolves against **CWD,
not the including file's directory** — `./` does not anchor, so
`./`-literals are Unproven exactly like bare relatives.
Recorded opt-in refinement: a `[runtime] include-path` pseudo-constant
(ADR-0037 §2 family) declaring the boot truth re-qualifies relative
literals against the declared path, modeling the verified three-step
order. The audit notes the same under-damming is latent in the
landed transform-side benign-include oracle; the checker dam and the
transform oracle take the corrected rule from one shared judgment.

**A6 (points 3, 5; G6) — the existence oracle records its SAPI.**
"The project's own PHP" is not one function table: the sidecar runs
CLI, production runs FPM/Apache, and per-SAPI ini files load different
extension sets. Legs: (i) the coverage posture records the sidecar's
SAPI, and existence claims are honest to it; (ii) a curated
SAPI-provided symbol set (`fastcgi_finish_request`, the `apache_*`
family, `litespeed_*`, …) is **never Absent** while the serving SAPI
is undeclared — FP prevented: `fastcgi_finish_request()` reported
undefined by a CLI sidecar though defined in every environment that
executes the path; (iii) `[runtime] sapi` (ADR-0037 §2 family)
declares the serving surface and unlocks the curated names against the
declared truth. The same reasoning covers extension classes loaded by
only one SAPI's ini under point 5.

**A7 (point 7; G7) — the read-context whitelist.** The severity table
is per-operation; the ladder is now too. `offset.missing` fires
**only** in: plain rvalue reads (return operands included), argument
positions whose parameter is proven non-by-ref on a *resolved* target,
and `foreach` subjects. Every other context is a silence leg with one
pinned fixture each: `isset`/`empty`/`??`/`array_key_exists`/`unset`,
write positions (assignment targets, autovivifying nested writes,
`&$a[k]`, `list()`/foreach-list targets), by-ref argument positions,
and **any argument of an unresolved or unreflected callee** —
by-ref-ness is unknowable there, and `f($a[0])` into `function
f(&$x)` autovivifies silently at runtime. Compound assignment is
**whitelist-eligible**: verified on PHP 8.5.8, `$a[0]++`,
`$a[0] .= …`, and `$a[0] += …` on a missing key all emit the
Undefined-array-key warning (the read half fires before the write
half creates the key), while `$a[0] ??= …` is silent and joins the
isset-family silence leg (auto-ADR log, 2026-07-24). Unverified
contexts default to silence.

**A8 (points 3, 5; M2) — the reference form must be fully resolved.**
PHP's relative form `namespace\foo()` / `new namespace\Bar` has no
lowered ref kind today and would resolve to a doubled prefix
(`Ctx\namespace\foo`) — Absent by construction, an FP-manufacturing
bug the moment points 3/5 fire. Lowering gains a distinct Relative ref
kind, normalized against the enclosing namespace, **before S4**; the
point-3 ladder gains the leg "the reference form is fully resolved",
and until the kind exists, any reference lowering to a raw
`namespace\`-headed name is Unknown-silent.

**A9 (family-global; M3) — monkey-patch extensions void the family.**
If the sidecar's loaded-extension list contains a runtime-redefinition
extension (`uopz`, `runkit7`, `Componere`), every id in point 9 —
including point 8's final-immunity leg, since finality itself stops
binding — is Unknown-silent, and the coverage posture names the
extension. One lookup against the point-1 oracle; these are dev
tooling in practice, so the posture will rarely fire in anger, but
with any of them loaded no absence claim holds.

**A10 (point 7; M5) — one key canonicalization, both sides.** The
read-side key lookup reuses the engine's array-key canonicalization
exactly as landed on the write side (`php_canonical_int_string`
semantics: `"5"` → 5; `"05"`/`"+5"`/overflow stay strings; bool → int;
null → `""`; finite floats truncate) — the same shared helper, never a
parallel comparison, so `$a = [5 => 'x']; $a["5"]` is present, not
missing. String-numeric keys and negative offsets behave per the
landed lowering and the verified table; if negative string offsets
enter scope they get their own verified row first.

**A11 (point 8, ADR-0052 §2/N4; M1) — version-skew demotion for
catalog-backed is-a.** The builtin hierarchy table is mined at a
pinned php-src version; when the sidecar-reported PHP minor differs
from the pin, catalog-backed is-a verdicts consumed for **arm
deletion** (ADR-0052 §2's class arms: the positive-branch final-arm
`No`, and any negative-branch `Yes` riding a catalog edge) and for
point 8's descendant closure **demote to Unknown** — the arm and the
claim survive. A skewed edge set can fake No-under-closure where truth
is Yes, wrongly delete a final arm, and manufacture
`phpdoc.undefined-method` on the wrongly narrowed receiver.
`class.undefined` is already double-locked by its sidecar leg; the
narrowing arms were not, and now are. Recorded refinement: per-minor
table generation selected by sidecar version; blanket demotion is v1.

**Sequencing (point 10, restated with the audit's consequences).**
Before S2: A1's carrier fix, A2's three legs, A3's silence condition,
and ADR-0052's N2 (the checked stratum bit — see that ADR's amendment;
every S-slice consumes env facts). Before S3: A7, A10. Before S4: A5,
A6, A8, plus measurement mode as designed. Before S6/N4: A4, A9, A11.
The reflect slice carries A3's precondition in its own gate. Every
"verify against PHP 8.5" above goes through `php -r` before its leg is
worded — never recall.

## Amendment (2026-07-26): the next-int rule is a project property

*A12's rule statement and its pre-8.3 column are superseded by the A22
amendment (2026-09-26): no supported minor floors a literal's next key
at `0`, and the 8.3 boundary is real only for an append onto an array
that began as `[]`. A12's machinery — the minor as a parameter, the
straddling range that declines — stands and now serves the append
index.*

Source: found while landing issue #39 (array literals as fold
arguments, commit `7c38323`) and **not** caused by it — the fold path
sends raw entries to the sidecar and lets the runtime assign keys, so
folded values were always right. The divergence was on the Rust side,
in `steins_syntax::normalize_array` and its consumers. Normative, and
sequenced before any further consumer of a lowered array key.

ADR-0028 §3 already named the hazard from the other direction — the
wire format hands absent keys to the project's own PHP precisely "so no
array rule is reimplemented in Rust to be wrong about later." A12 is
that principle applied to the Rust side, which had reimplemented one.

**A12 (A10's companion; ADR-0011, ADR-0052 A11) — the next-auto-index
rule follows the project's PHP minor, and declines when that minor is
unknown.** PHP 8.3 changed the edge case for an omitted key after a
negative one: before 8.3 the next auto-index floored at `0`, so
`[-5 => 'a', 'b']` put `'b'` at `0`; from 8.3 it is one past the
largest integer key seen, negative or not, so `'b'` lands at `-4`.
Witnessed, never recalled — `php -r 'var_export([-5=>"a","b"]);'` on
PHP 8.5.8 prints `-5, -4`; the same probe pins that the index tracks
the running **max** and never moves backwards (`[3=>a,-5=>b,c]` → `4`),
that a duplicate key still counts toward it (`[5=>a,5=>b,c]` → `6`),
and that auto keys climb back out of the negatives
(`[-5=>a,b,-1=>z,c]` → `-5,-4,-1,0`). `normalize_array` implemented the
pre-8.3 rule while `PINNED_PHP` is `(8, 5)`.

The fix is not "use the 8.3 rule". ADR-0011's floor is **8.1**, so both
rules are live across the supported range — 8.1/8.2 take the floor,
8.3/8.4/8.5 take max+1 — and following the catalog pin unconditionally
would be wrong for two of the five supported minors, which is not a
fringe skew. The rule is therefore selected from the project's own PHP
minor, the same `Folder::php_minor()` input A11 consumes.

Where A11 must **demote blanket-wise**, A12 resolves **exactly**, and
the difference is principled: A11's builtin hierarchy table is mined at
one php-src version and the *other* version's table is unknowable, so
any skew poisons every catalog edge. Here both rules and the exact
changeover version are known, and the ambiguity is a narrow, purely
syntactic property of a single literal — an omitted key falling where
every integer key seen so far is negative
(`next_int_is_version_dependent`). So:

- **minor reported** → that minor's rule, proven, no widening. This is
  the default configuration: the sidecar is default-on (ADR-0004).
- **minor unknown + version-independent literal** → proven. The two
  rules agree, so no version input is needed. This covers every literal
  without negative integer keys, i.e. essentially all of them.
- **minor unknown + version-dependent literal** → **unproven**.
  `normalize_array` returns `None` and the consumer drops the fact.

The third leg is the load-bearing one. A guessed key is not a cosmetic
error: `===` and `==` compare key order and key sets, so a wrong key is
a wrong identity verdict — a proof-layer premise (ADR-0002, ADR-0037),
not a diagnostic detail. Dropping the fact is the zero-FP side; A11's
"unknown minor means no detectable skew, trust the pin" default is
*not* inherited here, because unlike a catalog edge the divergence is
detectable per-literal, so there is no reason to guess.

**Consumers.** The inference walk carries the minor on `Cx` already
(A11's plumbing) and threads it to `val_of`/`singleton_fact`, the
`===`/`==` evaluators, condition refinement, and `resolve_cval`.
Diagnostic **rendering** is explicitly exempt: `ArgValue::render()` is a
config-free `&self` surface with wide reach, a message never carries a
premise, so `render_array` takes the pinned rule unconditionally and a
pre-8.3 project may see a negative-key literal rendered with 8.3+
positions. The **edit** layer (`steins_edit::common::arg_to_val`) runs
off the Salsa sweep path, which carries no `Folder`; it passes `None`,
so a version-dependent literal is simply not a self-evident literal
there and the site refuses to promote rather than writing a declaration
derived from a guessed key. Recorded refinement, mirroring A11's own:
thread the reported minor into the promote sweeps so the edit layer
resolves exactly instead of declining.

**Relationship to #28 — the divergence, argued rather than assumed.**
A12 reads `Folder::php_minor()`, which is the **sidecar's runtime**
version: the very input #28 identifies as the wrong question, since a
project declaring `require.php: ^8.1` analysed on a developer's 8.5 is
being asked about a PHP it does not ship on. A12 inherits that, and the
inheritance is deliberate. #46 requires the posture be "consistent
between them rather than decided twice"; while #28 is open, the way to
stay consistent is to consume the *same channel* A11 already consumes,
so that #28 replaces **one** seam and both amendments follow it. Giving
A12 its own private version source would manufacture exactly the second
decision #46 warns against.

The exposure, stated plainly: on a project targeting 8.1 but developed
on 8.5, A12 resolves a negative-key literal under max+1 where the target
floors at 0 — a wrong key, so potentially a wrong `===` verdict. That is
louder than #28's general failure mode (which is silent: a missing
finding, invisible by construction), but it is not a *new* skew — it is
the one A11 already carries, now with a fixture that makes it visible.

What keeps this cheap to correct is that the version is a **parameter**,
never a global: `normalize_array` is handed the minor and reads nothing
ambient, so #28 changes what callers pass, not the rule.

Recorded as the intended #28 integration: a resolved target is likely a
**range**, not a point — `^8.1` spans the 8.3 change outright — and
`next_int_is_version_dependent` generalizes to it directly. A literal
whose keys differ anywhere across the project's declared range is
version-dependent *within that project's own target* and must decline,
exactly as it declines today for an unreported minor. The unknown-minor
leg is therefore not a stopgap to be deleted when #28 lands; it is the
shape #28 will need, already built and already fixture-pinned.

**Evidence bar.** Every expectation in
`crates/steins-syntax/tests/it/array_lowering.rs` and in the A12 cases of
`steins-infer`'s `domain_tests` is a `php -r` witness at PHP 8.5.8 for
the 8.3+ column; the pre-8.3 column is the documented floor rule that
ADR-0011's 8.1 floor obliges Steins to keep serving. Both columns are
asserted, and the unknown-minor leg is asserted to return no verdict.

#46's named counterexamples each get a witnessed row: mixed negative and
positive explicit keys, a negative key *after* a larger auto key (the
index cannot be pulled back down), and string keys interleaved before
and around the negative one. `-1` gets its own case as the exact edge
where the two rules reconverge — one past `-1` is `0`, which the floor
also yields — so `-2` is the first key that splits them. Beyond the
hand-written rows, one test sweeps **every** key sequence of length ≤ 4
over `{auto, -2, -1, 0, 1, "k"}` and asserts A12's load-bearing
invariant: whenever `next_int_is_version_dependent` says no, the two
rules genuinely agree, which is what makes answering under an unknown
minor sound rather than merely convenient.

The corpus was triaged verbatim as #46 requires: `fp-gate` over 99,532
files reports numbers **byte-identical** to those at the parent commit
(`throw.*` 44,563; `phpdoc.*` 526; zero proof-layer diagnostics), so no
`===` verdict in the corpus moved. That is the expected result — the
shape needs a negative explicit key followed by an omitted one — and it
is recorded here so a future change to these numbers is attributable.

## Amendment (2026-08-08): stratum routing for the declared-receiver lane; obstacles become dischargeable records

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: the 2026-08-08 grilled design session over
`docs/notes/20260808-phpstan-rule-port-map.md`; issues #195/#196. This
amendment supersedes §8's layer sentence and sharpens the obstacle legs'
recording contract. Everything else in this ADR stands unchanged —
including point 6's refusal of an arity lane over declared receivers (a
descendant may legally relax arity, so the S6 descendant closure does not
transfer to argument counts without signature comparison, which no slice
has built).

### A13. The lane routes by minimum stratum, not by a fixed layer

§8 assigned the declared-receiver lane to `phpdoc.undefined-method` on the
contract layer wholesale. Measured against real receivers that is one case
of two: a **native** `C $o` parameter declaration is *Verified* evidence —
PHP enforces the declaration at the call boundary, so the runtime value
conforms or the program has already thrown — while a `@param`/`@var` claim
is *Asserted*. The lane already narrows arms whose provenance carries the
stratum (ADR-0037; ADR-0052 N2 computes the minimum across premises). The
amendment routes the emission on that minimum:

- **all arms Verified** → the finding is `call.undefined-method` — the
  proof layer, `Default` floor, the same id S2 emits, because it is the
  same claim at the same certainty. ADR-0022's emitter/id decoupling
  licenses one id from two emitters; `ALL_EMITTABLE_IDS` is unchanged as a
  set. The evidence string keeps the declared-receiver phrasing so a
  reader can tell which ladder proved it.
- **any arm Asserted** → `phpdoc.undefined-method`, exactly as today.

No id is renamed and none is added: after routing, `phpdoc.undefined-method`
fires only when a docblock premise participates, which makes its name
*correct* rather than approximately so. The §8 pairing precedent
(`type.property-mismatch` / `phpdoc.property-mismatch`) is the model.

Sequencing is normative: the A14 obstacle records for `@method` /
`@property` / `@mixin` (issue #195) land **before** the routed emission
reaches the default surface, and a full-corpus measurement is published in
the routing PR before the switch — a new corpus `call.undefined-method`
site is triaged as a true positive or the switch does not happen
(ADR-0013). The ladder itself — every leg of §4/§8 plus the audit
amendments — is untouched; this amendment moves *findings between two
existing ids*, never a firing condition.

### A14. Obstacles are dischargeable records, never opaque flags

The ladder's silence legs — `__call`/`__get` in a chain, the `@method` /
`@property` / `@mixin` tags once they are read (issue #195), dam sites —
are **default calibration** under the owner's zero-FP policy (2026-08-08
restatement): the FP tolerance they encode is meant to be *discharged* by
the plugin lane (ADR-0039: a pack declares what the magic actually
provides), not frozen into the engine. That imposes a recording contract:

- an obstacle is recorded **per site with its subject** — `(class-like,
  obstacle kind, subject)` where the subject is the tag's named member for
  `@method`/`@property`, the mixin target for `@mixin`, and the magic
  method's own name for `__call`/`__get`;
- a class-level boolean ("has magic somewhere") is barred, because a pack
  declaring `@method`-provided members one by one must be able to
  re-enable the absence proof for the *undeclared remainder* without the
  engine re-learning where the obstacle came from;
- `doctor` and the triage surface may aggregate the records — "N absence
  claims silenced by @method tags on M classes" is exactly the
  pack-demand measurement the adoption instrument needs.

The discharge channel itself (manifest schema, pack format) is ADR-0039's
to extend and is **not** designed here; this amendment only guarantees the
records are shaped so that extension needs no engine rework.

## Amendment (2026-08-08): `class.undefined` collects at every position that breaks

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: `docs/notes/20260808-phpstan-rule-port-map.md` P3;
issue #182; ADR-0078's vocabulary for the deferred twins. This amendment
supersedes the *position list* in point 5 and nothing else — the ladder,
the id, the layer and the floor are untouched.

### A15. Three further position groups, one unchanged ladder

Point 5 read the verified consequence table correctly and then drew the
position set too narrowly: it kept the four positions whose consequence is
`Error: Class "X" not found` and dismissed the rest as "not a hard error".
Two of those dismissals do not survive re-reading the same table.

- **Inheritance** — `extends` / `implements` on a class, `implements` on
  an enum, `extends` on an interface, and `use <Trait>` in a class body.
  A missing name here is a **fatal at class load**, the earliest and
  least escapable consequence in the whole family. Point 5 simply did not
  enumerate it.
- **`catch (X $e)`** — point 5's "matches nothing and errors nothing" is
  true and is not exculpatory. A handler that can never run is silently
  dead code around a live `throw`; the consequence is a wrong-behaviour
  break, which the proof layer's definition (runtime breakage, ADR-0002)
  covers.
- **Native type declarations** — parameter, return and property. Point 5
  is right that nothing errors *at the declaration*; the `TypeError` lands
  at the first typed use, and it is a genuine fatal there. What point 5
  refused, and this amendment still refuses, is a *declaration-coherence
  lint* (ADR-0030 §2): the finding is the missing class, never the
  declaration's tidiness. A nullable, union, intersection or DNF
  declaration contributes one reference per **named arm** — the built-in
  type keywords are excluded structurally, being their own CST hint
  variants rather than identifiers.

Anonymous-class `extends` / `implements` join the set too: the parent of
an anonymous class fatals at the `new` that declares it, so the same names
that already feed the S6 descendant closure are also hard references.

`instanceof` (evaluates `false`) and the docblock positions (`@param` /
`@return` / `@var`) stay out — both are ADR-0078's named contract twins,
and both carry a layer decision this ADR does not make. *ADR-0078's
2026-12-26 amendment makes it for the docblock positions:
`phpdoc.undefined-class`, contract layer, under this ADR's ladder.*

### A16. Widening the collection is not a firing licence

The consuming pass is unchanged, deliberately and testably: index Absent
over the class-*like* closure, absent from the builtin catalog hierarchy,
the ADR-0046 dam clear, `absence_family_available`, and the sidecar's
not-found answer — the same five legs, in the same order, over a longer
list. Every silence leg therefore covers the new positions with no new
argument, and the dead-region skip that serves as this id's guard leg
(a `class_exists('X')` folding its branch dead) applies at a `catch` or an
`extends` exactly as it does at a `new`.

One collection-side silence is specific to `catch`: a clause whose caught
type the lowering cannot name statically (`CatchClause::has_unresolvable`,
ADR-0040) contributes **nothing** — not even its resolvable arms, since
the unnameable member may be the one that would have caught.

The message register keeps ONE wording, `reference to undefined class X`,
across all four groups. A per-position phrasing ("extends undefined
class") was considered and declined for this slice: the position is
already legible from the reported line and column, and a position tag on
every collected reference would buy wording variety at the cost of a
wider lowering contract. It remains available if the corpus shows readers
mis-locating the reference.

## Amendment (2026-09-02): a literal spread is not an unpacking

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: issue #616. This amendment discharges one deferred
line in point 6's call-site conditions and sharpens the flag those
conditions are written in terms of; the ladder, the ids, the layer and
the floor are untouched.

### A17. The condition was "count proven", not "no `...` token"

Point 6 conditions the arity family on "no argument unpacking (`...$args`
makes the count unproven; counting proven `Singleton` arrays is deferred,
one line)". The parenthesis names the right test and then the
implementation took the token for the test: **any** `...` raised
`CallExpr::has_spread`, and six readers — the arity check, the guard
refinement, the return-arm walk, the condition lane, the dump lane and
the descent — read the flag as "this argument count is not proven".

For `...$args` those are the same statement. For `...[1, 2, 3]` they are
not: the operand's cardinality, order and values are all written in the
source, so the flattened list **is** the argument list the call site
spells. ADR-0001's array-literal rule already licenses reading it — the
same rule that lets `f([1, 2, 3])` carry a shape into the callee.

**Decision: a spread whose operand is an array literal flattens into the
positional list at its written position, and does not raise the flag.**
Every other spread — a variable, a call result, anything the source does
not spell as a literal — keeps the refusal exactly as written. The flag
therefore means what all six readers already asked it, and the deferred
line is discharged for the case that can be answered syntactically.

`CallExpr::positional_only` moves with the flag, and its reader set is the
wider of the two — a flattened literal spread is a fully positional call, so
every gate spelled "positional only" now admits one. That is the same
soundness claim, not a second one: the list is complete and in order, which
is exactly what those gates require. It does mean the surface is wider than
the six `has_spread` readers, which is why the movement was measured rather
than argued (conformance corpus: 19 rows changed, all 19 inside the 37
unpacking rows, no collateral movement; seed ledger unchanged).

The discharge is deliberately not the whole of the deferred line. "Proven
`Singleton` arrays" also covers `$a = [1, 2]; f(...$a);`, where the proof
arrives at the inference layer rather than the lowering seam; that needs a
spread carrier in the value IR and stays deferred. Measured on the
conformance corpus, the syntactic half reaches 20 of the 37 unpacking
rows and the deferred half the other 17 — 16 of which spread a function
**parameter**, whose cardinality no lowering can prove and which only a
variadic-join extension could ever reach.

### A18. Flattening is bounded by PHP's own unpacking rule, measured

The flattened list is the operand's **normalized values in iteration
order**, not its written elements: PHP discards integer keys when
unpacking (`f(...[2 => 'a', 0 => 'b'])` passes `'a', 'b'`), and the
array literal's own last-wins fold can drop an element before unpacking
sees it. Three cases decline rather than flatten, each for a reason the
vocabulary already carries:

- A **string key** is a *named* argument, legal since PHP 8.1 and bound
  by name (`named(...['y' => 2])` fills `$y`, not `$x`). `ArgValue::Call`
  has no named slot, so named arguments keep their existing refusal and a
  string-keyed literal is refused with them.
- A **non-literal key** is unresolvable under every rule (issue #336).
- A literal whose auto-key positions **depend on the PHP minor** (the 8.3
  next-auto-index change for negative keys) is not one the source names
  unambiguously; `normalize_array` is asked with an unknown minor so that
  it declines those and answers for the rest. *Superseded by A22
  (2026-09-26): no supported minor places a literal's keys differently,
  so `f(...[-5 => 1, 2])` flattens to `1, 2` like any other literal.*

A plain positional argument after any unpacking stays unanalyzable: PHP
rejects that source at compile time, so there is no call there to answer
about.

## Amendment (2026-09-10): a declaration-only target for an inexact receiver (issue #619)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: the owner's grilled design session of 2026-09-10
over issue #619. This amendment adds one resolution path and rules on
its carrier; A1 (points 4a, 8) and G1 stand unchanged, and every
consumer that walks a body keeps the resolver it has.

### A16. An inexact receiver may yield a declaration, never a body

`resolve_call_target` (`crates/steins-infer/src/dispatch.rs`) answers
`None` for a receiver whose runtime class is not proven: a non-`final`
class, a non-`final`/non-`private` method, `$this` in an open class.
That refusal is G1's, and it is right for every consumer that *acts on
the resolved method* — `descend` walks its body, `promote` rewrites its
call site, `asserts` applies its `@phpstan-assert` tags — because an
override may run instead. Measured on the 2026-09-02 unknown-fall
recount, the same refusal also kills ~290 method-call and ~28
static-call rows whose only question is *what the call returns*, and the
machinery behind the refusal (`method_return_arms_by_callee`,
`crates/steins-infer/src/return_arms.rs`, rendered by the dump surface)
already answers that question correctly on a `final` receiver.

The ruling is that the two questions get two resolvers:

- A **resolve-for-declaration** path returns the declaration of the
  method resolved by name in the receiver's *declared* chain, with no
  exactness claim, no `this_exact`, no receiver carries beyond the
  declared ones, and no receiver variable. It is consumed by
  `method_return_arms_by_callee` and its static twin **only**.
  `descend`, `promote` and `asserts` keep `resolve_call_target`
  untouched, and a test pins that they still see `None` for every
  receiver `resolve_guarded` refuses today.
- The declared **native** return envelope rides at whatever stratum a
  native hint carries today. PHP enforces return covariance at
  class-declaration time — a child cannot widen the parent's promise,
  and `override_return_widens` (`crates/steins-infer/src/overrides.rs`)
  already convicts the attempt — so the declaring method's native
  envelope is a sound upper bound under every descendant. That is a
  membership-direction claim about the *result*, which A1 point 8
  permits without the exactness bit; it is not a definite-No about the
  receiver.
- The declared **`@return`** merges at `Asserted`, by ADR-0069 §2's
  grade for the builtin declared-return floor; `refine_contract_arms`
  already merges the two halves for a project function and nothing new
  is needed for the merge. An `@return`-derived arm renders with the
  `(asserted)` marker and never premises a proof-layer finding.
- Unrepresentable hints (`void`, `iterable`, `mixed`, DNF, and the bare
  `: array` that #603 documents) lower to the same `None` an absent hint
  gives. The declaration path says nothing there; a fixture pins which
  of the two gates a `: array`-returning open method hits.
  **Amended 2026-09-11 (issue #603, ADR-0057 A9.5):** the bare `array`,
  `object` and `iterable` no longer lower to nothing — they lower to an
  enforced top — so the lowering gate is not the one holding them any
  more. The bullet's outcome is unchanged and its mechanism is not:
  `CallTarget::enforced_top` withholds the top from a declaration-only
  target, which makes A16's silence its own withholding rather than an
  absence elsewhere. Seeding it here is sound under this bullet's own
  covariance argument — a child overriding `: array` can only narrow it
  — and is deferred for measurement, not soundness.

### A17. The receiver carrier is the declared-receiver lane

Three refusals stack inside #619's attribution and the first is not
`resolve_guarded` at all: the non-exact `Receiver::Var` arm begins with
`store.obj_of(v)?`, and `seed_declared_param_object` declines a `?C`
hint, a union, `@param object` narrowed by `instanceof`, and every
`@param` spelling other than a plain class. Two of the issue's three
witnesses die there.

The ruling is that the declaration path reads the receiver **the way S6
does**: from the receiver's contract arms — native `C $o`, phpdoc
`@param User|Guest`, narrowed by branch analysis to a surviving arm
list — routed by the **minimum stratum** of the arms that survive (A13).
A heap object is not required. A `?Reservation` parameter after a null
guard is a one-arm list and resolves; a `@param object $foo` after
`assert($foo instanceof Foo)` carries the `Member` fact's class as its
arm and resolves. This is the same carrier ADR-0093 §3 makes the home
of object spellings, so the return floor and the object answer share
one lane rather than two.

### A18. The chain walk's own refusals, re-examined

`resolve_in_chain` returns `Unknown` for an abstract method and for a
trait-using class before finality is consulted.

- **Abstract**: lifted for the declaration path. An abstract declaration
  has a return type and a docblock; it is the richest floor source in
  the corpus (the `@return ($x is null ? null : string)` witness is one)
  and carries no body the walker could mistake for the one that runs.
- **Trait-using class**: lifted only when the name resolves on the class
  itself or its parent chain *without* trait resolution. A method the
  class obtains from a trait stays refused (about 19 rows): trait method
  bodies and return types are not lowered today, and "not found on the
  class" must not be read as "absent" while that is so.

### A19. `@return static` and late static binding are deferred, with the reason

Binding `static` to the declared receiver class is sound as an upper
bound, but it spells the same as `self` and loses the very identity
`@return static` exists to carry — the *calling* receiver's type. The
right mechanism is the one generics use: the calling receiver's contract
arms substituted for `static`, which is a template-binding question and
not a dispatch one. `override_return_widens` already goes silent on
`ret_bound_keyword`; the declaration path does the same, and the ~25
method-call rows plus the LSB share of the ~28 static-call rows are
recorded as deferred rather than answered wrongly.

### What the amendment does not change

- Enum receivers are not this amendment's case: `lower_enum` records no
  methods by design, so an enum resolves `NotFoundChainComplete` before
  finality is ever the question. Recording enum methods at lowering is
  issue #631's bounded slice and needs no relaxation here.
- The chained-receiver limit (ADR-0075 §3 / ADR-0052 §7, ~26 rows) is a
  different refusal and is untouched.
- Every override/variance finding and every absence-family id keeps its
  premises. The declaration path feeds the dump surface and the return
  floor; the one finding surface that reads the floor is the possibly-grade
  argument premise (`type.maybe-argument-mismatch` for a native envelope at
  its native stratum, `phpdoc.maybe-*` for an `@return`-derived arm), which
  A16's strata license — a definite `type.*` never premises on it.

## Amendment (2026-09-11): a declared-property lane for a fact-less read (issue #620)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: the owner's ruling of 2026-09-11 on issue #620. This
amendment adds one read lane and rules on its carrier and its floor
position; A16–A19 stand unchanged, and no consumer that walks a body,
rewrites a call site or applies an assert tag is touched.

### A20. A property read with no in-trace fact answers its declaration

ADR-0036 keeps declaration-derived property values **out of the heap**,
and that ruling is right: a property's value inside an arbitrary method
is whatever some other method last stored, so seeding the declared
default would produce null-property false positives past a `!== null`
guard. It is a ruling about the *value* lane. It says nothing against
the property's declared **type**, and the two are not the same claim —
PHP enforces a typed property's type on every write to the slot,
including a write through a reference and including the value a `get`
hook returns, so the hint is a sound upper bound on whatever is read out
without asserting that anything in particular was written.

The ruling is that a depth-1 property read `$var->prop` for which the
trace holds no `(object, property)` fact answers from the declaration:

- the **native** hint rides at its native stratum. There is no
  covariance question to weigh as there was for A16's returns: PHP
  requires a redeclared typed property to keep the parent's type
  identically, so the declaration found on the chain is the type under
  every descendant, not merely an upper bound on it;
- the **`@var`** merges at `Asserted` (ADR-0069 §2's grade).
  `refine_contract_arms` already merges the two halves and marks the
  docblock side; the merged arm renders with the `(asserted)` marker and
  never premises a proof-layer finding;
- **unrepresentable** hints lower to nothing, as for returns: `array`,
  `iterable`, `mixed`, `object`, DNF. A property so hinted, with no
  `@var`, answers exactly what an unhinted one does — silence;
- **static properties answer nothing.** ADR-0052 N5 defers them as
  owner-deferred and this lane does not reopen that; the chain walk skips
  a `static` declaration exactly as `Cx::class_props` does.

### A21. The carrier is A17's lane, and the heap outranks it

The receiver is read the way A17 reads it — `declared_receiver_class`,
the same function the declaration-only dispatch path calls — so a
property read and a method call on the same `$o` can never disagree
about what `$o` is declared to be. An allocation, an `instanceof` fact,
a narrowed one-class contract lane and a declared heap object all
qualify; a surviving lane of two or more class arms declines for A17's
reason. The receiver's own stratum demotes the whole answer (A13): a
native `int` property read through an `@param C $o` receiver is
`Asserted`, because the premise that `$o` is a `C` at all is.

Property resolution through the chain follows #673's shape one rung
over: nearest declaration first, so a project child redeclaring the
property wins over its ancestor; an ancestor's declaration answers for a
child that declares nothing; and a chain that leaves the project — a
builtin ancestor, which has no `ClassDecl` — answers **nothing**, which
is issue #715's slice and not this one's.

The lane is a **floor**. Every reader consults its in-trace
`(object, property)` fact first: a write the trace saw states what the
slot holds now, the declaration only what it may ever hold. The same
ordering is what makes the interesting fallback case sound rather than
lossy — a write whose rvalue the value lane cannot spell, and a write
swept away when the object escaped, both recorded nothing to beat the
floor, and the declaration is still true of them because PHP type-checked
those very writes against it.

A **hooked** property (PHP 8.4 `get`/`set`) answers nothing. The crate's
standing rule for the hooked surface is that it binds no fact ever (FP
class 16), and the read side keeps that rule rather than reasoning
separately about which half of a hook pair PHP type-checks.

One route past the enforcement argument is known and deliberately not
gated: `unset($o->typed)` removes a typed property's slot, so a later
read on a class declaring `__get` reaches the magic method, which may
return anything. The lane accepts that exposure at this grade because
what it feeds is the introspection surface — the same answer PHPStan's
own oracle gives at the same site — and no proof-layer finding premises
on it. A reader that ever wants to convict on a declared property type
must re-ask the question with `magic_obstacles_in_reach` in hand, the
way the absence family does.

### What the amendment does not change

- The heap still holds no declaration-derived property fact. Nothing here
  writes to it, and `store.prop_fact` answers exactly what it answered
  before.
- `descend`, `promote` and `asserts` are untouched, as under A16: a
  declared property type is a membership claim about a slot, never a
  proven value, so it does not flow into a callee's parameter, does not
  enter the reverse call-site sweep as an observed argument, and is
  neither fed by nor refined by an assert tag.
- **Assignment propagation is deliberately out.** `$y = $c->x` still
  binds `$y` nothing: seeding the assigned variable's contract-arm lane
  from a property's declaration would put the lane in front of the
  absence family and the argument-premise surface, which is a wider
  question than "what does this read answer" and wants its own
  measurement.

## Amendment (2026-09-26): the negative-key edge is an append rule, not a literal rule

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: a `php -r` witness on PHP 8.2.33, taken 2026-09-26,
contradicted A12's pre-8.3 column. This amendment records what php-src
and witnesses on every supported minor show. It supersedes A12's rule
statement, its two-rule machinery and its unknown-minor leg for array
literals. A12's principles stand — the version is a parameter, a target
range that straddles the boundary declines, a guessed key is a wrong key
— and they now govern the append index, which is where PHP draws the
8.3 line.

### A22. A literal has one next-int rule; the 8.3 boundary belongs to the append index

**What A12 got wrong.** A12 said that before PHP 8.3 the next auto-index
after a negative key floored at `0`, so `[-5 => 'a', 'b']` put `'b'` at
`0` on 8.1 and 8.2. That column was never witnessed — A12's own evidence
bar calls it "the documented floor rule" — and it is false on every
minor ADR-0011 supports. The primary sources show two separate changes:

- **PHP 8.0, the negative-index RFC.** "Arrays Starting With a Negative
  Index" (`wiki.php.net/rfc/negative_array_index`) passed for 8.0, 17–2;
  its 7.3 deprecation notice failed, 8–14. php-src commit `6732028`
  ("Implement the negative_array_index RFC") is in `php-8.0.0` and not
  in `php-7.4.0`. It starts `nNextFreeElement` at `ZEND_LONG_MIN`
  instead of `0`, and 8.0's UPGRADING lists it as a backward-incompatible
  change: "Any array that has a number n as its first numeric key will
  use n+1 for its next implicit key, even if n is negative."
- **PHP 8.3, GH-11154.** 8.3's UPGRADING says something narrower:
  "Assigning a negative index n to an empty array will now make sure
  that the next index is n+1 instead of 0." Commit `e2f477c` changes one
  field. The shared immutable `zend_empty_array` still carried
  `nNextFreeElement = 0`, and `zend_array_dup` copies that field when it
  separates an empty array, so an array that **began as `[]`** kept a
  next index of `0` through a negative write.

Witnessed with `php -r` on each minor (nixpkgs builds; 8.5.10 local):

| | 7.4.33 | 8.0.28 | 8.1.32 | 8.2.33 | 8.3.33 | 8.4.25 | 8.5.10 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `[-5 => 1, 2]` | `-5, 0` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` |
| `$a = [-5 => 1]; $a[] = 2;` | `-5, 0` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` |
| `$u[-5] = 1; $u[] = 2;` (`$u` unset) | `-5, 0` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` | `-5, -4` |
| `$b = []; $b[-5] = 1; $b[] = 2;` | `-5, 0` | `-5, 0` | `-5, 0` | `-5, 0` | `-5, -4` | `-5, -4` | `-5, -4` |
| `array_keys(array_fill(-5, 3, 'x'))` | `-5, 0, 1` | `-5, -4, -3` | `-5, -4, -3` | `-5, -4, -3` | `-5, -4, -3` | `-5, -4, -3` | `-5, -4, -3` |

The first row holds as well for `array(-5 => 1, 2)`, a literal with a
variable element, and a class constant. Every hand-written row in
`array_lowering.rs` (#46's counterexamples, `-1`/`-2`, the running max,
the duplicate negative key) prints the same keys on 8.1.32, 8.2.33 and
8.5.10. So a literal has **one** rule across the supported range: one
past the largest integer key seen, negative or not. A12's split never
existed there; its pre-8.3 column is PHP 7.4.

**The literal side collapses.** `NextIntRule`,
`next_int_is_version_dependent` and `normalize_array_with` are gone.
`normalize_array(items)` takes no minor and declines only on a key the
source does not spell (issue #336) or an omitted key past `PHP_INT_MAX`
(#812). `duplicate_array_keys` loses its parallel chains. What follows
from that:

- A12 resolved `[-5 => 'a', 'b']` with `'b'` at `0` on a reported 8.1 or
  8.2 minor. That was the manufactured wrong key A12's third leg existed
  to prevent, reached through its first leg. It is gone.
- A negative-key literal is a proven premise under an unknown minor and
  under a straddling target: `[-5 => 'a', 'b'] === [-5 => 'a', -4 =>
  'b']` decides `true`, and `array.duplicate-key` fires on `[-5 => 'a',
  'b', -4 => 'c']` on every minor. Before, it was silent without a minor
  and silent on 8.1/8.2 — a missed finding, since PHP drops `'b'` there
  too.
- The literal spread `f(...[-5 => 1, 2])` flattens (A17, A18);
  `render_array` no longer needs its exemption; and
  `steins_edit::common::arg_to_val` resolves such a literal instead of
  refusing, so A12's recorded edit-layer refinement is moot.
- The `php_minor` parameter threaded through `val_of`,
  `singleton_fact`, the `===`/`==` evaluators, condition refinement and
  the offset readers fed nothing but `normalize_array`, and leaves with
  it.

**The append side keeps the boundary.** `$a[] = v` and `array_push`
(ADR-0062 Amendment K, ADR-0077 §4) read the landing index off a
witnessed key sequence as `max + 1`. That sequence cannot tell
`[-3 => 1]` from `$a = []; $a[-3] = 1;`: both witness `[-3]`, and the
first lands the next append on `-2` on every supported minor while the
second lands it on `0` on 8.1.32 and 8.2.33 and on `-2` from 8.3.33.
Before this amendment the append answered `-2` for both under any minor,
an unknown one included, which is a wrong key for the second on 8.1 and
8.2. The index now reads the effective minor: `max + 1` when it is
non-negative, since the floor and `max + 1` agree there, or when the
minor is 8.3 or later; otherwise the append declines to Amendment J's
weak row, a write at an unnamed integer key. Measured on the walk:
`$a = []; $a[-3] = 1; $a[] = 9;` dumps `array{-3: 1, -2: 9}` on 8.3 and
8.5 and `non-empty-array{-3: 1|9, ...<int, 9>}` on 8.1, 8.2 or no minor.

That is A12's machinery on the seam that needs it. `Cx::php_minor` and
`effective_php_view` are unchanged: a target that straddles 8.3 answers
`None`, and a negative landing index then declines. #28's integration
stands, and A12's argument that the unknown leg "is the shape #28 will
need" survives with a different consumer. The cost is precision on a
literal-built array whose integer keys are all negative: below 8.3, or
with no minor, its next append index is no longer named. Recovering it
would need the shape to record whether the array began as the shared
empty array, and nothing needs that yet.

**The fold wire had the same defect.** ADR-0028 §3 rebuilds an array
argument in the runner with `$arr[] =` and `$arr[k] =` so that absent
keys get the engine's own next-int. The runner started from `$arr = []`,
which is exactly the GH-11154 path: on 8.1.32 and 8.2.33 the sidecar
folded `count([-5 => 'a', 'b', -4 => 'c'])` to `3`, where the literal
counts `2`. The runner now starts from `null` and lets the first write
autovivify a fresh array, which starts at `ZEND_LONG_MIN` — the third
row above, and `$n = null; $n[-5] = 1; $n[] = 2;` gives `-5, -4` on
8.0.28 through 8.2.33 as well — so the rebuilt argument is the literal
the source wrote on every minor. CI's matrix runs PHP 8.4 and 8.5, which is why no gate saw
this. `a_negative_key_argument_rebuilds_like_its_literal` fails on
8.1.32 and 8.2.33 before the fix and passes after, and the whole sidecar
suite is green on both when run serially.

**Evidence bar, restated.** A12 let one column of a two-column table
rest on documentation rather than a witness, and that column was wrong.
A column keyed on a PHP version is witnessed on that version or it is
not asserted. The literal tests now assert one column, witnessed on
8.1.32, 8.2.33 and 8.5.10; the append tests assert both sides of the
8.3 boundary, each witnessed on a minor from that side.

### What the amendment does not change

- `PhpView`, `effective_php_view` and the straddle computation, and
  A11's catalog-skew demotion.
- Amendment K's high-water-mark fence: `unset` still drops the order
  witness.
- ADR-0028 §3's principle that PHP owns array semantics on the wire; the
  fix is what makes the runner honour it on 8.1 and 8.2.

## Amendment (2026-09-27): a phpdoc shape's positional item follows the literal (issue #832)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: owner decision on #832. #831 moved the phpdoc shape
grammar onto A22's cursor and found that the grammar floored its
auto-index at `0`, where A22's literal rule does not. Nothing had
recorded that difference.

### A23. A shape reads a positional item as the literal places it

`array{-5: int, string}` declares the `string` at `-4`, the key
`[-5 => 1, 'x']` gives `'x'` on every supported minor (A22). Before, the
grammar started its auto-index at `0` and no negative key moved it, so
the item sat at `0`. That is how PHPStan's `ConstantArrayTypeBuilder`
reads a shape. The decision is that a shape denotes the literal it
resembles: `shape_keys` and `spell_shape` walk `NextInt::new`,
`NextInt::floored_at_zero` is gone, and the literal and the shape share
one rule.

- **Findings move both ways.** Under `@param array{-5: int, string}`,
  `f([-5 => 1, 'x'])` is accepted and `f([-5 => 1, 0 => 'x'])` is
  `phpdoc.param-mismatch`. The readings part only where a positional
  item's largest preceding integer key is below `-1`.
- **The spelling follows the reading back.** An unsealed field prints
  keyless where `shape_keys` would read it back at its key, so
  `array{-5: 1, -4: 2, ...}` prints as `array{-5: 1, 2, ...}`, and a `0`
  key after `-5` keeps its key.
- **No version enters.** A shape states a key layout, not how the array
  was built, and A22's literal rule holds on every supported minor. The
  8.3 boundary stays with the append index: an array begun as `[]` whose
  append floored at `0` below 8.3 is never proven with that key, because
  the append declines there and names no landing index.
- **No next key past `PHP_INT_MAX`** is unchanged: a positional item
  there names no key, and the shape lowers `Opaque`.

The difference from PHPStan is registered as core entry 20 in
`docs/type-specification/divergence-registry.md`, and
`docs/type-specification/phpdoc-grammar.md` states the rule.

## Amendment (2026-10-03): destructuring a scalar has its own rule (issue #931)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: the default-surface false-positive sweep (#963),
decision D1: the rule reuses `offset.on-unsupported` rather than adding
an id. Witnesses were taken 2026-10-03 with `error_reporting=-1` on PHP
8.1.32, 8.2.33, 8.3.33, 8.4.25 and 8.5.11.

### A24. A destructure source is judged by the destructure's rule, not the plain read's

§7's severity table is the plain read `$v[0]`: on `null`, `int`,
`float` and `bool` it is an `E_WARNING` reading `null`, on every
supported minor. `check_destructure_source` (issue #288) forwarded the
destructure source to the plain read, so `[$x] = $v;` reported
`Trying to access array offset on null` on a `null` source and on every
scalar one. PHP does not treat the two operations alike. A destructure
fetches each element in list mode, and php-src warns there only for a
non-null source (`zend_fetch_dimension_address_read`, `is_list &&
Z_TYPE_P(container) > IS_NULL`: `Cannot use %s as array`), and only from
8.5.

| Source (all four spellings) | 8.1 – 8.4 | 8.5 |
| --- | --- | --- |
| `null` | silent | silent |
| `int`, `float`, `bool` | silent | `Warning: Cannot use <type> as array` |
| `string` | silent | `Warning: Cannot use string as array` |
| object | `Error: Cannot use object of type C as array` | same |
| `$v[0]` on `int`, `float`, `bool`, `null` (the plain read) | `Warning: Trying to access array offset on <type>` | same |

The four spellings are `[$x] = $v`, `list($x) = $v`, a keyed pattern and
a nested pattern. PHP warns once per element it fetches (`[$a, $b] =
42;` twice, a hole skips its index, `[[$a], $b] = 42;` twice for the
outer fetches), `<type>` is `bool` for both `true` and `false`, and the
finding sits on the statement, so a statement is one finding.

**The rule.** `check_destructure_read` judges each first-level read of
the source, on a `Verified` `Singleton` source under A9's availability
gate and the `warning-handler` posture, as before:

- **`null`**: silent on every version.
- **`int`, `float`, `bool`, `string`**: `offset.on-unsupported`, quoting
  PHP's wording (`Cannot use <type> as array`), only where
  `Cx::version_id` proves the whole analysed interval is at or above
  `80500`. That interval is the declared target's floor when the project
  declares a target (`config.platform.php` or `require.php`), else the
  sidecar's minor, so a project declaring `^8.1` is silent on an 8.5
  sidecar, and `>=8.5` reports on an 8.5 sidecar. The answer is the same
  `PhpView::version_id` the `PHP_VERSION_ID` guard fold reads (issue #29).
  The interval is only half the gate: A9's availability gate stays in
  force, and the real session switches the whole offset family off when
  the sidecar's minor lies outside the declared target
  (`target_admits_runtime`, `fold.rs`), so `>=8.5` on an 8.4 sidecar is
  silent.
- **A straddling or unknown interval is silent**: no sidecar minor and no
  target, a range that admits any minor below 8.5, or a project that
  declares its own `PHP_VERSION_ID` constant (which zeroes the interval).
- **A container source** (`Singleton` array, `OneOf` of arrays) is Case 2
  (`offset.missing`), unchanged, on every version: PHP warns
  `Undefined array key` for a destructure exactly as for `$m[0]`.

The finding's message says what the plain read's did not: `destructuring
$v — provably int; from PHP 8.5 each target reads null with "Cannot use
int as array"`. The id is the plain read's, so existing `ignore` and
triage entries, the `contracts` rung and the documentation of
`offset.on-unsupported` keep their meaning. Findings move three ways:

- `null` sources and `int`, `float` and `bool` sources whose interval is
  not proven 8.5 lose their finding.
- `int`, `float` and `bool` sources on a proven 8.5 interval keep their
  finding with the corrected message. The baseline key carries no
  message, so no baseline churns.
- A proven `string` source is **newly reported** on a proven 8.5
  interval (`[$x] = 'ab';`, `$s = ''; [$x] = $s;`). The plain read's
  Case 1 declined strings as offsetable, so base was silent. These are
  true positives: 8.5.11 warns and 7.4 through 8.4 are silent.

**Not covered.**

- A scalar below the first pattern level: `[[$a]] = [1];` and
  `list($a, list($b)) = [1, 2];` warn on PHP 8.5, and Steins is silent,
  on the base and here, because `reads` below depth 1 names an
  intermediate base neither leg resolves (#288's depth-1 limit).
- An object source is a fatal `Error` on every version and was never
  reported; the offset family has no object case (§7's deferred
  `ArrayAccess` split).
- `foreach ($xs as [$x])` destructures each element with the same
  operation and the same rule, and is not judged at all.
- A source that is a `OneOf` of scalars, or a refined type, stays silent
  as at the plain read (value-domain evidence only).
- 8.5.11 is the only 8.5 patch witnessed; the rule takes the minor's
  floor, as every version-keyed rule here does.

## Amendment (2026-10-03): guard discharge is position-independent (issues #928, #930)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: the default-surface false-positive sweep (#963), slice
S5. §4's guard-respect leg and the N3 fold both existed, but each was wired
to one syntactic position: `defined()` and `class_exists()` discharged only
as an `if` condition, a ternary reached them only from the assignment seam,
and `method_exists($param, …)` was read only for an allocation-proven
receiver. A guard that a program provably cannot pass is a guard, wherever
it is written.

### A25. A guard discharges the same way in every position

The rule is that **a decided guard marks what PHP does not evaluate as dead
in every position the sweep and the condition lane reach**, and that a member
guard on a `$var` receiver folds or vouches **this binding** and nothing
else.

- **Operands carry their extent.** `CondExpr::And`/`Or` carry the right
  operand's source span (`OperandSpan`, outside `Hash`), so a short-circuit
  the left side decides marks the whole operand dead, not only the calls the
  lowered form could name. The documented residue — a class reference or a
  constant fetch in a dead operand — is gone.
- **One sweep per statement.** The lowering records every ternary and
  short-circuit expression in an expression statement (a `throw` included), a
  `return`, an `echo` or `<?=`, an arrow-function body and a property-hook
  body (`Stmt::guards`), read off the CST so that `echo`, a bare `a && b;` and
  a ternary in an argument reach it like any other position, and the plain walk
  judges each region against **no environment**: only a guard that names no
  variable decides there, so a statement's own bindings are never read stale.
  The decided arm or operand is a dead region, which is how `class.undefined`
  and `constant.undefined` already take their guard leg. The `&&`/`||` of an
  `if` or loop condition is judged by the condition lane, with the same
  verdicts.
  - **Not swept**, and tracked as #980: a ternary inside an `if`, `while` or
    `for` condition, the subject of a `foreach`, `switch` or `match`, and the
    arguments of `unset` and `isset`.
- **`switch (true)` is an `if` chain.** `true == <test>` is the test's
  truthiness, so a `switch (true)` whose cases do not fit the by-value shape
  lowers to `if`/`elseif`/`else` under the existing no-fall-through and
  no-stray-jump conditions, with one relaxation that only the chain takes:
  its last case may run off its end, and trailing empty labels are no-ops.
  A `default` that shares its body with case labels is the `else` only when
  that is the **last** body — before a later case, the shared labels may
  match first and own a body the `else` cannot give them — and then the whole
  construct stays unstructured, for the by-value `match`/`switch` too.
- **`extension_loaded('x')` is an existence predicate.** It answers from the
  sidecar `env()` loaded-extension list, case-insensitively, `Yes` or `No`;
  `Maybe` without a sidecar, and `Maybe` when `dl(…)` is called anywhere in
  the universe. `DamKind::ExtensionLoad` is a dam site that closes only this
  valve: the name and constant valves do not read it (whether a loaded
  extension should close them is #979). The answer is the analysing PHP's, as
  `class_exists`'s is.
- **Member guards on a `$var` receiver are about this binding.** It is never
  vouched through a declared arm. `method_exists($v, 'm')` and
  `is_callable([$v, 'm'])` fold to `No` when every narrowed, native-typed
  declared arm provably lacks `m` under the declared-receiver lane's own
  ladder (one helper, shared with the finding), so the guarded body is dead
  exactly where the lane would have reported inside it; an arm that may have
  `m` leaves `Maybe` (#981). A class-keyed vouch through an arm is wrong by
  construction: for a union the guard's truth names only the arms that have
  the member, and the vouch leaks to every other receiver of that class and
  survives a rebind. `property_exists($v, 'p')` cannot fold (PHP answers true
  for a dynamic property) and vouches `$v->p` for this binding only, dropped
  with the binding. An allocation-proven receiver keeps the N3 exact-class
  vouch.
- **A conditional declaration is undecided.** `class_exists` and its kin
  answer `Maybe` for a class declared under a condition
  (`if (PHP_VERSION_ID < 80000) { class Polyfill {} }`,
  `if (getenv('X')) { class C {} }`), at an `if` as in a ternary, whatever
  the dam says: whether the declaration ran is a run-time fact, and `Yes`
  would kill the `else` that is the program's way of tolerating its absence.
  `class_exists('C', $autoload)` with `$autoload` not literally `true` is
  `Maybe` for a project class too: declared is not loaded. The polyfill
  trade-off for functions is #978.

- **Findings disappear in code a guard proves unreachable** on the analysing
  PHP. A shared default before a later case, which the by-value structuring
  used to read as the `else`, now reports what it holds, as PHP runs it.
- **A guard on a symbol that exists keeps its body live**: the verdict is
  `Yes`, the `else` side is the dead one.
- **A reference outside any guard, or on the guard's other side, reports as
  before**: `defined('X') ? 1 : X` reads `X` when the guard fails.
- **Not changed:** `defined()` still never folds to `Yes` (the
  `!defined(…) { define(…) }` idiom), a `Maybe` guard still leans on the
  vouch, and `function_exists` on a conditional polyfill still answers `Yes`
  with the dam clear (#978).

*Amendment 2026-10-11 (read-position run S0c, #1050; PENDING ratification).*
`defined('C::K')` folds against the class-constant reach and the scope's
visibility instead of answering `Maybe`. Witnessed on PHP 8.5.11: `defined()`
autoloads nothing it cannot find and answers `false` for an unknown class, an
absent constant, and a constant the calling scope cannot access (`private`
from outside, an ancestor's `private`, `protected` from an unrelated scope); it
answers `true` for a public constant, an enum case and an interface constant,
and a `protected` one from a related scope or a `private` one from its own
class. The class name is case-insensitive and may open with `\`; the constant
name is case-sensitive.
- **`No`** (the true branch is dead, so `class-const.undefined` and
  `class-const.inaccessible` are silent inside it, and the code after
  `if (!defined('C::K')) return;` is dead): the reach (parents and interfaces)
  provides `K` nowhere, or provides it once and the scope cannot see it.
- **`Yes`** (the false branch is dead): `K` is provided once and the scope
  provably sees it.
- **`Maybe`**, as before, for `self::`/`static::`/`parent::` spellings, a
  non-class-const argument, a constant provided twice, and any obstacle of the
  `class-const.undefined` reach (unresolvable edge, trait node, incomplete
  file, conditional declaration with the dam standing, boot-surface homonym).
  A scope that is not exactly known (a closure or arrow fn, which can be bound to any class, or a trait method, which runs in its user) is `Maybe` for a non-public constant; only an ancestor's `private`, which is never inherited, answers `No` from any scope.
- `defined('X')` on a global constant is unchanged (`No` or `Maybe`). A
  `defined('C::K') || die;` statement is still not a guard region.

## Amendment (2026-10-11): a first-class callable is an existence site (read-position run S2, #1050; PENDING ratification)

Point 3(d) ("the call is a real call; first-class callable syntax is out of scope") and
the method ladder's leg (l) no longer exclude a first-class callable. PHP resolves the
callee when it builds the `Closure` and throws the same `Error` as for a call
(`missing_fn(...)`, `$c->gone(...)`, `C::gone(...)`; witnessed on PHP 8.5.11), so the
reference position `ReadKind::CallRef` (ADR-0104) is an existence site for
`call.undefined-function` and `call.undefined-method`. Legs (l) and (d) are removed from
`absence.rs`. Arity, types, descent, no-effect and dumps still never see a first-class
callable, since it has no arguments and runs no call. A consequence: a named-only call
`$o->m(x: 1)`, which leg (l) silenced by the same shape, is judged as the call it is.

## Amendment (2026-10-14): a use rests on its declaration having run (type/arity run S7, #1035; PENDING ratification)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: #1035, the conditional half, under decision D3 of #1051.
A2i read the dam and nothing else: with the dam clear, a conditional
declaration was judged as if it always ran, and nothing modelled PHP's early
binding, so a use above a declaration PHP binds only when execution reaches
it was judged against a signature PHP never consults. In both cases PHP
raises "Call to undefined function" or "Class not found", and the lane named
another error.

### A26. Whether the declaration has run is asked once, per use site

`crates/steins-infer/src/early_binding.rs` holds the rule table, every row
witnessed on PHP 8.5.11, and is the only place the A2i leg is written. Every
lane that read `conditional && !dam.is_clear()` now asks it.

- **Hoisting.** PHP binds at compile time a top-level unconditional
  function; a top-level class with no `implements`, no `use`, that is not an
  `enum`, and whose parent is absent, an engine class, or a project class
  declared earlier in the same file and itself bound early; an interface or
  trait with no parents and no `use`. Everything else binds when execution
  reaches it, and a declaration under a condition only if the condition held.
- **A use that names the class or function** (arity, `call.undefined-method`,
  `class-const.undefined`, `call.inaccessible-method`,
  `class-const.inaccessible`) **declines** in the file's top-level code above
  a declaration in the same file that is not bound early, whether conditional
  or not: PHP raises the not-found error there. Below it, inside a function,
  method, closure, arrow function or property hook (a body runs when called,
  after the top-level code above it), or from another file, the use is judged.
- **A conditional declaration with the dam clear keeps the lane's id and
  appends the disjunction** to the message (`or Error "Class not found" if a
  conditional declaration in its hierarchy has not run`): both worlds fail,
  so the finding stands, and its message now names both errors. With the
  dam standing it declines, as A2i always did.
- **Value lanes and existence verdicts ask only the dam leg.** A property
  read on an object, a declared receiver and an object in string context run
  after the class bound; a declaration fatal is raised when the declaration
  runs; `method_exists`, `function_exists`, the `defined('C::K')` fold and a
  callable's absence keep their A2i answers (the function-polyfill trade-off
  stays #978).
- **Not modelled:** a body called from top-level code above the declaration
  it uses (judged, as before); a class whose method signature names a class
  not yet loaded, which binds late without opcache and early with it (judged,
  as before); a load-time fatal of the declaration itself (a trait or
  parent not yet declared when a non-hoisted class runs, a class constant
  naming an absent class). Uses below it name a line PHP never reaches, as
  for any earlier fatal.


## Amendment (2026-10-14): arity of internal functions, engine methods and callbacks (type/arity run S5, #937; PENDING ratification)

Section 6's arity ladder stopped at project targets, and `call.too-many-arguments`
waited, registered and silent, for "the reflect slice". The reflect slice has shipped
(`Folder::builtin_param_types`, `Folder::reflected_class`), so the internal arms follow
the same rule table as the userland ones, with the engine's own reflection as the
signature. Every row was run on PHP 8.5.11; `arity/internal.rs` and `arity/callbacks.rs`
carry the tables, one test per row, mock and live.

- **Internal function, too few.** `strlen()`, `intdiv(1)`, `max()`, `compact()`,
  `mktime()`, `var_dump()` are an `ArgumentCountError`; the required count is the
  reflected one (one past the last non-optional parameter, variadics excluded from the
  count by their `isOptional()`). `call.too-few-arguments`.
- **Internal function, too many.** `strlen("a", "b")`, `session_id(1, 2)` are an
  `ArgumentCountError` for a non-variadic function: the asymmetry with userland (extras
  run clean) is the reason this id exists only for internal targets. `call.too-many-arguments`
  leaves `REGISTERED_NOT_YET_EMITTED`, which is now empty. Judged only when every
  argument is positional.
- **Unknown named argument.** `strlen(str: "a")` is an `Error`, and the existing
  `call.unknown-named-argument` states it. A **variadic** internal function declines:
  `sprintf(format: "x", foo: 1)` is an `ArgumentCountError`, but `call_user_func` and its
  kin forward named extras, and the reflected list cannot tell the two apart. A named
  argument over a positional declines (the overwrite `Error`), as in the userland arm.
- **Engine methods and constructors** (`$d->format()`, `new DateTimeZone()`): too few
  only, under a receiver the project does not declare and the walk proves exact. Too many
  would need a `variadic` flag on `ReflectedMethod`; adding one changes the sidecar
  reply, so it is left to a slice that wants it (`rand(1)`-style reflection gaps apply to
  methods too).
- **Callbacks.** A closure, first-class callable or proven string naming a function
  (project or internal) is judged against the arguments an invoking builtin passes,
  where the callback provably runs: `call_user_func` always; `array_map`, `array_filter`,
  `array_walk`, `array_reduce` over a proven non-empty array; `usort`/`uasort`/`uksort`
  over a proven array of two or more. `preg_replace_callback` declines (a match is the
  project's own PCRE's to decide).
- **Known false negatives, kept.** `rand(1)` (reflection says zero required), an internal
  callback that receives too many arguments, `[$o, 'm']` and `'A::m'` callbacks.

Every arm is gated on `Folder::absence_family_available` through the reflection
accessors, so a skewed or absent engine, or a loaded runtime-redefinition extension,
silences all of it: the arity is read from the analysing PHP, not from a table.

Two guards on the amendment above, added after review. **Version-dependent regions:** every
internal, engine and callback verdict declines inside an `if`/`elseif`/`else` chain whose
condition reads `PHP_VERSION_ID`, `PHP_MAJOR_VERSION`, `PHP_MINOR_VERSION`,
`PHP_RELEASE_VERSION`, `PHP_VERSION` or `version_compare`, unless the declared target range
decides it (`version_region.rs`; then only the arm no target runs is a region): the branch
runs on a PHP whose signatures the analysing PHP does not have. **Bundled extensions only:**
functions, classes and methods are judged only when reflection reports a php-src bundled
extension (`getExtensionName()`, now on the `reflect` reply as `extension`; absent from an
older runner or replay table means no verdict). PECL arginfo varies with the extension's
version and can be wrong (`gnupg` understates its arity, `gnupg_*()` and the class alike).
Bundled entries that parse by hand stay a per-name list (`DatePeriod::__construct`,
`Phar::setStub`, `PharData::setStub`).

Version-dependent regions also cover expressions (a ternary, the right operand of `&&`/`||`/`and`/`or`, `?:`, `match`/`switch` arms after a version label), read lexically from the source between a version read and the call; the table is on `version_region::in_version_dependent_region`.

**Target gate (supersedes the region rules above).** Review found eight version-skew shapes no region model sees (a stored flag, a helper, a class constant, a loop condition, an early exit, the file-top polyfill return, a file loaded only behind a version check). The families therefore judge only where every targeted PHP is the analysing engine: `Folder::arity_target_exact`, true when the declared target is exactly the runtime minor (`config.platform.php` 8.5.x, or a `php` constraint resolving to `~8.5.0` / `8.5.*`) with the absence family available. A range target leaves them dark until a per-minor arity table exists (mining follow-up). Under an exact target, a file that reads the PHP version at all (`version_region.rs`) is also not judged, the backstop for the indirection the walk cannot fold; an indirection through ANOTHER file stays a known gap. The bundled list gained `dba`, `FFI`, `Zend OPcache`, `uri` and `lexbor`.

## Amendment (2026-10-14): a trait user holds what its traits give it (type/arity run S8, #940; PENDING ratification)

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077
precedent). Source: #940 and #952 l3, under decision D1 of #1051; the design is
ADR-0105.

### A27. Leg (e) is the trait composition, not the trait bit

§4 leg (e) refused every class that `use`s a trait, §5 entered trait names into
the class-like index "as names, not yet flattened members", and A18 kept a
method a class obtains from a trait refused while trait bodies were not lowered.
All three are reopened by ADR-0105: trait members are lowered, and every chain
walk reads what a class *holds*, its own members first and then the ones its
trait composition gives it (`Cx::held_method` and its siblings), before the
parent's. Leg (e) is now the composition **declining** (two traits colliding, an
`insteadof`/`as` adaptation, an unresolvable, ambiguous or conditional trait, a
`use` cycle, or a reached file that did not parse), not the presence of a `use`.
A2i is unchanged for the importer; a conditional trait declines the composition
(ADR-0105 C7) rather than re-damming it. A trait name stays a name in §5's
sense: `extends` naming one, `new` on one and a chain node that is one still
answer as before.

## Amendment (2026-10-27): leg (f) is partly closed by the reflect method surface (issue #1112, run #1114 slice S11) — PENDING ratification

Designed in run #1114, slice S11 (#1112); landed in #1147.

The method-absence ladder's leg (f), "every chain class is project-defined — a chain
reaching a builtin ancestor waits for the sidecar reflect slice to enumerate that class's
method surface, Unknown-silent until then", is closed for the `method_exists` fold only,
and only with the sidecar. `ReflectedClass.methods` lists every method of the class,
inherited included, so a builtin node of the chain (the start class, a parent, an
interface) is answered by `Folder::reflected_class`, and the walk ends there. The call
lanes (`call.undefined-method`) keep leg (f) as written. Without the sidecar, or for a
class the sidecar cannot reflect, a builtin node stays `Unknown`. A builtin ancestor
node's private methods do not count, and the fold answers only when the project's
declared PHP target is the sidecar's minor or undeclared. See
[ADR-0106](0106-a-condition-narrows-along-its-paths.md) §2.7.

## Amendment (2026-12-06): A11 demotes a verdict, not a lane (issue #1161, slice 1 of the PHP version window #1160) — PENDING ratification

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077 precedent).
Owner decision D4 of #1160. The code has cited A11 as "ADR-0052 amendment A11"; its
text is A11 above, and the comments this amendment touches now cite ADR-0049.

**What A11 said, and what the code did.** A11 demotes a catalog-backed is-a verdict
consumed for arm deletion to `Unknown` when the analysis version is skewed against the
catalog's pin, and called blanket demotion "v1". Five consumers read the verdict, and
they did not agree. The descendant closure and the guarded-arm exclusion of the
declared-receiver lane returned an obstacle on **any** skew, whatever the walks read, so
a non-final arm whose hierarchy is project source alone was silent off the pin
(`silent_under_a_php_minor_skew_for_a_nonfinal_arm` pinned it). The contract-arm
subtraction (`ProjectIsa`) demoted a catalog-backed `Yes` and `No`. The operator sites
and the property-hook stand-in test demoted a catalog-backed `No` only.

**Decision.** One predicate, `Cx::deletion_verdict`: a walk's verdict is `Unknown` when
the walk expanded a builtin catalog row (`SupertypeWalk::catalog`) and the run is skewed,
and the walk's own verdict otherwise, `Yes` and `No` alike. The five arm-deletion
consumers A11 governs read it, through `Cx::deletion_is_a`. Other readers of the raw
`Cx::is_a` (the `instanceof` condition fold in `cond.rs`, and the is-a reads in
`contract.rs`'s acceptance and `value_tops.rs`) are as they were on the base, and are not
widened here:

1. **The descendant closure** (point 8, A4): a declared candidate's edge walks and an
   anonymous class's edges. A demoted verdict is an obstacle, as any `Unknown` is. The
   blanket return is gone. The closure has two readers, and both move: the
   declared-receiver method lane (`call.undefined-method`, `phpdoc.undefined-method`) and
   the declared-property lane (`property.undefined`, A20, through
   `arm_property_presence`), so `$b->nope` on a project-only `Base` now reports off the
   pin as well.
2. **The guarded-arm exclusion** (#1095): the arm's conjuncts against each guard, and the
   candidates against the guards and the other conjuncts. Here an `Unknown` *admits*, so
   a demoted `No` would admit a candidate the pin's catalog rules out and could turn a
   dead arm live: `if ($x instanceof Fin)` over a `Solo implements \Countable` is never
   entered, and reading the arm without its guard would report inside it. So a guarded
   reading that met a demoted verdict is `Unknown` as a whole (`GuardReader`), the
   per-verdict form of the old blanket. A genuine `Unknown` (an unresolvable name) admits
   as before, and the dam check stays.
3. **The contract-arm subtraction** (`ProjectIsa`), unchanged in effect.
4. **The operator sites** now demote a catalog-backed `Yes` too. Both decisive verdicts
   rule something out there (a `No` that no method runs on an exact class, a `Yes` that
   an operand is taken as it is or runs the `Iterator` methods and nothing else), and
   `Unknown` is a coverage gap, so the change can only add a gap.
5. **The property-hook stand-in test** (ADR-0099 §4.2): a stand-in is ruled out on `No`
   only, so its reading is unchanged.

At the pin the predicate is the identity and nothing changes. The skew input itself
(`effective_php_view`, the "equals the pin" comparison) is not touched here: slice 3 of
#1160 replaces it with the verified window.

**What it changes.** Off the pin, an arm whose closure and guards read project source
alone reports (`reports_under_a_php_minor_skew_for_a_project_only_arm`, inverting the
test above; the playground's 8.5 engine reports `$a->missing()` after
`$a instanceof Named` again). The reach is small: one class anywhere in the project that
extends a builtin class makes the closure of every non-final project arm read the
catalog (asking whether `Failure extends \RuntimeException` is-a `Base` walks
`RuntimeException`), so the closure stays an obstacle off the pin. A finer test, that a
catalog row can never lead back to a project class, would recover those; it is not taken
here, because a project class polyfilling a builtin name is exactly the case #1160 §3
shows unsound.

**Known and not fixed here.**

- **#1167, which must land before slice 3.** An `instanceof` guard whose class is a
  `class_alias` name is ignored by the guarded-arm reading, so the arm it should delete
  reports inside a branch it cannot reach. It reproduces at the pin, on the base as on
  this amendment. This amendment exposes it off the pin wherever every walk reads project
  source alone, and slice 3's window widens that exposure further.
- **A verdict can depend on the catalog without setting `SupertypeWalk::catalog`:**
  `class_identity`'s alias row (`Dom\DOMException`), `held_method` reaching a builtin
  `__toString` for a `Stringable` target, and `target_unseen`'s catalog lookup. The
  predicate reads only the flag, so these verdicts are not demoted on a skew. No false
  positive could be built from them inside 8.4 to 8.6 (review of #1165). A row that
  changes between window minors would need the flag set on these paths too.

**Witnesses** (PHP truth with `php -n` on 8.4.25, 8.5.10 and 8.6.0, identical on all
three). Reported off the pin and true: `$b->tyop()` on a project `Base` with and without
a clean `Sub`; `$x->qq()` under `instanceof T` over `Solo` with `SoloT extends Solo
implements T`; the playground's `Named` snippet; `$b->nope` on a project-only `Base`
and `Sub` (`Warning: Undefined property` on all three). Silent off the pin and reported
at it:
the `Base` arm beside `class Failure extends \RuntimeException` (true at the pin: `Error`
on all three); `\ArrayObject|Guest` after a negative `instanceof \Traversable` (the
deletion rides the catalog's `Yes`). Silent at both: `instanceof Fin` over
`Solo implements \Countable`, and over `Solo` with `SoloC extends Solo implements
\Countable`, where PHP never enters the branch. The predicate table
(`a11_verdict_table`) crosses `Yes`/`No`/`Unknown`, walk read the catalog or not, and
skewed or not with the five consumers, every cell written out; its `SoloC` case judges
the guarded-arm site whole, and fails when `GuardReader`'s demotion leg is turned off.

## Amendment (2026-12-08): A11's pin is a verified window (issue #1163, slice 3 of the PHP version window #1160) — PENDING ratification

Status: PENDING ratification (post-hoc-ratification mode, ADR-0077 precedent). Owner
decisions D1 to D4 of #1160 (2026-12-06). The 2026-12-06 amendment above made A11 demote a
verdict instead of a lane; this one moves what A11 compares against.

**1. What A11 said, and what the code did.** A11 trusted a catalog-backed verdict when the
project's minor *equals* the pin. Two predicates compared against `PINNED_PHP`:
`effective_php_view`'s skew flag (a declared target skewed unless it is exactly the pin,
else the runtime against the pin) and the folder's `curated_rows_admitted` (the same rule),
which admits the curated return facts and the resource producer, parameter and value rows.
`steins doctor` mirrored the first by hand. Measured on the three witnesses of #1153, three
runtimes (8.4, 8.5, 8.6) by nine declared targets, the lanes reached 2 of 27 cells at any
pin, and none of the ten public corpus projects declares a single-minor target. Seven tests
encoded the equality, with 8.4.12 or `PIN - 1` as "off the pin".

**2. The measurement.** The hierarchy mined at `php-8.4.26`, `php-8.5.11` and `php-8.6.0`
has no common row whose supertypes differ (slice 2, #1162, merges the three tags and refuses
a row that changes); the engines agree with it on what they load (`window_edges` on the CI
matrix). The curated resource and return-fact rows hold at every window tag's stub and in
95 of 95 probe transcripts re-run on 8.4.25, 8.5.10 and 8.6.0. At 8.3 both tables are
measurably wrong: `SplObjectStorage` has no `SeekableIterator` edge, and
`libxml_set_streams_context` accepts a closed handle. The property is a per-window
measurement, so the window ends at 8.4.

**3. Decision.** The catalog is verified for the window `[WINDOW_FLOOR_PHP, PINNED_PHP]`,
8.4 to 8.6.

- **R-window.** One predicate, `steins_infer::catalog_window`, reads the declaration
  (`DeclaredPhp`: none, a readable target, or a string the parser cannot read) and the
  runtime, and answers `Inside`, `Outside` or `Unconfirmed`. A readable target is read as a
  range through `steins_catalog::in_verified_window` and the runtime as the one-minor range
  it is; the runtime must also lie in the declared range. A declaration whose deciding
  string the parser cannot read (`">= 8.1"`, `"^8.1 | ^8.2"`, issue #1112) is `Outside` on
  every runtime: it may reach below the window, and nothing says it does not. The deciding
  string is the one issue #28 reads: a readable `config.platform.php` decides beside an
  unreadable `require.php`, and an unreadable platform pin is unreadable whatever
  `require.php` says.
  Nothing declared and no runtime is `Unconfirmed`. A11's skew is `Outside`; the
  curated rows are admitted on `Inside` (with the 64-bit engine, as before); doctor's Catalog
  section and its `catalog-pin-match` assertion print and test the same answer. A ceiling
  above the pin is clamped to it (D1), so `^8.5` is read as 8.5 to 8.6; a range whose floor
  lies below the window (`^8.1`) stays outside (D3). The runtime must be inside as well: a
  table read at php-src 8.6 says nothing about an 8.7 engine, whatever the project declares.
- **R-row.** The analysis floor is the declared target's floor, else the runtime minor, and
  none for an unreadable declaration. A walk that expands a hierarchy row newer than the
  floor (`builtin_class_since`, slice 2) answers `Unknown` for every reader of the walk
  (`Cx::versioned_verdict`): arm deletion through `Cx::deletion_verdict`, contract
  acceptance and the other readers of `Cx::is_a`, and the throw lane (D2). With no floor
  known, any such row counts as newer. Every context carries the run's floor, the
  auxiliary passes' included: `Cx::new` and `Fixpoints::new` take it, so the effect and
  throw fixpoints, the persisted own rows and the sweeps cannot read a walk at another
  floor than the file walk does.
- **R-verdict** is the 2026-12-06 amendment, unchanged.

A runtime outside the declared range is `Outside`. Issue #28's gate (the absence family's
`target_admits_runtime`) already stands the engine-held lanes down there; reading it as
outside the window too makes A11 agree with it, and lets doctor say what the analyzer does.

**4. Why this is the recorded refinement and not a version matrix.** A11 recorded per-minor
table generation as its later refinement. The window is that generation stored as the pin's
table plus each older minor's difference from it: `since` is presence across the window's
tags, derived as ADR-0094 §2 derives a constant's, and a changed edge would be refused at
the merge. Hierarchy rows carry `since`, an explicit exception to ADR-0056 §2's refusal of
per-fact version tags (D2). The curated rows get no per-row tag, only the table-level claim
that CI holds, so ADR-0056's refusal stands for them.

**5. The invariants and who holds them.** The stub merge at mining time, for every
extension (`merge_hierarchy.py`); the three engine tests (`window_edges`,
`window_resource_rows`, `window_return_facts`) on every minor of the CI matrix, for loaded
extensions; and the CI matrix containing every window minor. A pin bump now adds rows with
a `since` and moves the window's top; it no longer flips who is served.

**6. What stays refused.** Version emulation; a floor below 8.4 until its rows are mined and
an engine holds them (slice 4); a runtime outside the declared range; the curated rows on a
32-bit engine (`fold.rs`'s width gate, so the 32-bit playground engine keeps A11 and not
the curated rows); and the `--no-php` posture, where no window is confirmed and the curated
lanes have no engine.

**7. The polyfill case.** A project that declares an 8.6-only class twice (a polyfill of
`Io\Poll\PollException` in two files) leaves `find_class` without an answer, so the walk
reads the catalog's 8.6 row on an 8.5 floor. On PHP 8.5.10 `g(new Mine)` runs past
`if ($x instanceof \Io\IoException) return;` and calls `$x->only()` without error, so a
finding that the receiver is `{Other}` is false there. R-row demotes it; on an 8.6 floor the
finding stands and is true. Acceptance reads the same walk: a polyfill that implements
`Countable` passes `c(new Mine('m'))` on 8.4 and 8.5, where the 8.6 row says no
`Countable`, so `type.argument-mismatch` is false there and `Cx::is_a` answers `Unknown`.

**8. Membership.** A hierarchy row newer than the analysis floor is not "a class PHP
declares" for the readers that take it so. `class.undefined`'s extra-silence leg and the
callable class-half absence test no longer read such a row as a subset of the sidecar's
answer (`StreamException` and `catch (\Io\IoException)` on 8.5: `Class "StreamException"
not found`), so the sidecar decides, as it did before the catalog read 8.6.
`Cx::catalog_class_holds` is the one test, and the rebind rule's engine-constructor check,
`is_unminted_alias`, `target_unseen`, the reach site's engine-class constant and the
operator chain's engine-class end read it as well. The display, notice and doctor readers,
the builtin method-return walk (whose start class the caller has already proven absent
from the project) and the site model's engine-class test keep the raw table.

**9. Witnesses.** #1163's table, run against real PHP 8.3.33, 8.4.25, 8.5.10 and 8.6.0
(`php -n`). K1 to K3 (#1153's three) report in every cell whose floor and runtime lie in
the window and whose runtime lies in the declared range; K4 and K5 (a catalog walk) report
there and are silent for `^8.1`, `^8.3` and a runtime of 8.3; K6 is unchanged; K7 reports
`class.undefined` twice on an 8.5 runtime with no target and with `platform 8.5.0`, and is
silent on 8.6. S1 is silent on an 8.5 floor and reports on 8.6; S2 and S3 (an 8.4 edge and
an 8.4 resource behaviour) are silent below the window; a runtime outside the declared
range stays silent; `--no-php` is unchanged on the public corpus. The unit table
(`fold_args::php_view_tests::the_window_table`) crosses every state of the declaration
(none; read, by shape and floor; unreadable alone or beside a readable string) with the
runtime, every cell written out, and `tests/it/version_window.rs` runs the witnesses
against a boot surface per minor.
