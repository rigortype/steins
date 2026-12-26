# Dynamism and Absence Proofs

**Status: partial** — the dam is computed and consumed by the absence ids that
have landed, including the ADR-0049 S4 existence ids. ADR-0046,
ADR-0049.

## Unanalyzability, not nondeterminism

`eval`, dynamic `include`, `unserialize`, variable-variables: the honest posture
is that these make parts of the program **unanalyzable**, not that they make it
nondeterministic (ADR-0046). The distinction matters because it decides what
Steins does about them — it does not model them probabilistically or heuristically;
it identifies precisely which *claims* they invalidate and withholds those.

## The effect lane

The dam below is about names; the effect lane answers separately, per
function-like (ADR-0046 amendment, owner ruling 2026-09-26). An `eval(...)` is
a proven `eval` effect and an `include`/`require` a proven `io.files.read`, each at
its own span, and each also marks the containing body non-exhaustive, since the
code it runs is unseen: `effects: {eval, …?}`. A pure envelope over either is
exceeded. The vendor presumption and the in-universe path proof below do not
reach this lane: they decide what an inclusion can mint, not whether it reads a
file. See [effects.md](effects.md).

## What an absence proof needs

Most findings claim "this value breaks here". The **finding-breadth family**
claims something harder: "this thing does not exist". A negative claim needs
**closure** over every place the thing could hide.

For method absence, closure is over the class hierarchy — and PHP cannot reopen
a defined class, so a fully-enumerated hierarchy is genuinely closed. This is the
**immunity asymmetry** of ADR-0049 §2: method-absence claims need no dam.

For function and class *existence*, closure is over the whole universe of names —
and dynamic code can mint names no reference scan will ever see. Those claims
need the dam.

## The dam

The dam is a whole-universe fact, recomputed per run from the lowered project.
It is a **query answer**, with no entry state, no ordering dependence, and no
cross-scope coupling (the ADR-0048 constraint).

A dam site is any of:

