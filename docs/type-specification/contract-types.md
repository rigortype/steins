# Contract Types and Acceptance

**Status: implemented** (`steins-contract`; ADR-0029, ADR-0030, ADR-0038).

A **contract type** is a PHPDoc type expression lowered into a small semantic
form (`ContractTy`) and judged against the value domain. It is the bridge
between the *syntactic* PHPDoc AST and the *extensional* facts of
[value-domain.md](value-domain.md).

## Two acceptance relations, never mixed

Steins runs two distinct acceptance judgments, and confusing them would be a
false-positive vector.

| Relation | Governs | Coercion | Layer |
| --- | --- | --- | --- |
| **Runtime acceptance** | native parameter/return/property types, checked by PHP itself | yes — under the *calling file's* `declare(strict_types=1)` | `proof` |
| **Contract acceptance** | PHPDoc `@param`/`@return`/`@var` types, never checked at runtime | **none** — pure set semantics | `contract` |

Under contract acceptance a numeric string `"5"` does **not** satisfy `int`.
Under runtime acceptance in weak mode it does. The two never share a code path.

This document specifies contract acceptance. Runtime acceptance is PHP's own
rule, applied per the calling file's strict mode against PHP 8.1+ semantics
(ADR-0011).

## Lowering

`lower(&Type) -> ContractTy` is **total**: every parsed PHPDoc AST lowers, with
`ContractTy::Opaque` as the honest floor. Keywords normalize into a small
semantic vocabulary so acceptance is Kleene composition over a handful of leaf
rules instead of a keyword zoo:

