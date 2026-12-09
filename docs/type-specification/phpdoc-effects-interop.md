# Interop envelopes: effect labels on the PHPStan purity tags

**Status: implemented** (ADR-0082; issue #303). Steins reads these tags as
interop envelopes: a covered call contributes to the caller's **declared
lane** at abstraction-typed call sites (role A, ADR-0067), and the
declaring function is contract-checked against its own bound —
`effect.envelope-exceeded` (role B). `steins transform effects-envelope`
writes the tags from proven effects. This document is now the description
of that live behavior; it remains deliberately self-contained — motivation,
grammar, semantics, and compatibility — so it can be handed to an upstream
(PHPStan) discussion as-is. Steins-specific machinery is confined to the
[Steins semantics](#steins-semantics) section.

## Proposal in one line

Allow a list of **effect labels** as a parameter of the existing
`@phpstan-impure` tag — `@phpstan-impure io` — turning a boolean impurity flag
into a declared upper bound on *what kind* of impurity a function may perform.

```php
/** @phpstan-impure io.db, nondeterministic.time (reads the clock for cache TTL) */
function refreshCache(string $key): CacheEntry { … }
```

The idea and the parameter position are Ondřej Mirtes' own suggestion
(2026-08-09): *"The effect could just be a parameter after @phpstan-impure
PHPDoc tag. Like @phpstan-impure io."*

## Grammar

```ebnf
impure-tag      = "@phpstan-impure" [ label-list [ comment ] ] ;
pure-tag        = "@phpstan-pure" ;
class-pure-tag  = "@phpstan-all-methods-pure" ;
class-impure-tag= "@phpstan-all-methods-impure" [ label-list [ comment ] ] ;

label-list      = label { "," label } ;
label           = segment { "." segment } ;
segment         = lowercase-letter { lowercase-letter | digit
                                   | "-" ( lowercase-letter | digit ) } ;
comment         = "(" text-without-close-paren ")" ;
```

- The shape is `@phpstan-ignore`'s: a comma-separated identifier list, one
  optional parenthesized trailing comment. `@phpstan-ignore`'s identifiers are
  already dot-paths, so the two tags read alike.
- A hyphen sits **inside** a segment, between two of its letters or digits: no
  leading, trailing or doubled hyphen (`side-effect`, `reads-global.stat-cache`
  are labels; `io-`, `io--db`, `-io` make the remainder no list). A hyphen
  never joins segments and is not a separator.
- A **parameter list is not part of the grammar**: `writes-args($a)` reads as
  the label `writes-args` followed by a trailing comment, and
  `writes-args($a), io.db` is not a list at all (bare). The parameterized
  spelling is reserved, so a later grammar can claim it without a remainder
  that parses today changing meaning silently.
- The comment is only legal **after at least one label**. A `(` directly after
  the tag name is parsed by `phpstan/phpdoc-parser` as a Doctrine annotation
  and can produce `phpDoc.parseError` — `@phpstan-impure (why)` is not a valid
  spelling of anything.
- Accepted tag spellings mirror PHPStan's implementation exactly: the impure
  family is `@impure` / `@phpstan-impure`; the pure family is `@pure`,
  `@phan-pure`, `@phan-side-effect-free`, `@psalm-pure`, `@phpstan-pure`; the
  class-level pair exists only as `@phpstan-all-methods-pure` /
  `@phpstan-all-methods-impure`, no aliases.

## Semantics

### Labels are hierarchical; the declaration is a bound

A label is a dot-path in a known vocabulary, checked by **segment-aware prefix
subsumption**: a declared `io` admits an inferred `io.network.http`; it does not
admit `iota`. The label list on a tag is an **upper bound** (an *envelope*) on
the function's effects — a claim that every effect the body performs is
subsumed by some listed label. It is not an exhaustive description: declaring
`io` says nothing about *which* I/O happens, only that nothing *outside* `io`
does.

The v1 vocabulary (Steins' builtin registry, minus its `failure.*` family,
which names value provenance rather than an effect and is out of scope here):

```text
eval
exit
ffi
reads-global   writes-global
     reads-global   reads-global.locale   reads-global.precision
                           reads-global.timezone reads-global.encoding
                           reads-global.mbstring reads-global.env reads-global.ini
     writes-global  writes-global.locale  writes-global.precision
                           writes-global.timezone  writes-global.encoding
                           writes-global.mbstring writes-global.env
                           writes-global.headers writes-global.ini
io   io.db   io.files   io.files.read   io.files.write   io.input   io.process.ipc
     io.network  io.network.http   io.process   io.process.signal
     io.output   io.output.buffer   io.output.stderr   io.output.stdout
sleep
writes-this   writes-args
nondeterministic   nondeterministic.random   nondeterministic.time
```

Because a bound is checked by subsumption, a checker never needs the full leaf
vocabulary to be useful: the *subsumption half* of verifying `@phpstan-impure
io` is one question — "is every impure point I found subsumed by `io`?" — a
segment-wise string prefix test. (The full checking surface is of course
larger: the list grammar, a three-state reading — absent / unbounded /
bounded — effect attribution for language constructs and catalogued builtins,
call propagation, precedence, and diagnostics. The prefix test is the core
relation, not the whole implementation.)

### Bare tags

- A bare `@phpstan-impure` means what it means today: the function is impure,
  nothing said about how — the ⊤ bound. Adding labels only ever *narrows* an
  existing tag's meaning; under a checker that has not adopted this proposal,
  no existing docblock changes meaning. (What adoption itself changes is a
  separate, honest claim — see [Backward
  compatibility](#backward-compatibility).)
- `@phpstan-pure` is the empty envelope. Mutation of a local binding that the
  enclosing function **owns**, that is **not aliased**, and that does **not
  escape** the frame, written whole — `preg_match($p, $s, $matches)` into a local,
  `sort($rows)` on a local copy — is no effect at all and carries no label, since it
  replaces a binding no caller holds. A by-reference write elsewhere is named by its
  target, as upstream names it: `writes-this` for a property of `$this` or `$this[]`,
  `writes-args` for a by-ref formal parameter, `writes-global` for a static property,
  a superglobal, a `global` import or a `static` local, and outside the pure bound in
  each case. An element of a local or by-value array (`$m['k']`, `$o[]`) is not
  placed: the root may be an `ArrayAccess` object or hold a caller's reference
  (effects.md). Note the call
  boundary: `sort()` itself is not pure — it is the *enclosing function*, having
  confined the mutation, whose envelope holds, and only that enclosing function is
  a candidate for the pure-call optimizations below. This is the answer to the
  long-standing by-ref question that `hasSideEffects` flags could not express.
- `@phpstan-pure` takes no labels: "pure, except it performs effects" is a
  contradiction. A partially-effectful function is spelled as an impure bound.
- `@phpstan-pure` does **not** claim termination. The vocabulary has no
  divergence label (Koka separates `div` from purity for exactly this
  reason), so "pure" means "no observable effects", not "total": a checker
  may deduplicate or memoize repeated pure calls even though that changes
  behavior for a diverging program. Tracking divergence is out of scope.

### Unknown labels

A label a checker's vocabulary does not recognize does not narrow the bound
to the labels it does recognize — it makes the **whole tag** unspecified (the
⊤ bound), the same reading a bare `@phpstan-impure` already has. Current
PHPStan discards everything after `@phpstan-impure`, so a docblock may
legitimately carry a human's one-word note in that position —
`@phpstan-impure database` — syntactically indistinguishable from a typo of a
real label (`@phpstan-impure io.netwrok`). A checker cannot tell those apart, so
it must not choose the reading that manufactures a violation: judging the
body against only the recognized subset of the list would hold the function
to a narrower claim than its author wrote, which is not what `@phpstan-impure
io.db, io.netwrok` says. Widening the whole tag to ⊤ can only lose a finding,
never invent one.

An unspecified tag still **wins** whatever precedence rule applies to it (the
class-level override of the next section, in particular): a method whose own
tag is unspecified does not fall through to its class's tag, because the
method did write something, however uninterpretable — falling through would
check it against a bound its author never reached for.

This rule is deliberately **fail-open**, and the trade should be stated
plainly: it creates no new false positives, at the price of silently losing
enforcement — a typo'd `@phpstan-impure io.dbb` checks nothing, and (by the
precedence rule above) also suppresses the class-level bound that would
otherwise have covered the method. "Degrades safely" means "invents no
finding", not "loses nothing". A checker that *enforces* envelopes SHOULD
therefore pair the bound-reading rule with a vocabulary-conformance
diagnostic, so the degradation is at least visible at the declaration.

#### The paired diagnostic

That diagnostic stays **strictly separate** from the rule above: it changes no
bound, and a tag it reports on is inert exactly as if it were silent. Its
shape, as implemented:

- It reports an unrecognized label only where something makes **label intent
  evident**, and never merely because a token sits where a label could go.
  Four signals, any one sufficient: the token is within a small edit distance
  of a recognized label; some *other* member of the same tag's list is a
  recognized label (prose does not usually sit in a comma list beside a real
  effect label); the token has two or more dot-path segments, a shape an
  English note cannot take; or the token is a spelling this checker's own
  vocabulary has **retired**.
- A lone far-off word — `@phpstan-impure database` — matches none of them and
  is **silent on every surface, permanently**. That guarantee is the point:
  the fail-open reading exists because prose is legal there, and a hygiene
  rule that then reported the prose would take the ground back.
- The retirement signal is the one that cannot be derived. A rename that moved
  a label further than the edit cap is invisible to a distance metric, and a
  migration is exactly when a project's docblocks still name the old node, so
  a checker that renames labels wants a small table of retired spellings with
  their replacements — and the diagnostic that spells the replacement out.
  The respelling to PHPStan 2.4's names (ADR-0107) is such a migration: a tag
  that v0.1.x's transform wrote (`@phpstan-impure io.fs.read`) reads as
  unspecified, and the paired diagnostic says to write `io.files.read`.
- The message says what happened to the **bound**, not only that a word is
  unknown: the whole tag reads as unspecified and bounds nothing. That is the
  consequence the author cannot see, since their tag is still sitting there.
- It reports at the declaration, on both the method-level and class-level
  families, and it does *not* report a docblock that some other, checked
  declaration shadows — a bound nobody consulted cannot have misled anybody.
- It is **opt-in**. Enforcement is what makes the fail-open path cost
  something, so the diagnostic belongs on the same surface as enforcement, and
  a checker's quietest surface must not start failing over docblocks written
  before the rule existed. It must also be suppressable: a codebase mid-rename
  may carry many at once.

The Steins id, layer and floor are in [Steins semantics](#steins-semantics)
below.

### Class-level tags

`@phpstan-all-methods-pure` / `@phpstan-all-methods-impure` (PHPStan 2.1.39)
distribute the claim over the class's methods. Their semantics here are
PHPStan's implemented semantics, verbatim:

- A method-level purity tag always **overrides** the class-level tag (the
  class tag is a fallback for methods that say nothing themselves). This is
  also the exception mechanism: a class-wide claim with one deviant method is
  spelled class tag + method tag, which is why no `-except` syntax is needed
  in v1.
- `all-methods-pure` covers the constructor (a constructor initializing its
  own properties is still pure) and does **not** cover void-returning methods.
  `all-methods-impure` covers every method unconditionally.
- The tags apply to methods *declared* in the annotated class (static
  included). They do not propagate to methods a subclass declares or
  overrides, nor from an interface to its implementations.
- `@phpstan-all-methods-impure` accepts a label list with the same
  bound-over-all-covered-methods meaning: `/** @phpstan-all-methods-impure
  io.network */ class RedisClient` bounds every method at once.
  `@phpstan-all-methods-pure` takes no labels, like `@phpstan-pure`.

### Checking

A checker that understands the labels verifies the bound: an effect inferred
in the body that no declared label subsumes is a diagnostic on the
declaration ("declared `io`, performs `nondeterministic.time`"). A checker that does not
understand the labels loses nothing: the tag still carries its current
boolean meaning.

### Trust models for bounds on abstractions

An envelope on an interface method invites a second use beyond checking the
declaration: trusting it as an upper bound at call sites typed against the
interface, where the concrete callee is unknown. That trust is only coherent
under one of two disciplines, and an adopting checker must pick one:

- **Contract with substitutability.** The bound is trusted at call sites,
  *and* an overriding method's envelope must be subsumed by the overridden
  one (Liskov inclusion; with `pure = ∅` and bare impure = ⊤, the existing
  impure-cannot-override-pure rule is the degenerate case). This is the
  natural single-spelling choice for a checker that already trusts
  `@phpstan-pure` declarations in its purity checks.
- **Hint without proof.** The bound contributes what it claims but is never
  treated as exhaustive — a covered call reads as "≤ these labels, and
  possibly more" — and no substitutability rule is imposed on overrides.
  This is the right posture when a checked spelling exists *above* the
  docblock (Steins' native attributes) and the docblock is the unchecked
  stratum.

Trusting the bound at call sites while neither checking overrides nor
capping the trust is not a coherent option: an impure implementation behind
a pure-declared interface would then be invisible by construction.

### Beyond envelope checks: labels inside the engine (informative)

Envelope checking is not the only machinery inside a checker that can consume
effect *kinds*. Two engine-internal consumers fall out of the vocabulary, and
neither needs a user to write a single envelope. This section is informative,
not part of the tag semantics: it records that the labels pay for themselves
inside an engine.

**Invalidation keys.** A checker that remembers returned values across
statements — PHPStan documents its own such machinery in
[Remembering and forgetting returned
values](https://phpstan.org/blog/remembering-and-forgetting-returned-values) —
must forget them when an intervening call could have changed what they
describe, and with only a boolean impurity flag the trigger is
all-or-nothing: *any* side-effecting call forces forgetting. Labels let the
invalidation be scoped to what the memory actually depends on. Memory
derived from the filesystem's stat cache (`is_dir($x)`, `file_exists($x)`)
is invalidated by a call whose labels reach `io.files` or `writes-global` —
`clearstatcache()` is precisely a `writes-global` — while an intervening
`rand()` (`nondeterministic.random`) provably cannot have touched it and need not
forget anything.

**Discardability keys.** The same decomposition sorts the no-effect
statement rules and the must-use question. Read-shaped effects —
`reads-global`, `nondeterministic.time`, `io.files.read` (a policy choice
that declines to count atime) — change nothing a caller can observe, so a
call whose proven effects stay inside that set, and whose throw set is
empty, is a **dead statement** when its result is discarded: derivable, no
annotation needed — and reported as `statement.no-effect` (ADR-0096), for a
catalogued builtin over the literal arguments the catalog was calibrated on.
Effects outside the set make a discarded call legitimate
by default — it was called *for* the effect — and a must-use declaration
(PHP 8.5's `#[\NoDiscard]`) is then the opt-in for the one quadrant that
genuinely needs declaring: effectful calls whose result is still the point
(`fopen()`). Two boundary choices matter: `io.input` is not discardable (the
stream position advances, observably), and a by-reference write is not
discardable *at the call site* (`sort($rows);` is called precisely for the write)
even though a callee's own pure envelope holds over it — two predicates a single
boolean is forced to conflate. A boolean also cannot say
"`time()` may not be collapsed into one call, yet a bare `time();` statement
is dead" — the label vocabulary says both at once. `nondeterministic.random` is not in
the discardable set: a discarded draw advances the seedable generator state a
later draw reads (ADR-0096 §2, amended 2026-12-09).

### Vocabulary evolution

The dot-path vocabulary is **open**, and the openness has consequences a
consumer should be able to rely on:

- **Adding a leaf never changes a *recognized* bound.** A coarse bound is a
  predicate, not an enumeration: a declared `io` admits a future `io.xyz` by
  construction, and a fine bound (`io.db`) is unaffected by new siblings.
  (Contrast Koka, whose `io` is an *alias* expanding to a closed effect row —
  there, growing the alias changes the meaning of every `io` annotation.
  A prefix buys the evolution property an enumeration cannot have; the price
  is that a coarse bound's extension grows silently with the registry.)
  The claim is scoped deliberately: a docblock that already carried the new
  spelling *as an unknown label* flips from unspecified (⊤) to bounded the
  moment the vocabulary grows — for such docblocks a vocabulary addition is a
  semantic event, and it belongs in release notes.
- **Moving or removing a node is a breaking change**, and it degrades along
  two paths by design: in a docblock tag the retired spelling becomes an
  unrecognized label, so the whole tag reads as unspecified and no finding is
  invented; a checked native annotation carrying it earns the
  vocabulary-conformance diagnostic. The `output` → `io.output` migration
  (ADR-0083) exercised both paths. Retiring a node is therefore also the
  moment to record the replacement, so both paths can *say* it: a rename
  usually moves a label past any edit-distance cap, which is why the
  [paired diagnostic](#the-paired-diagnostic) treats a retired spelling as a
  signal in its own right rather than hoping the metric reaches it.

### Reserved: complement bounds

A future `-except` form ("anything but `io`") is sound — the check inverts to
"is the inferred effect subsumed by an excluded label?" — but is deliberately
not part of v1: the class/method override rule covers the motivating cases,
and the core subsumption relation stays one string prefix test. One caution the
evolution rules above imply: a positive bound is *stable* under vocabulary
growth, while a complement bound is not — every leaf added later silently
joins what "`io -except io.db`" admits, so an exclusion is always read
against the vocabulary at checking time, not at writing time.

### Discharging effects by policy (informative)

A checker that propagates effects across the whole program eventually meets a
shape no bound can express. A system-wide logging facade transitively reaches
the clock and the filesystem, so every path that can touch logging loses
purity, and a codebase that annotates its service layer earns a violation on
every one of those declarations. The reports are honest and unactionable at
once. This section records the operation that answers that shape, and the
family it belongs to; like the engine-internal consumers above it is
informative, not part of the tag semantics — the tags describe declarations,
and this describes a *judgment*.

**An ignore suppresses a report; it does not discharge an effect.** PHP
authors already write the intent, in the only vocabulary available:
`@phpstan-ignore impure.methodCall` on the logger call, meaning "this
impurity is understood and accepted." Under modular analysis that is where
the story ends, because the report at that site was the only thing that
existed. Under whole-program propagation the effect travels on: the same
impurity resurfaces at every pure-declared caller in the transitive cone,
each a different site, and no suppression written at the source travels with
it. The distinction is invisible until checking deepens, which is why an
engine can carry ignore-only for years and then need discharge in a single
release. Discharge is the missing first-class intent — a named effect,
having been recognized, stops here.

**The family: three ways to subtract from a bound.** They differ in what the
subtraction is attached to.

- **By vocabulary** — a complement bound, the `-except` form reserved above
  (steins#312). It is attached to one declaration, spelled in its own tag,
  checked like any other bound, and read against the vocabulary at checking
  time.
- **By higher-order containment** — masking. Attached to a function that
  provably confines an effect its callee performs: an `ob_start()` region
  makes the output written inside it unobservable outside, so the region's
  own declaration may deduct it. Koka's `mask` is the type-system form of
  the same move. The subtraction is licensed by a containment proof, and the
  annotation names where the containment happens.
- **By policy** — this section. Attached to nothing in the source: a
  project-wide configuration, consulted at judgment time, naming the labels
  this project has decided not to be told about. It is the only member of
  the three that does not travel with the code.

**This is not the complement bound reserved above**, and the two are worth
separating flatly, because both subtract. `-except` narrows what one
declaration *claims*; the narrowing is part of the declaration's meaning,
every consumer of that declaration sees it, and it survives copying the file
into another project. A policy discharge changes no declaration's meaning at
all: the tags say what they said, the inferred effects are what they were,
and only the verdict differs. Neither preempts the other — a project can
reasonably want a per-declaration exclusion on one function *and* a
project-wide tolerance for its logging facade — and an implementation of one
is not an implementation of the other.

**Tolerate semantic labels, not transport labels.** Discharging
`nondeterministic.time` outright is too blunt: it silences the log timestamp and the
business logic that branches on the current date in the same stroke. The
composition worth specifying is that something first attributes the facade
with a *semantic* label — `telemetry`, or a vendor-rooted equivalent — and
the policy tolerates that label. The same `time()` call is then
distinguishable by what it was *for*. This requires the judgment to know how
an effect arrived and not merely what it is: an effect that reaches a
declaration both through the attributed facade and through a direct clock
read is discharged for neither. An engine whose effect set is flat has to
grow that much path memory before a policy can be precise, and a blunt
policy over transport labels is what it gets until then.

**Four invariants keep this from being a lie**, and an implementation that
drops any of them has built the metadata lie instead:

1. The catalog never lies. The clock function keeps its label, the fixpoint
   is untouched, and whatever the engine's "show me the inferred effects"
   surface is keeps showing all of them. Only judgments consult the policy.
2. The concealment is named and auditable — one reviewed place, visible in
   configuration diffs, rather than scattered across call-site ignores that
   no one can enumerate.
3. It is reversible per question. "What touches the clock" still reads the
   labels, which are all present; an audit switch that runs the judgment with
   an empty tolerance set reproduces the unconcealed world on demand.
4. A policy never produces a spelling. A tool that writes purity tags back
   from inferred effects must keep writing them from the *undischarged* set:
   a docblock outlives and out-travels the policy, so a function whose only
   effects were tolerated telemetry has not earned a written `@phpstan-pure`.
   The asymmetry — checking says the envelope holds, emission declines to
   write the tag — is intended.

Most purity checkers already ship one hard-coded instance of this operation:
the local-mutation carve-out that lets a pure function assign to its own
variables (in this vocabulary, such a write carries no label at all). That one is
justified by caller-unobservability and needs no configuration, which is exactly what
telemetry cannot claim — fire-and-forget logging is unobservable *to the
program* but observable to the world, and "unobservable to whom" is the
project's call, not the analyzer's. So the mechanism generalizes and the
*set* becomes policy. Steins realizes the set as a top-level `[effects]`
table in `steins.toml` — `tolerated` for the policy, `[effects.attribution]`
for the semantic labels it grips, `--no-tolerated-effects` for the audit
switch (ADR-0084). That table is one concrete realization; the operation,
the family, and the four invariants are the shared part.

## Backward compatibility

Two claims, deliberately separated — conflating them was the honest mistake
an adversarial review caught, and the distinction is load-bearing:

**Parser compatibility (unconditional).** Verified against
`phpstan/phpdoc-parser` 2.3.3 and phpstan-src 2.2.x: `@phpstan-impure io`
parses as the `@phpstan-impure` tag with a `GenericTagValueNode("io")` value.
PHPStan reads only the tag name, so the tag functions exactly as today; the
labels are ignored. No `phpDoc.parseError`, no `phpDoc.phpstanTag`. The one
syntactic hazard is the Doctrine path noted under [Grammar](#grammar), and
the grammar forbids the only spelling that triggers it. No new tag name is
introduced, and a label list only ever narrows what its own tag claims.
Anyone can start writing labels today, under any checker.

**Semantic migration (at adoption).** A checker that *adopts* this proposal
reinterprets every already-written recognized suffix: `@phpstan-impure io`
goes from ⊤ (boolean impure, suffix ignored) to the bounded claim `io`, and
a body performing `nondeterministic.time` earns a new finding. That is the feature
working as intended — the docblock was lying — but it is a semantic change
for pre-existing docblocks, and an adopter should treat it as one: ship the
checking behind an opt-in (or a migration release), and provide the
vocabulary-conformance diagnostic so existing suffixes can be audited before
enforcement is enabled. The same discipline applies to later vocabulary
additions (see [Vocabulary evolution](#vocabulary-evolution)): they are
semantic events for docblocks that carried the new spelling as an unknown
label.

## Steins semantics

This section is Steins-internal; an adopting checker needs nothing in it.

Steins spells checked effect declarations as native attributes
(`#[\Steins\Effect('io')]`, `#[\Steins\Pure]` — ADR-0006), verified with full
contract checking and Liskov conjunction across the hierarchy. The docblock
forms above are the **interop envelope** (ADR-0082): the *unchecked* spelling
of the same envelope concept, one trust stratum below the attribute.

- An interop envelope enters the **declared lane** (ADR-0067) with an
  unchecked stratum tag and **never discharges taint** (ADR-0068's plugin
  discipline): a call covered only by an interop envelope contributes `≤label`
  facts without ever claiming exhaustiveness. Of the two [trust
  models](#trust-models-for-bounds-on-abstractions) this is "hint without
  proof" — coherent for Steins precisely because the checked attribute
  spelling exists above the docblock; a docblock-only checker choosing
  "contract with substitutability" is making the other coherent choice, not
  a conflicting one.
- The declaring function is contract-checked against its interop envelope
  (`effect.envelope-exceeded`) — reading the tag is not believing it, it is
  verifying it.
- A locale read is an effect (ADR-0101): a `@phpstan-pure` body that keeps a
  `reads-global.locale` read, which the printf family's `%f`, `%g` and
  `%G` conversions make, is `effect.envelope-exceeded` at that call. PHPStan has
  no locale concept and accepts `sprintf` under its purity model, so this is a
  finding Steins can make and PHPStan cannot, not a divergence of imported type
  semantics. `steins transform effects-envelope` writes `@phpstan-impure
  reads-global.locale` for a function whose only effect is that read, like
  any other label, and a project that wants the old silence tolerates
  `reads-global` (ADR-0084).
- A bare `@phpstan-impure` stays a non-tag in Steins (⊤ adds no information);
  a bare `@phpstan-pure` is read as the empty envelope.
- Within the interop stratum the class/method precedence is upstream's
  nearest-wins rule above; checked (attribute) envelopes continue to conjoin.
- **Unknown labels never reach `effect.unknown-label`** (owner ruling,
  2026-08-12): that id stays attribute-only. An interop tag naming a label
  Steins' registry does not know is read per [Unknown
  labels](#unknown-labels) above — the whole tag is unspecified, and the
  declaration is checked (or, at a call site, contributes) as if it carried
  no tag's *bound*, though the tag still wins its precedence contest.
- The [paired diagnostic](#the-paired-diagnostic) is
  **`effect.interop-unknown-label`** (issue #311): **contract** layer, floor
  `contracts`. A separate id from the attribute stratum's, because
  `effect.unknown-label` is mechanics — unsuppressable and on every profile,
  the fail-closed posture the ruling refused for docblocks. Contract layer is
  also what the finding *says*: the bound you declared is not the bound being
  checked, a statement about a declaration's debt, and one a baseline or
  `@steins-ignore` can absorb while a rename is in flight. The `contracts`
  floor puts it with `effect.envelope-exceeded`, so opting into envelope
  enforcement is exactly what turns on the diagnostic that keeps enforcement
  honest; a bare `steins check` stays silent.
  `steins_catalog`'s retired-spelling table is the fourth signal's data, and a
  row is appended to it whenever a taxonomy node moves — ADR-0083's `output`
  is its first entry. The same table now also supplies the attribute-side
  `effect.unknown-label` message with its replacement text, which nothing else
  changed about that id.
- Until a property write is coloured `writes-this` (ADR-0055 E2; today only a
  by-reference write into `$this->p` is), a pure-declared constructor's
  own-property initialization is admissible rather than a finding — matching the
  upstream fixtures that bless it.
- `steins transform effects-envelope` emits these tags conservatively:
  class-level pure only when every declared method is provenly, exhaustively
  pure; per-method impure bounds only from exhaustive inference;
  non-exhaustive functions get no tag at all. Emission never writes a bare
  tag and never writes per-method `@phpstan-pure`, and it refuses rather than
  touch a site it cannot read faithfully: an existing tag carrying an unknown
  label is left byte-untouched, and a computed bound is never written if it
  would itself contain one. Until the ADR-0055 labels are inferred, a body
  holding a `global` or `static` declaration, a superglobal, a static
  property or a property write is non-exhaustive, so its class gets no tag.
  A constructor initializing its own `$this` properties is exempt, matching
  the read side above and PHPStan's own constructor exclusion (ADR-0055
  amendment of 2026-09-26).

## Open questions for upstream

1. Should the label vocabulary be fixed in PHPStan, or open the way
   `@phpstan-ignore` identifiers are (with a typo-distance diagnostic against
   a known set)?
2. Is interface-to-implementation propagation of class-level purity tags
   desirable? (PHPStan's `reportMethodPurityOverride` rule already points in
   this direction; today the tags do not propagate.)
3. Does `@phpstan-all-methods-pure`'s void-method exclusion want to carry
   over to a labeled world, where a void method could still usefully declare
   `@phpstan-impure io.output`?