| Kind | Site |
| --- | --- |
| `Eval` | every `eval(...)` — code as data, universe havoc |
| `Include` | every **non-vendor** `include`/`require` whose path is not provably in-universe |
| `ClassAlias` | every `class_alias(...)` whose class names are **not known at compile time** — a runtime class-name mint |
| `ExtensionLoad` | every `dl(...)` call, vendor code included — an extension loaded at run time changes what `extension_loaded()` answers; a dam site that closes **only that valve**, neither the name nor the constant valve reads it (#979) |

"Not provably in-universe" is deliberately strict for includes: an unproven
path, a bare-relative literal (the runtime resolves it against `include_path`,
then the script directory, then the CWD — verified empirically on PHP 8.5.8),
a `./`-prefixed literal (verified to bind to the **CWD**, not the including
file's directory — `./` does not anchor), or an absolute / `__DIR__`-anchored
literal that resolves *outside* the analyzed universe. Directory-relative
belief is unsound in every one of these shapes.

The **vendor presumption**: `eval` and dynamic includes inside a `vendor/` path
are Composer plumbing and are presumed universe-internal. A `class_alias` whose
two class names are known at compile time is never a dam site at all — it
contributes an index edge. Two argument shapes are compile-time: a string
literal (a runtime FQN, taken as written), and the `X::class` constant, which
since PHP 8.0 is a plain compile-time string the *compiler* resolves — no
autoload, no runtime lookup, and `X` need not even exist. `X::class` is subject
to ordinary class-name resolution, so it is resolved against the file's `use`
imports and namespace before it becomes an edge key, unlike a literal. Anything
else — a variable, a call, a constant, any concatenation, and
`self`/`static`/`parent::class`, whose lexical class this file-wide lowering
does not carry — still dams.

With the dam raised, existence claims are withheld for the whole run.

## The sidecar's role

Absence proofs additionally require a **live PHP sidecar**, and the whole family
goes silent without one (the sound subset — [overview.md](overview.md)). Two
questions only the runtime can answer:

1. **Is this name resident on this PHP?** A function or class may exist as a
   builtin or in a loaded extension without appearing in any source file. The
   sidecar's `reflect` answers with a *structured not-found* rather than an
   error, so "definitely absent" and "unanswerable" stay distinguishable.
2. **The homonym question.** A textual class in the project may be dead code
   shadowed by a loaded builtin of the same name. Without asking, the question
   has no textual answer.

The family is additionally disabled outright when a **runtime-redefinition
extension** (`uopz`, `runkit7`, `Componere`) is loaded: with any of those
present, no absence claim holds.

## The family

| Id | Layer | Requires | Status |
| --- | --- | --- | --- |
| `call.undefined-method` | proof | proven-exact receiver, fully-enumerated hierarchy, no `__call`, no trait obstacle, no `@method`/`@property`/`@mixin` in reach, no builtin homonym | **emits** |
| `offset.missing` | proof | a fully-proven container value and a provably-absent key | **emits** |
| `offset.on-unsupported` | proof | a proven non-offsetable base (object → fatal; scalar/null → warning) | **emits** |
| `call.too-few-arguments` | proof | a uniquely-resolved target, fewer positional args than required params | **emits** |
| `call.unknown-named-argument` | proof | a named argument binding no parameter of a resolved non-variadic target | **emits** |
| `phpdoc.undefined-method` | contract | narrowed declared-receiver arms, each under descendant closure, **any arm `Asserted`** (a `@param`/`@var` premise) | **emits** |
| `call.undefined-method` (declared-receiver half) | proof | the same ladder with **every arm `Verified`** — a native declaration PHP enforces at the call boundary (ADR-0049 A13) | **emits** |
| `call.on-non-object` (declared-receiver half) | proof | a narrowed declared receiver with **no class arm** left (`?int $v`), every arm `Verified`; no `null` arm under `?->` | **emits** |
| `call.non-string-method-name` | proof | a computed method name (`$o->{$n}()`, `C::{$n}()`) that is provably no string, off a value or a declared type every arm of which is `Verified` | **emits** |
| `property.uninitialized` | proof | a read of a typed property with no default, off a variable bound by `new`, where the constructor cannot have written it and every mention since is a plain property read or assignment | **emits** |
| `call.undefined-function` | proof | the dam clear, no candidate FQN, sidecar not-found | **emitting** (ADR-0049 S4, landed) |
| `class.undefined` | proof | the same, at a position that breaks (`new`, static call, class-const fetch, `extends`/`implements`/`use <Trait>`, `catch`, a native type declaration) | **emitting** (S4 + ADR-0049 A15, landed) |
| `phpdoc.undefined-class` | contract | the same, at a class-like's `@mixin`, `@property` or `@method` type (ADR-0078) | **emits** |
| `call.too-many-arguments` | proof | an **internal** non-variadic target | **emitting** (ADR-0049 2026-10-14 amendment, from the analysing PHP's reflection) |

In both declared-receiver halves an arm that is never an object **fails** the call, so
it does not silence the lane (issue #1289): `null` when the call is not `?->`, a scalar
or an array always, since `?->` short-circuits on `null` alone. The claim is that every
arm fails, so one arm that may pass — a `null` under `?->`, a class with `__call`,
`object`, `callable`, `resource` — is silence. With a class arm in the lane the id is the
undefined-method pair; a type only a docblock keeps out of the lane that may hold the
method puts the finding on the contract id, or silences a lane with no class arm. That
type is remembered through every guard, join and copy until a runtime test deletes it.
Where a guard leaves only such types, the lane claims nothing of the value, but it is not
empty: only a test that deletes them too proves that no value is left. A held `is_callable([$v, 'm'])`
vouches `$v->m()` for the binding it tested. Where the value lane reports the same call
in the same walk, this lane says nothing of it; a call that binds a value is walked
apart, and its finding stands beside this lane's. A lane of class arms alone is still not
read under `?->`.

The arity table is **asymmetric on purpose**, and every row was `php -r`-verified
on PHP 8.5: too few arguments to a userland target is always a fatal
`ArgumentCountError`; too *many* to a non-variadic userland function runs clean
(extras are ignored) and is therefore **never a finding**, whatever PHPStan
reports. Consequences beat conventions.

## The vouch valve

For the transform engine, where "all callers are proven" must hold over a whole
universe, a user can *vouch* that a specific dynamic-code site does not mint the
names in question:

```toml
# steins.toml
[transform.vouch]
sites = ["src/Legacy/Loader.php:88"]
```

A vouched run **downgrades its completeness claim** loudly: the report says the
claim is conditional on N user-vouched exemptions and names them. A vouch that
matches no obstacle is reported as a no-op rather than silently ignored.

The vouch valve is transform-side only. Checker-side region scoping (ADR-0047
§9) is deferred; the checker's dam is whole-universe.

## Not implemented

- **Checker-side vouching and region scoping** — the checker is whole-universe.
- **`unserialize` shape recovery** — named in ADR-0046 as unanalyzable; no
  machinery models it.
- **Reflection-driven dispatch** (`call_user_func` with a computed name,
  `$class::$method()`) — an opaque taint, never a proven edge.