- `scalar` → the union of the four bases.
- `positive-int`, `negative-int`, `non-negative-int`, `int<lo, hi>` → `IntIn`.
- `float<lo, hi>`, `positive-float`, `negative-float`, `non-negative-float`,
  `non-positive-float`, `finite-float` → `FloatIn` (a `FloatRange`, PHPStan's
  `FloatRangeType`). `float<lo, hi>` takes int or float literal bounds or
  `min`/`max` (`-INF`/`INF`), both inclusive; `lo > hi` is `never`. An int bound
  widens to the nearest double, as PHP's `(float)` and PHPStan's
  `resolveFloatRangeBound` do (`float<0, 9007199254740993>` is
  `float<0, 9007199254740992>`). **`NAN` is in no range**, `float<min, max>`
  included (PHPStan: "float without NAN"). An int is judged by the float it
  widens to, as `float` itself admits it.

  A `FloatRange` is an inclusive interval of **ordinals** — each non-`NAN`
  double's position in PHP's comparison order, both zeros at one point
  (PHPStan's `toOrdinal`). An open end is therefore the closed end at the
  neighbouring double, so every set has one value: `positive-float` *is*
  `float<5.0E-324, max>`, `negative-float` is `float<min, -5.0E-324>`, and
  `finite-float` is `[-PHP_FLOAT_MAX, PHP_FLOAT_MAX]`. Containment, disjointness,
  hull and intersection are integer-interval operations.

  The value lattice carries no float refinement, so a declared range seeds a
  plain `float` fact. Against a proven value it decides exactly. Against an int
  fact it decides both ways, by the one interval the fact's ints widen to (the
  widening is monotone): `int<6, max>` violates `float<0, 1>`. Against a float
  fact it is `Maybe` — `float` holds `NAN`. `subsumes` between two intervals is
  `Yes` on containment, `No` when they share no float, and `Maybe` on a partial
  overlap. An interval **accepts** an int but is never its **supertype**
  (PHPStan's `isSuperTypeOf` is `No` for any int): `subsumes` of an int arm by
  an interval keeps an acceptance `No` and turns an acceptance `Yes` the
  intervals alone carry into `Maybe`, so `exclude-from<int<0, 5>, float<0, 10>>`
  keeps `int<0, 5>` instead of reaching `never`. Plain `float` still subsumes
  `int`.
- The **refined-string grid** (issue #240) → `StrWith`: a core rung ∈ {—,
  `non-empty-`, `non-falsy-`, `numeric-`, `non-falsy-numeric-`} followed by a
  casing rung ∈ {—, `lowercase-`, `uppercase-`, `uncased-`}, suffixed `-string`.
  Twenty cells, one word each — `non-falsy-lowercase-string`,
  `numeric-uppercase-string`, `uncased-string`, … — and the grid is exactly what
  the speller emits, so every cell round-trips through the lowering it came from
  (`every_grid_cell_round_trips`). `non-falsy-numeric-` is its own core rung
  because `numeric-string` does **not** entail `non-falsy-string` (`'0'` and
  `'0.0'` are numeric and falsy). The casing rung is `strtolower($s) === $s` (an
  identity, so an uncased string satisfies both halves — which is what `uncased-`
  names) and is orthogonal to the length/falsy axis.

  **Divergence (ADR-0030).** PHPStan spells these sets as intersections
  (`lowercase-string&uppercase-string`, `non-falsy-string&numeric-string`) and
  parses only the `non-empty-` casing compounds as single words. Steins keeps a
  single identifier per cell: the acceptance relation judges the two spellings
  equal (`lower` maps `A&B` to `Inter`, and an all-`StrWith` intersection folds
  to the same predicate set), while a compound keyword is what the emitted phpdoc
  can lower back through. The cost is that `uncased-string` and the
  `non-falsy-`/`numeric-` casing compounds are not PHPStan vocabulary — PHPStan
  reads them as class names.

  **That cost is accepted deliberately, by owner ruling (2026-08-08), with the
  full grid kept.** It is not a detail of the implementation: `transform` and
  `annotate` write these words into the project's own docblocks, so a project
  running both tools will see PHPStan reject an annotation Steins authored. The
  alternatives — trimming the grid to the `non-empty-` compounds, or lowering
  only the emitted spelling to a PHPStan-parseable cell — were weighed and
  declined in favour of one vocabulary that says what the domain actually holds.
  Steins' vocabulary is Steins' (ADR-0030); the acceptance relation still judges
  PHPStan's intersection spelling equal to the cell, so *reading* PHPStan-shaped
  annotations is unaffected — only what Steins *writes* diverges. An adopter who
  needs PHPStan-parseable output should not run the docblock-writing transforms
  until that is offered as a choice.
- `decimal-int-string`, `non-decimal-int-string`
  → `StrWith`, and NOT part of the grid above (neither is a spelling the speller
  emits; both widen to the cell their closure names).
  The array-key-cast pair is the engine's own `ZEND_HANDLE_NUMERIC_STR` rule —
  `'123'` becomes an `int` key, `'007'`/`'+1'`/`'-0'` and anything past
  `PHP_INT_MAX` stay string keys — so `decimal-int-string` is strictly narrower
  than `numeric-string` and entails it (plus, its alphabet being uncased, both
  casings). It does *not* entail `non-falsy-string`: `'0'` is one.
  `non-decimal-int-string` is the complement **within `string`**, so it is far
  wider than its name (`''`, `'foo'`, `'1.2'`, `'18E+3'` all qualify).
  `StrPreds` is a conjunction over positive literals, so the two are two bits
  rather than one bit and a negation: a *proven value* is decided exactly, while
  an *abstract fact* carrying one bit answers `Maybe` against the other — sound,
  and the honest ceiling of a lattice with no negation.
- `non-null-mixed`, `non-empty-mixed` → `MixedMinus(MixedCut::{Null, Falsy})`,
  and `non-empty-scalar` → `Inter[scalar, MixedMinus(Falsy)]`. The only
  **negative** leaf in the vocabulary: neither spelling is a union of the forms
  above, because the value lattice has no object inhabitant (so "anything but
  null" cannot be enumerated) and no float refinement (so "float minus `0.0`"
  cannot be spelled). The cut is a *value* predicate — `php_is_falsy` is the
  definition — so a proven value is decided exactly; against an abstract fact it
  decides only where the fact's own refinement answers (a `non-falsy-string`, an
  int range missing zero) and is `Maybe` elsewhere. Deliberate divergence:
  PHPStan resolves `non-empty-scalar` to `float|int<min, -1>|int<1, max>|
  non-falsy-string|true` and so stays silent on `0` and `0.0` (its `float`
  member is never narrowed and int-is-accepted-where-float-is-expected lets both
  back in); Steins spells the subtraction and rejects them.
