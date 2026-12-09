# `steins.toml`

**Status: partial** — the keys under "Keys the binary reads" are read by the
binary; the ones after are designed with no code. ADR-0020, ADR-0023, ADR-0046, ADR-0047,
ADR-0050, ADR-0052.

## Format and stance

TOML, at the repo root, **visible** (not a dotfile). Rust-native parsing means
configuration is readable even in a `--no-php` sound-subset run — a PHP-file
config (Rector style) would structurally conflict with the degradation path of
ADR-0004. A PHP config DSL with transparent caching stays a recorded future
option.

**Every key is optional. Absence means zero-config defaults** — that is the
banner, and it is why there is deliberately no `init` command. Config carries
*intent*, never per-finding accumulation.

The file is located at `--config <path>` for the transform commands, and
otherwise `./steins.toml` if it exists. Unknown top-level sections, and unknown
keys in `[paths]` and `[[policy]]`, are ignored with a warning; `[runtime]` is
stricter — see below.

## Keys the binary reads

### `[check]`

```toml
[check]
profile = "throws-direct"
```

The repo's default profile. The `--profile` flag beats it, which beats the
built-in `default`.

### `[profile.<name>]`

```toml
[profile.house]
extends = "throws-direct"
enable  = ["phpdoc.*"]
disable = ["effect.unknown-label"]
warn    = ["throw.undeclared"]
```

`extends` names a built-in or another user profile (`None` extends `default`).
The three arrays take ADR-0022 prefix id patterns. Errors (all exit 2): a
reserved name (`strict`, `boundary`) selected *or* defined; a built-in
redefined; an unknown name; an `extends` cycle; an id pattern that is not
registry-governed — **including** a facet-shaped token like
`throw.undeclared@direct`, which v1 does not accept in user profiles.

Mechanics ids ignore `disable`.

### `[runtime]`

```toml
[runtime]
warning-handler = "abort"      # default: abort
final-keyword   = "enforced"   # default: enforced
```

Boot-truth pseudo-constants the checker cannot observe from source.

- `warning-handler` declares what a proven `E_WARNING` *does* at runtime.
  `"abort"` (the default) assumes a handler converts it to an exception or halts,
  so proven warning-grade offset findings emit. `"null"` declares the app
  tolerates the warning, and those findings leave the proof surface.
