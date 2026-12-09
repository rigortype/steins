# Config: steins.toml carries intent; suppression splits into three channels

**Format**: TOML (`steins.toml`, repo root, visible). Rust-native parsing
means configuration is readable even in `--no-php` sound-subset runs — a
PHP-file config (Rector style) would structurally conflict with ADR-0004's
degradation path. A PHP config DSL with transparent caching remains a
recorded future option, deferred. Every key is optional; absence means
zero-config defaults (ADR-0020).

**Three suppression channels**, each with its own home:

| Channel | Role | Home |
|---|---|---|
| Baseline | the accumulated past at adoption | `.steins-baseline.jsonl` (machine-managed, ADR-0022) |
| Inline ignore | a point exception at the code site | `// @steins-ignore <id> (reason)` |
| Scoped policy | structural intent ("tests don't need X") | `steins.toml` |

Per-finding entries never accumulate in config: a proof-layer finding one
wants to ignore is either an FP (our bug — corpus material) or a rare
disagreement, and policy-layer noise is governed by profiles and scoped
policy. This severs the root of PHPStan's `ignoreErrors` sprawl, which is a
compensation mechanism a zero-FP tool does not need.

**Inline ignore follows `@phpstan-ignore`'s spec verbatim** (notation,
same-line/next-line placement, parenthesized optional comment) rather than
inventing a new form — familiarity over novelty, per the flow-back stance
(ADR-0016). An ignore whose diagnostic does not occur is itself a warning
(`suppress.unmatched`), the anti-rot mechanism; teams wanting mandatory
reasons opt in via a policy rule (`suppress.missing-reason`).

**Scoped policy ergonomics** (motivated by a real-world phpstan.neon whose
ignore section repeated the same path list six times and approximated
"PHPUnit-constrained methods" with message regexes — anonymized):

```toml
[paths.sets]
tests = ["**/*Test.php", "tests/**", "service-a/test/**", "service-b/test/**"]

[[policy]]
disable = ["type.missing-return", "type.missing-iterable-value"]
in      = "@tests"
where   = { method = ["test_*", "dataProvider_*"] }
reason  = "PHPUnit constrains these signatures"
```

- **Named path sets** (`[paths.sets]`, referenced as `@name`) replace YAML
  anchors and kill list duplication.
- **`disable` takes ID arrays** with ADR-0022 prefix semantics (`"type.*"`).
- **Semantic `where`** matchers (`method`/`class`/`extends` globs) replace
  message regexes: target structure, not wording.
- **Message-regex matching is deliberately unsupported** — diagnostic
  wording is not a contract and keeps improving; IDs + semantic scopes are
  always the substitute. This severs the coupling that complicates both
  PHPStan and Mago configs.
- **`reason` is a first-class field**, visible to the triage helper.

## Amendment (2026-07-26): scoped policy reports reach, not entries (issue #32/#15)

