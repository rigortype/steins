# Findings

CI just failed and printed a line you have not seen before. This chapter
tells you how to read it, which of Steins' four claim layers it comes from,
and what the analyzer had to prove before it was allowed to say anything.

Start with the line itself:

```
src/Native.php:19:8: error[type.argument-mismatch]: argument "1200" to charge() cannot become int $cents — proven TypeError (strict mode)
```

That is one finding. Every line Steins prints has the same shape.

## Reading one line

```
path:line:column: level[id]: message — tail
```

**Path, line, column.** The path is relative to where you ran `check`. The
column anchors the sub-expression the check judged, which is usually
narrower than the whole statement — here it lands on the `"1200"` argument
inside the `charge(...)` call.

**Level.** `error` or `warning`. `error` means the finding is fail-level and
the run exits `1`. `warning` means report-without-fail and, on its own, exit
`0`. A profile's `warn = [...]` list is what demotes an id from one to the
other, and `--format json` spells the same two levels `fail` and `warn`. See
[profiles, baseline, and suppression](05-profiles-and-baseline.md) for the
config side.

**The id.** `type.argument-mismatch`, in `family.rule` form. The id names the
*finding*, never the code that found it, so an id survives a rewrite of its
emitter (ADR-0022). It is also the only handle you get: ids are what
`@steins-ignore` accepts, what profiles select over, and what the baseline
records. There is no message-text matching anywhere in Steins.

**The message.** What Steins found, in the vocabulary of your source. It
names the value it folded (`"1200"`), the target it judged against
(`int $cents`), and the callee. Message wording is not a contract and keeps
improving.

**The tail.** The clause after the em dash, and the part worth reading
twice. It is Steins showing its work: either the runtime consequence it
proved, or the evidence that closed the case. `proven TypeError (strict
mode)` is a consequence. `hierarchy fully enumerated (Mailer), no __call` is
evidence — the reason the analyzer was entitled to claim absence rather than
stay quiet. Mechanics and debug lines carry no tail; they are not proofs.

The same tail records *why* the same code is silent elsewhere. Take the
`declare(strict_types=1)` away and pass both a numeric string and a
non-numeric one:

```php
<?php

function charge(int $cents): void {}

charge("1200");
charge("twelve");
```

```
$ steins check src/Coercive.php
src/Coercive.php:6:8: error[type.argument-mismatch]: argument "twelve" to charge() cannot become int $cents — proven TypeError (coercive mode)
```

Only the second call reports. `charge("1200")` works under coercive mode, so
Steins stays quiet about it; `charge("twelve")` still fatals, and the tail
now says `coercive mode`. That is the whole posture in one file: "the
program works" outranks the worst-case static reading (ADR-0002).

> **If you know PHPStan or Psalm:** the id is PHPStan's *identifier*, and it
> carries all the weight here that the error message carries there. Steins
> has no `ignoreErrors` with a `message:` regex and never will — diagnostic
> wording is not a contract, so ids plus semantic scope are always the
> substitute (ADR-0023). Grep your CI logs for `[` and you have the whole
> vocabulary of a run.

`--format json` emits the same finding structured, with the layer made
explicit:

```
$ steins check --format json src/Coercive.php
{
  "findings": [
    {
      "id": "type.argument-mismatch",
      "layer": "proof",
      "level": "fail",
      "path": "src/Coercive.php",
      "line": 6,
      "column": 8,
      "message": "argument \"twelve\" to charge() cannot become int $cents — proven TypeError (coercive mode)"
    }
  ],
  "profile": "default",
  "vendor_suppressed": 0,
  "suppressed": 0,
  "baselined": 0
}
```

## The four layers

Every id carries a **layer** as a registry attribute, and the layer names
what *kind of claim* the finding makes. It is not a severity dial (ADR-0050).

**proof** — your program provably breaks on a live path. A `TypeError`, an
`Error`, an `ArgumentCountError`, a warning-and-null read. Held to a
zero-false-positive bar. If a proof finding is wrong, that is a bug in
Steins, not a tuning problem.

**contract** — a proven behavior violates something your code *declares
about itself*: a `@param`, a `@return`, a `@throws`, an effect envelope, an
array shape. The program still works. These findings are true and abundant
in released code, which is why they are opt-in.

**mechanics** — the analyzer's own hygiene. A stale `@steins-ignore`, a
misspelled id, a typo'd effect label. Their absence would silently rot
another channel, so they print in every profile and no suppression channel
reaches them. `internal.panic`, the analyzer failing on a file, is
mechanics too, and goes further: not even the vendor filter or a baseline
reaches it.

**debug** — requested introspection (ADR-0053, ADR-0074). You wrote
`dumpType()`, a `@psalm-trace` docblock, or `var_dump()`; Steins answers. A
dump is an answer, not a finding, so the layer sits outside the profile
ladder and outside every gate.

Which profile puts each layer on the surface:

| Layer | `default` | `throws-direct` | `contracts` | `strict` | `pedantic` |
| --- | --- | --- | --- | --- | --- |
| proof | yes | yes | yes | yes | yes |
| mechanics | yes | yes | yes | yes | yes |
| contract | no | `throw.undeclared`, direct escapes only | all but the strict and pedantic rungs | contracts + the some-paths-only claims | contracts + the house-style asks |
| debug | yes | yes | yes | yes | yes |

`strict` and `pedantic` both build on `contracts` and neither contains the
other — see [chapter 5](05-profiles-and-baseline.md).

`steins doctor` prints the resolved surface for your build and config, which
is the authoritative answer for a given binary — two lines out of its
`Config + active surface` section:

```
$ steins doctor --no-php .
  active profile: `default` (from built-in default)
  surface: layers [mechanics, proof], 54 checked id(s)
```

Today that count runs 54 ids at `default`, 55 at `throws-direct`, 73 at
`contracts`, 83 at `strict` and 74 at `pedantic`. The profiles, the baseline
ratchet that makes raising one survivable, and user-defined profiles all live in
[chapter 5](05-profiles-and-baseline.md). The normative rules for layers,
facets, and suppression are in
[diagnostic-policy.md](../type-specification/diagnostic-policy.md).

> **If you know PHPStan or Psalm:** a profile is not a level. Moving from
> `default` to `contracts` admits a different *kind* of claim, one the
> engine always computed and always withheld; the checks themselves do not
> get more aggressive. Nothing about inference changes when you raise a
> profile (ADR-0050 §10).

## The catalogue

The registry holds **88 ids**, all of them with a live emitter. It is a closed
set bound by a totality test, so an id that reaches your terminal is in it
and an id outside it cannot be emitted (ADR-0022). Each id below is shown
with the PHP that triggers it and the transcript it produces.

**The catalogue covers thirteen families and is behind the registry.** v0.1.4
landed a large port wave — `property.*`, `variable.*`, `constant.*`,
`class-const.*`, `override.*`, `string.*`, `preg.*`, `array.*`, `closure.*`
and `syntax.*` — and those families have no section here yet. `steins doctor`
is the authoritative answer for your build; this page is a guide, not a
census.

Transcripts are from the v0.1.2 binary against PHP 8.5.8 except where a
section says otherwise; the `untyped.*` transcripts were produced on the
current build.

### `type.*` — native declared types, proven

Five ids. The first three are proof layer on the default surface: each fires
only when a value provably raises a `TypeError` against a *native*
declaration under that file's own coercion mode. The value is usually a folded
one; an argument or a `return` known only by its type is judged too, and
reported when *every* value of that type is refused. The last two
(`type.maybe-argument-mismatch`, `type.maybe-return-mismatch`) ask the same
question one notch weaker, about a type rather than a value, and reach only
`strict`.

```php
<?php

declare(strict_types=1);

final class Invoice
{
    public int $total = 0;

    public function tax(): int
    {
        return "0.08";
    }
}

function charge(int $cents): void {}

$invoice = new Invoice();
$invoice->total = "1200";
charge("1200");
```