- `class-string`, `interface-string`, `trait-string`, `enum-string` →
  `StrWith(CLASS_STRING)` — a value property, judged like any other string
  refinement (issue #236).
- `literal-string`, `callable-string`, `numeric-int-string` → `StrOpaque`.
  `non-empty-literal-string` → `Inter[StrOpaque, StrWith(NON_EMPTY)]`, the
  lowering `literal-string&non-empty-string` already had: `''` is refuted by
  the length half, and the provenance half keeps every other string `Maybe`.
- `int-mask<f₁, f₂, …>`, `int-mask-of<f₁|f₂|…>` → every bitwise-or
  combination of the flags, `0` included, following PHPStan's
  `expandIntMaskToType`: `IntIn` when the combinations are contiguous or number
  more than 128, the `LitInt` union otherwise. The context-free lowering reads
  int literals only and floors to `Opaque` on anything else; a class-constant
  operand (`int-mask-of<Flags::*>`, `int-mask<Flags::A, Flags::B>`) is resolved
  at acceptance, where the project index is, and only when every constant the
  pattern matches across the whole class-like closure is a known int literal —
  a mask built from part of the flags would refuse the combinations the rest
  make.
- `list<T>`, `non-empty-list<T>` → `ListOf`; `array<K, V>`, `T[]` → `MapOf`;
  `iterable<K, V>` → `IterableOf`.
- `array{…}` / `list{…}` → `Shape`.
- `callable`, `Closure`, `callable(P): R` → `CallableTy(Option<CallableSig>)`
  — `None` for the bare forms, `Some(sig)` carrying the lowered parameter and
  return contracts. A template-bearing signature (`callable(T): T`) drops to
  `CallableTy(None)`, so every carried signature arm is a ground contract.
- `A|B` → `Union`; `A&B` → `Inter`.
- A class or interface name → `Class(name)`, lowercased and still unresolved:
  lowering has no namespace, so the caller resolves every class name in the
  lowered type, nested ones included. A name written fully qualified keeps its
  leading `\`, which tells that resolver `\Foo` is the global `Foo` and not `Foo`
  relative to the docblock's namespace (issue #699); a resolved name has no `\`.
  A generic class reference (`Collection<T>`) lowers to the same
  `Class(name)` — the type *arguments* are not a `ContractTy` concern: proven
  argument *values* ride the check-time value carrier and are judged at the
  direct-`new` argument position (ADR-0032 stage 1; see
  [object-model.md](object-model.md)).
- `template-type<Subject, Owner, 'TName'>` → `Opaque`, at *every* arity: it is
  known vocabulary this lane models no relation for (issue #360). The name is
  checked before the argument count, so PHPStan's error-type arities floor here
  silently too (a registered divergence). Without the entry it would read as a
  class named `template-type` — a nonexistent-class reference, the same wrong-`No`
  hazard `key-of`/`value-of` solve — which is why the floor is `Opaque` and not
  `Class`.

  **What this lane sees is already the residue.** The utility is *resolved* one
  layer earlier, where phpdoc envelopes are built (issue #361): a node whose
  answer is decidable from declarations is rewritten into the type it names
  before anything reaches here, so `template-type<Box<int>, Box, 'T'>` lowers as
  `int` lowers and this entry never fires on it. It has to happen there, because
  finding `'TName'`'s position needs the owner's `@template` list out of the
  project index and this crate has no index — the same reason `Class(fqn)` hands
  the class question back to each lane's own machinery. A `@return` whose subject
  is a class-level template of the receiver is decided one layer out again, at
  the call site, where the receiver's generics carry exists (issue #362); so is
  one naming the declaration's own function- or method-level template, off the
  carry of the argument that bound it (issue #363). Both produce contract *arms*
  directly rather than a node to lower, so this lane never sees those spellings
  either. The floor is what remains for everything neither the declarations nor a
  carry decide.
- `unset` → `ContractTy::Unset`, the **possibly-undefined pseudo-type**
  (ADR-0087, issue #395). `/** @var \DateTime|unset $x */` is the Blade-view
  idiom: `$x` is a `\DateTime`, or the variable is not defined at all. The member
  states something about the *binding*, so it contributes **no value** — it is
  not `null`, not `void`, not `never`, not `mixed` — and the arms of
  `\DateTime|unset` are exactly the arms of `\DateTime`. It is **non-shadowable**
  (`unset` is a reserved language construct, so `class unset {}` does not parse),
  unlike every pseudo-type that is also a legal class name.

  It has its own leaf rather than a `KNOWN_UNENFORCED` entry for two reasons: the
  opaque floor spells back as `mixed`, so `\DateTime|unset` would round-trip as
  `\DateTime|mixed` and lose the word the author wrote; and every other name in
  that table denotes some unmodeled *set of values*, which this one never will.
  The word is carried through lowering for the speller alone and dropped from the
  value lane at one boundary (`flatten_arms`), so a `T|unset` arm list is
  *structurally* a `T` arm list and no later reader sees the variant. A bare
  `@var unset $x` lowers to an empty arm list — the "no envelope, seed nothing"
  outcome (ADR-0029) — and reports nothing. The leaves that remain reachable
  floor honestly: acceptance answers `Maybe` (never `Never`'s `No`, which would
  convict every value a bare-`unset` variable holds) and `to_fact` answers
  `None`.

  What a `T|unset` read *means* — `isset`/`empty`/`??`/`??=`/assignment
  discharge, the guard never redundant, and the `phpdoc.maybe-undefined` id — is
  issue #396, and it attaches to an inline `@var` naming a **top-level** local
  and to nothing else. In every other position (`@param`, `@return`, a property
  `@var`, `$this->p`, a function-scope local, a nested `array<int, unset>`) the
  member is **inert** (ADR-0087 §5, issue #397): no presence claim, no new
  finding — and no *lost* finding either, since the acceptance folds drop the
  member instead of folding its `Maybe` in. Registered as divergence-registry
  core entry 15 — PHPStan reports the spelling as an unknown class.
- Conditionals, offset-access types, const fetches, `$this`/`self`/`static`,
  templates, and anything the parser marks unsupported → `Opaque`. A
  **template name in scope shadows the class universe** for its own
  declaration's docblock types (issue #5): a bare, unqualified name declared
  by `@template` on the declaration or its enclosing class-like lowers
  `Opaque` even when a real class of that name exists. The shadow match is
  deliberately case-insensitive — over-shadowing only ever silences — and a
  `\`-qualified or namespaced reference opts out and still resolves to the
  class.

## The judgment

Two entry points, both returning [`Certainty`](certainty.md):

- `admits_val(ty, &Val)` — is this concrete value in the contract's denotation?
- `admits_fact(ty, &Fact)` — is *every* value the fact denotes admitted?

Everything is Kleene composition: `and` for "all conditions hold", `or` across
union members, and an all-members fold for "every possible value".

Only a definite **`No`** is ever reported. `Maybe` is silence.

The abstract-fact path uses a documented sound under-approximation: a union that
only *jointly* covers a base — `int<min,0>|int<0,max>` against a general `int` —
answers `Maybe`, never a wrong verdict. Steins would rather be silent than
compute a joint-coverage decision it cannot justify.

## Leaf rules worth knowing

These are the places where "obvious" would be wrong.

**`float` accepts `int`.** PHPStan core semantics, and PHP's own widening; an
int value satisfies a `float` contract with `Yes`. `to_fact` (`steins-contract`)
lowers a `float` declaration to `Fact::General { base: Float }` — what the slot
*holds* — while acceptance, which admits an int, is answered against the arm
lane, not the value lane (issue #607). A declared float interval (`FloatIn`)
seeds the same `float`, and a narrowed shape's dump renders such a field as
`float` from its declared arm rather than `mixed` (issue #424): the value lane
may not claim more than the lattice holds, and the declared type is never
spelled as less than it is.

**Float literal types compare by PHP value equality.** Int `5` satisfies the
literal type `5.0` (IEEE `==`), deliberately unlike the domain's set equality
where `5` and `5.0` are distinct values.

**`mixed` admits everything, including null. `never` admits nothing.**

**`unset` decides nothing — and is not `never`.** The possibly-undefined
pseudo-type answers `Maybe` for every value, because it says nothing *about* a
value (ADR-0087). `never`'s `No` would be the arithmetically tidy answer for a
member no value inhabits, and it would convict every value a bare `@var unset $x`
variable holds. The union case never reaches the leaf: the member is dropped
twice over — out of the arm list at `flatten_arms`, and out of a union's own
or-fold in `admits_val`/`base_only`/`admits_shape_fact` — so `\DateTime|unset` is
judged as `\DateTime`. The second drop is not redundant: without it the leaf's
`Maybe` would absorb a sibling's `No` and a `@param \DateTime|unset $d` would
accept an argument `@param \DateTime $d` refuses (ADR-0087 §9.1).

**Provenance-flavored string types can never answer `Yes`.** `literal-string`
and `callable-string` lower to `StrOpaque`: a non-string is `No`, a string is
`Maybe`. Membership in these types is a fact about where a value *came from*,
not about the value, and Steins does not do taint tracking (ADR-0038). It
reserves value-provenance labels as the general mechanism, unimplemented.

**`class-string` is not one of them.** Naming a class-like is a property of the
value, so it lowers to a `CLASS_STRING` refinement instead (issue #236,
ADR-0038's amendment): it **refutes** the strings PHP's identifier grammar rules
out (`''`, `'0'`, `'123'`) and **satisfies** `string`/`non-empty-string`/
`non-falsy-string`. What it still never answers is `Yes` for a concrete
identifier — whether `'App\User'` is in the class table needs the class table,
which `StrPreds::of` has not got — so that stays `Maybe`. `class-string<T>`
drops its bound and is carried as plain `class-string` (issue #10).

**`callable` is `Maybe` for strings and arrays.** A string may name a function,
a two-element array a method; other scalars are `No`. A declared
`callable(P): R` **signature** is not consulted by value/fact acceptance at all
— a runtime string value cannot be judged against a call shape. The signature is
consumed only by the closure-argument variance check
([closures.md](closures.md)).

**`Opaque` is always `Maybe`.** By construction, never by omission.

## Arrays, lists, and shapes

`array{…}` and `list{…}` are specified per PHPStan issue #14939, a deliberate
divergence entry (ADR-0030 — see [divergence-registry.md](divergence-registry.md)):

- **`array{…}` is an order-agnostic key *set*.** Positional fields get keys
  assigned automatically (`array{int, string}` has keys `0`, `1`), but matching
  is by key, not by position.
- **`list{…}` is a positional key *sequence*.** `list<T>` additionally requires
  keys to be exactly `0..n-1`.
- **Sealed shapes reject extra keys.** An unsealed tail (`...<K, V>`) admits
  extras against the tail contract.
- **Optional fields** (`a?: int`) may be absent.

Acceptance of an array value requires the *whole array* to be known — see
`Val::Array` in [value-domain.md](value-domain.md). A partially-known array has
no fact, so it is silent.

## The normalizer

`steins-contract::normalize` is the type-side normalizer (ADR-0052 §4),
**extracted from the honesty renderer's dedup/subsumption logic rather than
built as a fresh combinator layer** — the explicit discharge of ADR-0030's
"no TypeCombinator/TypeUtils layer" refusal.

Types stay syntactic **arm lists**, judged arm-wise through the single
acceptance relation above. The module adds no parallel judgment; `subsumes`
reduces an arm to the denotation query acceptance already answers. Its surface is
final:

| Function | Role |
| --- | --- |
| `subsumes(a, b)` | pairwise arm subsumption, trinary |
| `arm_eq(a, b)` | semantic type equality — **defined only** as mutual subsumption (ADR-0030 registry entry 5) |
| `dedup_arms(arms)` | order-stable dedup + subsumption collapse, then interval absorption (`merge_int_arms`, `merge_float_arms`: `positive-float\|0.0` is `float<0.0, max>`) |
| `summarize_vals(vals)` | proven value set → normal-form arm list |
| `subtract(arms, subtrahend)` | arm-wise negative narrowing (see [narrowing.md](narrowing.md)) |

There is deliberately **no** `union(A, B)` and no generic `remove(T, S)`: joins
stay the value domain's job. Provenance-flavored arms are barred from the
normalizer's vocabulary by the type system — `ContractTy` carries no provenance
slot — so the equality rule cannot be violated by review error.

Every function is **pure** in its arguments: no inference, no cross-scope
coupling, no whole-project ordering dependence (the ADR-0048 constraint that
keeps position queries reachable).

`steins-contract::spell` renders a summarized arm list back to a terminal-safe
PHPDoc type string (`int|numeric-string|null`, `'GET'|'POST'`). It spells the
literal and range arms a lowered PHPDoc envelope carries value-precisely —
int-range (`IntIn` → `int<1, 5>`, `positive-int`), int literal (`LitInt` → `5`),
float range (`FloatIn` → `float<0.0, 1.5>`, `positive-float` →
`float<5.0E-324, max>`, a point → its literal) and float literal (`LitFloat` →
`1.5`) — extended for the contract-arm dump
surface (ADR-0052 §9); the docblock renderer is unchanged, since a summarized
value set never produces those buckets (its int members collapse to `Base(Int)`).
Every float, there and in diagnostics, takes PHP's own spelling
(`steins_domain::php_float_repr`, PHPStan's `ConstantFloatType::describe`):
`(string) $f` under `precision = -1` with `.0` on an integral finite value, so
`5.0`, `0.0001`, `1.0E-5`, `10000000000000000.0`, `1.0E+17`,
`1.7976931348623157E+308`, `INF`, `-0.0`.
It is the one shared spelling, consumed by both the `annotate`/dump emitters and
the docblock renderer in `steins-edit` — the latter layering docblock-literal
armor (`*/` and raw-newline widening) on top before delegating.
