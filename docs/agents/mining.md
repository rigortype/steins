# Re-mining the generated tables

Six of the catalog's tables are generated rather than written by hand. Five of
them are mined from engines and take the same repeatable `--php` flag; the
engines are a real input: a row mined from one build is a claim about every build
a target may run on, so what a run is given decides what the table is worth. The
sixth is mined from php-src's stubs, because the type it records is one no engine
can voice.

| table | command | what the extra engines buy |
| --- | --- | --- |
| `phpsrc-mining/constants.toml` | `mine-constants` | `since`/`until` from presence, and a value the engines disagree about is refused (ADR-0094 §2) |
| `phpstan-mining/declared_returns.toml` | `mine-function-map --functions` | a lower minor vetoes a row it contradicts (ADR-0069 §3) |
| `phpstan-mining/declared_method_returns.toml` | `mine-function-map --methods` | the same |
| `phpstan-mining/migrated_resource_classes.toml` | `mine-function-map --migrated` | nothing — the top engine alone answers, and the pin is `declared_returns.toml`'s rather than the checkout's, so regenerate it alongside that table (ADR-0097 §2.6) |
| `phpsrc-mining/param_facts.toml` | `mine-param-facts` | a platform's own builtins, and a by-ref disagreement refused rather than merged (issue #703) |
| `phpsrc-mining/resource_params.toml` | `mine-resource-params --php-src DIR…` | no engine: the stubs are the only record of a `@param resource` position (ADR-0097 §2.5), so one checkout per window tag is given, oldest first, and the run refuses when an older tag gives a function both declare other rows; the engine's part is the tripwire at the call site. The curated columns (`accepts_closed`, `closes`, `kind`, `probe`) are carried forward from the committed file by `(function, index)`, never invented, and a run refuses to write when one is orphaned |

A row the pinned phpstan map states wrongly is corrected at the source, in
`SOURCE_CORRECTIONS` of `xtask/src/mine_function_map.rs` (the function, what the map says, what it
should say, and the witness). The correction is applied before the countersign, and a run refuses to
write once the map says anything else, so a re-mine neither loses it nor outlives the upstream fix.
`numfmt_get_attribute` (`int|false`, really `int|float|false`) is the one so far.

Run `cargo xtask gen-catalog` after any of them, and commit the TOML and the
generated `.rs` together — `gen-catalog --check` is a CI gate and the two are one
artefact.

## The PHP version window

The catalog is mined at the pin and claimed for every minor of the **window**,
`steins_catalog::WINDOW_FLOOR_PHP` (8.4) to `PINNED_PHP` (8.6) (#1160). The claim is
held twice: at mining time against the stubs of one release tag per window minor (the
latest patch of each: `php-8.4.26`, `php-8.5.11`, `php-8.6.0` today), and in CI by three
engine-held tests in steins-catalog (`window_edges`, `window_resource_rows`,
`window_return_facts`) that the test job runs on every window minor and that fail
rather than skip there when `php` is missing.

So **a pin bump mines every window tag**: the hierarchy at each and merged, the
resource parameters with one `--php-src` per tag, `window_stub_check.py` over the same
checkouts for the hand-curated `resource_returns.toml` and `return_facts.toml`, and their
headers re-pointed at the new tags. Raising the floor drops the oldest tag; lowering it
adds one, an engine of that minor to CI's matrix, and the rows that differ there (at 8.3:
`SplObjectStorage`'s `SeekableIterator` edge and `libxml_set_streams_context`'s
`accepts_closed`).

```sh
for t in php-8.4.26 php-8.5.11 php-8.6.0; do
  git -C <php-src> worktree add --detach <scratch>/$t $t
done
```

## The class hierarchy