```
$ steins check src/Native.php
src/Native.php:11:16: error[type.return-mismatch]: return "0.08" cannot become int (return type of Invoice::tax()) — proven TypeError (strict mode)
src/Native.php:18:1: error[type.property-mismatch]: Cannot assign "1200" to property Invoice::$total of type int — proven TypeError (strict mode)
src/Native.php:19:8: error[type.argument-mismatch]: argument "1200" to charge() cannot become int $cents — proven TypeError (strict mode)
```

`type.argument-mismatch` judges an argument against a parameter,
`type.return-mismatch` a `return` expression against a return type,
`type.property-mismatch` an assignment against a property type. The handbook's
[type system chapter](../handbook/02-the-type-system.md) covers what "cannot
become" means for each PHP type.

Where the value is not known but its type is, the first two name the type:

```php
<?php

declare(strict_types=1);

function label(int $id): string
{
    return $id;
}
```

```
src/Label.php:7:12: error[type.return-mismatch]: return $id cannot become string (return type of label()) — every value of int raises a TypeError (strict mode)
```

The type has to come from something PHP enforces: a native declaration, a
runtime test, or your PHP's own signature for a builtin. In a coercive file
`int` becomes `string` without complaint, so the same function is silent
there. Inside a condition Steins does not decide, or after one that may have
left the function, the claim drops to the `type.maybe-*` id below: the
condition may be one that no value of the type satisfies. A test of a
parameter that leaves exactly the values that pass it (`if (is_int($id))` on a
`mixed $id`) does not lower it; a test of a call's result does, since a function
need not return every value its type allows. A call to a function or method
declared `never`, by its return type or by a docblock, its own or one it
inherits, counts as leaving; one that always throws and does not say so is
taken to return. A callee Steins cannot name (`$callback()`, `$a->$method()`,
`make()->run()`) counts as leaving when anything in the project is declared
`never`.

**`type.maybe-argument-mismatch`** is the fourth, and the odd one out: proof
layer, but reaching only `strict`. It fires where the *type* an argument
carries has an arm the parameter rejects **and** an arm it accepts. Nothing
here is proven to break — a type says what a value may be, not what it is —
which is why it sits on the opt-in rung and not the default surface.

```php
<?php

declare(strict_types=1);

function shorten(string $path, int $max): string
{
    return substr($path, 0, $max);
}

function shortAbsolute(string $path, int $max): string
{
    $resolved = realpath($path);

    return shorten($resolved, $max);
}
```

```
$ steins check --profile strict src/Paths.php
src/Paths.php:14:20: error[phpdoc.maybe-argument-mismatch]: argument $resolved to shorten() may not become string $path — $resolved is non-empty-string|false, and its false arm raises a TypeError (strict mode)
```

`realpath()` returns `string|false`, and handing that straight on to a
`string` parameter works until the day the path does not resolve. Guard it
and the finding goes away:

```php
$resolved = realpath($path);
if ($resolved === false) {
    throw new \RuntimeException("cannot resolve {$path}");
}
```

`assert($resolved !== false)` discharges it too, as does any `!== false` /
`!== null` / `instanceof` guard the branch reaches through, and a
`@phpstan-assert` tag that subtracts the arm.

The id comes in two spellings, and which one you get says where the evidence
came from — the same split `call.undefined-method` and
`phpdoc.undefined-method` make. **`phpdoc.maybe-argument-mismatch`** (contract
layer) means at least one arm came from a docblock or from a builtin's
declared return, so the claim is conditional on that declaration being
honest — the `realpath()` case above. **`type.maybe-argument-mismatch`**
(proof layer) means every arm came from a native declaration PHP itself
enforces:

```php
function shortHome(string|false $home, int $max): string
{
    return shorten($home, $max);
}
```

```
src/Paths.php:22:20: error[type.maybe-argument-mismatch]: argument $home to shorten() may not become string $path — $home is string|false, and its false arm raises a TypeError (strict mode)
```

Both reach `strict` and neither reaches `contracts`, because both make a
*may* claim. Note the mode in the message: the judgment runs under the calling
file's own `strict_types`. A `?string` into an `int` parameter fires in
coercive mode — the `null` arm breaks, a numeric string does not. In strict
mode *every* arm breaks, so whatever value arrives the call throws, and that is
the definite `type.argument-mismatch` on the default surface, unless the call
sits behind a condition Steins does not decide.

**Arguments to builtins are judged too**, on the same two ids and the same
relation. The parameter types come from your own PHP — Steins asks it, through
the sidecar, what `strlen`'s parameter is — so what you get is the signature
the engine that will run your code actually has, at your PHP's version, with
your extensions loaded:

```
$ steins check src/Paths.php
src/Paths.php:9:8: error[type.argument-mismatch]: argument 1 to strlen() cannot become string $string — proven TypeError (strict mode)
```

There is **one thing PHP itself spells differently** for a builtin, and Steins
follows it: passing `null` to a non-nullable scalar parameter of a builtin is
a *deprecation* in a coercive file and a `TypeError` only under
`declare(strict_types=1)`. So `strlen(null)` reports in a strict file and says
nothing in a coercive one — Steins has no deprecation finding, and claiming a
`TypeError` where PHP raises none would be a false positive.

