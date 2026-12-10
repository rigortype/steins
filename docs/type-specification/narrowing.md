# Control Flow and Narrowing

**Status: partial** — the parts that are absent are marked inline and collected
in [not-implemented.md](not-implemented.md). ADR-0031 (branch analysis),
ADR-0052 (narrowing and subtraction).

## The trace model

Propagation runs over a **linear trace IR** per scope (ADR-0027): a flat list of
statements the analyzer understands, with everything else lowered to an explicit
unknown. Control flow is added to the trace **one construct at a time** — the
ADR-0027 ratchet — so that what the trace does not model is visible in the IR
rather than hidden in the walk.

Modeled today:

| Construct | Trace form |
| --- | --- |
| `if` / `elseif` / `else` (statement form) | structured sub-traces per branch |
| `match` / `switch` | arms + optional default, with strict/loose comparison distinguished |
| `assert($expr)` | a guard applied to the fall-through env at the `Verified` stratum (read as a throw-guard — owner ruling, ADR-0052 amendment) |
| `throw`, `exit` / `die` | trace terminators |
| loops, nested blocks, a `try` holding a `goto` or a label | `Opaque { writes, reads, poisons }` |
| `try` / `catch` / `finally` | the block, each `catch` and the `finally` walked; the exits that complete normally joined (ADR-0027, #943) |
| `goto`, labels, `declare`, `__halt_compiler`, anything unsure | `Barrier` |

A `match` used as an **expression** — `$r = match (…)`, `return match (…)`,
`echo match (…)`, `f(match (…))` — is structured too, as an entry placed ahead of
the statement that consumes its result. Its arms are walked, its subject is
refined per arm, and its dead arms are pruned exactly as the statement form's
are; what the expression itself evaluates to is a separate question and is not
answered here, so the consuming statement's value lane is unchanged. A `match` in
an `if` condition or a loop header is evaluated in an env this pass does not
hold, and stays `Opaque`.

`match`/`switch` structuring is **all-or-nothing**: the subject and every arm
condition must lower to a bare variable or a literal, and every non-empty
`switch` case must terminate without fall-through. A single unrepresentable arm
makes the whole construct `Opaque` — partial structuring would be unsound for
`match`'s first-match rule and its `\UnhandledMatchError` on no match.

### What `Opaque` costs, precisely

An `Opaque` construct does not erase the environment. It forgets:

- **`writes`** — every variable the subtree may assign, over-approximated
  (assignment lvalues, compound assigns, `++`/`--`, `foreach` bindings, `catch`
  parameters, `list()` destructuring), *plus* every variable handed to any call
  inside it (by-reference conservatism).
- **`reads`** — every *other* variable the subtree merely mentions. This is not
  paranoia: a construct that reads a variable may branch on it and early-return,
  so the fall-through path can *exclude* the currently-known value. Keeping the
  binding would assert an unreachable path.
- everything, when **`poisons`** is set — the subtree contains an ADR-0001
  poison marker.

Nested function and closure bodies are separate scopes and are not descended.
Over-collection is always sound: it only forgets more.

A known residual gap, recorded rather than hidden: a construct that early-returns
on *every* branch makes all fall-through code dead, so even a fact about a
variable it never reads could describe an unreachable path. Closing that needs
real reachability analysis and is deferred until the trace models control flow.

### What a statement's calls cost

A variable handed to a call is forgotten *after* that statement — a callee's
`&$x` parameter is an alias of the caller's lvalue. That drop is **declined**
for a variable the callee provably cannot reach (ADR-0070). PHP passes scalars,
strings and arrays by value with copy-on-write, so a by-value parameter is a
copy and the caller's binding is untouchable; `array_first($a)` therefore leaves
`$a`'s shape standing for the next line. All five must hold, per variable:

1. **every** occurrence of the name in the statement is a plain positional
   argument of a callee that resolves — a project function (its declared
   `&$x` bit answers) or a builtin whose argument semantics the catalog states;
2. the argument is **by value** at that position;
3. the binding is **value-semantic**, not an object handle (a handle is copied,
   the object is not, so its heap facts always drop);
4. neither the calling scope nor the callee's own body is poisoned (below) —
   the callee half is what excludes a `global $x` reaching a caller local;
5. `isset`/`empty`/`unset`/`list` are constructs, not calls, and never route
   through this path at all.

Anything else keeps the blanket drop, and so do the v1 exclusions: method,
static and constructor calls, dynamic callees, named and general-spread arguments,
variadic positions, and the `Opaque` write set above. `preg_match($re, $s, $m)`
is the shape of the whole rule — `$s` survives, `$m` does not. Survival and
*assignment* are different questions: a name the drop condemns here can still be
re-bound on the branch where the callee is proven to have written it (see
[Out-parameter seeding](#out-parameter-seeding)).

### Scope poisoning

A scope containing `extract`/`compact`, `global`, `static $x`,
variable-variables, reference assignment, by-ref closure capture, or
`include`/`require`/`eval` is **poisoned**: no variable value is ever considered
known anywhere in it (ADR-0001 give-up list).

## Three fact lanes

A variable can carry three independent kinds of knowledge. Keeping them separate
is what lets each be consumed only where it is sound (ADR-0052 §1).

**1. Value facts** — the four-layer [`Fact`](value-domain.md), in the walk's
environment, with a [trust stratum](trust-stratification.md) and a provenance
line. This is the lane that answers "what value is this".

**2. Contract facts** — the variable's *declared* type as a lowered, syntactic
**arm list**, seeded at scope entry and narrowed arm-wise by guards. The seeding
is a trichotomy over the native type and the `@param` PHPDoc, under the trust
order's subset discipline (ADR-0052 §9, `refine_contract_arms`): a native member
the PHPDoc **provably cannot cover** (`string` under `int`) is a contradiction
and seeds **nothing** — the docblock never widens past the runtime-enforced
native type; a PHPDoc arm that covers a native member **exactly** stays
`Verified`; a strict refinement within it (`positive-int` under `int`) is
`Asserted`. With no native type every PHPDoc arm is `Asserted`; with no PHPDoc
every native member is `Verified`. An undecidable is-a (two unrelated classes)
is *not* a contradiction — the arm stays, the FP-safe side. Consumed by exactly
four things: arm filtering, `instanceof` implication, catch matching, and the
declared-receiver lane. It is **never** consumed by `call.on-null` proofs, arity
checks, the exact-receiver `call.undefined-method` lane, or binding descent.

The per-arm stratum is not decoration: the declared-receiver lane routes its
finding on the **minimum** stratum across the surviving arms (ADR-0049 A13). An
all-`Verified` lane emits `call.undefined-method` on the proof layer; one
`Asserted` arm keeps the whole finding on `phpdoc.undefined-method`. So a
docblock that merely restates the native type costs nothing, and a docblock that
refines past it moves the finding off the default surface — the trust order,
observable.

A plain copy `$c = $o` carries the lane to the destination unchanged, arms and
strata alike: the copy binds the same value, so the same declared possibilities
hold of it. Narrowing on the copy subtracts from the copy's arms only.

The same refinement seeds the **declared-return arm list** at a call site
(`$x = f(...)` where `f` has a native/PHPDoc return): a uniquely-resolved user
target's return type refines the assigned variable's contract lane, as the floor
*below* every proven-value path (a folded literal, the R1 builtin return
envelope — [value-domain.md](value-domain.md)). **Verified membership is never
exactness**: a `: Foo` native return seeds an Instance-*membership* arm, not an
exact-class object — PHP guarantees the value *is a* `Foo`, but the runtime class
may be any subclass — so the arm feeds the declared-receiver lane and the
`instanceof` Yes-side only, never an exactness-requiring proof leg.

**3. Class facts (`Member`)** — guard-derived is-a bounds on an object variable:
`instanceof T` on the positive branch binds `T` into `yes`, the negative branch
into `no`. `Member` is deliberately **weaker than exactness** and is not fed to
the exactness-gated consumers. A `Member` on a `final` class is *not* treated as
exactness in v1 — a deliberate, recorded conservatism.

Objects themselves live in the heap store ([object-model.md](object-model.md)).

## Guards

A guard narrows a variable on the branch where it holds.

**Positive facts.** `$x === v` binds a `Singleton`. `is_int($x)` and kin bind the
base. A native-type seed at scope entry binds the declared type's fact.

**Negative facts** (ADR-0031 stage 2):

| Guard | Effect on the branch where it holds |
| --- | --- |
| `!== null` | clears the nullable flag |
| `!== v` | removes `v` from a finite layer |
| `!== ''` | adds `NON_EMPTY` |
| `<`, `<=`, `>`, `>=` against a literal | intersects the int interval |
| truthiness (`if ($x)`) | adds `NON_FALSY`, clears null |
| `instanceof T` | binds into the `Member` lane — **not** exactness |

`instanceof` binding nothing exact is the important one: membership is not
exactness, and treating it as such would make an exact-class fact *wrong* for a
subclass instance.

**Condition evaluation** is trinary. Over a finite candidate set, all member
pairs must agree for a verdict; any disagreement or undecidable pair yields
`Maybe`. `===` and truthiness are exact; `==` is settled **empirically against
PHP 8.5.8** rather than from the manual's table; ordering comparisons decide only
for concrete numeric operands, and any other pairing is `Maybe`.

**Which call is the builtin.** Every recognizer that matches a callee against a
builtin vocabulary — the `is_*` family, strict `in_array`, the `*_exists`
family, `array_key_exists`/`key_exists`/`array_is_list`, `array_all`/`array_any`,
and the out-parameter seed below — asks one question first, in one place: does
this reference denote the *global* function of that name? The answers follow
PHP's own resolution and are measured against the interpreter. `\is_string($x)`
does, whatever the file's namespace and whatever same-named function the
namespace declares. A bare `is_string($x)` does, through PHP's function fallback,
unless the project defines a function that wins or a `use function` alias binds
the spelling elsewhere. `Foo\is_string($x)` does not. `namespace\is_string($x)`
inside a namespace does not either — it reaches that namespace only, with no
global fallback, so an undefined one is a fatal error rather than the builtin —
though in the root namespace the same spelling *is* the global one. Anything that
does not denote the builtin narrows nothing, silently.

`instanceof` additionally decides on the **value side, before any class
reasoning**: an operand whose value-domain fact proves it holds a non-object
value (a `null` or scalar `Singleton`/`OneOf`, any `Refined`/`General` — all
four layers denote non-objects) answers `No` — nothing non-object is an
instance of anything. The `No`-side heap conclusion stays exactness-gated as
above.

## Existence-guard verdicts

The `*_exists` family (`function_exists`, `class_exists`, `interface_exists`,
`trait_exists`, `enum_exists`, `method_exists`, `property_exists`) folds to a
trinary verdict where the catalog and project index can decide it, and the
positive branch **vouches** for the name (FP class 15). A guarded body —
`if (class_exists($c)) { new $c(); }`, `if (method_exists($o, 'm')) { $o->m(); }`
— never produces an absence finding: the guard already established presence on
the branch it protects, so the absence family ([object-model.md](object-model.md),
[dynamism.md](dynamism.md)) stands down there. The negative branch is the mirror.
This is a soundness rule, not a convenience: emitting an absence finding across a
guard that checked for exactly that would be a false positive.

**A guard discharges the same way in every position** (ADR-0049 A25).
`defined`, `class_exists` and `function_exists` fold against the project index, the
dam and the analysing PHP, and `extension_loaded` against the analysing PHP's
extension list. A decided one marks the ternary arm or the `&&`/`||` operand PHP
never evaluates as dead, in an expression statement, `return`, `echo`, an arrow
body or a hook body as in an `if` condition, and a `switch (true)` case is judged
as an `elseif` is. A ternary inside an `if`/`while`/`for` condition, the subject
of a `foreach`/`switch`/`match`, and the arguments of `unset`/`isset` are not
swept. `extension_loaded` stays undecided without a sidecar and wherever the
project calls `dl()`. A class declared under a condition, and a project class
asked about with an `$autoload` that is not literally `true`, leave `class_exists`
undecided.

A member guard on a `$var` receiver is about that binding. `method_exists($v, 'm')`
and `is_callable([$v, 'm'])` fold to false when every narrowed, native-typed declared
arm provably lacks `m` (the declared-receiver lane's own ladder), so the guarded body
is dead; an arm that may have `m` leaves the guard undecided. `property_exists($v, 'p')`
cannot fold, since it is true for a dynamic property, and vouches `$v->p` until the
binding is rebound. An allocation-proven receiver keeps the exact-class vouch.

## Short-circuit threading

Implemented (ADR-0052 §6 / N3). The operands of `&&`/`||` no longer all
evaluate in the pre-branch env: `And(a, b)` evaluates `b` under the entry env
plus `a`'s then-refinements; `Or(a, b)` under the entry env plus `a`'s
else-refinements (De Morgan — `b` runs only when `a` was falsy). The composed
verdict stays the trinary `and`/`or`; only the operand-evaluation env threads
left to right, so a contradiction (`$x === 5 && $x === 6`) proves its branch
dead and a `||` tautology over a finite fact proves its else dead.

**Guard calls are retained**, not opaqued. A resolvable call in guard position
keeps three payoffs: the receiver check runs inside the threaded env (the
`$x !== null && $x->foo()` shape sees a non-null receiver), the callee's
`@phpstan-assert-if-true`/`-if-false` envelopes consume on the matching
polarity — including in nested `&&`/`||` positions, always at the `Asserted`
stratum — and foldable predicate calls evaluate to verdicts where the catalog
licenses it. The obligation is **sequenced, not blanket, invalidation**: a
method call does not rebind its receiver variable (the receiver fact survives
while the escaped object's properties are swept), but by-ref arguments and
other mentions are forgotten at the call's position in left-to-right order.

Ternary arms resolve under the guard's then/else refinements. `$a ?? $b`
lowers to a coalesce value (`ArgValue::Coalesce`) and yields
`clear_null(fact($a)) join fact($b)` — a fact only when *both* operands are
visible, so `??` never manufactures certainty for a value it cannot spell
(an unseen array offset yields no fact); the stratum is the min over both
operands. `??` in *guard position* does not yet refine like
`$a !== null ? $a : $b` — see the gap list below.

## Arm-wise subtraction

Negative guard information removes arms from a contract-fact arm list
(ADR-0052 §2). The subtrahend vocabulary is closed:

| Subtrahend | Guard |
| --- | --- |
| `Null` | `!== null` |
| `Value(v)` | `!== v` |
| `Base(b)` | `!is_int($x)` and kin — deletes the base's arm and every literal arm it covers |
| `Class { fqn, polarity }` | `instanceof` narrowing over class arms |

**An arm dies iff the subtrahend subsumes it with `Yes`.** `Maybe` keeps the arm
— the silence side. Surviving arms keep their own stratum, so an `Asserted` arm
can never launder to `Verified` through subtraction.

One partial deletion is layered on that law: an `int<lo, hi>` arm minus one of
its own **endpoints** shrinks by one (`!== 0` clips `int<0, max>` to
`int<1, max>`; a two-point interval collapses to the surviving literal; the
point interval dies). An **interior** point keeps the arm whole — an interval
minus an interior point is not an interval, and the gap has no arm spelling. A
narrowed arm keeps the stratum of the arm it shrinks.

The `Class` subtrahend is **polarity-asymmetric**, and the asymmetry is a
soundness rule, not an optimization: on the negative branch (`!($v instanceof
T)`) is-a is inherited, so every arm that is provably a `T` dies; on the positive
branch, deleting the non-instances requires knowing no descendant of the arm is a
`T`, which is finality-gated. A catalog-backed is-a verdict used for arm deletion
is additionally demoted to `Unknown` when the project's PHP minor line differs
from the catalog's pin (ADR-0052 amendment A11).

## Branch joins

At a merge point, per-variable facts are joined by the value domain's `join`
(precision may be lost, members never are; an unrepresentable join drops the
fact). Contract arm lists are concatenated and then **deduped by structural
equality** before subsumption collapse.

The dedup is not a micro-optimization. Structural equality on canonical facts is
cheap and total, and without it a deeply nested `if` over opaque arms doubles the
arm list at every join — a measured non-termination on real code (a single
migration method with ~40 sequential `if` blocks grew one variable's lane to
65,280 arms, all of one distinct shape). Canonical forms are what make the fix
correct rather than a heuristic cap.

## `@phpstan-assert` application

After a call to an assertion helper, the asserted type narrows the **caller's**
environment for the variable passed at the asserted position:

- `@phpstan-assert T $x` applies on the fall-through (statement position).
- `@phpstan-assert-if-true` / `-if-false` apply only in guard position.

All of these bind at the `Asserted` stratum
([trust-stratification.md](trust-stratification.md)), so they narrow contract-
layer reasoning but never premise a proof-layer finding. This is the
`@phpstan-assert` *tag family* — distinct from the `assert($expr)` *construct*,
which the owner ruling reads as a throw-guard and binds `Verified` (see the table
above and trust-stratification.md).

## Out-parameter seeding

A builtin that writes through a by-reference parameter may teach the walk *what*
it wrote (ADR-0077). The fact is a **refinement, not a transfer**: it enters on
the branch where the call's result is proven truthy, and nowhere else. Nothing
happens at the call statement, so an unguarded call still leaves the name
forgotten exactly as it always did.

Truthiness is the soundness condition, not a precision knob. Measured on PHP
8.5.9, `preg_match` returns `1` and assigns the success shape, `0` and assigns
`[]`, and — on a pattern PCRE refuses to compile — `false`, assigning **nothing
at all**, so the variable keeps whatever it held or stays undefined. That third
outcome is the absence of an assignment, which no value-shaped fact can express;
an unconditional seed would state a fact that is false on a reachable path.
Truthy ⟺ the write happened.

The catalog states the witness per name and position, and states one today:
`preg_match`'s `$matches`. Every other by-reference row (`sort`,
`similar_text`, `str_replace`, `preg_match_all`, …) states none and seeds
nothing. The seeded fact binds at the `Asserted` stratum — a declared contract
plus proven inputs, never an observed run — so it may feed contract-layer
reasoning but never premises a proof-layer finding.

**What `preg_match` writes**, for a pattern whose capture-group structure the
catalog's reader fully understands: key `0` plus one key per capture
group in numeric order, every value a `string`, a named group additionally under
its string key with the same presence, and a sealed tail. A group that can be
*trailing* unmatched is an **optional** key, an interior unmatched group is
**required** — PHP drops the first from the array and writes `''` for the
second. A group-only pattern asserts `is_list = Yes` (the written keys are a
prefix of `0..n`); any named group leaves list-ness to the denotational
computation, because the string key may or may not participate.

The seed refuses, silently and with no finding of its own, whenever a premise is
missing: a pattern that is not a proven `Singleton` string, a pattern the group
reader declines, a flags argument that is not a proven `0` (`PREG_OFFSET_CAPTURE`
and `PREG_UNMATCHED_AS_NULL` both change the entry shape and neither is
modelled), a named or general-spread argument, a callee that does not denote the global
`preg_match` (the rule under [Guards](#guards)), a poisoned scope, and an out-parameter argument that is anything but a plain
local variable — `$this->m` and `$row['m']` are refused, because the write may
be visible to callers this scope cannot see.

## Not implemented

Recorded honestly; each costs true positives, never false positives, because an
unknown widens to silence. The second is ADR-0052's N5 slice, **deferred out
of v0.1.0 by owner decision** — designed in full, no code.

- **Loop-carried facts out of a loop** (N6's remainder). Loop bodies are
  walked now (ADR-0027's 2026-09 amendments): each body is entered from an
  env in which every name the loop can rebind is forgotten and every other
  name kept, narrowed by the header — `do`/`while` excepted — and `foreach`
  binds its targets from the subject's element type. What a body computes
  still never reaches the statement after the loop: the exit env is
  discarded, there is no fixpoint, and the fall-through knows only what the
  write set leaves standing plus, for a loop no jump can leave, the negated
  header.
- **Property chains as guard operands and static properties as a fact lane**
  (N5). One level of property access is modeled
  ([object-model.md](object-model.md)); chained lvalues stay `Barrier`.
- **`??` in guard position** — refining like `$a !== null ? $a : $b`; today
  `??` yields a value fact only.
- **`assert($x instanceof T)` does not narrow the class carrier.** The
  `assert()` construct applies its condition's *value-domain* refinements
  (`Exact`/`NotNull`/`Exclude`/`IntRange`/`Truthy`) on the fall-through at the
  `Verified` stratum, but the `Member` (is-a) lane is bound only by the
  statement-form `if` walk — so an `instanceof` inside `assert()` establishes no
  class fact. A recorded capability gap (walk_if-only `Member` binding), costing
  true positives only.
- **`try`/`catch`/`finally` with a `goto` or a label.** Since ADR-0027's
  2026-10-11 amendment (issue #943) the construct is walked and its exits
  joined; one that holds a `goto` or a label keeps the old opaque join.
- **Array element narrowing.** A *shape* narrows through the
  `isset`/`array_key_exists`/`empty`/`??` family (ADR-0062); an unprovable write
  widens the shape rather than refining it, and the *value* lane still holds an
  array only when it is fully known.
- **Reachability analysis** — the all-branches-early-return gap above.