`phpsrc-mining/hierarchy.toml` is the odd one out: no xtask and no engine. It is the output of
`extract_hierarchy.py` over the stubs of a php-src checkout **at each window tag**, merged by
`merge_hierarchy.py`, and `cargo xtask gen-catalog` turns it into `hierarchy_generated.rs`,
`display_names_generated.rs`, `class_aliases_generated.rs` and `class_since_generated.rs` (a
class-level `/** @alias X */` becomes `aliases = [...]` on the declared class's row;
`Dom\DOMException` on `DOMException` is the only one at the pin, and a re-mine that finds another
has found a second name for a class, so read it before committing). The pin is `php-8.6.0`
(`steins_catalog::PINNED_PHP` is its minor):

```sh
for t in php-8.4.26 php-8.5.11 php-8.6.0; do
  PHP_SRC_ROOT=<scratch>/$t python3 docs/research/phpsrc-mining/extract_hierarchy.py > <scratch>/hier-$t.toml
done
python3 docs/research/phpsrc-mining/merge_hierarchy.py \
  <scratch>/hier-php-8.4.26.toml <scratch>/hier-php-8.5.11.toml <scratch>/hier-php-8.6.0.toml \
  > docs/research/phpsrc-mining/hierarchy.toml
cargo xtask gen-catalog
```

The merge keeps the pin's rows, writes `since = '8.5'` or `'8.6'` on a row the older tags lack,
and records every tag with its object id in the header (15 rows since 8.5 and 43 since 8.6 at
`php-8.6.0`). It **refuses to write** when a row two tags share differs in a column the generator
emits (declared casing, `kind`, `extends`, `implements`, `aliases`) unless the row is listed in
its `CHANGED` with the reason, and when a row an older tag declares is gone at a newer one, since
the table has no `until`. `gen-catalog` refuses a header whose window tags are not one per minor
from `WINDOW_FLOOR_PHP` to `PINNED_PHP`, so a bump that re-mines only the pin fails its `--check`.
The merge also refuses a row whose `source` names another extension at two tags: the engine
oracles excuse an absent row by the pin's extension, so a class that moved would be excused by
the wrong one on the older minors (`mine-resource-params` refuses the same for a `stub`).

What each engine can see of `since` is one-sided. A `since` set too **late** (`'8.6'` on a class
8.5 declares) is visible only on the older-minor lanes, where the engine declares a row the
table says it lacks; the pin's own lane sees nothing wrong. A `since` set too **early**, or
missing, shows on the minor that lacks the class, as an absence with its extension loaded. The
merge derives `since` from presence, so neither happens by mining; hand edits are what CI's
8.4 and 8.5 jobs catch.