`[[policy]]` is unimplemented (#15), which makes this the moment to fix a
constraint in advance rather than after the format ships. A cross-analyzer
survey of ten open-source PHP projects, run through PHPStan, found the same
"the suppression ledger does not grow" promise holding **vacuously**
wherever a ledger entry had unbounded, unenumerated scope. Two
identifier-keyed `ignoreErrors` ledgers made the point starkly: one project
suppressed **10,379 diagnostics with 16 lines**, another **2,484
diagnostics with two lines** — adding a new occurrence under an
already-listed identifier costs zero new lines, so entry count cannot
distinguish a ledger that stopped growing from one still absorbing
thousands. The first project's own six-week history is the sharper
warning: its entry count fell **54 → 16** while its reach barely moved
(**10,762 → 10,379**), and by every metric defined at the time that read
as exemplary cleanup, not as a ledger about to swallow ten thousand-plus
diagnostics under 16 lines. A message-only entry (a `message:` regex with
no `count:`) has the identical property for a subtler reason — it matches
however many occurrences exist, present or future, with nothing in its own
text bounding that count: 25 such entries measured at reach 366, and over
two months the entry count moved by **1** while the reach moved by **52**.

**The constraint**: a `[[policy]]` scope is not measured, reported, or
reviewed by its entry — the `disable`/`enable` list, the `in` path set,
the `where` matcher — but by its **reach**, the count of diagnostics it
actually suppresses at the point it is evaluated. Any surface that prints
a `[[policy]]` entry (a `steins.toml` listing, a future `doctor` policy
section, a triage view keyed on `reason`) prints the reach beside it,
unconditionally — no config flag may turn the reach column off, on the
same footing as `suppress.unmatched`'s always-on posture (ADR-0050 §1,
amended below). Reach-blind reporting is exactly how the survey's third
failure mode went unnoticed: one project shipped 13 of 25 `ignoreErrors`
entries at reach zero — dead exclusions matching nothing — because the
analyser's own unmatched-reporting flag was off. A `[[policy]]` scope at
reach zero is the same shape: not a quiet success, a dead entry, and
silence about it is the bug.

This binds #15's eventual implementation: the resolved reach of a
`[[policy]]` scope is data the filtering pass itself must produce (which
findings a scope actually removed, not merely which ids/paths it was
configured to consider) — a reach computed any other way than diffing
against the unfiltered run is not honest. `where` narrowing is exactly why
the entry alone cannot substitute: a scope's `disable` list can name a
whole family (`"type.*"`) while `where` narrows it to almost nothing live
in a given tree, and only the reach number tells "broad by design, thin in
practice" apart from "broad and biting."

**And note which of the survey's shapes this leaves.** It measured three
ways to write a ledger of unbounded scope, and this design already refuses
two of them outright: the bare `message:` regex is foreclosed by the body
above (message-regex matching is deliberately unsupported), and the
occurrence-keyed baseline cannot express one at all (ADR-0022, amended).
What remains expressible is exactly the `disable` + `in` shape — an id
family over a path set — which is the one the survey's worst cases were
written in. So the reach constraint is not defence-in-depth against a
hazard already handled elsewhere; it is the whole of the defence for the
one shape this config surface still permits, and the reason it has to be
fixed before #15 ships rather than after.

## Amendment: what #15 implements first (PENDING ratification)

`[paths.sets]` and `[[policy]]` ship with `disable`, `in` and `reason`. The
body's example, which narrows by `where`, does not load yet (the next amendment
adds `where`).

**Implemented.**

- `disable` takes ADR-0022 prefix id patterns; `in` takes a glob, `@name`, or a
  list of either. Both are required: an entry with no scope would be a profile's
  `disable`. `reason` is optional.
- A glob is anchored to the directory `steins.toml` is read from. `*` matches
  within a segment, `**` is a whole segment spanning directories, and no other
  metacharacter is accepted. This is not the `[transform.partitions]` matcher,
  whose `**/` also matches mid-segment.
- The stage sits third in ADR-0050 §6's order and filters finished findings, so
  inference and the stored generation do not see it. As §6 fixes, a baseline
  entry whose finding a policy removes goes stale. By the same order an inline
  ignore on such a finding is `suppress.unmatched`.
- Mechanics ids (ADR-0050 §1) and the debug lane (ADR-0053 §4) are out of reach.
- Reach (the amendment above) is counted by the filtering pass and printed for
  every entry, zero included, by `check` (all formats, and on stderr under
  `--set-baseline`), the MCP `check` tool and `triage`. Entries are counted
  independently, so an entry shadowed by another is not shown as dead. `doctor`
  validates the tables and lists no entry, because it runs no analysis and could
  not print a reach.
- Validation fails toward more findings. `where`, `enable` and message matching
  are config errors, as are an unknown set or id and a malformed glob. Another
  unknown key in an entry warns and leaves the entry unapplied, since it may be
  a misspelled narrowing. Unknown top-level tables and `[paths]` keys warn.