Several positions stay silent on purpose, each because there is nothing to
judge rather than because nobody got to it: an untyped or `mixed` position
(`var_dump()`), a by-reference out-parameter (`preg_match()`'s third
argument), a variadic tail (`sprintf()`'s), a type the native relation does
not model anywhere — `array`, `iterable`, `callable`, `object`, a class name —
so `array_map('f', 'notanarray')` and `str_replace([], 1, 1)` say nothing, and
a named argument to a builtin. **Without a PHP** — `--no-php`, a sidecar that
cannot start, the browser playground before it boots — no builtin argument is
judged at all, because the only honest source is the engine itself.

One limit remains on the argument side: a `$o->prop` argument is not read.
`f($v)`, `f(g($x))`, `f($o->m())` and `f($a['k'])` all are.

**The same pair exists for `return`**, on the same rung and with the same
split: **`type.maybe-return-mismatch`** where every arm came from a native
declaration, **`phpdoc.maybe-return-mismatch`** where any arm came from a
docblock. It reads a returned *variable* against the enclosing function's
native return type, and it is where an object union finally gets an answer:

```php
<?php

declare(strict_types=1);

final class Ok {}
final class Err {}

function unwrap(Ok|Err $result): Ok
{
    return $result;
}
```

```
$ steins check --profile strict src/Result.php
src/Result.php:10:12: error[type.maybe-return-mismatch]: return value $result may not become Ok (return type of unwrap()) — $result is Ok|Err, and its Err arm raises a TypeError (strict mode)
```

An `instanceof` guard, an early `throw`, or any narrowing that deletes the
rejected arm discharges it, exactly as on the argument side. Two bounds worth
knowing: a class arm is judged only when the class can have **no subclass**
(`final`, or an enum) — an extensible class may have a subclass the return
type accepts, so Steins says nothing rather than guess — and only a plain
`return $variable;` is read, not `return g();` or `return $a['k']`.
A property `get` hook's body is judged against the property's own type, since
that is what PHP enforces there.

### `call.*` — calls that cannot complete

Seven ids, proof layer, default surface. The family splits into four
questions: is the receiver alive, is the name a string, does the target
exist, do the arguments bind.

**`call.on-null`** — the receiver is proven `null` on this path, so the call
is a guaranteed `Error`. Only a proven `null` fires. A value that merely
*might* be null stays silent, which is the single most common reason Steins
says nothing about code you expected it to flag (see the handbook's
[narrowing chapter](../handbook/03-narrowing-and-trust.md)).

```php
<?php

declare(strict_types=1);

function stamp(?DateTimeImmutable $at): string
{
    if ($at === null) {
        return $at->format('c');
    }

    return $at->format('c');
}
```

```
$ steins check src/OnNull.php
src/OnNull.php:8:16: error[call.on-null]: method call $at->format() — $at is proven null on this path — proven Error (Call to a member function on null)
```

**`call.non-string-method-name`** — a method name computed at run time
(`$o->{$n}()`, `$o?->{$n}()`, `$o->{$n}(...)`, `C::{$n}()`) that is provably no
string. PHP does not convert it: an object with a `__toString` is refused like
an `int` or an array, before the arguments run. Write `(string) $label`.

```php
<?php
final class Label
{
    public function __toString(): string
    {
        return 'title';
    }
}

final class Tag {}

function render(object $view, Label $label): mixed
{
    return $view->{$label}();
}

function read(object $view, Label $label, Tag $tag): array
{
    return [$view->{$label}, $view->{$tag}];
}
```

```
$ steins check src/View.php
src/View.php:14:20: error[call.non-string-method-name]: dynamic method name is proven Label, not a string — proven Error (Method name must be a string; a Stringable is not converted)
src/View.php:19:38: error[string.non-stringable]: object of class Tag in a dynamic property name — hierarchy fully enumerated (Tag), no __toString, not Stringable: PHP raises "Error: Object of class Tag could not be converted to string"
```

A property name **is** converted, and so is the name in `$$n`. There an object
without a `__toString` is `string.non-stringable`, and an array is
`string.array-conversion`, in a write, an `isset` or an `unset` as in a read. The
evidence is a proven value or a native type; a `@param` alone is not enough. Drop
`final` from `Tag` and its finding goes, because a subclass may add a
`__toString`.

**`call.undefined-method`** and **`call.undefined-function`** — the target
does not exist. Absence is hard to prove, and the tail tells you what closed
it: a fully enumerated hierarchy with no `__call` for the method, and the
live PHP's own answer for the function.

```php
<?php

declare(strict_types=1);

final class Mailer
{
    public function send(string $to): void {}
}

$mailer = new Mailer();
$mailer->sendMail("ops@example.com");

echo str_slugify("Hello World");
```

```
$ steins check src/Absence.php
src/Absence.php:11:1: error[call.undefined-method]: call to undefined method Mailer::sendMail() — hierarchy fully enumerated (Mailer), no __call
src/Absence.php:13:6: error[call.undefined-function]: call to undefined function str_slugify() — not defined in the project, not on PHP 8.5.8 (70 extensions)
```

`70 extensions` is not a static table. Steins asked the PHP on your `PATH`.
Run with `--no-php` and this family goes quiet, because the sound subset
cannot rule out an extension homonym.

**`call.too-few-arguments`** and **`call.unknown-named-argument`** — the
arguments do not bind. Both need a uniquely resolved target.

```php
<?php

declare(strict_types=1);

function schedule(string $job, int $delay): void {}

schedule("reindex");
schedule(job: "reindex", timeout: 30);
```

```
$ steins check src/Arity.php
src/Arity.php:7:1: error[call.too-few-arguments]: too few arguments to schedule(): 1 passed, 2 required — provable ArgumentCountError
src/Arity.php:8:1: error[call.unknown-named-argument]: unknown named argument $timeout to schedule() — no parameter $timeout, provable Error
```

**`call.too-many-arguments`** fires for an *internal* non-variadic function
only (`strlen("a", "b")`, `session_id(1, 2)`): extra arguments to a userland
function are silently ignored by PHP, so they are never a finding. The
signature is read from the PHP that runs the analysis, so the id is silent
under `--no-php`, with a skewed PHP, or beside a runtime-redefinition
extension. The same reflection gives `call.too-few-arguments` for internal
functions (`strlen()`), for the methods and constructors of an engine class
(`new DateTimeZone()`), and for a callback an invoking builtin provably runs
with too few arguments (`array_map(fn($a, $b) => 1, [1])`).

### `class.*` — a class name that resolves to nothing

`class.undefined`, proof layer, default surface, fires wherever a missing class-like
actually breaks the program: `new`, a static call, a class-constant or
static-property fetch (fatal `Error`); `extends`, `implements` and `use
<Trait>` (fatal at class load); `catch (X $e)` (the handler is silently
dead); and a parameter, return or property native type declaration
(`TypeError` on the first typed use — nullable, union and intersection
declarations report once per named arm). It stays silent where PHP does not
break: `instanceof` evaluates `false`, `X::class` is a plain string,
`self`/`static`/`parent` and the built-in type keywords are not class names,
and a docblock is a comment (a class named there is
[`phpdoc.undefined-class`](#phpdocundefined-class--a-docblock-names-a-class-that-does-not-exist)).
Like the absence ids above, it needs the sidecar.

```php
<?php

declare(strict_types=1);

namespace App;

$client = new QueueClient();
```

```
$ steins check src/Queue.php
src/Queue.php:7:15: error[class.undefined]: reference to undefined class App\QueueClient — not defined in the project, not on PHP 8.5.8 (70 extensions)
```

The family also holds three ids for a class PHP refuses to load:
`class.abstract-unimplemented`, `class.extends-final` and
`class.trait-property-conflict`. They need no sidecar for the classes your
project declares. The last one reports a property that a class takes from two
traits, or from a trait and its own body, whose declarations do not agree:

```php
<?php

namespace App;

trait HasId { protected int $id; }
trait HasUuid { protected string $id; }

final class User
{
    use HasId;
    use HasUuid;
}
```

```
$ steins check src/User.php
src/User.php:8:13: error[class.trait-property-conflict]: class App\User takes property $id from trait App\HasId and from trait App\HasUuid, and their types differ (int, string) — fatal when the class is loaded
```

PHP compares the visibility, `static`, `readonly`, the type and the default
value, so give the two the same declaration, or keep the property in one of
them. `insteadof` does not help: it chooses between methods only.

### `offset.*` — array reads that do not land

Four ids, split across two layers and three profile rungs. This is the one
family where reading the layer matters, because two ids prove things about
*values* and two prove things about *declarations* (ADR-0062).

**`offset.missing`** and **`offset.on-unsupported`** are proof layer, on the
default surface. Steins folded the container itself, so it knows the keys.

```php
<?php

declare(strict_types=1);

function host(): string
{
    $config = ['host' => 'localhost', 'port' => 5432];

    return $config['hostname'];
}

function port(): int
{
    $port = 5432;

    return $port['host'];
}
```

```
$ steins check src/Offsets.php
src/Offsets.php:9:12: error[offset.missing]: offset 'hostname' provably missing — $config is ['host' => 'localhost', 'port' => 5432] on this path; reads null with "Undefined array key "hostname""
src/Offsets.php:16:12: error[offset.on-unsupported]: offset read on $port — provably int; reads null with "Trying to access array offset on int"
```

Destructuring is a different operation from a plain read, and
`offset.on-unsupported` follows PHP's own rule for it. `[$x] = $port;`
on a `null` is silent on every version. On an `int`, `float`, `bool` or
`string` it warns `Cannot use int as array` from PHP 8.5 only, so Steins
reports it only when the whole analysed PHP range is 8.5 or later: the
`require.php` (or `config.platform.php`) floor when `composer.json`
declares one, else the version of the PHP that Steins runs. A range that
admits 8.4, such as `^8.1`, is silent. A PHP that Steins runs outside the
declared range silences the whole `offset.*` proof family, so `>=8.5`
under an 8.4 PHP reports nothing.

**`offset.undeclared`** and **`offset.maybe-missing`** are contract layer.
The evidence is your docblock rather than a folded value, so the claim is
conditional on the declaration being true — which is exactly why they are
not proof-layer findings. `offset.undeclared` reaches the `contracts` rung;
`offset.maybe-missing` reaches only `strict`.

```php
<?php

declare(strict_types=1);

/** @param array{host: string, port?: int} $dsn */
function scheme(array $dsn): string
{
    return $dsn['scheme'];
}

/** @param array{host: string, port?: int} $dsn */
function port(array $dsn): int
{
    return $dsn['port'];
}
```

```
$ steins check --profile contracts src/Shape.php
src/Shape.php:8:12: error[offset.undeclared]: offset 'scheme' is outside the declared shape — $dsn is non-empty-array{host: string, port?: int}, which cannot carry the key; reads null with "Undefined array key "scheme""
```

```
$ steins check --profile strict src/Shape.php
src/Shape.php:8:12: error[offset.undeclared]: offset 'scheme' is outside the declared shape — $dsn is non-empty-array{host: string, port?: int}, which cannot carry the key; reads null with "Undefined array key "scheme""
src/Shape.php:14:12: error[offset.maybe-missing]: offset 'port' may be missing — $dsn is non-empty-array{host: string, port?: int}, which declares the key optional, and no guard on this path discharges it; reads null with "Undefined array key "port""
```

A guard discharges `offset.maybe-missing`. Wrap the read in
`isset($dsn['port'])` or `array_key_exists('port', $dsn)`, or put it behind
`??`, and the finding goes away on that path. `strict` is the stage that
asks you to prove presence instead of assuming it.

### `property.*` — a read that finds no value

**`property.uninitialized`** — a typed property with no default holds nothing after
`new`, and reading it is an `Error`, not a `null`. Proof layer, default surface.

```php
<?php

declare(strict_types=1);

final class User
{
    public string $name;
    public int $visits = 0;
}

function greeting(): string
{
    $user = new User();
    $user->visits = 1;

    return 'Hello, ' . $user->name;
}
```

```
$ steins check src/User.php
src/User.php:16:24: error[property.uninitialized]: read of $user->name before it holds a value — the property is typed and has no default, the constructor does not write it, and nothing since the `new` has — proven Error (Typed property User::$name must not be accessed before initialization)
```

Steins reports it where the `new` is in the same function, the constructor (if there
is one) only assigns other properties and calls no code of yours, and nothing touched the object in between except reads
and assignments of its declared properties. A method call, a copy, a pass to
another function or a write on any path keeps it silent, and so does an `isset`,
an `empty` or a `??` on the object. A `__get` does not help: PHP asks it only for
a property that was `unset()`. Write a default, or set the property in the
constructor.

### `readonly.*` — a second write to a readonly property

One id, proof layer, default surface. Two proven writes on one path are a
guaranteed `Error`, including inside the constructor that made the first.

```php
<?php

declare(strict_types=1);

final class Order
{
    public function __construct(public readonly int $id)
    {
        $this->id = 7;
    }
}
```

```
$ steins check src/Readonly.php
src/Readonly.php:9:9: error[readonly.reassigned]: Cannot modify readonly property Order::$id — proven Error
```

### `phpdoc.*` — declared contracts you wrote in a docblock

Contract layer, `contracts` rung (one member opts up to `strict`; the section
says so where it does). PHP does not enforce PHPDoc at runtime, so nothing here
breaks your program. What breaks is the promise the docblock makes to every
reader and every tool downstream.

The acceptance relation is stricter than the runtime one. `"60"` satisfies a
native `int` parameter under coercive mode and never satisfies a
`@param int` — the docblock says the value *is* an int, and a numeric string
is not (ADR-0030,
[contract-types.md](../type-specification/contract-types.md)).

```php
<?php

declare(strict_types=1);

final class Session
{
    /** @var int */
    public $ttl = 60;

    /** @return int */
    public function remaining()
    {
        return "30";
    }
}

/** @param int $seconds */
function extend($seconds): void {}

$session = new Session();
$session->ttl = "60";
extend("60");
```

```
$ steins check --profile contracts src/Contract.php
src/Contract.php:13:16: error[phpdoc.return-mismatch]: return value "30" violates declared @return int of Session::remaining() — declared contract violation
src/Contract.php:21:1: error[phpdoc.property-mismatch]: value "60" assigned to property Session::$ttl violates declared @var int — declared contract violation
src/Contract.php:22:8: error[phpdoc.param-mismatch]: argument "60" to extend() violates declared @param int $seconds — declared contract violation
```

**`phpdoc.undefined-method`** is the family's fourth id and a different
shape: a method call whose receiver type comes from a `@param` rather than
from a folded value. Absence is proven under descendant closure, so an open
class with a subclass that defines the method stays silent.

```php
<?php

declare(strict_types=1);

final class Clock
{
    public function now(): int
    {
        return 0;
    }
}

/** @param Clock $clock */
function stamp($clock): int
{
    return $clock->currentTime();
}
```

```
$ steins check --profile contracts src/Receiver.php
src/Receiver.php:16:12: error[phpdoc.undefined-method]: call to undefined method Clock::currentTime() — declared receiver $clock narrowed to {Clock}, hierarchy and descendants fully enumerated, no __call
```

Write the same declaration natively and the finding changes id. A native
`Clock $clock` parameter is enforced by PHP itself — the call either passes a
`Clock` or has already thrown a `TypeError` — so the absence is proven, not
merely asserted, and the finding is `call.undefined-method` on the **default**
surface:

```php
function stamp(Clock $clock): int
{
    return $clock->currentTime();
}
```

```
$ steins check src/Receiver.php
src/Receiver.php:16:12: error[call.undefined-method]: call to undefined method Clock::currentTime() — declared receiver $clock narrowed to {Clock}, hierarchy and descendants fully enumerated, no __call, no @method/@property/@mixin
```

One `@param`-derived arm anywhere in the receiver's type is enough to put the
finding back on `phpdoc.undefined-method` and back behind `--profile contracts`:
the id follows the weakest premise the claim rests on. The evidence wording is
the same either way, so `declared receiver $x` in a `call.undefined-method`
message is how you tell this lane's findings from the exact-receiver ones.

A receiver type may also hold arms that are not classes. `null`, a scalar or an
array has no methods, so calling one on it throws the same `Error`, and the
finding is reported when every arm fails. The end of the message names those
arms (here with the docblock gone):

```php
function stamp(?Clock $clock): int
{
    return $clock->currentTime();
}
```

```
$ steins check src/Receiver.php
src/Receiver.php:15:12: error[call.undefined-method]: call to undefined method Clock::currentTime() — declared receiver $clock narrowed to {Clock|null}, hierarchy and descendants fully enumerated, no __call, no @method/@property/@mixin; every other arm is an Error (Call to a member function on null)
```

`$clock?->currentTime()` is silent, because a `null` receiver is fine there. `?->`
does not excuse a scalar, so `Clock|int $clock` is reported either way. When the
type has no class in it at all (`?int $count`), the finding is `call.on-non-object`.

**`phpdoc.maybe-undefined`** is the fifth, and the one that is about a
*binding* rather than a value. In a top-level script, `/** @var \DateTime|unset
$x */` says `$x` is either a `\DateTime` or **not defined at all** — the
included-partial idiom, where the file is handed its variables by whatever
included it. Steins reports nothing about presence in a top-level script
otherwise, and deliberately: an included file inherits the includer's symbol
table, so nothing in the text can claim a name is absent. The `unset` member is
you saying it, so it is you who lifts that silence, for that name only.

```php
<?php

/** @var \DateTime|unset $date */
echo $date->format('Y-m-d');

/** @var \DateTime|unset $other */
if (isset($other)) {
    echo $other->format('Y-m-d');
}
```

```
$ steins check --profile contracts view.php
view.php:4:6: error[phpdoc.maybe-undefined]: $date is declared \DateTime|unset and may be undefined at this read — guard it with isset($date) or give it a default
```

Everything that makes the read safe discharges it, from the point it appears:
`isset($x)` on its true branch, `!isset($x)` or `empty($x)` on their false
branches (an early `return` included), `$x ?? $default`, `$x ??= $default`, an
assignment, and the defaulting idiom `if (!isset($x)) { $x = …; }`. A guard
through a chain reaches its root, so `if (!isset($x['k'])) { return; }` guards
`$x`. Inside the guard the type is plain `\DateTime` — the `unset` member
carries no value — so member resolution is unchanged, and the guard is never
reported as redundant.

An `include`, `require`, `extract`, `compact`, `get_defined_vars`, `eval` or
`$$name` **ends** the claim rather than blanking the file: reads before it are
still judged, reads after it are not, because from there the symbol table is no
longer readable from the text.

The id sits on the `contracts` profile, with the rest of the `phpdoc.*` family:
its premise is your own declaration, not something Steins proved, so it is a
finding you asked for by writing the tag. A bare `steins check` stays silent on
it.

#### Where `unset` is accepted but means nothing

You may write the word in any phpdoc position, and it is never read as a class
anywhere — a `@param \DateTime|unset $d`, a `@return \DateTime|unset`, a property
`@var \DateTime|unset`, an inline `@var \DateTime|unset $this->p` and a nested
`array<int, unset>` all lower to the pseudo-type and produce no
type-resolution finding. What they do **not** carry is the definedness claim
above: "undefined" has no subject in those positions, because a parameter is
always bound by the call, a function returns a value or does not return, and a
property slot exists whenever the object does. The member is dropped from the
value arms and everything else behaves exactly as the same declaration without
it — `@param \DateTime|unset $d` accepts and refuses precisely what
`@param \DateTime $d` accepts and refuses, and the message quotes your spelling
so you can see which declaration was violated.

Inside a function, a method or a closure, an inline `@var \DateTime|unset $x`
is likewise inert for this id — but the *proof*-layer pair is not. A local
nothing binds still reports `variable.undefined`, and one bound on only some
paths still reports `variable.maybe-undefined` at `--profile strict`: a
docblock cannot manufacture a binding the body proves absent, and it does not
silence one either. An arrow function's body keeps its own silence, unchanged.

`steins transform phpdoc-to-native` will not promote a `T|unset` `@param` to a
native declaration. There is no native syntax for "the argument may not be
there", so the rewrite would delete what you wrote; the transform refuses it as
`type-not-natively-representable`.

#### `phpdoc.undefined-class` — a docblock names a class that does not exist

**`phpdoc.undefined-class`** — a class, interface, trait or enum that a docblock
type names and that exists neither in your project nor in the PHP that analyses
it. It is read in the tags that declare members on a class-like: `@mixin`, the
type of `@property`, `@property-read` and `@property-write`, and the return and
parameter types of `@method`. The other docblock positions are not read yet.

```php
<?php

declare(strict_types=1);

namespace App;

/** @mixin QueryBuidler */
final class Users {}
```

```
$ steins check --profile contracts src/Users.php
src/Users.php:7:5: error[phpdoc.undefined-class]: `@mixin` names undefined class App\QueryBuidler — not defined in the project, not on PHP 8.5.8 (70 extensions)
```

It asks what [`class.undefined`](#class--a-class-name-that-resolves-to-nothing)
asks, and goes quiet where that does: without the sidecar, under a dynamic
`include`, or in a branch a `class_exists` guard proves dead. A name is resolved
in the file's namespace and imports, so `@property DateTime $at` in a namespace
without `use DateTime;` is reported. A `@template` name, a type alias this or an
earlier docblock of the file declares or imports, and every type keyword are not
class names, and a tag that does not parse is skipped. A name in all capitals may
be a constant (`int<0, PHP_INT_MAX>`), so it is reported only as the target of
`@mixin`, before `<…>`, or before `::`. A class of an extension the analysing PHP
lacks is reported unless Steins' own catalog has it. An alias declared in another
tool's configuration file is unknown to Steins: declare it in the docblock, or
carry the finding in the baseline.

The tag keeps its other effect either way: a class with any of these tags may
have members Steins cannot see, so calls on it are not reported as undefined.

#### `phpdoc.unknown-vocabulary` — a type name that denotes nothing

**`phpdoc.unknown-vocabulary`** — a phpdoc type name containing a `-` that
Steins does not recognize as type vocabulary.

```
src/Order.php:12:5: error[phpdoc.unknown-vocabulary]: `non-empy-string` is not type vocabulary — a class name cannot contain `-`, so the name denotes nothing
```

Normally an unrecognized type name buys silence, because Steins cannot rule out
that it is a class it has not indexed, a `@template` parameter, or a
`@phpstan-type` alias. **A hyphenated name can be none of those.** PHP's
compiler rejects `-` in a class, interface, trait or enum name, so no such class
can exist to be found, and a hyphenated `@template` or `@phpstan-type` name is
refused rather than declared (ADR-0091 §4.1). Only two possibilities are left —
you misspelled a keyword, or you wrote vocabulary from a tool Steins does not
model — and neither says anything false about your program, which is why this
one can report where its unhyphenated cousin cannot.

**Nothing is rejected because of it.** The name still means "unknown", so the
annotation accepts every value it always accepted; the finding is the *only*
consequence. That is the fix for the older behavior, where `@param
non-empy-string $s` was read as a reference to a class named `non-empy-string`
and then refused every string you passed it.

Steins knows the whole vocabulary it implements plus the spellings it recognizes
without enforcing — `int-mask-of`, `properties-of`, `key-of`, `int-range`,
`non-empty-string`, the `…-string` grid, and the rest — so none of those ever
reports. If your project uses a hyphenated spelling from a tool Steins has not
modeled, the finding is telling you the truth (Steins does not know that type),
and a baseline entry or `@steins-ignore` is the way to carry it.

### `throw.*` — `@throws` envelopes

Three ids, contract layer. An unannotated function is never envelope-checked;
writing `@throws` is what opts a declaration in (ADR-0040).

**`throw.undeclared`** is the one id with a *facet*: `origin`, either
`direct` (the exception is thrown in the annotated body itself) or
`propagated` (it escapes through a call). The `throws-direct` profile
surfaces only the direct ones — the high-signal subset, where the docblock
is wrong about the method you are reading.

```php
<?php

declare(strict_types=1);

final class Importer
{
    /** @throws LogicException */
    public function run(): void
    {
        throw new RuntimeException('disk full');
    }

    /** @throws LogicException */
    public function runAll(): void
    {
        $this->run();
    }
}
```

```
$ steins check --profile throws-direct src/Throws.php
src/Throws.php:10:9: error[throw.undeclared]: RuntimeException can escape Importer::run() but is not declared (@throws LogicException) — proven escape
```

```
$ steins check --profile contracts src/Throws.php
src/Throws.php:10:9: error[throw.undeclared]: RuntimeException can escape Importer::run() but is not declared (@throws LogicException) — proven escape
src/Throws.php:10:9: error[throw.undeclared]: RuntimeException can escape Importer::runAll() but is not declared (@throws LogicException) — proven escape
```

Both findings point at the same `throw` statement, and the escaping function
named in the message is what distinguishes them. `contracts` added the
propagated one. Only proven escapes report — a `Maybe` escape, or a class
whose hierarchy Steins cannot fully resolve, stays silent.

**`throw.maybe-undeclared`** is the strict-floor sibling of `throw.undeclared`,
and it is on the `strict` rung only: a bare `check` and `contracts` print
nothing new. `throw.undeclared` reports an escape Steins *proved*; a body whose
throw set is marked `…?` in `steins annotate` is silent there, because an
unknown is not an escape. This id names the unknowns, so the silence is a
choice you can inspect rather than a hole. It fires on the declarations
`throw.undeclared` already judges, once per site and gap kind (the kind's
spelling, such as `dynamic-callee` or `declared-receiver`, is in the message),
and once per call into a project function that is itself `…?` and declares no
`@throws` of its own.

```php
<?php

declare(strict_types=1);

final class Importer
{
    /** @throws RuntimeException */
    public function run(callable $step): void
    {
        $step();
    }
}
```

```
$ steins check --profile strict src/Gap.php
src/Gap.php:10:9: error[throw.maybe-undeclared]: what can be thrown at this site is unbounded (dynamic-callee: the callee is computed at run time), but Importer::run() declares only @throws RuntimeException
```

It is deliberately loud on real code: on the public corpus about four in five
declarations that spell `@throws` have a `…?` throw set. Three things quiet it,
and nothing else does. A declared `@throws \Throwable` is the top envelope and
is never judged. A call to an enveloped function is owed to that function's own
finding, not repeated at every caller. A site under a `catch (\Throwable)` is
caught. The rest is yours to calibrate: a plugin that declares what a
dynamic call provides, a `@steins-ignore throw.maybe-undeclared` with its
reason, or the baseline. Because the id is strict-floor, `contracts` keeps its
meaning.

**`throw.liskov-widened`** fires when an override declares a checked
exception the abstraction does not, and only when both sides declare
`@throws`.

```php
<?php

declare(strict_types=1);

abstract class Job
{
    /** @throws LogicException */
    abstract public function run(): void;
}

final class ImportJob extends Job
{
    /** @throws RuntimeException */
    public function run(): void {}
}
```

```
$ steins check --profile contracts src/Liskov.php
src/Liskov.php:14:21: error[throw.liskov-widened]: RuntimeException is declared thrown by ImportJob::run() but Job::run() (its abstraction) declares only @throws LogicException — Liskov widening
```

### `effect.*` — effect envelopes

Five ids in two layers. Effects are the second dimension Steins infers, and
the handbook's [effects chapter](../handbook/04-effects.md) is the tour.

**`effect.envelope-exceeded`** and **`effect.liskov-widened`** are contract
layer, `contracts` rung. The first judges a body against its own
`#[\Steins\Pure]` or `#[\Steins\Effect(...)]` declaration; the second judges
an override against the abstraction's declaration. Implementations may be
purer, never less pure.

```php
<?php

declare(strict_types=1);

abstract class Formatter
{
    #[\Steins\Pure]
    abstract public function format(string $line): string;
}

final class EchoFormatter extends Formatter
{
    public function format(string $line): string
    {
        echo $line;

        return $line;
    }
}

#[\Steins\Pure]
function slugify(string $line): string
{
    echo $line;

    return $line;
}
```

```
$ steins check --profile contracts src/Effects.php
src/Effects.php:13:21: error[effect.liskov-widened]: EchoFormatter::format() has proven effect output but Formatter::format() (its abstraction) is declared #[\Steins\Pure] — Liskov effect widening
src/Effects.php:24:5: error[effect.envelope-exceeded]: echo has effect output, but slugify() is declared #[\Steins\Pure]
```

**`effect.maybe-envelope-exceeded`** is the strict-floor sibling of
`effect.envelope-exceeded`, on the `strict` rung only. The definite id judges
what inference *proved*, so a declared-pure body that calls something Steins
cannot resolve (`{…?}` in `steins annotate`) is silent there. This id names
that call, so "declared pure, but the body runs something the analyzer cannot
see" has somewhere to surface. It fires on the declarations the definite id
judges, excluding the top envelope (a bare `@phpstan-impure`), once per site
and gap kind, and once per call into a project function that is itself `…?`
and carries no envelope of its own.

```php
<?php

declare(strict_types=1);

#[\Steins\Pure]
function apply(callable $f, string $line): string
{
    return $f($line);
}

/**
 * @pure-unless-callable-is-impure $f
 */
#[\Steins\Pure]
function applyChecked(callable $f, string $line): string
{
    return $f($line);
}
```

```
$ steins check --profile strict src/Gap.php
src/Gap.php:8:12: error[effect.maybe-envelope-exceeded]: effects at this site are unbounded (dynamic-callee: the callee is computed at run time), but apply() is declared #[\Steins\Pure]
```

`applyChecked()` is silent: the tag says the function is pure unless the
callable bound to `$f` is impure, and the call sites decide that. It holds only
on a free function, for a by-value parameter with no default that nothing
rebinds; a caller that passes its own `callable` through (`applyChecked($c)`)
does not decide it, and is named at the call. The typed spelling
`@param pure-callable $f` is **not** a discharge: the check that guards its call
sites proves a closure impure, and says nothing about a string or an array
callable that would run the same code. The other discharges are an interop
envelope whose imported bound fits the declaration's, a call to a function with an
envelope of its own that fits this one's, and a call or receiver the project's
tolerated-effects policy attributes to a tolerated label. A missing catalog row
(`no-effect-row`) is *not* discharged: it is the analyzer's own coverage hole.
The ids add findings at `strict` and change no exhaustiveness bit, no tag
`effects-envelope` writes, and no other id; `steins annotate`'s text margin lists them
beside the other strict ids, with its `…?` marker and gap kinds unchanged.

**`effect.unknown-label`** is mechanics, and prints in every profile
including a bare `check`. A typo'd label silently disables the envelope that
contains it, which is the rot the mechanics layer exists to catch.

```php
<?php

declare(strict_types=1);

#[\Steins\Effect('io.netwrok')]
function fetch(string $url): string
{
    return $url;
}
```

```
$ steins check src/Label.php
src/Label.php:5:3: error[effect.unknown-label]: unknown effect label 'io.netwrok' in #[\Steins\Effect] on fetch()
```

**`effect.interop-unknown-label`** is the same mistake made in one of
PHPStan's purity tags instead — and it is contract layer, `contracts` rung,
because a docblock is not Steins' own syntax. The reading rule is the one
[the interop
spec](../type-specification/phpdoc-effects-interop.md#unknown-labels)
describes: a label Steins does not recognize makes the **whole tag**
unspecified, so `/** @phpstan-impure io.netwrok */` quietly bounds nothing. This
id is what stops that from being silent.

It fires only where something says the token was *meant* as a label: it is
close to a real one, another member of the same list is a real one, it has two
or more dot segments, or it is a spelling Steins retired. A one-word note —
`/** @phpstan-impure database */`, which current PHPStan discards and which
therefore appears in real docblocks — matches none of those and never reports,
on any profile. That silence is a promise, not an oversight.

The migration case is the one most projects meet first. `output` was retired
for `io.output.buffer` / `writes-global.headers` / `io.output`, and `output` →
`io.output` is three edits — too far for a "did you mean", which is why the
replacement is written out instead:

```php
<?php

declare(strict_types=1);

final class Renderer
{
    /** @phpstan-impure output */
    public function render(string $line): void
    {
        echo $line;
    }

    /** @phpstan-impure io.netwrok */
    public function fetch(string $url): string
    {
        return file_get_contents($url);
    }
}
```

```
$ steins check --profile contracts src/Renderer.php
src/Renderer.php:8:21: error[effect.interop-unknown-label]: unknown effect label 'output' in @phpstan-impure on Renderer::render() — the whole tag reads as unspecified and bounds nothing; 'output' was retired, so write io.output.buffer for echo-shaped code, writes-global.headers for header()/setcookie(), or the umbrella io.output
src/Renderer.php:14:21: error[effect.interop-unknown-label]: unknown effect label 'io.netwrok' in @phpstan-impure on Renderer::fetch() — the whole tag reads as unspecified and bounds nothing; did you mean 'io.network'?
```

A bare `steins check` prints neither: enabling envelope enforcement is what
turns on the check that keeps enforcement honest. Being contract layer, it is
also suppressable — `@steins-ignore effect.interop-unknown-label`, or a
baseline entry — which is what a codebase halfway through a rename needs.

### `statement.*` — a statement that does nothing

Two ids, proof layer, on the default surface.

**`statement.no-effect`** reports a call written as a statement whose result is
unused and whose callee, *at that call*, is proven to do nothing anyone can
observe. The proof, not the name, is what fires it — there is no curated list
of "side-effect-free functions" anywhere in Steins — and the things that must
hold are spelled out in
[ADR-0096](../adr/0096-discardable-effects-and-dead-statements.md): the callee
is one of PHP's own functions with an effect summary the catalog has, every
effect it proves is a discardable read (`reads-global`, `nondeterministic.time`), it has no throw row, and every argument is a literal of exactly
the type the parameter declares.

```php
<?php

declare(strict_types=1);

function summarize(string $line): int
{
    strlen('x');
    time();

    return strlen($line);
}
```

```
$ steins check src/summarize.php
src/summarize.php:7:5: error[statement.no-effect]: `strlen()` has no effect anything can observe and its result is unused — the statement does nothing
src/summarize.php:8:5: error[statement.no-effect]: `time()` has no effect anything can observe and its result is unused — the statement does nothing
```

`time();` is the line worth looking at. It is *impure* — it reads the clock —
so a tool that gates this family on a per-function "has side effects" boolean
must stay silent on it. Steins knows *which* effect it is, and reading the clock
and then throwing the value away is dead code all the same.

The literal-argument bar is the other line worth looking at. `strlen('x');`
reports and `strlen($line);` does not, and the difference is not caution: the
catalog knows `strlen` is pure *given the arguments it accepts*, and `$line`
could be anything — an object with a `__toString` that logs, say. A literal
is exactly what it looks like, so what the catalog says about the name is what
happens at the call.

Shapes that are silent, each for a reason you can check:

- **A draw from the random number generator.** `rand();`, `mt_rand();`,
  `shuffle($a);` and `uniqid();` are silent. A discarded draw is not dead: it
  advances the seeded generator, so `mt_srand(42); rand(); mt_rand();`
  and `mt_srand(42); mt_rand();` return different numbers.
  `nondeterministic.random` is therefore not a discardable effect (ADR-0096 §2).
  `random_int(1, 10);` and `random_bytes(4);` were already silent on their throw
  rows.
- **A throwing callee.** `random_int(1, 10);` can raise a `ValueError`, and a
  bare call may be exactly how a program asserts something — with the throw as
  the result. Steins reads the callee's throw row, so this is answered per
  function rather than by a list of names that look like assertions. The row is
  per name: `str_repeat('a', 3);` is silent because `str_repeat` can throw on a
  negative count, not because that call does.
- **An argument that is not a literal, or not exactly of the declared type.**
  `strlen($s);`, `strlen(PHP_EOL);`, `array_filter($paths, 'unlink');`,
  `json_encode($m, JSON_THROW_ON_ERROR);` and `count($countable);` are all
  silent, and so are `strlen(null);` and `array_merge([], 'string');` in either
  `strict_types` mode — a coercion, a deprecation or a `TypeError` is something
  the statement observably does.
- **A call another check has already proven throws.** A `type.argument-mismatch`
  on the line is the finding; `statement.no-effect` never fires beside it.
- **A callee it cannot see all of.** `ob_start();` carries no effect colour at
  all, and unknown effects are not absent effects. A few catalogued-pure names
  are refused for a reason of the same kind: a literal call to `json_encode`,
  `preg_split`, `bindec`, `trim` or `idate` can still raise a warning or write
  engine state that no catalog row records, and `implode`, `join`, `strtr` and
  `substr_replace` can throw a `TypeError` on a shape their declared parameter
  types admit. An array literal counts as a literal only where the parameter
  is declared `array`, so `strval([1]);` — a warning — is silent too.
- **A call that mutates.** `sort($rows);` is written for what it does to
  `$rows`, and `fgets($handle);` advances the stream — both are excluded from
  the discardable set on purpose.
- **A method call, and a call to your own code.** `$repo->save($x);` and
  `myHelper($x);` are both out of scope in this release.

Being proof layer it is red on sight, and like every proof id it is
suppressable — `@steins-ignore statement.no-effect`, or a baseline entry.

**`statement.result-discarded`** is the mirror case: a call written as a
statement whose callee carries PHP 8.5's `#[\NoDiscard]`, so PHP warns that its
return value is thrown away. It reports only when every PHP the analysis is about
is 8.5 or newer, and only where the call reaches one declaration: your own
function, a static call, or a method on an object whose exact class is known
(`$d = new DateTimeImmutable(); $d->modify('+1 day');` reports, from the running
PHP's own reflection). The attribute is not inherited, so a call through a
parameter typed with a non-final class stays silent. `(void) f();` is PHP's
opt-out and is silent, and so is an assigned, echoed or returned result. Under
`warning-handler = "null"` the warning changes nothing, so the id is silent there
(ADR-0096's 2026-12-08 amendment).

### `untyped.*` — the type declarations you have not written yet

Six ids, contract layer. This family is the odd one out: every other family
reports a claim that *disagrees* with your code, and this one reports a claim
your code never makes. It answers one question — how much untyped surface is
left, and where — which is the question a modernization project actually has.

Five of the six are on `contracts`. The sixth is on `pedantic` and nothing
else; that split is the family's whole design and is explained below.

A type written **anywhere** counts. A native declaration types the subject, a
docblock claim types it, and a claim that turns out to be *wrong* still types
it — a wrong claim is `phpdoc.*`'s finding, never this family's. Steins
reads `@param` / `@return` / `@var` and their `@phpstan-` and `@psalm-`
prefixed spellings alike.

```php
<?php

declare(strict_types=1);

final class Registry
{
    const DEFAULTS = ['retries' => 3];

    public $cache;

    /** @var array */
    public array $entries = [];

    public function put($key, array $rows)
    {
        $this->entries[$key] = $rows;
    }
}
```

```
$ steins check --profile contracts src/Untyped.php
src/Untyped.php:9:5: error[untyped.property]: property Registry::$cache has no type — no native type and no `@var`
src/Untyped.php:12:5: error[untyped.iterable-value]: property Registry::$entries is an iterable with no value type — write `array<T>`, `T[]`, `list<T>` or an array shape
src/Untyped.php:14:21: error[untyped.return]: Registry::put() has no return type — no native return type and no `@return`
src/Untyped.php:14:25: error[untyped.parameter]: parameter $key of Registry::put() has no type — no native type and no `@param`
src/Untyped.php:14:31: error[untyped.iterable-value]: parameter $rows of Registry::put() is an iterable with no value type — write `array<T>`, `T[]`, `list<T>` or an array shape
```

**`untyped.parameter`** — a parameter with no native type and no `@param`.
Variadic (`...$args`) and by-ref (`&$x`) spellings still name the parameter.
A promoted constructor parameter reports here and *only* here: one
declaration, one finding.

**`untyped.return`** — no native return type and no `@return`.
`__construct` and `__destruct` are excluded by construction, since PHP
forbids a return type on either — their silence is a language rule, not
information withheld.

**`untyped.property`** — no native type and no `@var` on the declaration.
Each item of `public $a, $b;` is its own subject, and one `@var` above the
declaration types them both.

**`untyped.iterable-value`** — a native `array` or `iterable` whose docblock
never states the *value* type. `array` is a real type, so the plain parameter
and property arms stay quiet; this id is the one that asks what is inside.
`array<T>`, `T[]`, `list<T>`, `iterable<T>` and an array shape all answer it.

**`untyped.generics`** — a docblock type naming a class that declares
`@template` parameters, written without type arguments.

```php
<?php

declare(strict_types=1);

/** @template T */
final class Collection {}

final class Report
{
    /** @param Collection $rows */
    public function render(Collection $rows): void {}
}
```

```
$ steins check --profile contracts src/Generics.php
src/Generics.php:11:28: error[untyped.generics]: parameter $rows of Report::render() names the generic class Collection without type arguments — it declares `@template T`
```

**`untyped.class-constant`** — a class constant with no native (PHP 8.3)
constant type and no `@var`. **This one is on `pedantic`, not `contracts`.**
A constant is inherently static: its initializer is a constant expression, so
`const DEFAULTS = ['retries' => 3];` has exactly the type it would have with
the declaration written out. Nothing is withheld, which is not true of any
other arm — a parameter, property or return with no type is `mixed`, and the
analyzer has to guess. Inheritance can still overwrite a constant with a
differently shaped value, and Steins takes that risk knowingly rather than
asking you for a declaration that buys it nothing.

So Steins does not ask. A team that wants every constant annotated does,
and says so by name:

```
$ steins check --profile pedantic src/Untyped.php
src/Untyped.php:7:11: error[untyped.class-constant]: class constant Registry::DEFAULTS has no type — no native type and no `@var`
src/Untyped.php:9:5: error[untyped.property]: property Registry::$cache has no type — no native type and no `@var`
...
```

Enum cases are never subjects — a case's type *is* its enum. An enum's
ordinary constants still are.

This family is what the baseline ratchet was built for. A repo with years of
untyped surface produces a large first run by design; freeze it with
`--set-baseline` and only newly untyped declarations fail CI. See
[chapter 5](05-profiles-and-baseline.md).

### `suppress.*` — the ignore channel keeping itself honest

Two ids, mechanics layer, every profile, fail level, exempt from every
suppression channel. You cannot ignore them, baseline them, or turn them off
in a profile — a dead suppression that never bites is a suppression nobody
ever removes.

```php
<?php

declare(strict_types=1);

function charge(int $cents): void {}

// @steins-ignore call.on-null
charge(1200);

// @steins-ignore type.argument-mismach
charge("1200");
```

```
$ steins check src/Ignore.php
src/Ignore.php:7:1: error[suppress.unmatched]: @steins-ignore of call.on-null matches no diagnostic on line 8
src/Ignore.php:10:1: error[suppress.unknown-id]: @steins-ignore names unknown diagnostic id 'type.argument-mismach'
src/Ignore.php:11:8: error[type.argument-mismatch]: argument "1200" to charge() cannot become int $cents — proven TypeError (strict mode)
```

Three lines from two mistakes. The first ignore names a real id that matches
nothing on its target line. The second misspells `type.argument-mismatch`,
so the ignore is rejected *and* the finding it meant to suppress prints
underneath. Ignore syntax and placement rules are in
[chapter 5](05-profiles-and-baseline.md).

### `internal.*` — the analyzer failed on a file

One id, `internal.panic`: the analysis of one file hit an internal error, a
panic, in Steins itself. That file gets this one finding at its line 1, in
place of everything its own walk would have reported, and every other file
is analyzed as usual. Findings the project-wide passes attribute to the
file (a `throw.undeclared` from the throw analysis, an effect finding) do
not come from that walk and can still appear beside it. The run then exits `2`, not `1`: the report is
incomplete, so it is no verdict on your code (see
[the exit codes](02-cli-reference.md#exit-codes)).

```
$ steins check --no-php src
src/Area.php:3:6: error[type.argument-mismatch]: argument null to area() cannot become int $a — proven TypeError (coercive mode)
src/Width.php:1:1: error[internal.panic]: the analyzer panicked on this file: STEINS_TEST_PANIC_ON names this file (at crates/steins-infer/src/panic_guard.rs:198); its findings are missing from this run — this is a bug in Steins, please report it
steins: 1 file(s) panicked in analysis (internal.panic); their findings are missing, so this run exits 2 — this is a bug in Steins, please report it
```

The transcript comes from a debug build's test hook, which panics on
purpose; a real panic names its own message and its place in the analyzer
in the same position. (The sound-subset notice line is omitted.)

Nothing you configure reaches it: not a profile's `disable` or `warn`, not
`@steins-ignore`, not the vendor filter, not the baseline. A run that
reports one writes nothing: `--set-baseline` and `check --fix` refuse, and
`transform`'s post-check fails, because each would act on a report missing
the panicked file's findings. For the same reason the panicked file's own
`@steins-ignore` comments are not reported as `suppress.unmatched`, and its
baseline entries are not counted stale. `annotate` exits `2` too when its
margin shows `✗ internal.panic`. The remedy is a bug report;
[troubleshooting](07-troubleshooting.md#a-file-reports-internalpanic) says
what to put in it.

Only the per-file analysis is isolated this way. A panic in the
whole-project phases (parsing, the project index, the effect and throw
fixpoints) has no file to name, and still ends the run, as does a panic in
`annotate`'s value margin.

A run that reports `internal.panic` also publishes nothing to the warm
cache, so no later run replays the panic. While it reproduces, no run
publishes: runs start from the last generation published before it, or
cold when there is none.

### `debug.*` — you asked, Steins answered

Four ids, debug layer, on every surface. These report what the analyzer
inferred at a point, which makes them the fastest way to find out why some
*other* finding did or did not fire.

```php
<?php

declare(strict_types=1);

/** @param non-empty-string $method */
function route($method): void
{
    \PHPStan\dumpPhpDocType($method);
}

$verb = 'POST';
\PHPStan\dumpType($verb);

$limit = 25;
var_dump($limit);
```

```
$ steins check src/Dump.php
src/Dump.php:8:29: error[debug.phpdoc-type]: dumped phpdoc type: non-empty-string (asserted)
src/Dump.php:12:19: error[debug.type]: dumped type: 'POST'
src/Dump.php:15:10: warning[debug.var-dump]: dumped type: 25
```

`debug.type` renders the walk's best knowledge of a value — here the proven
literal `'POST'`, not the type `string`. `debug.phpdoc-type` renders the
declared side instead, the contract arms as narrowed by guards.
`debug.var-dump` reports one line per argument of any default-on `var_dump()`.

The fourth id is the committable spelling of the `debug.type` question
(ADR-0074): a `/** @psalm-trace $x */` (or `@phpstan-trace`) docblock above
a statement reports the same rendering, answered against that statement's
*exit* facts — the tag applies to the next statement and reports what it
leaves behind, so a trace above an assignment prints what the variable
became. A comma list (`@psalm-trace $a, $b`) reports each named variable in
source order.

```php
<?php

/** @psalm-trace $verb */
$verb = 'PUT';
```

```
$ steins check src/Trace.php
src/Trace.php:3:5: warning[debug.trace]: traced type of $verb: 'PUT'
```

The levels differ on purpose. The explicit pair is **fail** and reds your
build, because `PHPStan\dumpType` is not a real PHP function and a committed
call is a guaranteed fatal. `var_dump()` is legal working PHP, so
`debug.var-dump` is **warn** and exit-neutral by construction — no channel
can promote it to fail. Silence it with `disable = ["debug.var-dump"]` in a
named profile. `debug.trace` is **warn** and exit-neutral for the mirror
reason — a docblock is runtime-inert and legal to commit — but it has no
disable switch: an annotation is always an authored question, and the remedy
is deleting the comment.

All four are exempt from `@steins-ignore` — an ignore naming `debug.type`
reports `suppress.unmatched`. ADR-0053 exempts them from the baseline as
well: `--set-baseline` never writes a debug entry, and a leftover one (from
before this exemption, or a hand-edit) never suppresses a dump either — it
resurfaces as a stale baseline entry instead. The remedy for an unwanted
dump is deleting the call (ADR-0053) — and for the explicit pair, `check
--fix` does exactly that: `debug.type` and `debug.phpdoc-type` carry the
statement deletion as a fix payload (ADR-0010), applied under a
post-check gate. See the [`--fix` section of the CLI
reference](02-cli-reference.md#--fix). `debug.var-dump` carries no fix —
deleting working PHP is your judgment call.

## What to do with a finding

1. **Fix it.** For a proof finding this is the only real option. It is a
   runtime break, and Steins was held to a zero-false-positive bar before it
   was allowed to say so.
2. **Discharge it.** Some findings are answered by code rather than by
   configuration: a guard discharges `offset.maybe-missing`, a `catch` dams
   a `throw.undeclared`, a widened envelope admits an effect.
3. **Suppress the one site**, with an `@steins-ignore` naming the id.
4. **Freeze today's debt** with a baseline when you raise a profile over an
   existing codebase, so only new findings fail CI.

Options 3 and 4, the five named profiles, and the ratchet workflow that walks
a repo from `default` to `strict` without a first run that buries you are
all in [profiles, baseline, and suppression](05-profiles-and-baseline.md).
The binding rules behind everything on this page are in
[diagnostic-policy.md](../type-specification/diagnostic-policy.md).