The script refuses a checkout that is not exactly at a release tag, and writes the tag into the
header. Reading `master` instead would list classes only php-src's development branch declares, and the
lanes would answer for classes the pinned PHP does not have; that was the first mining (#871). A
bump of the pin is a new tag, a re-mine of every table above at it and of the window's tables at
every window tag, the throwless audit (`audit_throwless.py`, its `TAG` and `PINNED`) re-run and its
new hits read, and a `PINNED_PHP` change, together (#1153 moved 8.5 to 8.6).

Every key is the class's FQN: the script reads a `namespace` statement across lines and resolves a
parent the way PHP does (a leading backslash is fully qualified, anything else is relative to the
declaring namespace), and it says on stderr when a relative parent names no declaration. A run that
prints such a line has found a stub that spells a parent the engine does not read that way; read
the line before committing.

Membership is the pin's, not the running engine's, as the function rows are: a class of an
extension the build lacks (`SNMPException`, `com_exception`) is still a row. The
`engine_hierarchy_keys` test holds each row to a live PHP's `ReflectionClass`; a row the running
PHP lacks has to say why (its extension is not loaded, the PHP is an older minor than the pin, the
stub declares it under a preprocessor condition, which the script records as the row's `guard`, or
it is a stub-only pseudo-class), and no share of unexplained absences is tolerated.

## The engine set

One engine per PHP minor, low first, the top one last. On the maintainer's Mac
they are the nix `php-with-extensions` derivations plus the Homebrew build, run
through a wrapper doing `exec php -n "$@"` so no `php.ini` loads an extension
the build does not ship (`uopz` rewrites the engine the miners read):

```sh
ls -d /nix/store/*php-with-extensions*/bin/php   # 8.2, 8.3, 8.4, 8.5
which php                                        # Homebrew, 8.6, behind the `-n` wrapper
```

The PECL extensions (`ast`, `brotli`, `gnupg`, `pcov`) are built for one ABI
only, the 8.5 one on the maintainer's Mac, so an 8.6 top engine has none of
them and their constant and function rows left the tables at the 8.6 re-mine
(#1153). They come back the day the top engine loads them.

`mine-constants` refuses two engines of the same minor outright: presence is read
one engine per minor, and two answers for one column is not a table.

### The engines at a boundary have to be comparable

The set above is **two packagers**, and that is a real cost. php-src registers
whole blocks of constants behind the linked library's version or a configure-time
feature, so the nix→Homebrew step between 8.5 and 8.6 carries differences that
have nothing to do with the minor: libxml2 2.15.3 against 2.9.13, `--with-mhash`
on one side only, `HAVE_LDAP_SASL` on one side only, zlib compiled in against
loaded as a shared module.

`mine-constants` therefore records a **build fingerprint** per engine
(`[engines.build]` in the TOML) and mints a minor boundary only when the two
engines forming it agree on every fact that extension's registrations are guarded
on; a departure (`until`) additionally needs the same packager on both sides.
What this takes back is listed by name in `[declined.build_parity]` with the fact
that differed — read it before concluding a constant arrived in a minor.

The fingerprints are a mitigation and not a fix. **One packager for every
minor is the right answer** the day a PHP 8.6 build from the same source as the
others is reachable (`nix eval nixpkgs#php86.version`); re-mine then, and the
declined boundaries above come back as real answers.

## The Linux half of `param_facts.toml`

`param_facts.toml` is the one table whose universe is a **platform's** and not
only a version's. `chroot` is a Linux builtin, no Darwin PHP has it at any minor,
and nix cannot build a Linux PHP on an Apple-silicon Mac without a Linux builder
this machine does not have. So the Linux engine comes from CI, and its rows are
merged deliberately:

1. Dispatch the job — it runs only when the dispatch asks for it by name, so
   neither a push nor a webhook-escape-hatch re-run pays its twenty minutes:

   ```sh
   gh workflow run ci.yml --ref <branch> -f mine_param_facts=true
   ```

2. Download the artefact once the run finishes:

   ```sh
   gh run download <run-id> -n param-facts-linux -D /tmp/pf
   ```

3. Merge it as one more source, with the local engines, and regenerate:

   ```sh
   cargo xtask mine-param-facts --php <8.2> --php <8.3> --php <8.4> --php <8.5> --php <8.6> \
     --merge /tmp/pf/param_facts.toml
   cargo xtask gen-catalog
   ```

   `--merge` reads a previously-mined `param_facts.toml` back in its own shape —
   its rows, the `platforms` each already records, and its `[refused.by_ref]`
   findings — so the CI job runs the same command a maintainer does and nothing
   needs converting on the way down.

   **`--merge` sources are always appended last**, whatever order the flags are
   written in, so the merged table's signature spellings win: the last source that
   has a name supplies `params`, `param_names`, `optional` and `params_required`
   whole. `[meta] extensions` is NOT last-wins — it is the union over every
   source, because `mine-constants` reads that list back as its own allowlist and
   a CI build with a narrower extension set would otherwise delete every `ast\*`,
   `BROTLI_*` and `GNUPG_*` constant from the other table on the next run.

4. Read the run's output. `[refused.by_ref]` names every function the sources
   disagree about, with the positions each reported — those rows are left out of
   the table entirely, and a new entry is a finding, not noise.

Until step 3 has been done on a branch, that branch's committed table is
**macOS-only**, whatever `[meta] engines` says about minors: check the `os`
column there before claiming a platform is covered.