**Left.** The `where` matchers; `enable` and its later-entry-wins precedence
(ADR-0050 §6); the opt-in `suppress.missing-reason`; applying a policy to
`annotate`, which today runs no suppression channel. Also open: a scope is
matched against the one spelling the walk reports, and the walk keeps the first
spelling of a file it reaches twice, so a symlink in an earlier-sorting
directory moves the real file's findings into that directory's scope.

## Amendment: the `where` matchers (PENDING ratification)

`where` narrows a `[[policy]]` entry to findings written inside a named
class-like or method. `method` and `class` ship first; `extends` is specified
here and ships second, and is a config error until it does.

**The example in the body, as it loads.** Its two ids were never registry ids.
The exemption is spelled:

    [[policy]]
    disable = ["untyped.return", "untyped.iterable-value"]
    in      = "@tests"
    where   = { method = ["test_*", "dataProvider_*"] }
    reason  = "PHPUnit constrains these signatures"

Both ids are contracts-layer, so the entry reaches nothing under the default
profile and says so.

**A finding carries no scope.** The stage reads the enclosing declaration off
the lowered tree at the finding's position. The tree records, for each
class-like and each method, the extent from its adopted docblock through its
closing brace; this is a trace-payload change and moves no schema number.
`class` is the innermost class-like containing the position; `method` is the
method of that class-like containing it. Closures, arrow functions and nested
named functions are transparent. An anonymous class is a class-like with no
name and no matchable methods. A free function and top-level code have neither,
and `method` does not match a free function.

**`extends` is the declared supertype relation**, transitive through `extends`
and `implements`, excluding the class itself: what `instanceof` tests, as the
engine's own walk enumerates it (ADR-0043 §3), the builtin catalog included. A
supertype matches by the name it is referred to by and by the name of its
declaration. A name nothing declares, or that several declarations share,
still matches as a name, and the walk does not go past it. A trait is not a
supertype, and a finding inside a trait is judged on the trait, not on the
classes that import it. An anonymous class is judged on its own parent and
interfaces.

**Patterns.** `where` is a table of `class`, `extends` and `method`, each a
pattern or a list of patterns: alternatives within a key, a conjunction across
keys. A `method` pattern is one name in which `*` matches any run of
characters. A `class` or `extends` pattern is the path dialect with `\` as the
separator, matched against the fully qualified name from the global namespace:
`*` within a segment, `**` a whole segment spanning namespaces, an optional
leading `\`. All three compare ASCII case-insensitively, as PHP resolves the
names; path globs stay case-sensitive. There is no negation.

**A matcher that cannot decide keeps the finding.** Because every matcher is
positive, an unknown is read as no match, and that only ever shows more. It is
not silent: a finding inside an entry's ids and paths whose `where` could not
be evaluated (a position that maps to no declaration extent in a readable
tree, a file with parse errors or undecodable names, an ancestry that ends at
an undeclared or ambiguous class with no match before it) is counted on the
entry as undecided, and the count is printed beside the reach wherever the
reach is, under the same no-flag rule. Negation, if it is ever added, cannot
reuse this reading: an unknown would have to stay unknown through it.

**Reach, baseline, `--fix`.** Reach is counted after `where`, and an entry is
printed with its `where`. The order of ADR-0050 §6 is unchanged: a baseline
entry or an inline ignore for a finding `where` removes goes stale or
unmatched, and narrowing an entry with `where` returns the findings it no
longer covers as new. `--fix` acts on what the pipeline left.

**Validation** fails toward more findings, as before: an empty or malformed
`where`, a malformed pattern and a message key inside `where` are config
errors; another unknown key inside `where` warns and leaves the entry
unapplied.

**Left.** `enable`, `suppress.missing-reason`, `annotate`, and the symlink
spelling question, as in the previous amendment. No `function`, `namespace` or
attribute matcher is specified.
