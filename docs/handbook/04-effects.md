# Effects

Types are the first dimension Steins infers. **Effects** are the
second: what an expression *does* beyond computing a value —
throw, output, touch the filesystem, hit the network, read the
clock. Steins infers and propagates effects the same way it
infers types, and this is the design feature that sets it apart
from every other PHP checker.

By the end of this chapter you will be able to:

- read an effect **label** and understand prefix subsumption;
- declare an **envelope** with `#[\Steins\Pure]` /
  `#[\Steins\Effect]` and know what it promises;
- read the effect and throw margins that `steins annotate`
  prints;
- tell the three effect findings apart, and know which surface
  each lives on.

## The second dimension

An effect is what a function does that a return value cannot
capture. Steins cares about it for a concrete reason: the
project's end goal is to **structurally separate effectful code
from testable code**. A function you can prove is pure is a
function you can test without mocking the world; a function whose
effects are declared is one whose surprises are on the label.

Where PHPStan collects a flat list of a body's "impure spots" to
check `@phpstan-pure`, Steins *types* the side effects — the
difference between noting that something is impure and saying
exactly *how*.

> **If you know PHPStan:** this grew out of the `ImpurePoint`
> mechanism. PHPStan gathers evidence of impurity; Steins turns
> impurity into an inferred, propagated, hierarchical type with
> declared upper bounds. The full comparison is in
> [phpstan-divergences.md](../phpstan-divergences.md#impurepoint-vs-effect-system).

## Labels

An effect's identity is a **hierarchical dot-path string**, and
checking is by **prefix subsumption**, segment-aware:

```text
subsumes("io", "io.files.read")   = true
subsumes("io", "iota")         = false     // segments, not raw string prefix
```

A declared `io` therefore admits an inferred `io.files.read`: the
general permission covers the specific act. The known-label set
is closed today — the taxonomy roots plus whatever the builtin
catalog can color a function with:

```text
eval   exit   ffi
io   io.db   io.files   io.files.read   io.files.write   io.input
     io.network   io.network.http   io.process   io.process.ipc
     io.process.signal   io.output   io.output.buffer
     io.output.stderr   io.output.stdout
sleep
nondeterministic   nondeterministic.random   nondeterministic.time
reads-global   reads-global.locale   reads-global.precision
     reads-global.timezone   reads-global.encoding   reads-global.mbstring
     reads-global.env   reads-global.ini
writes-global   writes-global.locale   writes-global.precision
     writes-global.timezone   writes-global.encoding   writes-global.mbstring
     writes-global.env   writes-global.headers   writes-global.ini
writes-this   writes-args
failure   failure.environment   failure.input   failure.resource
```

You will not memorise these. You will read one off an `annotate`
margin, decide whether it belongs on the function, and put it in
the envelope if it does.

A by-ref out-parameter write is named by where it lands. Into
a variable of the *calling* frame, written whole —
`preg_match($p, $s, $matches)`, `sort($localRows)` — it is no effect
at all: it replaces the frame's own binding, which no caller holds,
and a `Pure` function may call `preg_match` on its own local
variables. Into `$this->items` or `$this[]` it is `writes-this`; into
the function's own by-ref parameter, `writes-args`; into a static
property, a superglobal, a `global` import or a `static` local,
`writes-global`. A target Steins cannot place — a property of an
object parameter, or an element of a local or by-value array
(`$m['k']`, `$o[]`), which may be an `ArrayAccess` object or hold a
caller's reference — carries no label and makes the body `…?`
instead of guessing.

## Envelopes

An **effect envelope** is a declared upper bound on what a
function may do. Its mere presence opts the declaration into
always-on checking; with no envelope, nothing about effects is
checked. Envelopes are spelled as native PHP attributes — the
**checked** spelling, verified everywhere it matters:

```php
#[\Steins\Pure]                          // the empty set — the tightest bound
function slug(string $s): string {
    return strtolower($s);
}

#[\Steins\Effect('io.files')]             // an upper bound: filesystem, nothing wider
function readIt(): string {
    return file_get_contents('/etc/hosts');
}
```

`#[\Steins\Pure]` is the empty envelope: this function computes a
value and does nothing else. `#[\Steins\Effect('io.files')]` says
"filesystem effects are allowed here" — and by prefix subsumption
the `io.files.read` this call proves falls under `io.files`, so it raises
no finding. Both the fully-qualified spelling and a `use`-imported
`#[Pure]` / `#[Effect(...)]` are recognised.

The literal path is doing work in that example. `file_get_contents`
is a *stream* function: hand it `'https://…'` and it reads the
network, so its effect is whatever its target turns out to be.
Steins reads a constant target and colors the call precisely
(`io.files.read` here, `io.network.http` for the URL); with a target it
cannot see — `file_get_contents($path)` — the honest answer is the
parent `io`, and an `io.files` envelope over that call reports. Widen
the declaration to `io` when the destination is genuinely a
parameter.

## The docblock spelling: interop envelopes

The attribute is not the only envelope Steins reads. A
parameterized PHPStan purity tag — `@phpstan-impure <labels>`,
`@phpstan-pure`, or the class-level `@phpstan-all-methods-pure` /
`@phpstan-all-methods-impure` pair — is read as an **interop
envelope**: the same concept, spelled in a docblock, one trust
stratum below the attribute.

```php
/** @phpstan-impure io.db, nondeterministic.time (reads the clock for TTL) */
function refreshCache(string $key): CacheEntry { … }
```

The unchecked stratum still does real work. A call reached only
through one of these tags contributes to the caller's **declared
lane** — a `≤label` fact, never a proven one, so it never
discharges the call's own exhaustiveness taint — and the
declaring function is contract-checked against its own tag
exactly as an attribute is: `effect.envelope-exceeded` still
fires on it, quoting the tag back in its own spelling
(`@phpstan-impure io.db, nondeterministic.time`, never translated into
`#[\Steins\Effect]` syntax).

A label the tag names that Steins does not know reads the
**whole tag** as unspecified rather than as a narrower bound —
current PHPStan discards everything after `@phpstan-impure`, so
one-word prose (`@phpstan-impure database`) is legal today and
must never fail a run because of this. `effect.unknown-label`
does not fire from this spelling at all — the opt-in
`effect.interop-unknown-label` is what reports the ones that are
plainly typos, and it changes no bound (see below); a bare
`@phpstan-impure` is read the same way, on purpose — it is ⊤, no
information — while a bare `@phpstan-pure` is read, as the empty
envelope.

You rarely write these by hand: `steins transform
effects-envelope` seeds them from a declaration's own proven
effects, the docblock-world sibling of `throws-envelope`. The
full grammar and semantics are their own document:
[phpdoc-effects-interop.md](../type-specification/phpdoc-effects-interop.md).

## Reading effects with `steins annotate`

You do not have to guess what Steins inferred. `steins annotate`
reprints a file with an effect (and throw) margin on each
function. Given this file:

```php
<?php
declare(strict_types=1);

#[\Steins\Pure]
function slug(string $s): string {
    return strtolower($s);
}

#[\Steins\Pure]
function leaky(string $s): string {
    echo $s;
    return $s;
}

function noisy(): void {
    echo "hi";
    $r = rand();
}

#[\Steins\Effect('io.netwrok')]
function typo(): void {}
```

`steins annotate` prints:

```text
<?php
declare(strict_types=1);

#[\Steins\Pure]
function slug(string $s): string {  //=> effects: {}
    return strtolower($s);
}

#[\Steins\Pure]
function leaky(string $s): string { //=> effects: {}
    echo $s;                        //=> ✗ effect.envelope-exceeded
    return $s;
}

function noisy(): void {            //=> effects: {io.output.buffer, nondeterministic.random}
    echo "hi";
    $r = rand();
}

#[\Steins\Effect('io.netwrok')]     //=> ✗ effect.unknown-label
function typo(): void {}            //=> effects: {}
```

Read it top to bottom. `slug` is genuinely pure (`{}`). `leaky`
declared `Pure`, so its margin shows the empty set it is *allowed*
— and the `echo` that breaks that promise is pinpointed inline
with `✗ effect.envelope-exceeded`. `noisy` has **no** envelope, so
there is nothing to measure it against and the margin simply lists
its full inferred set: `echo` contributes `io.output.buffer`, `rand()`
contributes `nondeterministic.random`. `typo` misspelled its label, flagged
on the attribute line. The margin is the fastest way to see both
dimensions at once — and note the `throws:` clause appears only
when a function has a proven throw set to report.

## The exhaustiveness marker

Effects propagate to a fixpoint over the call graph, joined with
an **exhaustiveness bit** that a dynamic or unresolved call
taints. When Steins cannot see everything a function reaches, the
margin says so with a `…?`:

```text
#[\Steins\Effect('nondeterministic.random')]
function maybeMore(callable $cb): void {   //=> effects: {…?}; throws: {…?}
    rand();
    $cb();          // an opaque callback — could do anything
}
```

`maybeMore` declares `nondeterministic.random` and does exactly that with
`rand()` — but `$cb()` is an opaque callback that could do
anything. Steins cannot bound what lies beyond the envelope, so
the residual is `{…?}`: "and possibly more." The `throws: {…?}`
says the same about exceptions. The `…?` never becomes a finding
on its own — an over-approximation of the unknown is not a proof
of anything. It is honesty in the margin: Steins is telling you
where its view ends.

State the effect system does not label yet ends the view the same
way. A `global` or `static` declaration, a superglobal such as
`$_GET`, a static property, or a write to an object's property
marks the body `…?` until the `reads-global`, `writes-global` and
`writes-this` labels are inferred for them, so `function f() { return
$_GET['q']; }` reads `effects: {…?}` rather than the `{}` of a
pure function. A constructor setting its own `$this->…` properties
is creating the object, not changing it, and stays `{}`.

## The four findings

Effects produce four findings, and they live on different
surfaces — which is the whole point of the layered design.

**`effect.envelope-exceeded`** (contract layer) fires when a
function's *proven* effects exceed its declared envelope. It is a
contract-layer finding — the program still *works*; it just does
more than it promised — so a bare `steins check` does **not**
print it:

```text
$ steins check leaky.php
(nothing about the envelope — contract layer is off by default)
```

Reach it with a named profile:

```text
$ steins check --profile contracts leaky.php
leaky.php:11:5: error[effect.envelope-exceeded]: echo has effect io.output.buffer, but leaky() is declared #[\Steins\Pure]
```

**`effect.liskov-widened`** (contract layer) applies the same
proven-only rule across an override: an implementation whose
proven effects exceed the envelope on the method it overrides is
a finding. Implementations may be *purer* than their abstraction,
never less pure.

```php
interface Store {
    #[\Steins\Pure]
    public function get(string $k): string;
}
class LoudStore implements Store {
    #[\Steins\Effect('io.output')]
    public function get(string $k): string { echo $k; return $k; }
}
```

```text
$ steins check --profile contracts store.php
store.php:9:21: error[effect.liskov-widened]: LoudStore::get() has proven effect io.output.buffer but Store::get() (its abstraction) is declared #[\Steins\Pure] — Liskov effect widening
```

**`effect.unknown-label`** (mechanics layer) is the odd one out —
and it fires on the **default** surface. A misspelled label is
not a contract claim about your program; it is rot in the
apparatus, a declaration that can no longer mean what it says. So
it is red on sight, with a suggestion:

```text
$ steins check typo.php
typo.php:20:3: error[effect.unknown-label]: unknown effect label 'io.netwrok' in #[\Steins\Effect] on typo() — did you mean 'io.network'?
```

Mechanics findings cannot be disabled — the anti-rot channel is
the one thing you do not get to turn off. Typo safety is Steins'
job, not yours.

This is the **attribute's** rule; it does not extend to the
docblock spelling above. An unrecognized label on
`@phpstan-impure` never becomes `effect.unknown-label` — it
reads the whole tag as unspecified instead, which is what keeps
wild prose like `@phpstan-impure database` legal.

**`effect.interop-unknown-label`** (contract layer) is that
docblock's own version of the same problem, and the difference in
stratum is the difference in surface. `#[\Steins\Effect]` is
Steins' syntax, so a typo in it is rot and gets shouted about
everywhere; `@phpstan-impure` is *someone else's* tag, in a
position where upstream discards the text and people therefore
write English. So this id is suppressable, and it waits for
`--profile contracts` — the same profile that turns envelope
checking on, since this is the finding that keeps that checking
from quietly doing nothing:

```php
/** @phpstan-impure io.netwrok */
function fetch(string $url): string { return file_get_contents($url); }
```

```text
$ steins check --profile contracts fetch.php
fetch.php:4:10: error[effect.interop-unknown-label]: unknown effect label 'io.netwrok' in @phpstan-impure on fetch() — the whole tag reads as unspecified and bounds nothing; did you mean 'io.network'?
```

It reports only where the token *shows* it was meant as a label:
near a real one, beside a real one in the same list, shaped like
a dot-path, or a spelling Steins retired (`output`, which the
message walks you to `io.output.buffer` / `writes-global.headers` /
`io.output`, since that rename is too far for a "did you mean").
`@phpstan-impure database`, alone and far from everything, stays
silent on every profile — permanently. That is the deal the
reading rule was built on, and the hygiene rule does not take it
back.

> **If you know PHPStan:** the layer split is the mechanism. The
> three contract findings sit behind `--profile contracts`
> exactly as `throw.undeclared` does — declared-debt findings
> that are true and abundant in real code, so never dumped on you
> by a first run. The one mechanics finding is always on because a
> typo'd envelope silently checks the wrong thing.

## Where effects come from

Effects have exactly two origins: **catalogued builtin/extension
functions** and **language constructs** (`echo`/`print`/inline
HTML → `io.output.buffer`, `exit`/`die` → `exit`, `eval` →
`eval`, `include`/`require` → `io.files.read`). Nothing
else *creates* an effect — user code only propagates what it
calls. An uncatalogued function widens to *unknown effect*,
which taints the `…?` exhaustiveness bit but never produces a
finding. That seeding order — color what you know, widen the
rest — is the only one compatible with the zero-false-positive
bar.

`eval` and the inclusions are both at once: the construct itself
is proven, and the code it runs is not seen, so a body holding
one reads `effects: {eval, …?}` or `effects: {io.files.read, …?}`.

This also connects back to Chapter 1's sidecar: Steins may fold a
value by executing it in the sidecar **only when its effect set
is empty**. Purity is what licenses constant folding, so the two
dimensions are not independent — the effect system is part of why
a folded value is trustworthy.

## What is not implemented yet

Recorded honestly:

- **Most of the plugin channel.** A Composer package of `type:
  steins-plugin` can now register ecosystem effect labels and color
  plain functions with them, through a `steins-plugin.json` manifest
  Steins reads out of `vendor/`; those labels stop being `unknown`
  and their colorings reach caller summaries in the *declared* lane.
  What does not ship: library effect signatures, method colorings,
  and anything that would need the sidecar to boot your framework
  and ask it.
- **PSR-mediated envelopes as an out-of-the-box story.** The
  mechanism works (an interface method's envelope binds its
  implementations, as the Liskov example shows), but no framework
  knowledge ships to make dependency-injected effects checkable
  without your own annotations.
- **Typo detection for the docblock spelling.** An unrecognized
  label on an interop tag reads as unspecified rather than as a
  reported typo (see above); a dedicated rule for that is future
  work, not yet built.

## Where to go from here

You now have the two dimensions Steins infers — values and
effects — and the trust model that keeps both honest. The
[planned chapters](README.md#planned-chapters) build outward from
here: declared-type contracts and the two acceptance relations
(5), the throw accounting that mirrors this effect chapter (6),
and the profiles and baseline that decide which of these surfaces
you see (7). Until those land, the
[type specification](../type-specification/README.md) is the
binding source for every one of them.