- `final-keyword` declares what the analyzed runtime *does* with the `final`
  keyword (issue #234). `"enforced"` (the default) is PHP's own rule: a `final`
  class admits no subtype, so an intersection carrying a final class arm is
  uninhabited. `"stripped"` declares a loader that rewrites the keyword away
  before the engine compiles the class — `dg/bypass-finals` does this in a stream
  wrapper — which is what makes `FinalClass&MockObject` a real type under a test
  harness, so the intersection stays inhabited.

  The posture governs exactly one judgment,
  `steins_contract::normalize::provably_uninhabited`, and reaches the checker only
  once intersections are consumed (issue #238); it is project-wide in v1, where a
  path-scoped version would key on ADR-0047 regions. It does **not** touch
  `readonly` (`dg/bypass-finals` strips that only under an explicit
  `bypassReadOnly: true`), `class.extends-final`, `override.final`, or the
  ADR-0049 §8 descendant-closure `Immune` leg.

An unrecognized *value* on either key warns on stderr and falls back to the safe
default; only an unrecognized *key* is the exit-2 error described below.

There is **no `zend-assertions` key**: the 2026-07-25 owner ruling (ADR-0052
amendment "assert() reads as a throw-guard") reads `assert($expr)` as statically
equivalent to `if (!$expr) throw` — `Verified` unconditionally, `zend.assertions`
never consulted. `assert()` semantics are part of the source language's assertion
vocabulary, not a boot truth Steins models, so the key was abolished; a
`steins.toml` still carrying it is an unknown-key config error (below).

**This section uses `deny_unknown_fields`.** A misspelled key fails the parse,
deliberately: a silently-ignored `warning-hadler` typo would leave the safe
default in force while the user believed otherwise. What the binary does with
that failure: it is a **hard config error — the run aborts with exit 2**
(ADR-0050 §7 / ADR-0052 §5 N2), the same class as any other unparseable
`steins.toml`. The abolished `zend-assertions` key reaches the same exit-2 path.
Proceeding on defaults was rejected: a typo that leaves the safe
default silently in force while the user believes they overrode it is exactly the
failure `deny_unknown_fields` exists to prevent, so it must stop the run, not
warn past it. An unrecognized *value* on a known key (e.g.
`warning-handler = "yes"`) still parses, so it warns and keeps the safe default.
Reserved keys for future pseudo-constants (`include-path`, `sapi`) join here as
they land. `doctor` treats the same unparseable-config condition as a
configuration contradiction (exit 1, ADR-0054 §10).

### `[transform.vouch]`

```toml
[transform.vouch]
sites = ["src/Legacy/Loader.php:88"]
```

The ADR-0046 §2 vouching valve. A malformed entry (not `file:line`) is a warning
and is skipped, not a hard error — a vouch typo must not stop a run. A vouch
matching no obstacle is reported as a no-op. A run that vouched anything
**downgrades its completeness claim loudly**. See
[transform-engine.md](transform-engine.md).

### `[transform.partitions]`

```toml
[transform.partitions]
observers = ["tests/**"]

[transform.partitions.sets]
svc-a = ["svc-a.example/**"]
batch = ["batch/**"]
```

The ADR-0047 §7 region map. Glob syntax is the minimal subset the design needs:
`*` matches any run of characters except `/`; `**` spans directories. No `?`, no
character classes, no brace expansion. Patterns and paths use `/`.

Assignment precedence is fixed and deterministic:

1. **Vendor always wins** — a `vendor/` file is `Shared { vendor: true }` even
   if a partition glob covers it.
2. **Observer** — a test inside a service tree is a test, not that service's
   private code.
3. **Partition** — a first-party file matching exactly one partition's globs.
4. **Shared** — every remaining first-party file.

Overlapping partition globs are a **hard config error** (unlike a vouch typo),
computed on each glob's literal segment prefix. A pattern beginning with a
wildcard has an empty prefix and is therefore treated as overlapping every
partition — deliberately conservative.

Slice A wires the map to the planners; no planner *decides* on it yet, so with
one region the behavior is byte-identical to whole-universe.

### `[paths.sets]` and `[[policy]]` — scoped policy

```toml
[paths.sets]
tests = ["**/*Test.php", "tests/**", "service-a/test/**"]

[[policy]]
disable = ["type.argument-mismatch"]
in      = "@tests"
reason  = "tests pass wrong types on purpose"
```

ADR-0023, issue #15. `disable` takes ADR-0022 prefix id patterns; `in` takes a
glob, a `@name`, or a list of either; `reason` is optional and printed beside the
entry. Globs are anchored to the directory of `steins.toml`, `*` stays inside a
segment and `**` is a whole segment spanning directories. The stage sits third in
the pipeline (ADR-0050 §6), and every entry reports its reach.

Errors (exit 2, `doctor` contradiction): unknown `@name` or id, malformed glob,
missing or empty `disable`/`in`, an empty or malformed `where` or pattern,
`enable`, message matching (top level or inside `where`).
Another unknown key, inside `where` too, warns and leaves the entry unapplied. The user-facing reference is
[the configuration chapter](../user-manual/03-configuration.md#policy).

## Designed, not implemented

### `enable` in `[[policy]]`

`where` ships with `method`, `class` and `extends` (ADR-0023, the `where` amendment):

```toml
[[policy]]
disable = ["untyped.return", "untyped.iterable-value"]
in      = "@tests"
where   = { method = ["test_*", "dataProvider_*"] }
```

Matchers read the enclosing declaration off the lowered tree at the finding's
position (`SourceTree::enclosing`, from the `extent` of each `ClassDecl` and
`MethodDecl`), so a finding carries no scope and no persisted schema changes. A
finding that cannot be placed stays and is counted as `undecided` on the entry.
`extends` reads the declared supertype relation, transitive through `extends` and
`implements`, from the class index of the run (`steins_infer::supertype_names`:
the merged index a warm run keeps on `GenerationOutcome::classes`, one built from
the parsed trees on a cold run, on the first `extends` that asks) and decodes only
the trees the walk reaches. A name nothing declares or two files share matches as
a name and ends the walk; a non-match over such an ancestry stays and is counted
`undecided`. `enable` adds ids inside a path set (ADR-0050 §6, later entries
winning on overlap) and is not implemented. Message-regex matching is
deliberately unsupported.

### Other declared-but-absent keys

Anything ADR-0020 or ADR-0023 mentions beyond the above — exclusion sets for
`check`, per-package vendor budget overrides, catalog paths — is not read.
Unknown sections warn and have no effect.
