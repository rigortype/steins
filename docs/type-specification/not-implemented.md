# Not Implemented

This document exists so no other document has to be vague. Everything here is
either **designed with no code**, or **known imprecision** that costs true
positives. Nothing here costs *false* positives: an unknown widens to silence,
which is the whole shape of the zero-FP bar.

Sequencing and exit criteria live in [`docs/ROADMAP.md`](../ROADMAP.md); this is
the semantic inventory.

## Designed, no code

Each table keeps a one-line status per surface, and a surface with more to say
links to its own subsection after the table — a table row cannot wrap, so the
detail lives where it can.

### Type and inference machinery

| Surface | ADR | Note |
| --- | --- | --- |
| Narrowing N5 — property-chain guards, static-prop channel | 0052 | Deferred out of v0.1.0 by owner decision; designed in full in ADR-0052 §7. N6's structured loops **landed** under ADR-0027's 2026-09 amendments instead (see [Control flow](#known-imprecision) below for what a loop still does not carry). |
| Template scope transfer | 0051 | Templates as functions, render sites as call sites. Out of v0.1.0 scope by owner decision; promoted only if dogfooding demands it. |
| [`template-type<Subject, Owner, 'TName'>` resolution](#template-type-resolution) | 0032 | Resolves on the declared side and off a receiver's or an argument's carry (issues #361–#363); the rest floors to `Opaque`. |
| [Derived type operators past `key-of` / `value-of`](#derived-type-operators) | 0089, 0090 | The `lower_generic` roster has **landed**; `constructor-parameters-of<C>` and the six shape modifiers are deferred. |
| [The hyphen reservation, and the unknown-vocabulary id](#the-hyphen-reservation) | 0091 | **Both slices have landed**; the plugin half of the allowlist (issue #551) is deferred. |
| Callable signatures beyond the closure-variance arm | 0033 | A declared `callable(P): R` is checked against a *closure argument*; nothing else consumes it. |
| [Arrays *of* resources](#arrays-of-resources) | 0056 §8.7, 0097 §2.5, §3 | The resource leaf, its closed state and one level of array elements have **landed**; properties, unproven keys, deeper nesting and the operators have not. |
| [A **function-scope** `T\|unset` that reports](#function-scope-unset) | 0087 §5.6 | The vocabulary, the top-level semantics and the positions have **landed**; `phpdoc.maybe-undefined` stays silent inside a function, method or closure. |
| Value-provenance labels | 0038 | Reserved as the general mechanism in place of taint analysis. |
| Ecosystem packs — PSL, Serde, Valinor, PSR | 0044, 0045 | Dependent shapes, witness refs, mapper returns as runtime truth. The mapper-boundary types are exactly where legacy modernization needs truth. |
| [Plugin contract](#plugin-contract) | 0012, 0039, 0068 | **Partial.** The manifest channel has **landed**; everything the sidecar half was for is deferred. |
| Per-package vendor budgets | 0015 | Descent into `vendor/` bodies is implemented (diagnostics off); the budget cap that would bound it, naming its cutoff per the Certainty discipline, has no code. Vendor propagation runs uncapped today. |

#### `template-type` resolution

**Resolves on the declared side** (issue #361): a spelled parameterization of
the owner, a one-level inheritance edge to it, or the template name itself is
rewritten into the type it names before lowering, and judged exactly as that
type is.

**A `@return` whose subject is a class-level template of the receiver's class
resolves too** (issue #362), off the generics carry the receiver object holds at
the call site — two lookups, one level each, seeding the arms a hand-written
`@return` would seed.

**A subject naming the declaration's own function- or method-level `@template`
resolves too** (issue #363), bound from the carry of the argument that flowed
into a top-level `@param Owner<…, T, …>` (or, for `@param T $p`, from the
argument's proven value) — and since #361 rewrites
`template-type<Box<T>, Box, 'T'>` to `T`, the same read serves both spellings.
The spelling was made recognized vocabulary first (issue #360), which is also
why its owner argument is exempt from `untyped.generics` — a class-reference
position, not a missing type argument.

What still floors to `Opaque`: a receiver that carries nothing to read (a
`$this`, static, non-exact or **declared** receiver, or one whose value carry an
earlier method call swept — a registered divergence, entry 13); a **union or
intersection subject**, where PHPStan unions over the subject's class names; a
subject reaching the owner only through a **generic intermediate**, which is
substitution rather than lookup (ADR-0032's amendment: one level, no recursion);
every argument spelling outside #363's binding rule (a nested or nullable
`@param`, a named or spread argument list, a by-ref or variadic parameter, two
occurrences that disagree, a **bounded** template — which reads its bound
instead); and the resolution does not run over `@var`/property docblocks at all,
which keep the #360 floor.

#### Derived type operators

**The `lower_generic` roster has landed** (#473): `non-nullable<T>`,
`return-type<F>`, `parameters-of<F>`, `exclude-from<T, U>` and
`extract-from<T, U>` project into an existing `ContractTy` and are judged,
spelled and round-tripped as the type they project to. With them, the three
rules ADR-0089 fixes for the whole family: **kebab-case** naming (a hyphenated
spelling is not a legal PHP identifier, so nothing can shadow it — the lowercase
spelling the family was proposed in could not have done this, since PHP class
names are case-insensitive); **projection over representation** (no new
`ContractTy` variant, so the operator spelling does not survive lowering and
`annotate` never emits one); and an **arity-blind `Opaque` floor** through
`DERIVED_OPERATORS`, which also closed a live wrong-`No` — `key-of<int, int>`
used to lower to `Class("key-of")` and answer a definite `No` for every
non-object value.

**Deferred**: `constructor-parameters-of<C>` (#474), the one operator whose
operand resolves against machinery that already exists, held back because it
reads the class registry and so lowers as a pre-lowering rewrite at the seam
`Cx::resolve_template_types` runs at rather than in `lower_generic` —
`template-type`'s declared-side precedent. And the six **shape modifiers**
(ADR-0090, #475), one pair per part of ADR-0062's shape fact: `partial-of` /
`required-of` on the presence axis, `unsealed-of` / `sealed-of` on the seal
axis, `pick-of` / `omit-of` on the field set. All six require a
`ContractTy::Shape` operand — the rule that keeps
`sealed-of<array<string, int>>` from sealing a field-less `MapOf` into `array{}`
and answering a confident `No` for every non-empty array it was written to
describe; `pick-of` / `omit-of` additionally require a *sealed* one, since an
unsealed tail re-admits the key they claim to remove. `isList` is recomputed by
`ShapeFact::normalize` rather than carried, so a modified `list{…}` generally
spells back as `array{…}` under divergence entry 2.

**Refused, not deferred**: `Record` (denotes `array<K, V>` exactly; ADR-0030's
entry 6 is the measured precedent for refusing a re-spelling), `Readonly` (PHP
arrays are value types, so it denotes the same set), `InstanceType`
(`class-string`'s bound is dropped at lowering by design, issue #236, so the
operand carries nothing to read — and the container idiom is issue #363's
argument carry), `NoInfer` (ADR-0032: no solver to steer), `ThisType` /
`ThisParameterType` / `OmitThisParameter` (no `this` parameter in a PHP callable
type), `Awaited` (no promise in PHP core), and the four casing intrinsics (the
refined-string grid holds the predicates, issue #240; the sidecar folds the
transforms). A test pins that these keep the ordinary class reading, so the
absence is not read later as an oversight.

**What the shape modifiers wait on**: an operand that is a *name*. Written
inline, every modifier is longer than the type it projects to, so they earn
their keep only over a name. ADR-0090 §7 makes issue #472 the prerequisite, and
**#472 has landed**: a class-like's `@phpstan-type` / `@psalm-type` declarations
are resolved where envelopes are built, so a modifier written over an alias name
now has a shape operand to read (within #472's own bound — see the type-alias
entry below for the positions that stay dark).

**Left open**: whether an operator that provably states nothing — `omit-of` with
a key the shape lacks, `non-nullable<null>` yielding `never` — should raise a
`phpdoc.*` id at the contracts floor. One id or neither, in its own slice with
its own fp-gate evidence.

#### The hyphen reservation

**Both slices have landed; one deferral is left.** A phpdoc type identifier
containing `-` is vocabulary and never a class: no namespace resolution, no
shadowing, and never `ContractTy::Class`. §3's rule is now structural rather
than a maintenance property — `lower_identifier`'s last arm answers `Opaque` for
an unrecognized hyphenated name instead of falling to `Class(norm)`, so
`@param non-empy-string $s` (one letter) no longer reads as a contract that
rejects every string, and `KNOWN_UNENFORCED` / `DERIVED_OPERATORS` stopped being
the safety valve. §6's id ships as `phpdoc.unknown-vocabulary` (issue #479,
`Floor::Contracts`), and since issue #472 it speaks at the **declaration** as
well as the use site: a hyphenated `@phpstan-type` name is refused whole and
reported, which is what keeps the third possibility closed rather than merely
unexercised. The declaration half speaks on a class, interface, trait or enum
docblock only (issue #668) — the same tag on a function or a method declares
nothing upstream and nothing here, so a refusal there would be a claim about a
declaration nobody attempted — and it reads the alias **body** as a type
position too (issue #669), through the same walk and the same allowlist the use
site gets, where `@phpstan-type Row foo-bar` used to floor in silence.

**Still deferred**: the plugin registration kind that makes the allowlist
*builtin ∪ plugin* (§4.1, issue #551) — `VocabularyAllowlist` holds the seam and
every project's plugin half is empty.

**Not a Steins-only defect**: on the conformance suite's namespaced `int-range`
fixture, 5 of 16 analyzer configurations reject a call the fixture marks valid,
having resolved the keyword into a class that cannot exist. Across the 69
namespaced fixtures using a hyphenated keyword, 84 over-rejections in 48
fixture-instances across 7 tools carry the fingerprint — a floor, since Qodana
exhibits the defect without printing a qualified name. Phan is the control (it
implements `int-range`, passes, and its over-rejections elsewhere drop out);
PHPStan already behaves as ADR-0091 proposes, reporting
`parameter.unresolvableType` rather than manufacturing a contract.

**Why the reservation is airtight**: a hyphenated identifier cannot be a class
(PHP's compiler rejects it — zero hyphenated class-likes in the seeded catalog,
zero in 6,670 corpus PHP files), cannot be a `@template` name and cannot be a
`@phpstan-type` alias (the tag scanner's `is_ident_byte` excludes `-` while the
type lexer's `is_ident_cont` includes it, so a tag-position name stops at the
hyphen). All three of the possibilities that force silence on an unrecognized
identifier are therefore closed, which is what makes an unrecognized
*hyphenated* one a **provable** docblock defect rather than an undecidable one.

**Two slices, deliberately not bundled**: ADR-0091 §3 is the rule and strictly
removes wrong answers, needing no calibration; §6's `phpdoc.*` id for
unrecognized vocabulary is a judgement call whose one FP source is other tools'
spellings Steins does not model, so its surface floor is measured against the
fp-gate rather than assumed, and is not `default`. Under the rule
`KNOWN_UNENFORCED` stops being a safety valve and becomes that id's allowlist,
and `DERIVED_OPERATORS` is subsumed for flooring. `unset` is **not** an
instance: it carries no hyphen and is safe because PHP reserves the word
(ADR-0087 §2.2) — a sibling reason, same shape.

**Owner ruling 2026-08-24** (ADR-0091 §4.1): a user-defined type alias may be
named `foo_bar` (PHPStan/Psalm compatible) and may **not** be named `foo-bar` —
rejected outright rather than silently truncated at the hyphen. Issue #472
implemented that: the scanner carries the whole spelling so the refusal can name
what the author wrote, and the divergence from the phpdoc-parser oracle is
divergence-registry entry 17. The space is reserved, not frozen: a plugin
registers utility types into it as a second registration kind on the existing
`steins-plugin.json` manifest (ADR-0039/0068), which is what keeps §6's
allowlist open. That makes the diagnostic **plugin-set dependent** — dropping a
plugin introduces findings on the docblocks that used its vocabulary, a baseline
that moves with configuration rather than code, which ADR-0022 has to be told
about.

#### Arrays *of* resources

The resource leaf itself has **landed** (ADR-0056 §8): 19 stub-mined producers
seed a `resource`(`|false`) arm lane, the ordinary `=== false` subtraction
narrows it, and a scalar/class parameter handed the result is a mode-independent
finding.

**The consuming direction has landed too** (ADR-0097 §2.5): 100 stub-mined
`@param resource` positions (`resource_params.toml`, the producer table's twin)
are admitted by the same gate in the parameter direction — the engine reporting
no type at the position is the tripwire — and a proven non-resource there
(`fwrite('x', …)`, `fclose(null)`, `fread([], …)`, a `new`) is
`type.argument-mismatch` in either mode; a declared `string $s` forwarded is a
type and not a proven value, and stays silent.

The **state** has landed too (ADR-0097 §2.3–§2.4): a producer's handle is a heap
resource — identity shared by aliases, `Open` at allocation, `Closed` after a
closing call returns, `Unknown` after an escape — so `@param open-resource`
refuses a closed handle, the lane survives a by-value builtin (`ftell($h)`), and
`is_resource()` narrows the state on its false branch. (`@param closed-resource`
refusing a *fresh* handle was the other half, and it is retired — see the `Open`
retraction below.) The **closed-state** cell of the consumer table has landed
with it: `fclose($h); fread($h, …)` reads the heap state through
`closed_handle_verdict`, convicts on a proven `Closed` at any row whose
`accepts_closed` is false (98 of the 100, 92 of them with a closed-handle probe
behind the bit), and stays silent on `Open` and on `Unknown` — including the
`Unknown` a top-level call that could rebind the global leaves behind.

**Arrays of resources have a carrier now** (ADR-0098): an array element under a
key the walk has **proven** at `Stratum::Verified` is a **place** that names the
same allocation the variable does, so `$arr = [$h]; fclose($arr[0]);` closes
`$h`. **Two** judgments read the place so far — the closed-state cell at a
builtin resource position (`fclose($arr[0]); fread($arr[0], 1);`) and the §2.7
folds (`gettype($pipes[0])`), which additionally take a key spelled as a
variable and refuse one spelled as anything that could run code.

The two **producers** that hand back an array of fresh handles have landed on
that carrier (ADR-0098 §4 slice 2): `stream_socket_pair()` binds `pair[0]` and
`pair[1]` to two distinct fresh `Open` stream handles, and `proc_open()` — which
now has the `out_params` row at position 2 it had none of — binds one place per
`pipe` descriptor of a **proven** spec, at that descriptor's own key, so
`$pipes[0]` is a resource from the moment it exists.

**The §2.7 folds have landed** (ADR-0097, issue #756): `gettype`,
`get_debug_type`, `get_resource_type` and `get_resource_id` answer from the
handle's state and kind instead of the declared `string`/`int`, at an assignment
whose right-hand side is the call and at a single-argument dump — a composed
spelling keeps the declared answer, because another call in the same statement
can close the handle before this one reads it.

The measurement that came with them retired **`Open` as a proof outright**:
three routes close a handle while naming nothing — `closedir()` with no
argument, `socket_import_stream()` handing out a socket that owns the stream,
`bzopen()` taking ownership of the stream it wraps — and between them they reach
every producer, while a stream filter dies with its stream, a `proc_open` pipe
with its process, and two `pfsockopen()` calls answer one handle. So an open
state reads `Unknown`, which convicts nothing, and `@param closed-resource` no
longer convicts a handle that really is closed. `Closed` is untouched: nothing
reopens a handle, so every closed-handle finding stands. What that costs,
deliberately: a fresh handle at `@param closed-resource` stops reporting, and
`is_resource()`'s true branch proves nothing judgeable.

What is left there: the resource-**ness** cell (`fwrite($arr[0], …)` on a proven
non-resource), the `@param open-resource`/`closed-resource` state check and
`is_resource()` narrowing, all three of which still read a bare variable only;
the folds in a composed expression, and a condition that compares one directly
(`if (gettype($h) === 'resource')`, which reads the declared `string` while the
two-statement spelling decides); `pg_socket`'s kind spelling, unprobed for want
of a server, and `stream_socket_client`'s, which is the union of the two stream
spellings since `STREAM_CLIENT_PERSISTENT` changes it; the **operators**
(`$h + 1` is a `TypeError` §2.1's table states and `type.invalid-operand` does
not yet read); a spec the walk cannot read whole binds nothing at all, and so do
the `socket` and `pty` descriptor words, which were probed to produce an entry
and are held back until a build with pseudo-terminal support can be probed; a
produced place is read only at a resource position, since the carrier is the
heap's and seeds no value fact; a `proc_open` whose *return* a branch proved
false still carries its `$pipes` places, because the guard names the return and
nothing ties the two; **properties** (`$this->stream` forgets a handle's state
for the same reason an element used to); an **unproven key** (`$arr[$i]` where
nothing proves `$i`, a docblock `@phpstan-assert` included — a claim is not a
proof and names no place); the closing seam, which is literal-key only and so
moves no state through `fclose($arr[$i])` even where `$i` is proven; and nesting
past one level.

#### Function-scope `unset`

The **vocabulary** (issue #395), the **top-level semantics** (issue #396) and
the **positions** (issue #397) have all landed: `unset` lowers to its own leaf
instead of a class named `unset`, is non-shadowable, round-trips through the
speller, contributes no value — `\DateTime|unset` accepts and refuses exactly
what `\DateTime` does, in every position — and a **top-level inline**
`@var T|unset $x` seeds the name as possibly-unbound, reported by
`phpdoc.maybe-undefined` (`Layer::Contract`, `Floor::Contracts`) on any read
`isset`/`empty`/`??`/`??=`/an assignment/the defaulting idiom has not
discharged. Every other position is **inert** by ruling, not by omission
(ADR-0087 §5).

What is deferred is one leg: an inline `@var T|unset $x` inside a **function,
method or closure** never emits the id, although `include`-inside-a-function is
a real idiom and §8.3's positional dam rule is the machinery it would need. The
premise does not transfer — a script scope has no proof of absence, which is
what makes the declaration the only premise there, while a function scope
*does*, so the declared and the proven claims would have to be ordered before
the id could speak. Until then a function-scope local keeps
`variable.undefined` / `variable.maybe-undefined` unchanged.

One residue of the landed slice (ADR-0087 §8): where two docblocks declare the
same name the read attributes to the later one.

#### Plugin contract

**Partial.** The manifest channel has **landed**: a `type: steins-plugin`
Composer package's `steins-plugin.json` registers effect labels (vendor-root
checked) and colors plain functions, whose labels enter the *declared* lane with
the taint kept. Deferred: everything the sidecar half was for — synthetic
declarations, pattern subscriptions, booting the real framework (the `plugin`
JSON-RPC method is still the stub returning `widen`), method colorings,
value-provenance registrations, response caching by environment fingerprint, and
the ADR-0044/0045 packs.

### Diagnostics and CLI

| Surface | ADR | Note |
| --- | --- | --- |
| Scoped policy — `[paths.sets]`, `[[policy]]` | 0023 | `disable`, `in`, `reason` and `where` (`method`, `class`, `extends`) have **landed** (#15); `enable` and message matching are deferred and are config errors today. |
| [`doctor` (full report)](#doctor) | 0054 | The minimal report, `--format json` and part of the C4 audit have **landed**; two counts are deferred. |
| [`check --fix` fix-its](#fix-its) | 0010 | Fix payloads and `check --fix` have **landed** with two families; every further fix family is deferred. |
| `lsp` | 0048, roadmap M6 | Position queries are *constrained* today (replay over retention, canonical entry states, no global-ordering dependence) but not built. The flagship capability is type-directed member completion. |
| [`mcp`](#mcp) | 0010, roadmap M7 | `steins mcp` has **landed** with four tools; an `annotate` tool, resources, prompts and a fix-applying tool are deferred. |
| `init` / config generators | 0020 | **Refused**, not deferred — zero-config is the banner. |

#### `doctor`

The **minimal** `doctor` (ADR-0054 C3 scope — index-bound posture report, runs
no emitter) has **landed**, and so has `--format json` and part of the richer
ADR-0054 C4 audit: Catalog (builtin catalog pin vs. analysis version,
hierarchy/foldable table sizes) and Registry totality (emittable/pending id
partition) sections. Deferred: the dump-site count (waits on the unlanded D3/D4
recognizer) and `contract_touches_class`'s project-wide count (needs a second,
index-only entry point the checker does not expose yet).

#### Fix-its

Autofix as a first-class diagnostic payload has **landed**: a finding may carry
a `Fix` (a title plus byte-span `FixEdit`s), `--format json` shows it as an
additive key, and `check --fix` pours a run's fixes into one atomic plan that
writes only past the ADR-0034 dual-verification post-check — a refusal is named
and nothing touches disk. Two families ship: deleting a committed
`\PHPStan\dumpType()` / `\PHPStan\dumpPhpDocType()` statement (`debug.type`,
`debug.phpdoc-type`), the remedy ADR-0053 names; and respelling a literal
printf conversion that reads the locale (`%f` as `%F`, `%g` as `%h`, `%G` as
`%H`) on the `effect.envelope-exceeded` or `effect.liskov-widened` finding it
causes (ADR-0101, #1000). Deferred: every further fix family. `debug.var-dump` carries no fix by decision, not by deferral — deleting
legal working PHP is the author's call.

#### `mcp`

The agent-driven dry-run → diff → approve → apply loop has **landed** as
`steins mcp`: an MCP server on stdio with four tools (`list_transforms`,
`plan_transform`, `apply_plan`, `check`), plan and apply deliberately separate,
and a plan handle scoped to the serving process. Deferred: an `annotate` tool,
MCP resources and prompts, and a tool that applies a finding's `fix` payload
(the payload is returned; the agent applies it). Also **landed** (#491, #534):
`check` answers from the published generation, warm ≡ cold asserted at the MCP
surface, so the resident process gets ADR-0092's warm path there.
`plan_transform` and `apply_plan` still re-analyze from scratch on every call —
deliberately, since their post-check verifies the plan against hypothetical
edited text no generation holds (the dirty-buffer lane, ADR-0092 §6,
issue #492).

### Runtime knowledge

| Surface | Note |
| --- | --- |
| [Extension-class reflection, past the first slice](#extension-class-reflection) | Resolves against the project's own PHP (#269); a class the runtime cannot reflect stays `Unknown`-silent. |
| The full effect catalog | What ships is a frequency-seeded starter set; ADR-0014's php-src stub sourcing is not built. |
| Computed folding purity | Folding permission is a hand-picked allowlist, not a derived property. |
| Locale/timezone pseudo-constants | The ADR-0008 opt-in that would let `mb_*` and locale-sensitive functions fold. A setting read is now a catalogued effect (ADR-0101, `reads-global.locale` on the printf family and, from S4, on the `ctype_*` predicates, `basename`, `strnatcmp`, `strftime` and the other locale readers of §3.9, and from S5 on the `preg_*` functions under a literal pattern that reads the locale's tables, §3.10), so what the opt-in would do is drop that label, and a fold of `sprintf('%f', …)` stays refused until it exists. The `precision` cell (`precision`, `serialize_precision`) is in the ADR's roster and has its first coloured row, a `%s` of a value shown to be a float in the printf family (`reads-global.precision`, ADR-0101 D4), with `value-dependent-read` for a value the site cannot place; the float-to-string operator sites (`(string) $float`, `.`, `echo`) wait for this opt-in, while the builtin readers (`strval`, `settype`, `implode`, `print_r`, `var_export`, `json_encode`, `serialize`, the `var_dump` family) carry the label where the value they render is a float. |

#### Extension-class reflection

The sidecar's `reflect()` **does** resolve extension classes against the
project's own PHP (#269): a class an installed extension provides carries its
methods, constants, properties and inheritance edges. What stays out: a class
the runtime cannot reflect — an unloaded extension, `--no-php`, no `php` on
`PATH` — is `Unknown`-silent exactly as before, and no absence-family finding is
ever premised on a reflected declaration (it resolves; it does not convict).

## Known imprecision

Places where Steins is quieter than it could be.

**Byte strings** (ADR-0080): a PHP string value carries its bytes, so equality,
array-key identity and offset absence are exact for a literal like `"\xC0"`.
What such a value does **not** do is fold: the sidecar wire is JSON and cannot
carry arbitrary bytes, so a non-UTF-8 argument is not sent and every
`PORTABLE` builtin over it (`strlen`, `substr`, `strrev`, `str_pad`, `md5`,
`base64_encode`, …) falls back to its declared return envelope instead of a
constant. Restoring the exact fold needs a lossless encoding on the ADR-0024
protocol and is ADR-0080 §3.1. The name lanes decline in the same direction —
a byte string never resolves as a class, function, method, effect label,
include path or preg pattern — and the phpdoc spelling lane widens rather than
inventing an escape the grammar does not have. A *source file* that is not
itself valid UTF-8 (a legacy Shift-JIS or EUC-JP file) is still decoded with
U+FFFD for each ill-formed sequence before parsing, and spans and offsets are
the decoding's (ADR-0080 §3.2). The value and name lanes no longer read that
collapse (issue #927, ADR-0080 §3.2's interim): a string literal over a replaced
byte is the bytes the file spells, so it compares and keys as a byte string and
does not fold, and a file with a class, function, method, property, constant or
variable name over a replaced byte makes no claim at all, nor is its code
descended into from other files. `check --fix` and `transform` leave such a
file's edits out with a named notice (`byte-lossy-source`) and write the rest,
and MCP apply and `annotate` refuse it, since writing the decoding back would
replace its original bytes. What stays open is the byte-source move itself: the
text is still the decoding, so the writers cannot touch these files; a name in
a docblock is not read through the map (#983); and the salsa backdating in §3.3
is closed only for what the value lane reads.

**Builtin parameter types reach only what the engine can be asked and the
native relation can spell** (issue #423, ADR-0056 §9; the whole-surface gap of
issue #391 is closed). A builtin's parameters now have a type source — the
sidecar's `ReflectionFunction::getParameters()`, Verified — and
`type.argument-mismatch` plus the possibly pair judge a builtin argument by the
same relation they judge a project one, at the call-site file's `strict_types`,
with the internal-null coercive carve-out §9.3 measures. What is left is
bounded and stated:

- **No engine, no judgment.** `--no-php`, a sidecar that cannot spawn, the
  pre-boot playground and a replay table recorded before the field all answer
  `None`. That is the sound subset (ADR-0004) and not a gap to close: ADR-0069's
  note of 2026-08-17 explains why no static row may stand in.
- **Positions the native relation does not model.** `array`, `iterable`,
  `callable`, `object` and a class-typed position all decline, so
  `array_map('f', 'notanarray')` and `str_replace([], 1, 1)` stay silent. Every
  one of those declines exactly as the same spelling written on a *project*
  parameter does — the cap is `NativeType`'s member set, in one place, for both.
  `resource` is the one exception, because the engine cannot spell it: an
  untyped position the pinned stub declares `@param resource` is judged from
  the consumer table (ADR-0097 §2.5), so `fwrite('x', …)` reports and
  `fwrite($notAResource, …)` reports when `$notAResource` is a proven value.
- **Named arguments to a builtin** (v1): name→position binding for an internal
  target is its own slice.
- **`mixed`, untyped, by-reference and variadic positions**, each for a reason
  §9.4 gives; these are silence by construction rather than unfinished work.

The argument *carrier* is a separate cap in the same place, and it has shrunk to
one shape: the possibly-grade pair reads `$v`, `f(g($x))`, `f($o->m())` and
`f($a['k'])` (issue #418) but not `f($o->prop)`, which has no condition-operand
variant of its own to narrow through and so cannot be shipped guarded.

The **return** seam's half of the same pair (issue #537) is capped narrower
still: it reads `return $v;` and nothing else, so `return g();`,
`return $o->m();` and `return $a['k'];` are silent there even though the
argument seam reads all three. Its object arms carry their own cap — a class
arm is judged only where the class can have no subclass (`final`, or an enum),
because the acceptance oracle decides an *exact* class and an extensible one
may have a subclass the return type accepts.

**Generic type-argument carry drops conservatively past a variable binding**
(issue #295, ADR-0032 stage 1). `$box = new MutableBox(1); f($box);` now
judges the full `MutableBox<int>`, not just the class half — the direct-`new`
argument position (already landed) and the variable-binding carry (v0.1.5)
together cover assignment. The arguments are dropped again wherever they
could have gone stale: any method call on the object drops them, and so does
passing the object to any function whose signature so much as mentions the
parameter, whether or not that function's body actually observes or mutates
the type argument. Only a function that never mentions the parameter in its
own text keeps them, which is provable from the function's text alone. This
costs true positives only — a live argument dropped early is a widen, never a
wrong answer.

**The value IR carries what it can spell, and a call it cannot spell is
silence** (ADR-0027; ADR-0075 §3 as amended by issue #386). A method or static
call in value position is an `ArgValue::MethodCall` and resolves as its
assignment form does — `takesString($b->unwrap())`, `dumpType($b->get())`,
`Foo::m(1)`, `(new C(1))->m()`. What still lowers to `ArgValue::Other` there,
each because the carrier has no way to say it: a **dynamic** receiver or method
name (`$o->$m()`, `$obj[0]->m()`, `$var::m()`), a receiver deeper than one
property hop (`$a->b->c->m()` — depth 1 is a `Receiver::Prop`, which is
carried and then declines as a dispatch target by ADR-0052 §7), a **general
spread** in the argument list (`$o->m(...$args)`, `$o->m(...f())`, and the same
for a plain function call — a spread of an array *literal* flattens into the
list instead and is carried, issue #616), a `static::` static class (late static binding), and a
`clone`/property/offset expression in receiver position. A **nullsafe** call is
carried but never rebound, in any position (§3.1) — the receiver may be `null`
and the summary does not say so. None of these costs a false positive: an
un-carried call is a value nobody claims to know.

**A member call on a call's result is judged, and its value stays unknown** (ADR-0109 §5, issue
#945). `makeUser(1)->m()` draws what `$v = makeUser(1); $v->m();` draws: existence, visibility,
the receiver, the arguments. What does not follow from it yet:

- The call's own value: `$x = f()->m()` binds nothing to `$x`, `g(f()->m())` and `return
  f()->m()` check nothing against a type. Written as statements, each does.
- Its effects, purity and throws: the callee is still opaque to those lanes.
- `f()?->m()` where `m` is undefined, silent for `$v?->m()` too. Past a `?->` a value is not
  known (ADR-0075 §3.1), so `$o?->a()->missing()` is silent.
- A call another use in the body reads, `if (f()) { f()->m(); }` or `if (f()->has('m')) {
  f()->m(); }`: nothing holds what a test on a call proves, so `f()->m()` is not judged there
  (ADR-0109 §5).
- A receiver of another form: `$this->repo->find()`, `$a[0]->m()`, `($x ?? f())->m()`, and a
  pipe's result, `($x |> f(...))->m()`.

**A callable value is known only where one frame makes and calls it** (issues #1178, #633; ADR-0033,
amendment of 2026-12-26). Silent:

- One passed as an argument, returned, or read from a property or an element: `$o->cb` called,
  `$fs[0]()`.
- One whose receiver is no variable: `(new C)->m(...)`, `$o->p->m(...)`, `[mk(), 'm']`; and one whose
  method is computed, `$o->$m(...)`.
- `'self::m'`, `['parent', 'm']` and `[$o, 'parent::m']`, which PHP 8.6 refuses at the call, and
  `[C::class, 'm']()` of an instance `m`, which throws: neither is reported.
- `$o->m(...)` or `C::m(...)` of a method the scope may not see, which throws where it is
  written; an undefined `m` is reported there.
- An absent or hidden method, too few arguments or an unknown named argument, where the call of an
  array, a string or `$f` stands inside a larger expression: `strlen([$r, 'nope']())` and
  `strlen('C::m'(b: 1))`, though `strlen($r->nope())` and `strlen(C::m(b: 1))` are reported.
- A class nothing declares, named in a string: `'Nope::m'()` is no `class.undefined`, as
  `Nope::m()` is.
- A callee put together where it is called, `('C::' . 'm')()`: nothing of the call is judged.
- A partial application of a method, `$o->m(?)`.
- The effects, purity and throws of the call: the callee stays opaque to those lanes.
- `call_user_func([$o, 'm'])`: the callback table's judgments are as they were (#633).

**A pipe is judged as the call it is, and ends no path** (issue #1178). Its arguments, arity,
existence, effects and throws are the written call's, and `$y = $x |> f(...)` binds what `f`
returns. Nothing else about the program changes: `$x |> exit(...)`, `die(...)` or a callee
declared `never` does not end the path, so a `return-missing` or `maybe-undefined` finding
after one stays; a pipe statement keeps nothing held before it; and the pipe's value is not
typed as a `return` value's summary, a property written from it, or a condition that narrows.
PHP evaluates the left operand before the right one, and a member call reads its receiver
first, so where the left operand may rebind what the right one reads (`($o = new B) |>
$o->m(...)`, or a call in the left operand beside a property receiver) the callee is left
unnamed. A pipe into an invokable object, a partial application with placeholders or any
other value nothing names keeps an unknown result.

Two findings inside a pipe's own span can name what PHP raises on no input, and both are
accepted. A right operand that is itself a call reports what its arguments would raise written
`f2(...)("a")`, even where the guard around one of them never holds (`"a" |> f2($o instanceof
Repo ? $o->find("a") : 0)(...)` with `$o = new Other`). And since a pipe ends no path, a
pipe after `if ($m) { 'x' |> exit(...); } else { 'y' |> exit(...); }` is judged though it
never runs, as a written call there is.

**`class-string<T>` carries no bound** (issue #236 landed the bare form; the
parameterized one is issue #10). `class-string`, `interface-string`,
`trait-string` and `enum-string` are judged as a value refinement — they refute
`''`, `'0'` and `'123'`, and satisfy `string`/`non-empty-string`/
`non-falsy-string` — but a written `class-string<Foo>` drops to plain
`class-string`. That widens rather than misstates (every `class-string<Foo>` is
a `class-string`), so a bound the annotation states costs a true positive, never
a false one. Whether a concrete identifier names a real class is never asserted
in either form: that needs the class table, and the refinement is decidable in
the refuting direction only.

**Control flow** ([narrowing.md](narrowing.md)):

- Loop bodies are walked, and a loop's **exit env is discarded** (ADR-0027,
  the 2026-09 amendments; issues #649–#653). `while`, `for`, `foreach` and
  `do`/`while` lower to structured variants whose body is entered from an
  iteration-count-agnostic env — every name the loop can rebind forgotten,
  every name it cannot kept, the mutable state of every kept object swept —
  under the header's true-side narrowing (withheld for `do`/`while`, whose
  first iteration runs untested). `foreach` binds `$k`/`$v` from the
  subject's element type, witnessed or declared. What the body computes
  never reaches the code after it: bodies contribute findings, not facts,
  and there is no fixpoint. The fall-through knows only what the sets leave
  standing, plus — for a loop no `break`/`goto` can leave — the negated
  header. A `for`'s `init`-only names are forgotten at the fall-through like
  any other write; a by-reference `foreach` binds nothing (issue #677);
  destructuring and property/offset targets stay writes alone.
- `try`/`catch`/`finally` is walked (ADR-0027's 2026-10-11 amendment, issue
  #943): the block like the code around it, a `catch` from what holds where an
  exception can arrive, a `finally` the same way, and the code after the
  statement from the join of the exits that complete normally. A `try` that
  holds a `goto` or a label keeps the old opaque join, and a finding inside the
  block is reported even where a `catch` would handle the error it predicts.
- Reachability is decided **structurally only** (ADR-0078 §5, issue #199). Every
  statement carries a `BodyEnd` — `Terminates` / `FallsThrough` / `Unknown` —
  computed from the CST, and `body_end` folds a statement list to the same
  verdict. What it does not do is feed *value* flow: a construct that early-
  returns on every branch is now provably terminal, but a fact about a variable
  the dead tail never reads is still carried as if that tail ran. The judgment's
  own silences are a `try` holding a `goto` or a label, `goto`/labels
  otherwise (a `goto` ends the code after it up to the next label, and no
  further), a `switch` whose case body runs into the next case, and a
  provably-infinite loop containing a `break` whose target is unresolved.
  `try`/`catch`/`finally` itself is judged (#943), and so are multi-level
  `break`/`continue` and a last `switch` case without `break` (#904, #944).
  A second, orthogonal question — `body_has_terminator`, does the body exit the
  function anywhere — splits a falling-through body into the unconditional and
  the conditional class. The `type.return-missing` pair is the only consumer
  today; the level-4 dead-code family is the deferred one, and reads `Unknown`
  the opposite way round.
- Static properties are not a fact lane; property chains (`$a->b->c`) are a
  `Barrier` (ADR-0052 N5, same owner deferral).
- `??` refines an *array offset* in guard position (ADR-0062 S5); over any other
  operand it yields a value fact only.
- Array shapes carry key presence, optionality and list-ness, and the
  `isset`/`array_key_exists`/`empty`/`??` family narrows them (ADR-0062). A
  write at a key Steins cannot name (`$a[$i] = v`) **weakens** the shape
  rather than forgetting it (Amendment J): every same-class key's slot is
  joined with the value, the tail unsealed, list-ness re-derived, the order
  witness dropped — so what survives is a coarser shape, never a precise one.
  The value side of `in_array`/`array_search` declines to project through a
  shape at all (its answer is a multi-base union the value domain cannot
  spell).
- `array_slice` projects through a shape (ADR-0062 Amendment B), but only as far
  as the element union, the key class and list-ness carry: it claims no size
  bound, and it never projects *positionally* from a declared shape — a key set
  has no runtime order (§2). An order-witnessed array is where the exact slice
  comes from, and only there.
- An array literal with an unproven element seeds a `Fact::Shape` rather than
  dropping the fact (ADR-0062 Amendment C), so its keys, entry count and sealing
  survive what its values do not. The *order-dependent projections* consume the
  order witness now (issue #328): `array_keys` of a literal-seeded shape is the
  sequence (`list{'a', 'b'}`), and `array_values`/`array_reverse`/`array_slice`
  execute over it — while a *declared* shape still takes the key-set widening,
  which is the answer a key set with no runtime order deserves.
- The array transfers bind a **property-fetch subject** now (issue #610):
  `count($o->p)`, `array_is_list($o->p)` and the projections read the
  allocation-keyed heap the assignment form reads, so the two spellings cannot
  disagree. A property read with **no in-trace fact** answers its
  **declaration** since issue #620 (ADR-0049 A20–A21): the native hint at its
  native stratum, the `@var` at `Asserted`, through the same receiver carrier
  the declaration-only dispatch path reads, and always underneath an in-trace
  write. What still answers nothing, each by ruling: a **static** property
  (ADR-0052 N5), a **hooked** one (PHP 8.4 `get`/`set`), an unrepresentable
  hint with no `@var` (`array`, `iterable`, `mixed`, `object`, DNF), a
  declaration found only on a **builtin** ancestor (issue #715), and a
  receiver whose contract lane holds two or more class arms. The heap itself
  still holds no declaration-derived property fact, and `$y = $c->x` still
  binds `$y` nothing — assignment propagation from a declaration is
  deliberately out, wanting its own measurement.

**`settype`'s cast grid states only cells a probe measured** (issue #595). The
statement-position write is real, and the cells it declines are the honest
remainder rather than unfinished work in most cases: `'object'` writes a
`stdClass`, which the value domain has no member for; an array cast to
`'string'` is the `E_WARNING` cell PHP fills with the literal `'Array'`; and a
float's decimal spelling is `precision`-ini dependent, so the value answer is
declined and even the abstract one is only `uppercase-string&non-empty-string`
— never `numeric-string`, since `is_numeric('NAN')` is `false`. Two cells are
genuinely deferred: a **non-numeric string's** integer value (`(int)'12abc'` is
`12`, a leading-numeric-prefix rule this slice does not author, so the answer
widens to `int`), and an **out-of-range float value's** truncation
(`(int)1.0E+30` is the hardware's `5076964154930102272`, not the saturation the
numeric-string path takes). Every declined cell leaves the by-ref invalidation
standing, so the name is forgotten exactly as it was before the row existed.
The vocabulary the row introduced (`WrittenWhen::CallReturns` plus the
statement-position seed) is what the by-ref array writers needed: eighteen of
them carry a measured witness since issue #635 (ADR-0077's 2026-09-02
amendment — the sorts, `reset`/`end`, `array_shift`/`array_pop`,
`array_push`/`array_unshift`), and where a rule cannot state a precise
out-state it floors to `list<T>`, `non-empty-array` or `array` rather than
declining. `array_splice` is not among them and still invalidates.

**`filter_var`'s `T|false` half is still declined by the rung** (issue #597).
The transfer answers the combinations it was written for — every
`FILTER_NULL_ON_FAILURE` outcome (`T|null`), `FILTER_VALIDATE_BOOL`'s plain
`bool`, and the success-proven inputs whose failure arm vanishes — and
declines the rest rather than widening it. When the rung was written,
`int|false` had no spelling short of `int|bool`, which claims `true` is
possible when it is not; issue #600 (ADR-0093 §2) has since given a `bool`
arm its literal member set, so the spelling exists now, and what remains is
re-measuring the rung over it — the rung still answers `None` for those
cells, by the rule it was calibrated under. The smaller declines are the
rule's own: a flags argument whose value is not proven (a declared
`int $flags` parameter has no bits to decompose — a constant, a `|` chain of
constants and a `?:` over them are read, issues #598 and #615), an options
array carrying any key but `'flags'` (`'options' => ['default' => …]`
replaces the failure value outright, and `min_range` / `max_range` narrow a
success arm the rung does not read), the string-rewriting flags, and
`FILTER_THROW_ON_FAILURE` — a PHP 8.5 constant that deletes the failure arm
and so would answer *more* than anything here, but needs a PHP-minor gate the
rung does not carry. Two cells are declines **against**
upstream PHPStan's own fixtures, because the engine refutes them: a `float`
input under `FILTER_VALIDATE_FLOAT` is not proven (`NAN`/`INF`/`-INF` answer
`false`, and `-0.0` returns `+0.0`), and `FILTER_VALIDATE_DOMAIN`'s success
value is a plain `string`, not `non-empty-string` (`filter_var('',
FILTER_VALIDATE_DOMAIN)` is `''`). `FILTER_VALIDATE_REGEXP` is unreachable by
construction: its `'regexp'` option lives in the array shape that declines, so
every call the rung could answer raises a `ValueError` instead of returning.
`filter_var_array` and `filter_input*` answer arrays and have no rule at all.

**`sscanf`'s `%u` and the whole of `fscanf`** (issue #617). The format-shaped
return rule answers every specifier the four-layer domain can spell and declines
the rest, both declines being a union of two non-`bool` bases, which no `Fact`
spells (ADR-0093 grew `bool`'s member set and nothing else). `%u`
reinterprets a negative value as unsigned and re-renders it, so
`sscanf('-8', '%u')` is the *string* `'18446744073709551608'` and the slot is
genuinely `int|string|null` — a two-base union no shape slot states — and one
unreadable specifier declines the whole call rather than emit a `mixed` slot.
`fscanf` shares the format table exactly and cannot use it: it reflects
`array|int|false|null`, and a `Fact::Shape` carries a `nullable` side-flag and no
`false` one, so the answer would be unsound rather than coarse. Two further rows
are declines **against** upstream PHPStan's fixtures, because the engine refutes
them: a width on `%s` is an *upper* bound, so `sscanf('0', '%2s')` is `['0']` and
the `non-falsy-string` credited to `%2s`/`%3s` is being read off those rows'
literal subjects; and `%c` is not a one-byte non-empty string, since
`sscanf(' ', '%c')` is `['']`. Independently, the `list($a, $b) = sscanf(…)`
rows stay unknown — the answer is available at the call now, and reading it
through a destructuring pattern is the separate list-destructure slice.

**Constants** (ADR-0094): an engine constant answers the union of what it can
be on any host, from a generated table, and `[runtime] os` pins the platform
family; a same-file `const NAME = <literal>;` or `define('NAME', <literal>)`
binds its value. What declines: a **cross-file** project constant (its value
is an input to every file that reads it, which meets ADR-0092's package
artifacts and name delta — a separate slice), a non-literal initializer, and
a conditional or guarded `define`. The table's `until` column is recorded and
never read: no absence claim is ever premised on it.

**Objects** ([object-model.md](object-model.md)):

- `__get`/`__set` are not modeled; `__call` is an absence-proof obstacle.
- Traits compose into the classes that use them (ADR-0105, issue #940): the
  class's own member first, then its traits', then its parent's. A composition
  PHP rejects or reshapes — two traits giving one concrete method, an
  `insteadof` or `as` adaptation, a missing, duplicate or conditional trait,
  a `use` cycle — is still an obstacle, and a trait's method body is walked
  with its receiver open, so nothing about `$this`, `self` or visibility is
  judged there.
- `class.trait-property-conflict` (ADR-0078, issue #545) is silent on a pair the
  declarations do not decide: two class names of which one is declared nowhere
  Steins reads, a type with `self` or `parent` against another class member, and
  a default that is not a literal (`1 + 1`, `self::X`, `E::A`) against another
  default. It does not compare a trait's property with an inherited one, nor a
  hooked declaration with itself when it is reached through two traits.
- A computed member or variable name (`$o->{$n}()`, `$o->{$n}`, `$$n`; ADR-0078, issue
  #1190) is judged off a proven value or a native declared type alone. It is silent for a
  name in a conditional arm (`$c ? $o->{$n}() : 1`), one that comes straight from a call
  or a property, one written as an assignment or an operator (`{$n = e}`,
  `{$n + 1}`), a hint with `array` beside a class, and a local read by `$$n`, whose
  scope binds no value. The computed names of a class constant and a static property are
  not judged at all.
- A property that a hook of an ancestor's declaration may govern takes no write check
  (`type.property-mismatch`) and holds no written value. That is more than PHP asks: a
  hook on a `private` property of the ancestor does not touch the child's own one, and a
  `get`-only hook leaves the write type-checked, so a mistake there is missed.
- `property.uninitialized` (ADR-0078, issue #1290) follows one variable from its `new`
  through reads and assignments of its declared properties, and nothing else. It is silent
  once the object is used in any other way, for a parameter that was reassigned, for a
  constructor that holds anything but assignments, `if`, `return` and calls of pure
  builtins (no method, project function, `new` or loop), and in a function that returns by
  reference. A static property, and `$this->p` read before the
  constructor writes it, are not judged at all.
- `@method`/`@property`/`@mixin` are absence-proof obstacles too, not member
  sources: `$obj->scopeActive()` still resolves to nothing.
- A `Member` fact on a `final` class is not treated as exactness in v1.
- `Closure::bind`/`bindTo` rebinding drops the binding.

**Propagation**:

- Binding descent is capped at 8 frames (`MAX_BINDING_DEPTH`), plus on-stack
  recursion detection. Past the cap: silence.

**Docblock tags read as obstacles only** (ADR-0049 A14): `@method`,
`@property`, `@property-read`, `@property-write`, `@mixin`. Steins recognizes
each tag's presence and its subject — the method name, the property name, the
`@mixin` target — and records one `(class-like, kind, subject)` obstacle per tag
site. A class-like carrying any of them anywhere in its resolved reach (parents,
interfaces, `@mixin` targets transitively) is not enumerable, so the absence
family is silent on it, exactly as for `__call`. Reading them as **member
sources** — resolving `$model->scopeActive()` or `$model->created_at` to a type
— remains deferred, as does the subject-granular discharge channel that would
re-enable the absence proof for a class-like's *undeclared* remainder
(ADR-0039's to design). Their types are read for one thing: a class-like named
there that does not exist is `phpdoc.undefined-class` (contract layer, issue #542).
A tag wrapped across lines is not read for it, a name in all capitals is taken for
a global constant and not judged (`@property PDF $p`, though `@mixin PDF` is), and
no type of these tags is checked against anything else. A class of a PECL extension
the analysing PHP lacks is reported, as `class.undefined` reports it. The
`@phpstan-type` / `@phpstan-import-type` pair left this set with issue #471 (it
declares no member) and stopped being unread with issue #472, below.

**Type aliases: the positions that stay dark** (issue #472). A
`@phpstan-type` / `@psalm-type` declaration on a **class-like** is in force over
that class-like's own member docblocks, and `@phpstan-import-type Name from
Other` resolves through `Other`'s table — the whole of #472's scope. Since
issue #1192 the same declarations above a **function or a method** are in force
over that declaration's own `@param`/`@return`/assert tags, as PHPStan 2.4
reads them (a method's alias shadows its class-like's of the same name), and a
**generic** alias (`@phpstan-type Pair<A, B = A> …`, phpdoc-parser 2.6) is
substituted at each use, one level, with an argument binding only under a
bound it provably meets. Where upstream's resolution order gives a reading
Steins does not reproduce, the name floors instead: a generic alias's parameter
named like an alias in force, and a bounded `@template` beside an alias of its
name (upstream reads both as the alias). A use that would splice more than a
fixed node budget into one type floors whole, so a nest of generic uses cannot
grow by its fan-out per level. Six positions stay dark, each a bounded gap
rather than an oversight:

- **A closure's adopted docblock** reads no alias at all. Upstream reads no
  alias tag above a closure either, but it does put the enclosing function's
  or method's aliases in force inside one; Steins does not, for the same reason
  the class-level `@template` shadow already stops there (issue #128's known
  limitation). A property hook's docblock is in the same position: Steins
  builds no envelopes for one.
- **A property's `@var`**, which is a different lane: `parse_envelopes` reads
  `@param`/`@return`/assert tags, and the property lane resolves its own
  `@var` against the class shadow alone.
- **A second level of alias-names-alias, and any cycle**: one substitution at
  the use site plus one inside the body, then the floor — the "one level, no
  walk" bound ADR-0032's amendment set for `template-type`. An import of an
  import floors for the same reason.
- **The assertion lane.** `Envelopes::resolve_aliases` rewrites the parsed
  assert specs along with `@param`/`@return`, but the two consumers that read
  them (`asserts.rs`) call `Cx::envelopes_of` directly and run neither
  class-level stage — not the `@template` shadow either — so a class-like's
  alias in `@phpstan-assert Row $x` is not resolved. Silence, and the same
  silence the shadow's absence already produces there. An alias the function's
  or the method's own docblock declares does resolve there, since
  `Cx::envelopes_of` applies that table itself.
- **A plain alias used as a generic base** (`@param Row<int>` where `Row`
  declares no parameters). Upstream answers `null` there and reads the name as
  a generic class, and so does Steins; an imported alias spelled with
  arguments floors instead, since only the owner knows whether it is generic.
- **A docblock statement's `@var`** inside a function or a method: the
  function-level table is applied where envelopes are built, not to the
  statement docblocks of the body, as the class-level table never was either.

In every dark position the name lowers as it did before #472 — as a class, if
it names one, and otherwise through the unknown-name path. Inside the alias
machinery the floor is `Opaque`, never `ContractTy::Class`.

A body **is** reassembled across the physical lines it wraps: an alias tail has
no trailing anchor, so a wrap at `|`, `&` or inside an unclosed bracket leaves a
first line that is often a valid type on its own, and binding that prefix would
be a narrower contract than the author wrote — a manufactured `No`, which is the
one outcome #472 exists to prevent. What ends the body is what upstream also
leaves out of the type: a blank gutter line, a new `@tag`, the `*/` closer, and
prose. A tail ending in a dangling `|` or `&` floors rather than being completed
across the wrap, which is where upstream declares the tag invalid.

A **hyphenated** alias name is refused whole rather than truncated at the hyphen
(ADR-0091 §4.1; divergence-registry entry 17), and the refusal is **reported** —
`phpdoc.unknown-vocabulary` fires on the declaration line, not only where the
name is later used.

A declaration whose body — or whose generic parameter list — the parser
**rejects** is reported as `phpdoc.unparsable` (issue #1192), with the `@param`
calibration: a remainder after a parsed prefix (`@phpstan-type Row int the
row`), an empty body and an unbalanced one floor in silence, though upstream
reports the first (`typeAlias.invalidType`). What is **not** reported is a use
that resolves to no alias: a name no alias, template or class answers, an
import of a name the owner does not declare, and a generic alias applied with
the wrong number of arguments or outside a bound all floor to `Opaque` in
silence. Upstream reports each (`class.notFound`, `typeAlias.notFound`, an
unresolvable-type error). Steins reports the first alone and only where a
class-like's `@mixin`, `@property` or `@method` type names it
(`phpdoc.undefined-class`, ADR-0078's 2026-12-26 amendment); `@param`, `@return`,
`@var`, `@throws` and `@template` bounds are not read for it yet.

A name the vocabulary already owns binds nothing: `@phpstan-type integer …`
leaves `@param integer` reading `int`. The predicate is
`steins_contract::is_type_vocabulary` (does this identifier reach the lowering
tables' class catch-all), **not** `is_shadowable_pseudo_type` — a class may
shadow `integer`, an alias declaration may not rebind it, and taking the
shadowing answer for the declaration question made every non-reserved
pseudo-type aliasable and then convicted values the declaration accepts.

**Case folders below PHP 8.2** (ADR-0101 §3.18, D-S6f). On PHP 8.1 under a
German `LC_CTYPE`, `strtolower`, `strtoupper`, `ucfirst`, `ucwords`, `stripos`
and `stristr` read the locale; PHP 8.2 made them locale-insensitive. The catalog
colours them for the pinned PHP (8.6), where they read nothing, and has no
version axis to colour them per floor. A project whose PHP floor is below 8.2
therefore gets no locale label at these calls, and its effect set under-reports
on 8.1. Closing it needs a floor-keyed row, which ADR-0021 does not provide.

## Engine and performance

**Cross-run persistence and the warm path have landed** (ADR-0092, the
issue-#493 series). A run seals its sources, builds per-Composer-package
artifacts — symbol shards, declared contracts, per-file trace IR,
per-declaration own-rows and per-file walk blocks — and publishes them
atomically; the next run reuses every package and every file whose content
fingerprint is unmoved, decodes a lowered tree only where a walk reaches
it, walks only the files an edit could reach, and answers everything else
from persisted diagnostics. Fold results persist as one generation-level
table keyed by engine identity (§4, over ADR-0066's replay seam).
`project_index` shards **per package** rather than per symbol — ADR-0092
§3 replaced ADR-0009's interning plan — with every global table recomputed
per generation from the shards, because PHP's autoloading is not a module
system and a symbol added in one package can move a name's answer in
another.

What is not done, and what it costs:

- **The last scale criterion is unmet.** On the ten pinned corpus packages
  (6,670 files) a cold run is 7.70s and a rebuild that walks nothing is
  1.41s, which straight-lines to roughly 6s at the ~30k-file scale
  ROADMAP M5 names, over its ≤2s target. Everything an edit reaches is
  proportional to the edit; what is left — capture, and the merge and
  fixpoint work that survives — scales with the universe.
- **The store is bounded at one generation, and that is the whole
  bound** (#529 landed). A publish sweeps what it superseded and an open
  collects what a crash left unreachable, with flock-based liveness so a
  sweep never takes a live build (#533). What does not exist is any
  finer policy — no size cap, no age, no keeping a second generation for
  a quick rollback; `doctor` reports the store's size and nothing acts
  on it.
- **The per-file walk is parallel; the rest of a run is not.** Parallelism
  was re-scoped by measurement (#490) from the generation build to
  `check_units`' per-file loop and landed there (#532), one folder per
  worker with per-file diagnostic sinks merged at the end. Capture, the
  package merges and the fixpoints still run on one thread, and they are
  the phases the unmet scale criterion above is about.
- **The affected set is sound-conservative, and two of its legs are
  coarse.** A file is walked when it changed, when its footprint meets a
  name whose resolution could have moved, when it reaches a changed file
  within the descent depth, or when a whole-universe verdict moved. The
  call-graph leg over-approximates where a walk's answer is not available,
  so a core-file edit still walks more than an edit to a leaf (14 files of
  341 on nikic/PHP-Parser, against 2 for a leaf); tightening further is
  gated on measurement, not appetite.
- **Artifacts cost about 4.3x the source they describe** after the binary
  codec (#504 took them from 13.7x). The residue is the lowering genuinely
  being larger than its text — spans, resolved names, per-node vectors —
  rather than encoding overhead, so the next lever is per-package string
  dedup, not another codec.
- **The perf harness exists** (`cargo xtask perf`, with `--warm`,
  `--edits` and `--paranoid`) and carries the warm ≡ cold oracle. Its
  `--paranoid` mode walks every file and grades each would-be skip against
  the fresh walk — the instrument that earns every tightening of the
  affected set. Its limit is worth stating: it proves the answer, not the
  reasoning, so a missed dependency whose findings happen to agree passes.
- **Whole-corpus numbers taken before 2026-08-26 are suspect.** Until
  #524, the file walk followed symlinks out of the analyzed tree and the
  CLI and the harness disagreed about how far — the harness saw 220,110
  files where there were 6,670 — which invalidated one measurement badly
  enough to need a public retraction (#523). One collector now serves
  both, a directory link is followed only into the named roots, and
  `doctor` names what it skipped.

## Deliberate refusals

Not gaps. Recorded here so a reader does not file them as such: numeric
strictness levels, worst-case `maybe`-reporting, message-regex suppression,
benevolent-union semantics, a call-site template *solver*, a
`TypeCombinator`/`TypeUtils` layer, lint and format rules, Rector integration,
tool-specific docblock tags beyond `@phpstan-*`/`@psalm-*`, `init`, and a
PHP-version emulation matrix. Each is anchored in an ADR; see
[overview.md](overview.md) and `docs/ROADMAP.md`'s "Won't build".

The template refusal is worth stating precisely, because part of what a solver
buys is now delivered by other means. What Steins **does not** do: generate
constraints from every occurrence of a template variable, unify them, or
propagate a solution back through the signature — no unification, no fixpoint,
no reverse flow into an argument. What it **does** do (ADR-0032's 2026-08-15
amendments, issues #362/#363): a single positional *read* of the generics carry
a receiver or an argument already holds, one level, top-level positions only,
all-or-nothing across *every* occurrence of a name (an occurrence the read
cannot perform contests it, rather than being skipped) — and always underneath
the body summary, which wins wherever it speaks. That is tier 1's "T is whatever
flowed in" made legible at the call site, not a second inference engine beside
it.
