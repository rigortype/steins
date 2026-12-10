# Effect labels are spelled as PHPStan 2.4 spells them

> Pointer 2026-12-10, ADR-0108 (#1276): §4's by-reference bullet and §6's "until #1261" are
> answered at the call edge. Demotion 1 (`sort($o->items)` on a never-written object parameter)
> is `writes-args` again; demotions 2-4 are restored by ADR-0108 §10 inside a binding's
> region; the fifth (`preg_match($p, $s, $o[])` on an `ArrayAccess` parameter) is a may-write
> and stays the gap. An own variable passed to a project callee's by-reference parameter is no
> longer a finding.

**Status: the core (§1) is accepted, owner-ratified 2026-12-10; the decisions of §4 are
PENDING ratification.** Run #1254 (v0.2.0). Slice S1a (#1256) lands the respelling, the
retired-spelling table, the configuration error and this ADR; slice S2 (#1258) lands the header
family and `sleep`; slice S3 (#1259) places a by-reference write by its target; slice S4 (#1260)
splits the encoding cell so `mb_*` readers carry upstream's `reads-global.mbstring`. Amends ADR-0006, ADR-0082,
ADR-0083 and ADR-0101, and points at the ADRs listed in §8 (their bodies stay as history).

## 1. The ratified core

Owner rulings, 2026-12-10, verbatim:

1. **Whole vocabulary.** `#[\Steins\Effect]`/`#[\Steins\Pure]` declarations, the annotate/check
   `effects:` output, the `tolerated` config (ADR-0084), interop tags `@phpstan-impure <labels>`
   (ADR-0082), catalog rows and diagnostic messages all use PHPStan's names.
   ADR-0006/0082/0083/0101 (and any others) get amendments.
2. **Finer labels stay as children.** Labels finer than PHPStan's stay as children under
   PHPStan-named parents (`io.files.read`, `reads-global.locale`). Roots upstream lacks (`eval`,
   `ffi`, `failure.*`) stay as explicitly documented Steins extensions.
3. **Old labels are errors.** An old label written in a declaration or in config is an error
   (`effect.unknown-label`) that names the replacement, through ADR-0083's retired-spelling
   mechanism. No aliases, no deprecation period.

Owner answers to the design's open questions, 2026-12-10, verbatim in substance:

- **Interop tags keep the 2026-08-12 reading.** A tag carrying a retired spelling
  (`@phpstan-impure io.fs.read`, as v0.1.x's transform wrote) reads as unspecified, never
  `effect.unknown-label`; `effect.interop-unknown-label` at `contracts` names the replacement,
  and the changelog states the upgrade consequence.
- **`mutate` is placed by target (option A, slice S3).** No rename of `mutate` to `writes-args`.
- **S4 is in the run.** The encoding cell splits so `mb_*` readers carry upstream's
  `reads-global.mbstring`.

## 2. Context

phpstan-src#7120 fixed a vocabulary for `SideEffects` (upstream pin `phpstan/2.4.x`,
`689b2e3a5c`; `src/Reflection/SideEffects.php`). Steins had grown its own taxonomy
(ADR-0008, ADR-0018, ADR-0083, ADR-0101) for the same concept. Two tools spelling one effect
two ways, or one spelling naming two effects, is the cost: a `#[\Steins\Effect('io')]` that
admits what PHPStan's `io` does not, or an interop tag one tool reads and the other does not.
Steins is a preview, and ADR-0083 already moved the shared vocabulary once on the same
reasoning; this is the moment to finish it.

## 3. The table

A Steins label is upstream's name, a child of one, or a documented extension root
(`eval`, `ffi`, `failure`). "Slice" names where a row lands; S1a rows are in force with this ADR.

| Old | New | Class | Slice | What the retired spelling says |
|---|---|---|---|---|
| `eval`, `ffi`, `failure`, `failure.{environment,input,resource}` | unchanged | Steins extension roots | - | - |
| `exit`, `io`, `io.db`, `io.input`, `io.output`, `io.output.{buffer,stdout,stderr}`, `io.process` | unchanged | upstream's name, or a Steins child of it | - | - |
| `global` (an ancestor, never an entry) | none | no single parent exists | S1a | `reads-global and writes-global (there is no single label for both)` |
| `global.read` | `reads-global` | rename | S1a | `reads-global` |
| `global.read.setting` | none; `ini_get_all`'s row becomes `reads-global` | parent collapsed | S1a | `reads-global, or the cells you mean: reads-global.locale, .precision, .timezone, .encoding, .mbstring, .env, .ini` |
| `global.read.setting.{locale,precision,timezone,env,encoding,ini}` | `reads-global.{...}` | rename, one level flatter | S1a | `reads-global.<cell>` |
| `global.write` | `writes-global` | rename | S1a | `writes-global` |
| `global.write.setting` | none (no row carries it) | parent collapsed | S1a | `writes-global, or the cells you mean: writes-global.locale, ...` |
| `global.write.setting.{6 cells}` | `writes-global.{...}` | rename | S1a | `writes-global.<cell>` |
| `io.fs`, `io.fs.read`, `io.fs.write` | `io.files`, `io.files.read`, `io.files.write` | rename; the children are Steins' | S1a | the new spelling |
| `io.net`, `io.net.http` | `io.network`, `io.network.http` | rename; `.http` is Steins' | S1a | the new spelling |
| `io.ipc` | `io.process.ipc` | re-parent | S1a | `io.process.ipc` |
| `io.signal` | `io.process.signal` | re-parent | S1a | `io.process.signal` |
| `nondet`, `nondet.random`, `nondet.time` | `nondeterministic`, `.random`, `.time` | rename | S1a | the new spelling |
| `io.output.header` | `writes-global.headers` | crosses roots | S2 (in force) | `writes-global.headers` |
| `sleep`, `usleep` (rows under `io`) | the root `sleep` | new root | S2 (in force) | - |
| `mutate` | by target: `writes-this`, `writes-args`, `writes-global`, or no label and a gap | semantic | S3 (in force) | `writes-this for the object's own state, writes-args for a by-reference argument, writes-global for static or global state` |
| `mutate.local` | no label | semantic | S3 (in force) | `nothing: a write into the function's own local is no longer an effect` |
| encoding cell | `reads-global.mbstring` for `mb_*` readers; `.encoding` stays for `iconv_*` and the HTML functions | split | S4 (in force) | `reads-global.encoding` over `mb_strlen($s)` is exceeded by `reads-global.mbstring` |
| `output`, `output.header` (retired by ADR-0083) | guidance re-pointed | - | S1a, S2 | `output.header` and `io.output.header` point at `writes-global.headers`; `output` names it for `header()`/`setcookie()` |

The core roots after the run are `eval`, `exit`, `failure`, `ffi`, `io`, `nondeterministic`,
`reads-global`, `sleep`, `writes-args`, `writes-global` and `writes-this` (`sleep` joined in
S2, `writes-args` and `writes-this` in S3, which retired the root `mutate`).
The retired roots `global`, `mutate`, `nondet` and `output` stay reserved: a plugin may
neither refine one nor claim one as a vendor root (ADR-0068 §2). A label or colour a plugin
manifest names under a retired node (`io.fs.s3`) is refused with the retirement sentence.

Sort order moves with the spelling: labels render sorted, and `reads-global.*` and `writes-*`
now follow `nondeterministic.*`. `{global.read.setting.timezone, nondet.time}` is
`{nondeterministic.time, reads-global.timezone}`.

## 4. Decisions added by the design (PENDING ratification)

- **Cells sit directly under the verb root** (`reads-global.locale`), as the ruling's own
  example spells it and as upstream's parts do; the `setting` parent retires, and `ini_get_all`
  is the bare `reads-global`. "Ambient setting" and "setting cell" stay glossary terms.
- **A declared `global` has no successor.** Under dot-segment subsumption no string is a prefix
  of both verb roots, and a Steins root above two upstream roots would be the collision this run
  removes. The retired row tells the author to write both; this is the one place the new
  vocabulary is strictly less expressive, and it costs one extra string.
- **`io.ipc` and `io.signal` hang under `io.process`**, where upstream puts `msg_send`,
  `sem_acquire`, `shm_attach`, `posix_kill` and `pcntl_alarm`. The move is monotone: every
  envelope that admitted them still does, so the move itself can only silence a finding: a
  declared or tolerated `io.process` now admits signal and IPC calls it used to report.
- **`io.output.header` is `writes-global.headers`** (S2, in force), crossing roots, because
  upstream has a name for exactly this state and ruling 1 decides the spelling. A declared or
  tolerated `io` or `io.output` no longer admits `header()`, `header_remove()`, `setcookie()`,
  `setrawcookie()` or `http_response_code()` (findings can appear), and `writes-global` now does
  (findings can disappear). `session_start`'s row is `io.files.write` and `writes-global`: the
  parent subsumes the headers child, so a pure body earns two findings where it earned three.
- **`sleep` is a root** (S2, in force), recoloured from `io`, so `#[\Steins\Effect('io')]` over
  `sleep()` means the same in both tools. `sleep()` and `usleep()` pass time and write nothing
  (PHP 8.6: no output byte, no header); a declared or tolerated `io` or `io.db` no longer admits
  them (findings can appear). `time_nanosleep()` and `time_sleep_until()` have no catalog row
  yet (F2, #1262).
- **A by-reference write names its target** (S3, in force): the written argument's lvalue
  root, offsets and appends peeled, is `$this->p` or `$this` itself (`writes-this`), a by-ref
  parameter of the enclosing function (`writes-args`), a superglobal, a static property or a
  name the frame binds with `global` or `static` when such statements are its only aliasing
  construct (`writes-global`), or a frame binding written whole or a temporary no binding holds
  (no label). A peeled path places only through such a shared root: on a frame local or a
  by-value parameter it may run an `ArrayAccess` object's `&offsetGet` or land in a reference
  element, so it is unplaced. The residue — that path, a variable of a frame with another
  aliasing construct, a property of another object, `$$v`, a call result — is the coverage gap
  `unplaced-write`: no label, `…?`, and `effect.maybe-envelope-exceeded` at
  `strict`. `PDOStatement::setFetchMode` is `writes-this`; `data://` and `php://memory` narrow to
  the empty row. No label is tolerated by every envelope any more, so a bare `@phpstan-pure` and
  `#[\Steins\Pure]` are the empty envelope. ADR-0055's `mutate.self` is `writes-this`,
  `mutate.arg` is `writes-args`, `mutate.instance` dissolves into the call-site judgement of
  #1261, and `mutate.static` is `writes-global` (a `.static` child when ADR-0055's E2 lands),
  which the ADR-0055 pointer asks the owner to confirm against that ADR's refusal of `global.*`
  for it.
- **The interop grammar admits a hyphen inside a segment** and reserves a parameter list (S0,
  #1255), so the transform's tags can spell `writes-global`.
- **A retired spelling in `steins.toml` is a configuration error, exit 2.** `[effects] tolerated`
  and `[effects.attribution]` values are judged: a retired label, or a refinement of a retired
  node, is refused with the retirement sentence and no report. A merely unknown label stays
  ADR-0084 §5's notice. Exit 2 already means "the configuration is wrong". Without this a stale
  list silently stops discharging and every tolerated finding returns under one stderr line.
- **The interop stratum stays fail-open.** Ruling 3 names declarations and configuration; the
  attribute stratum is the "declaration". A retired spelling in a tag reads as unspecified
  (ADR-0082's 2026-08-12 reading) and `effect.interop-unknown-label` carries the retirement
  sentence.
- **The encoding cell splits** (S4, in force): `mb_*` readers and the mb-regex functions carry
  `reads-global.mbstring`, `iconv_*` and the HTML functions keep `reads-global.encoding`, the
  mbstring accessors, `mb_convert_encoding` and `mb_scrub` read and write `mbstring`,
  `iconv_set_encoding` writes `encoding`, and a write of `default_charset`, `internal_encoding`,
  `input_encoding` or `output_encoding` (`ini_set`, `ini_alter`, `ini_restore`) carries both
  writes. An `mbstring.*` name writes `writes-global.mbstring` alone and an `iconv.*` name
  `writes-global.encoding` alone; `ini_get` follows the name, `default_charset` reading
  `encoding`. The call-decided reading of ADR-0101 §3.13 is unchanged, per function family.
- **Discardable** is `reads-global`, `nondeterministic.time`, `io.files.read` (ADR-0096's set,
  respelled; `nondeterministic.random` stays out).
- **The effect baseline file is version 3.** The entry shape did not move, but a version-2 file
  holds the old vocabulary and would diff as one removal and one addition per label per
  function; the existing refusal names the way out (capture again).
- **A plugin manifest may not register under a retired node**, for an explicitly listed plugin
  as much as a discovered one.

## 5. Divergences kept, each with its witness

- `eval`, `ffi`, `failure.*`: Steins extension roots upstream has no label for (an `eval` is an
  unnamed impure point there; `failure.*` is value provenance, outside the interop vocabulary).
- `io.input` and the `io.output.{buffer,stdout,stderr}` children; `io.files.read`/`.write`,
  `io.network.http`: finer than upstream, children of its names.
- The cells `locale`, `precision`, `timezone`, `env`, `encoding` and `ini`: upstream has
  `mbstring`, `stat-cache` and `session` only. `mbstring` is registered (S4) and is upstream's.
- `encoding` is wider than `mbstring` and stays a Steins child: PHP 8.6 shows
  `ini_set('default_charset', ...)` changes what `mb_internal_encoding()`, `mb_strlen`,
  `iconv_strlen` and `htmlspecialchars` answer, and `mb_internal_encoding('SJIS')` changes none of
  `default_charset` or iconv. So `default_charset` is the root: its write is both writes, and an
  mbstring-only write (`mb_internal_encoding('SJIS')`) is `writes-global.mbstring` alone.
- `nondeterministic.random` is not discardable while a seedable draw carries no write label
  (ADR-0096's amendment of 2026-12-09); `writes-global.random` is not adopted here.
- `io` rows carry no `nondeterministic`: Steins treats every `io.*` row as world-dependent for
  every consumer (ADR-0101 §5.4 item 5).
- No `warns`, `error.*`, `stat-cache`, `session` or `random`: Steins states the same facts as
  refusals and ADR-0099 reach; the stat family is `io` by ADR-0102 D1.
- `...?` is upstream's `others: Maybe`; `exhaustive: true` is `others: No`; `others: Yes` (a
  definite effect with no name) has no Steins state, because Steins names every definite effect
  or reports a gap. `'*'` is not admitted to the label grammar.

## 6. Consequences

The three upgrade behaviours, which the changelog states:

1. **Attribute**: an old label in `#[\Steins\Effect]`/`#[\Steins\Pure]` is `effect.unknown-label`
   naming the replacement, and the envelope it declared admits nothing, so
   `effect.envelope-exceeded` follows at the `contracts` floor.
2. **`steins.toml`**: an old label in `[effects] tolerated` or `[effects.attribution]` is exit 2.
3. **Interop tag**: a tag Steins wrote under v0.1.x (`@phpstan-impure io.fs.read`) bounds
   nothing after the upgrade, says so only from `contracts` up
   (`effect.interop-unknown-label`), and `steins transform effects-envelope` refuses to touch it
   (`existing-tag-unreadable`).

S3 moves verdicts on code that never spelled `mutate`, in five classes the changelog states:
`mutate.local` leaves every summary, baseline and written tag without moving a verdict (every
envelope tolerated it); an offset or append on a local or a by-value parameter that was
`mutate.local` gains the gap `unplaced-write`, reported at `strict` only; `mutate` is a placed
name, so a declared `writes-this` admits `sort($this->items)`; an unplaced write loses its
definite `effect.envelope-exceeded` and gains the gap; and `data://` / `php://memory` rows are
empty. Five true positives move to the possibly-grade id until #1261 judges a project callee's
by-reference writes at the call edge, each a write PHP 8.6 shows the caller sees: a property of
an object parameter (`sort($o->items)`); an element a by-ref `foreach` binds over `$this`'s
state or a by-ref parameter (`foreach ($this->items as &$v) sort($v);`, `foreach ($rows as &$r)
sort($r);` with `&$rows`); a name a destructuring binds by reference from a by-ref parameter
(`[&$a] = $src;`); and an offset or append on a by-value parameter (`preg_match($p, $s, $o[])`
on an `ArrayAccess` `$o`). Two holes predate S3 and stay as silent at `contracts` as before,
tracked in #1273: an offset write that lands in a reference element of a by-value array
(`sort($rows[0])` over a caller's `[&$x]`), and an offset on an `ArrayAccess` parameter
(`$o['k']`); S3 names both at `strict` as `unplaced-write`. A false positive stays definite
under a truer name until then: an own local passed to a project function's by-ref parameter is
`writes-args` via that function.

Two changes reach code that never used a retired spelling, and the changelog says so:
`io.process` now admits `io.process.signal` and `io.process.ipc` (an
`#[\Steins\Effect('io.process')]` over `posix_kill` was exceeded and is clean), and an interop tag spelled with a new name
(`@phpstan-impure writes-global`) was unspecified and is a real bound, so findings can appear
there from `contracts` up.

Also: the annotate/check JSON and SARIF label strings change, and sorted sets re-order
(no version field exists on them); `steins-effects-baseline.json` is version 3; the
`.steins-baseline.jsonl` key carries no message and is unaffected; the `.steins/gen` store needs
no `SCHEMA_VERSION` bump (the layouts do not move, and a row replays only under a stamp naming
the analyzer); fp-gate counts carry no label strings.

## 7. Rejected

- **Aliases or a deprecation window** (ruling 3): v0.1.x is a preview.
- **A `global` parent above the two verb roots**: a Steins root above two upstream roots.
- **`mutate` renamed to `writes-args`**: `mutate` erases the target, so `#[\Steins\Effect('writes-args')]`
  over `sort($this->items)` would admit a write to `$this`, one spelling meaning two things.
- **Adopting `writes-global.random` here**: it would make a declared `nondeterministic.random`
  envelope over `rand()` exceeded, a verdict change with no consumer waiting on it.
- **Failing a retired interop tag closed**: reopens the 2026-08-12 ruling for one class of token.

## 8. Amendment pointers

Each of these 18 ADRs carries a dated line at its head and an otherwise untouched body: 0006,
0008, 0018, 0021, 0032, 0046, 0055, 0063, 0064, 0066, 0068, 0076, 0082, 0083, 0084, 0096, 0101
and 0102. ADR-0101 alone
has 125 lines naming a retiring label and ADR-0055 has 52, which is why the bodies stay as
history. ADR-0019 and ADR-0067 name no retiring label (`exit` is upstream's name) and carry none.
