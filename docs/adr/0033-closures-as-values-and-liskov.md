# Closures as values, invocation-shape catalog, and Liskov as a standing rule

Redeems ADR-0005's claim that opaque-callback problems dissolve under
propagation:

1. **Closures / arrow fns / first-class callables are env values**
   (`Closure` facts carrying their scope; string callables via literal +
   context). Normal value discipline — reassignment and Opaque reads drop
   them; by-ref `use (&$x)` still poisons.
2. **Calling a known callable is binding descent** into its body (shared
   depth budget/memo), with `use` captures bound into the initial env.
3. **Higher-order builtins get invocation-shape metadata** in the catalog
   (Steins layer, ADR-0014): `array_map` is described not by an effect but
   by *how it calls* — (callback param, immediate, args drawn from array
   elements). Effects become callback-effects ∪ own-effects; with proven
   element values the callback descends and even folds. Deferred invokers
   (`register_shutdown_function`) propagate effects without claiming when.
4. **Exhaustiveness stays honest**: an unknown callable still taints with
   `…?`; a known one flows proven effects — `#[Pure]` bodies calling
   `array_map($impureCb, …)` report with via-provenance (the final Steins
   answer to the PHPStan conditional-purity saga).
5. **Liskov substitutability is a standing rule, deliberately weighted**
   (user directive): wherever an envelope sits on an abstraction —
   interface or parent method; effects, `@throws`, phpdoc contracts —
   every project implementation/override is checked against it:
   implementations may be *purer, throw narrower, accept wider, return
   narrower*, never the reverse. Carrier interfaces (PSR-20 class,
   ADR-0005) are the canonical case; the same check covers ordinary
   inheritance. Violations report at the implementation site, naming the
   abstraction's envelope.

**Ordering**: branch-analysis stage 1 (ADR-0031) → this closure wave →
the `throw` color (`@throws` envelope checking) — throw is the one
dammable color, so try/catch structuring must exist first.

## Amendment (2026-12-26, issues #1178 and #633): a callable value is the written callee with its receiver held

D28, PENDING ratification. Point 1 above made closures and function first-class callables values.
This adds the methods, and the call of any callable written in place.

**The decision.** `$f = $o->m(...)` and `$f = [$o, 'm']` hold the callee `$o->m` with `$o` read where
the callable is made. PHP keeps the object, not the variable, so the receiver is bound to a reserved
variable by the function that binds `$slot = $o;`. Nothing else is new: which object it is, what a
write through another name does to it, and what a join or a loop leaves of it are the rules of a
local variable, and `$f()` is judged as `$slot->m()` is. Messages name `$o`. A static callee needs
no slot, and a string or an array of two strings is read from its value at the call.

The alternative was a closure value carrying the receiver's fact and heap entry. It would need its
own copy of every one of those rules, and `$r->v = 1; $f = $r->get(...); $r->v = 's'; $f()` answers
`'s'`.

**Who resolves the method.** Witnessed on PHP 8.6.1:

| | `$o->m(...)`, `C::m(...)` | `[$o, 'm']`, `[C::class, 'm']`, `'C::m'` |
|---|---|---|
| an absent method | throws where it is written | throws at the call |
| a private method, called outside its class | runs, if made inside | throws at the call |
| an instance `m` on a class name | in an instance of `C`, runs on `$this` | always throws |
| `self::m` in a string, `parent::m` in an array | | throws at the call |
| `$f[1] = 'other'` | throws, a closure is no array | calls `other` |

A literal called where it stands is compiled as the written call: `'C::m'()` is `C::m()`, forwards
`$this`, and finds a `__call` of `C` where `$this` is a `C`. A string or an array that is a value
does neither.

So a first-class callable is judged for existence at its creation, as before, and its call for arity
and arguments. Its visibility is not judged: `$o->hidden(...)` from outside throws and is silent. An
array or string callable is judged for all of them at its call, and for existence and visibility
only where no undecided condition was passed since it was made: D24's rule, so `if (is_callable($f))
{ $f(); }` and `if (method_exists($o, 'm')) { … }` stay silent. A class named by a value binds
nothing for an instance method.

**What a guard decides.** `$f instanceof Closure` is true of a closure value and false of an array
callable, and nothing new is decided of `is_callable`, `is_array` or `is_object`.

**Its reach is one frame.** A descent binds no closure to a parameter and a summary returns none, so a
callable passed or returned is unknown as it was, and a slot is never read in a frame that did not
bind it. The call stays opaque to the sweeps, and to the effect, purity and throw lanes.

**In place.** `(fn () => 1)()`, `f(...)()`, `[$o, 'm']()` and `'C::m'()` are judged as the call of a
variable holding the value, in receiver position too, which ADR-0109 §5 had left silent.

**A warm run.** A finding now depends on a function or class that a file names only in `f(...)`,
`C::class` or a string, so each such name is an edge of the replay. A name put together from several
literals is not.
