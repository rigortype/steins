# PHP;STEINS

A PHP type checker / static analyzer in Rust — officially a parody of PHPStan
and a proving ground for BC-breaking proofs-of-concept (ADR-0016) — re-importing
Rigor's value-precise analysis model, designed from the start for LSP and automated
refactoring, with a declarative effect system as a differentiator.

## Language

### Type sources

**Native declaration**:
A type written in PHP syntax that the engine enforces at runtime (parameter,
return, property types). The highest-trust type source — a checked contract
equivalent to a static language's declaration, not a comment.
_Avoid_: type hint (deprecated PHP terminology), annotation

**PHPDoc type**:
A type expressed in a docblock (`@param`, `@return`, `@var`); advisory only —
the runtime never checks it. Steins encourages only simple one-dimensional
phpdoc types (`list<Foo>`, `non-empty-array<int, bool>`).
_Avoid_: annotation (collides with PHP attributes)

**Derived type operator**:
A phpdoc spelling that *computes* a type from its operands instead of naming
one — `key-of<T>`, `value-of<T>`, `template-type<…>`, and the roster ADR-0089
governs. Always **kebab-case**: PHP class names are case-insensitive, so a
lowercase name is shadowable by a class of that name, while a hyphenated one
is not a legal PHP identifier and therefore cannot be shadowed at all. Always
lowered as a **projection** into an existing `ContractTy`, never as a variant
of its own — so the operator spelling does not survive lowering, and never
appears in Steins output.
_Avoid_: utility type (TypeScript's word, and only for a subset of them),
type function

### Analysis model

**Call-site value propagation**:
The core analysis model (ADR-0001): actual argument types and values flow from
each call site into the callee body, flow-sensitively — shapes and literals
cross function boundaries by inference, not annotation.
_Avoid_: modular analysis (the rejected PHPStan model)

**Authoritative envelope**:
The role a declared type (native or phpdoc) plays in inference: an upper bound
the analyzer trusts and refines within — call-site precision may tighten
inside it, never widen beyond it.

**Order-witnessed / order-declared** (ADR-0062):
The provenance split for arrays. An order-witnessed array's insertion order
was *observed* by the analysis (a literal, tracked writes, call-site
propagation) — order-dependent results are sound on it. An order-declared
array is known only through a declared shape (a key set) — reading its field
declaration order as runtime order is unsound and never done.
_Avoid_: "declared order" as a truth source (it is spelling, not order)

**Shape fact** (ADR-0062):
The one canonical abstract array fact: fields (key, presence, value) + tail
(sealed, or unsealed with key/value bounds) + denotational `isList` trinary +
non-emptiness + key covers. `array`, `array<K, V>`, `list<T>` and `array{…}`
are all degenerate cases of this single form; the contract lane's distinct
spellings lower into it at the fact boundary. Always a *single* shape — a
union of shapes lives as contract arms (where discrimination happens), never
inside one fact.
_Avoid_: mirroring the contract lane's array split into the fact domain

**Remembered call result** (ADR-0102; slice 1 implemented for allowlisted builtin function callees with local-variable or scalar-literal arguments, the rest designed):
A call's result held as a value-domain fact on its **call key** — the resolved
callee, its argument places (ADR-0098) and receiver place — so a later call with
the same key in the same frame answers the remembered fact until an invalidating
site: a write to an argument or receiver place, a setting write to a cell the
callee reads, an escape hatch, or an effect-lane gap (slice 1 forgets on a write to an
argument place only, since it remembers no setting read). Slice 1 produces one only for a builtin on an allowlist of functions that read no ambient
state at all (locale, ini, environment, clock, error state), whose own site is exhaustive and empty;
a `{}` row is not enough, since many read unlabelled state, and no setting read is remembered until
v2. A "possibly impure" call never produces one, and the stat family is never remembered (PHP
caches only a successful stat of the last path, and `file_exists` never reads
the cache). The invalidation set is derived from effect labels (ADR-0101 §5.4),
never from a purity bit.
_Avoid_: impure point / forgetting (PHPStan's mechanism and its trigger; ours
is label-scoped), memoization (an optimisation, not a fact), CSE

**KeyCover** (ADR-0062 A-G8):
A disjunctive presence fact on one array: "at least one of these keys is
there", recorded from `isset(…) || isset(…)`-style guards and consumed by
the coalesce right-arm discharge. Two flavors with different strength:
an Isset-cover promises a *non-null* member, a KeyExists-cover only a
*present* one — the flavor decides what `??` may conclude.
_Avoid_: union-of-shapes expansion (the cover is the compact form)

**Resource** (ADR-0097):
A value of PHP's eighth runtime kind — neither scalar, array, object nor
null — that PHP cannot declare in a signature and that no class can shadow.
Spelled `resource`, `open-resource` or `closed-resource`, in phpdoc only. A
handle with identity: aliases share it, a callee can close it, and its one
state change (open → closed, never back) is a fact about the handle, not
about a variable. Refined by *state* and by *kind* (stream, dir, process,
stream-context, …), nothing else.
_Avoid_: "resource class" (a native `resource $x` hint is a reference to a
class named `resource`, never this type), "stream" as a synonym (a stream is
one kind of resource), "handle" for the type (it names the value's identity)

**Closing call** (ADR-0097):
A builtin that leaves its resource argument closed when it returns —
`fclose`, `pclose`, `closedir`, `proc_close`, `gzclose`, `bzclose`,
`stream_filter_remove`. The return is the premise: every argument such a call rejects has already
thrown. Kind-sensitive: `fclose` warns and keeps a directory handle open.
_Avoid_: "destructor", "release" (PHP closes a dropped handle silently, and
that is not a closing call)

**Place** (ADR-0098):
What may name a heap entity — a variable (`h`), or one array element of one
under a constant key (`bag[0]`). The heap's binding key, not a syntax node: a
place is bound when something puts an allocation there and dropped whenever the
base could have stopped holding it.
_Avoid_: "lvalue" (a place is what the heap keys by, not what may be assigned
to — `$a[$i]` is an lvalue and is no place), "path" (reserved for the file kind)

**Trait composition** (ADR-0105):
What a class or enum holds through its `use` statements: the methods, properties
and constants its traits give it, flattened at query time through one memo per
universe, its own members first and its parent's after. A composition PHP would
reject, or one `insteadof`/`as` reshapes, **declines**: the class reads as
unenumerable, as every trait user did before. A trait's method body is walked once,
with its receiver **open** (`$this`, `self`, `static` name the importer).
_Avoid_: "trait flattening" for the walk (it is a query, not a copy), "mixin"
(a docblock tag of its own, ADR-0049 A14)

**Surface floor** (ADR-0062 A-G10):
The single registry attribute that places a diagnostic id on the profile
ladder (`default ⊂ contracts ⊂ strict`): the lowest surface at which the id
reports. Evidence classification (layer) and surface selection (floor) stay
separate axes.
_Avoid_: per-profile id lists, a "strict layer"

### Syntax layer

**Syntax tree contract**:
The trait Steins owns for its lossless, error-tolerant CST (ADR-0003). All
analysis and rewriting go through it; parser backends live behind it.

**Mago**:
The existing Rust PHP toolchain (linter/formatter) whose parser is the
**adopted** backend behind the syntax tree contract (spike-verified,
ADR-0003; pinned fork). Not the contract owner.
_Avoid_: the parser (it is a backend behind our contract)

**Span+splice editing**:
The rewriting model the syntax contract guarantees: text edits are computed
from accurate node spans and spliced into the retained source bytes —
unchanged regions stay byte-identical by construction. Chosen because Mago's
tree is data-lossless but not uniformly traversable.
_Avoid_: format-preserving printing (that names the harder, rejected
tree-rendering approach)

**Partial application** (PHP 8.6, #1154):
A call of a named function written with a hole or a rest instead of every
argument: `f(a, ?, n: ?, ...)`. It builds a closure and runs nothing; the closure takes the
holes as parameters, in written order. `f(...)` alone is a first-class callable,
not a partial application, and `new C(1, ?)` is not PHP. Lowered as a closure
reference that keeps each argument slot as written; a method, static or
closure-variable callee is not lowered.
_Avoid_: "partial function application" in code (the RFC's title; the
construct is not limited to function callees), "curried call" (a partial
application fixes no left-to-right prefix)

**Hole** (PHP 8.6, #1154):
A `?` (positional) or `name: ?` (named) argument of a partial application: the
argument the closure takes in the call's place. A trailing `...` is the **rest**,
a hole for every parameter still unbound, and is not itself a hole.
_Avoid_: "placeholder" (the parser's word for `?` and `...` alike), "slot" for
the hole alone (a slot is a hole or a bound argument)

**Const-receiver write**:
An assignment to a property of an object a constant holds: `SETTINGS->id = 2;`,
`Config::DEFAULT->name = 'x';`. Valid since PHP 8.1, where a global `const` may
be initialised with `new`; a class constant may not be, and holds an object
only by aliasing a global one (`const DEFAULT = SETTINGS;`). Lowered as a
statement of its own that the walk reads as a barrier until the constant's
class is known; a write through a local bound from the constant is a
different statement.
_Avoid_: "constant write" (writing the constant itself is a compile error)

### Execution & coverage

**PHP sidecar**:
The resident helper process — the project's own PHP (version, extensions,
autoload) running a Steins request loop — that executes real PHP calls for
literal folding. Default-on, lazily spawned, never used for syntax (ADR-0004).
_Avoid_: the PHP process, the worker; optional (it is the default)

**Folding**:
Evaluating an expression to a value-precise type at analysis time by executing
the real PHP function in the sidecar, gated by a purity allowlist.
_Avoid_: constant propagation (that is the static notion; folding executes PHP)

**Array envelope**:
The tagged entry-list wire form that carries a PHP array across the fold seam
in either direction, because JSON can express neither PHP's key normalization
nor its last-wins duplicates.
_Avoid_: array literal (that is the source construct), JSON array

**Portability class**:
A foldable name's verdict on whether its answer survives being computed by an
engine other than the project's own: *portable* (probed against a second engine,
agreed), *refused* (a divergence is on record, carried as data by `refusal()`
with the axis it is about), or *unverified* (never measured, so the name folds
only on a proven 64-bit engine).
_Avoid_: width class, 32-bit safety

The entry said *width class* while every refused row was about `PHP_INT_SIZE`.
`preg_split` ended that — it is refused because one build's PCRE has a JIT and
the other's does not, at the same version and the same ini — so the term now
names the question the gate has always asked. The integer width remains the axis
most refusals are about, and the **argument range guard** is still exactly about
it: a portability verdict is stated only for tuples whose integers fit ±(2³¹−1).

**Refusal axis**:
What a *refused* row is refused about — `IntegerWidth` or `BuildOption` today.
It records what the differential has actually found, not everything that could
go wrong: the two probe engines are both POSIX and share their `precision`, so
an OS- or ini-shaped hazard cannot be refused by measurement at all and is
excluded from the allowlist by argument instead.
_Avoid_: refusal reason (the *witness* is the reason; the axis is its kind)

**Sound subset**:
The diagnostic set emitted WITHOUT the sidecar — sound (zero-FP holds) but
incomplete (findings requiring PHP execution widen away). What `--no-php`
produces.
_Avoid_: degraded mode (name the guarantee)

**Coverage posture**:
Which diagnostic set a run operated at — full fidelity (sidecar) or sound
subset — always surfaced so incompleteness is never silent.
_Avoid_: mode, level

**Separate-process backend**:
An external tool (formatter, linter) the project already uses, which Steins
detects and orchestrates as its own process — e.g. the post-edit hook that
styles transform-generated code. Never linked, never re-emitted as Steins
output (ADR-0017).
_Avoid_: integration, bundled tool

### Extension

**Plugin**:
A fact producer for a target library or DSL — returns facts, synthetic
declarations, effect-catalog entries, and diagnostics through a core-owned
contract; not part of the inference engine. Written in PHP, hosted in the
sidecar; may boot the real framework and ask it (ADR-0012).
_Avoid_: extension (collides with PHP extension modules), addon

### Rewriting

**Fix-it**:
An autofix attached to a diagnostic as a first-class payload — the exit that
accompanies a finding (ADR-0010).
_Avoid_: quick fix (LSP protocol term; fine in protocol code only)

**Transform**:
A standalone semantic rewrite whose preconditions are spelled in types and
effects (loop→map requires purity; deletion requires empty effects). Driven
conversationally by an AI agent via dry-run → diff → approve → apply
(consult-rector's conceptual heir).
_Avoid_: rule (Rector's vocabulary; a Transform carries preconditions, not
just a pattern), codemod (generic)

### Effects

**Effect**:
What an expression does beyond computing its value (throw, output, IO, global
state, nondeterminism, …), inferred and propagated exactly like types — the
second dimension of analysis (ADR-0005).
_Avoid_: side effect (reserve for informal prose), impure point (PHPStan's
mechanism, not ours)

**Effect label**:
The canonical identity of an effect: a hierarchical dot-path string
(`io.network.http`, `nondeterministic.time`, `email.send`), checked by prefix
subsumption (a declared `io` admits an inferred `io.network.http`). Spelled as
PHPStan 2.4 spells them (ADR-0107). Semantic labels
(`email.send`) layer above transport labels and may co-occur on one
declaration. Class constants are completion sugar; the string is the canon.
_Avoid_: effect kind, Kind (collides with type theory's kind), color
(internal slang only)

**Label registry**:
The set of known effect labels — core taxonomy plus plugin-registered
ecosystem/private labels. An unregistered label is a diagnostic.
_Avoid_: label catalog (the effect catalog maps *functions* to labels; the
registry lists the labels themselves)

**Effect envelope**:
A declared upper bound on a function's effects. Its presence opts the function
into always-on contract checking; inference exceeding it is a finding. Absent
annotation, no check. Spelled with a dedicated Steins annotation (form under
decision); `@throws` is NOT the effect syntax — it stays Throwable-only, an
analogy for the declarative style at most.
_Avoid_: effect signature (implies exhaustive description; it is a bound)

**Effect catalog**:
The curated effect signatures of builtin/extension functions — together with
language constructs, the *only* origins of effects (origin closure).
Uncatalogued functions widen to unknown-effect.
_Avoid_: function metadata (PHPStan's artifact)

**Ambient setting** (ADR-0101):
A cell of process-owned state the script is born holding, that only its own
calls rewrite, and that a builtin reads implicitly rather than through an
argument — the locale, the default timezone, the environment block, an ini
value. Unlike `nondeterministic.*`, a repeat read with no intervening write returns the
same value; unlike `io.*`, nothing outside the process writes it. The RNG
state is not one (every draw writes it), nor is the stat cache (the world
writes the file and any plain-stream operation evicts the entry): those stay
`nondeterministic.random` and `io`.
_Avoid_: ambient channel (ADR-0083's `io.output`/`io.input`, born-held but
written by the world), pseudo-constant (ADR-0008's unbuilt opt-in that would
pin a setting, not the setting itself), global state (too wide — superglobals
and `global $x` are `reads-global`/`writes-global` and are variables, not settings)

**Setting read / setting write** (ADR-0101):
The effect of reading or rewriting an ambient setting, labelled
`reads-global.<cell>` / `writes-global.<cell>` — a child of
`reads-global`/`writes-global`, so a coarse envelope admits it and ADR-0096's
discardable set covers it by prefix. A read is an effect like any other: no
envelope admits it by default, `Pure` included. A literal argument can decide
it lexically — a printf format with no `f`/`g`/`G` conversion drops the
locale read; `%F`, `%h` and `%H` are the locale-independent spellings a
fix-it offers. A read is a proven label only where it is unconditional for the
call as written; one that depends on a value the site cannot see (a `%s` of a
value not shown to be a float, a format that is not literal, a sort `$flags`
or a `substr_compare` case switch that is not literal, a `ctype_alpha($s)` over
a string that may be empty) is the `value-dependent-read` coverage gap until the
site rules it in or out: a literal argument shows whether the call reaches the
routine that consults the cell (ADR-0101 §3.9), and a literal `preg_*` pattern shows
whether the compiler asks the locale's tables (§3.10).
_Avoid_: pure modulo ambient state / practically pure (the rejected
convenience, owner ruling 2026-10-03), locale-sensitive as a catalog
disposition (a reason to colour a row, not to refuse one), epoch-stable read

**Setting cell** (ADR-0101 §3.11):
One member of the ambient settings' roster — `locale`, `precision` (the `precision`
and `serialize_precision` inis together), `timezone`, `env`, `encoding` (the default
charset and the mbstring and iconv entries) and `ini` (the residue, one entry at a
time) — and the unit a label pair, a gate and an ini name belong to: the cell names
`reads-global.<cell>` and `writes-global.<cell>`, a call-decided gate
(`SettingReadGate`) names the cell whose read it decides, and `ini_get` or `ini_set`
with a literal option name is the read or write of the cell that owns the name. A
cell's labels are registered with the first row that colours it.
_Avoid_: setting family (the whole set of cells under `reads-global`/`writes-global`), locale gate (the
gate now names its cell)

**Site** (ADR-0099):
One call-like or operator construct in a body — a call, a method call, a
`new`, a callback, a `throw`, a language construct, an operator that may run
a magic method — lowered once and resolved once into what runs there, what
the engine may run implicitly on its operands (reach), and its coverage gaps.
Both the effect and the throw lane read the resolved site; neither scans.
_Avoid_: effect origin / throw origin (the two per-lane lists a site
replaces)

**Coverage gap** (ADR-0099):
A recorded reason an effect or throw answer is incomplete — a dynamic
callee, an unknown class, unseen code, user code an operand may reach, a
missing row on an axis, a setting read that depends on a value the site cannot
see. A body is `…?` on a lane exactly when its sites, or a
callee its edges reach, left a gap on that lane; exhaustive is modulo handlers
attributed to their registration (ADR-0099 §4.5) and the drops ADR-0100 §7 lists
as residue. Not a **Dischargeable
obstacle**, which is a silence leg of a check family.
_Avoid_: obstacle (taken by Dischargeable obstacle)

**Written parameter** (ADR-0108):
Which of a function's parameters a `writes-args` finding writes, and how deep:
the parameter itself (`sort($a)`), through an offset or append (`$a['k']`), a
property of the object a by-value parameter holds (`sort($o->items)`), or below
such a property (`$o->items[0]`). It names
a location relative to the function's own frame, so a caller never inherits it
as is: the call's edge binding re-places it. It appears in messages only; an
`effects:` set says `writes-args` bare.
_Avoid_: written argument (an argument is the caller's side), out-parameter
(a builtin catalog term for a by-reference position, written or not)

**Edge binding** (ADR-0108):
What one call to a project body put where, as the calling frame sees it: the
place of the object the callee's `$this` is, and for each argument the callee
parameter it binds and its place at each depth the callee may write it. Crossing
the edge, a callee's write to its `$this` or a written parameter lands at that
place and is labelled as if the caller had spelled it: dropped in the caller's
own binding, a temporary, or a property of a `new` object written whole;
`writes-this`, `writes-args` or
`writes-global` in state a caller of the caller sees; the gap `unplaced-write`
where the place is unknown. An edge with no readable argument list (a spread, an
invoker's callback) places no parameter.
_Avoid_: call-site binding (the walker's value bindings of a descent), argument
mapping

**Exposed name** (ADR-0110):
A local to whose variable a reference may be held outside the frame's own code:
a by-reference parameter from entry, and a name handed to a callee that may keep
the reference, from that call on. Assigning it does not end it, since the
assignment writes through the reference; an `unset($v)` that runs on every path
does.
_Avoid_: escaped (an object escapes; a name is exposed), captured

**Foreign run** (ADR-0110):
An evaluation that runs code able to write through a reference the frame no
longer controls: userland code, a suspension, an engine call that fills a bound
variable. The frame's own write of a property that may hold the reference has the
same effect without being one. No fact of an exposed name outlives one.
_Avoid_: impure call (a pure project function counts), side effect

**Coercion site** (ADR-0099 §4.3's Coerce row):
A place a type declaration converts an object to a string with no cast written
— an argument handed to a project function's, method's or constructor's
parameter (or forwarded to a callback), a parameter's default value, a `return`
through a return type, a constructor's write to a typed property — when the
declared type admits `string` and not the object as it is (`?string`,
`string|int`, `string|array`; never `object`, `mixed` or `Stringable`) and the
governing file is coercive: the calling file for a parameter, the declaring file
for a return and a default, the writing file for a property. Resolved by the
ToString rule, so an exact class with `__toString` is an edge and an operand
nothing names is `operator-to-string`. A `strict_types=1` file has none, but for
the callbacks an engine invoker (`array_map`) calls in coercive mode whatever the
file declares.
_Avoid_: boundary conversion, coercion gap

**Drop site** (ADR-0100 §7):
A place a frame releases a value — `unset`, a reassignment, the end of the
body, a `new` that dies in the expression holding it, a write to or `unset` of
a property — resolved to the `destructor` gap when the value's class (for a
property, its declared hint) reaches a `__destruct` (its chain, a trait it
imports, a subclass, or a typed property's class; a class no file declares may
declare one), and to nothing otherwise. Never an
edge: the destructor runs in whichever frame frees the last reference.
_Avoid_: destructor site, release site

**Interop envelope**:
The unchecked docblock spelling of an effect envelope — `@phpstan-impure
<label-list>` (and `@phpstan-pure` as the empty envelope), sharing
`@phpstan-ignore`'s list-and-comment grammar; at class level, PHPStan's own
`@phpstan-all-methods-pure` / `@phpstan-all-methods-impure`. It is an interop
surface, not a second canonical spelling: `#[\Steins\Effect]` stays the
checked stratum; interop envelopes enter the declared lane and never
discharge taint. Within the interop stratum, upstream's semantics are
followed faithfully (a method-level tag overrides the class-level one) —
unlike checked envelopes, which always conjoin (Liskov). A bare
`@phpstan-impure` is ⊤ and stays a non-tag.
_Avoid_: effect tag (hides the trust-stratum difference from the attribute),
phpdoc purity flag (the rejected metadata-only lie; an interop envelope is a
checkable bound)

**Envelope carrier interface**:
An interface whose method declarations carry effect envelopes, making
DI-mediated effects checkable: call sites typed against the interface assume
the envelope; implementations must stay within it (Liskov for effects).
PSR-20's `ClockInterface` is the canonical ecosystem example.
_Avoid_: effect interface (too vague)

**Budget**:
A named inference cutoff (per-package and global) that caps propagation cost.
A budget cutoff names itself in output — `maybe` is reported as `maybe`,
silence is never manufactured (the Certainty discipline).
_Avoid_: timeout (budgets are structural, not wall-clock)

**Value domain**:
The four-layer representation of what the analyzer knows about a value:
Singleton (one concrete value) → OneOf (finite set) → Refined (base type +
predicate bitset / int interval) → General (bare type). Widening is layer
descent with computed predicate summaries (ADR-0035).
_Avoid_: type lattice (names the ordering, not the representation), carrier
(Rigor's term; ours is the layered enum)

**Refined** (layer):
Base type plus refinement — predicate bitset for strings, `IntRange` for
ints. Produced by guard survival, consumed by contract acceptance; rendered
in PHPStan vocabulary (`non-empty-string`, `int<1, max>`).
_Avoid_: accessory type (PHPStan's representation, deliberately not ours)

**Liskov (substitutability)**:
The standing rule that any envelope on an abstraction binds every
implementation/override (purer, narrower-throw, wider-in, narrower-out
only — ADR-0033). Always written out as "Liskov" / リスコフ.
_Avoid_: LSP (reserved exclusively for the Language Server Protocol)

**Divergence registry**:
The tracked ledger of intentional departures from PHPStan's semantics
(ADR-0030) — each entry records the rationale and, where applicable, the
upstream proposal it feeds. Imported from rigor-rs.
_Avoid_: incompatibility list (entries are deliberate and justified, not
defects)

### Diagnostics

**Proof layer**:
The always-on diagnostic class: only findings proven to break on a live path,
held to the zero-false-positive bar (ADR-0002).
_Avoid_: errors (names a severity, not the class)

**Policy profile**:
A named, opt-in rule set for works-but-violates findings (coercion strictness,
annotation restraint, effect declarations). Replaces PHPStan's numeric levels.
_Avoid_: level, strictness level

**Zero-false-positive bar**:
The proof-layer discipline imported from Rigor: "the program works" outranks
the worst-case static reading; gated against a corpus of real PHP codebases.

**Crying-wolf prohibition**:
The paramount product principle (shared with Rigor): a noisy default gets the
tool discarded in the first week. Every default is quiet; noise boundaries
move only via explicit config knobs.
_Avoid_: strictness trade-off (this is not a trade-off; it is a constraint)

**Baseline**:
The acknowledged pre-existing findings a project starts from; only new
findings surface. The adoption path that replaces gradual level-raising.

**Member-kind family**:
The id-family axis for the finding-breadth port wave: the first segment names
what kind of member or construct the finding is about (`property.*`,
`constant.*`, `variable.*`, `class-const.*`, `override.*`, `string.*`,
`untyped.*`), joining the older premise axis (`type.*` = Verified native /
`phpdoc.*` = Asserted docblock) and syntactic axis (`call.*`, `class.*`,
`offset.*`).
_Avoid_: PHPStan identifier mirroring (`property.notFound` — camelCase ids
are not Steins vocabulary)

**Dischargeable obstacle**:
A silence leg (`__call`, `__get`, `@method`/`@mixin` tags, dams) read as
*default calibration*, recorded at a granularity (per tag, with its subject)
that lets the plugin lane later declare what the magic actually provides and
re-enable the absence proof member-by-member. Obstacles are dischargeable,
never terminal.
_Avoid_: permanent omission, class-level opaque flag

**maybe- sibling**:
The possibly-grade twin of a definite finding id, spelled with a `maybe-`
prefix on the rule name and floored at `strict`
(`offset.missing` / `offset.maybe-missing` is the precedent pair). Every
"Maybe ⇒ silence" describes the default floor; the sibling names the
strict-floor end state, registered ahead of emission when its definite leg
ships.
_Avoid_: scoping the possibly-leg out of existence

**Defensive terminator** (ADR-0088 §3):
A provably-dead arm whose body does nothing but terminate — `throw`, `exit`, a
call to a `: never` function. Never reported as dead, at either coverage grade:
guarding a case the type system already excludes is the conservative style
Steins encourages, and scolding it teaches the author to delete their own safety
net. Extends ADR-0019 §2's ruling on live `exit` to the dead case. Structural —
what the body *does*, never what it is called.
_Avoid_: unreachable arm (names the position, not the intent), assertNever
handling (the rule knows no such name)

**Sentinel parameter** (ADR-0088 §4):
A parameter declared `never` — uninhabited, so a call to it is coherent only if
unreachable. The explicit opt-in that separates ordinary error handling in a
dead branch from a *claim* the author wants checked, licensing one rule that is
not about `match` at all: an argument whose most-refined **declared** type is
non-empty on this path is a finding. Docblock-spelled, so contract-layer and
`phpdoc.`-prefixed by construction. Leaves `phpdoc.param-mismatch` entirely —
that id's remedy is "fix the argument", this one's is "handle a case".
_Avoid_: exhaustiveness check (the rule is about one call, not one construct),
never-type check

**Coverage grade** (ADR-0088 §2):
Which domain a `match`'s arms are asked to exhaust: the **Verified** one the
engine enforces (what decides whether `\UnhandledMatchError` can be thrown) or
the **Asserted** one the docblock most-refines (what decides whether the
author's own case analysis is complete). Two questions, asked separately; every
finding in the area names which it answers. Asserted coverage is the weaker
claim — exhausting `1|2` says nothing about `int`.
_Avoid_: exhaustiveness (singular — it hides which of the two is meant)

**Warning-handler gate**:
The `[runtime] warning-handler = "abort" | "null"` pseudo-constant
(ADR-0049 §7): under the default `"abort"` a proven `E_WARNING` is a proven
runtime break and warning-grade ids sit on the proof layer; under a declared
`"null"` posture they demote off the proof surface. Gate boundaries and id
boundaries must coincide — one id never straddles the gate.

**Final-keyword posture**:
The `[runtime] final-keyword = "enforced" | "stripped"` pseudo-constant
(issue #234), the warning-handler gate's sibling on the ADR-0037 §2 shelf:
under the default `"enforced"` a `final` class admits no subtype, so an
intersection carrying a final arm is uninhabited; under a declared
`"stripped"` the analyzed runtime has rewritten the keyword away
(`dg/bypass-finals`), so `FinalClass&MockObject` is a type the test suite
genuinely holds. It withdraws an emptiness proof and never adds a claim.
_Avoid_: reading it as a `final`-diagnostics switch, or letting it reach
`readonly`

**Annotation restraint** (provisional name):
The design stance that complex structural types (`array{foo: int}` shapes,
scattered `@var`) should not be hand-written: Steins infers them, and steers
code toward runtime-enforced native declarations instead. A core
differentiator from PHPStan.
