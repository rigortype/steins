# Fact liveness: exposed names and same-statement writes

**Status: PENDING ratification**, taken under the owner's standing delegation. Issue #1297, slice
S1-pre of #1288. D9 of #1288 is recorded in §6. Points at ADR-0001 (a frame that creates a
reference is poisoned), ADR-0070 (by-value call sites keep a name), ADR-0103 (`goto`) and
ADR-0104 (read positions, headers).

## 1. Context

The walk judges a statement against the environment at its entry and forgets what the statement
may write once it is done. PHP does not wait. In `pair(mutate($v), $v)` the second argument is
read after `mutate` wrote `$v`; after `$o->hold($v); $v = 5; $o->set();` the variable holds what
`set()` put there. Both were reported as proven `TypeError`s on code PHP accepts. The defect is one
missing property: a fact of a local is a premise only where the local still holds the value the
fact describes.

It is not a check's property. A value fact, a declared-type lane, a heap binding, a stored
condition and a suspect value are all read by many checks, and a fix per check leaves the next one
open.

## 2. Decision: the gate forgets, before the checks read

One function, `liveness::enter`, runs at the start of every statement the walk visits, in the
scope's own pass and in a call-site descent, before any check reads the environment. What it refuses
it removes: the name leaves the env (value fact, bound closure, declared lane of a value) and is
unbound in the store (heap binding, declared arms, resource, stored conditions and what they
vouch for). A lookup after that finds nothing in any lane, so no check consults the gate itself, and
a check added later passes it without knowing. `enter_header` does the same for a header a
construct's walker evaluates (an `if` or loop condition, a `foreach` subject).

**L1, within a statement.** Where statement S may write local `n` and mentions `n` more than once,
`n` is forgotten at the start of S. One mention keeps the fact: in `sort($v)` the read is the
write's own slot. (No check judges a by-reference argument today, so the exception costs nothing and
keeps the slot open for one that does.) No evaluation order is used, because PHP reads a plain variable operand lazily
(`$i + ($i = 5)` is 10).

**L2, across statements.** A local is *exposed* while a reference to its cell may be held outside
the frame's own code. After every *foreign run* each exposed name is forgotten; inside S they are
forgotten at the start unless S is exactly one call, whose arguments PHP reads before the callee
runs. What re-minted the fact (an assignment, a guard, an `assert`, an out-parameter) makes no
difference.

- **Exposure.** A by-reference parameter of the frame, from entry. A name handed to a callee that
  may keep the reference (§4). It is monotone along a path, a join takes the union, and only
  `unset($n)` ends it: an assignment writes through the reference.
- **Foreign run.** The statement suspends its generator, may run userland code
  (`rebind::may_run_userland`), calls an engine function that writes through a reference an
  earlier call kept (`mysqli_stmt_fetch`, the `oci_*` fetches and `oci_execute`), makes a call
  no list records, iterates a subject not proven an array, or writes at an offset of a base not
  proven an array (`offsetSet`, the same test #762 uses).
- **Order inside a construct.** A loop and a `try` run their parts more than once or out of order,
  so what any part exposes is exposed from the construct's start, and if any part is a foreign run
  no exposed name keeps its entry fact in the body, a handler, the `finally` or the successor.
  A condition's narrowing of an exposed name is dropped where the condition is a foreign run. A
  scope holding a `goto` label exposes from entry whatever it exposes anywhere.

The poisoned frame is skipped: it holds no fact (ADR-0001).

### 2.1 One foreign-run predicate

Three rules ask "may other code write this frame's locals here", and differ in which locals:

| Frame | Locals such code reaches |
| --- | --- |
| the top-level one, whose locals are the globals (#762) | every one |
| a generator that yields by reference (#1048) | every one, at a suspension |
| any other | the exposed ones |

They share `may_run_userland` and `suspension_reaches_every_local` in `rebind.rs`; `foreign_run`
adds to the first the suspension, the retained-reference writers and the unrecorded call.

The issue words the predicate as "a call the purity oracle cannot prove effect-free". The one built
is wider on one side and narrower on the other. A project function counts as foreign even when its
body is proven pure, because that is what the top-level rule shares and a proof of purity is not
available in every mode. A builtin that runs no userland code is not foreign even when it carries an
effect label (`file_put_contents`): it cannot reach a PHP reference it was not handed, the
retained-reference writers aside.

## 3. Table A: every form that writes a local

"Drop after" is the state before this ADR: whether the statement's invalidation set held the name,
so the *next* statement did not read the old fact. "Sibling read" is whether another expression of
the *same* statement could be judged against the entry fact. Every row was run on PHP 8.6.

| Form in S | Drop after, before | Sibling read, before | Now |
| --- | --- | --- | --- |
| `$v = e` as the statement | rebound | reads the entry value, which is right: the write lands last | unchanged |
| `$v = e`, `$v op= e`, `$v ??= e` in an expression | yes | **stale** | forgotten |
| `++$v`, `$v--` in an expression | yes | **stale** | forgotten |
| `[$v] = e`, `list('k' => $v) = e` in an expression | yes | **stale** | forgotten |
| by-reference argument of a function: positional, variadic | yes | **stale** | forgotten |
| the same, named (`f(x: $v)`) | yes, opaque | **stale** | forgotten |
| the same, with a spread in the list | yes, opaque | **stale** | forgotten where any parameter is by reference |
| by-reference argument of a method, static method or `new` | yes, opaque | **stale** | forgotten unless the declaration takes it by value |
| argument of a dynamic callee | yes, opaque | **stale** | forgotten |
| constructor argument of `new class(…) {}` | **no** | **stale** | in the set, and forgotten unless by value |
| `settype($v, …)`, `sort`, `preg_match` and other by-reference builtins | yes | **stale** | forgotten |
| `foreach (e as $k => $v)` targets | bound at the head | none: the subject is evaluated first | unchanged |
| `foreach (e as &$v)`, `$r = &$v`, `use (&$v)`, `static $v`, `global $v`, `$$n`, `extract` | the frame is poisoned | none | unchanged (ADR-0001) |
| `unset($v)` | unbound | none: a statement, not an expression | unchanged; it also ends exposure |
| a `match` arm, hoisted ahead of the statement that reads its value | with the arm | **stale** in the arm | forgotten: the hoisted entry carries the reading statement's record |
| a write by code outside the frame, through a held reference | **no** | **stale** | L2 |
| `$h->hold($o->p)`, `$h->hold($a['k'])`: a reference to a part of what `$v` holds | `$v`'s object swept, or `$a` dropped, once | **stale** | `$a` is exposed; **`$o->p` is not, §6** |

## 4. How a callee takes an argument

| Callee | Passing |
| --- | --- |
| a project function; a method or constructor whose body the site fixes | by value where the parameter is, or beyond the parameter list; else once, or *kept* where the body may keep it |
| a method whose declaration alone is known | by value where the declaration says so (PHP refuses an override that changes it, a constructor's aside); else kept |
| a builtin function | by value or once, from the mined arginfo; kept for the hand-kept `mysqli_stmt_bind_*`, `oci_bind_*` and `oci_define_by_name` |
| an engine constructor or method with a mined row | by value |
| anything else: dynamic callee, unresolved class, `PDOStatement::bindParam` and `bindColumn` | kept |

A body may keep the reference its parameter binds if it holds a reference construct, is a
generator, reads its frame with `get_defined_vars()`, gathers the parameter as a variadic, or
passes it on to a callee that takes it by reference or cannot be resolved. PHP 8.6 confirms that
`compact()` and `func_get_args()` copy.

## 5. Table B: every premise a check reads at a site

| Premise | Lives in | Through the gate |
| --- | --- | --- |
| value fact, its stratum and provenance | `env` | yes: the entry is removed |
| array shape | `env` | yes, with the value fact |
| proven closure value | `env` | yes, with the value fact |
| `OneOf` path taint (`suspect`) | `env` | yes, with the value fact |
| declared-type lane (contract arms), the types a docblock keeps off it and its non-class arms (#1289) | store | yes: unbound; each is part of an arm |
| the `method_exists` / `property_exists` vouch of a variable | store | yes, with the name |
| heap binding, and the class, properties and type arguments read through it | store | yes: unbound, and the object is marked escaped |
| resource handle | store | yes: unbound |
| stored condition over the name, and what it vouches for (`$b = is_int($v)`) | store | yes: unbinding a name drops every condition that reads it |
| `isset` and existence vouches | store | yes, with the name |
| values an `if` hands back after its join (`restore`, untested lanes) | local to `walk_if` | yes: filtered by the header's run |
| remembered call results (ADR-0102) | store | yes: keyed on names, swept when one is unbound |
| the statement's own out-parameter seed and `assert` facts | applied after the run | they describe the value after the run, so they are applied after the exposed names are forgotten |
| a property reached through a reference to it (`&$o->p`) | heap object | **no, §6** |
| a static property, a global read in a function | no local's fact | out of scope: no local is written |

## 6. What the rule gives up, and what it leaves open

- **D9 (#1288): a read before the write in the same argument list.** `pair2($v, mutate($v))` is a
  `TypeError` PHP throws and Steins no longer reports. An ordered exception for by-value argument
  slots that precede the write is the possible follow-up. The same exception would keep a builtin's
  own by-value slot (`preg_match($p, $m[0], $m)`).
- **A name handed to a method whose body is not fixed is held for the rest of the scope.** Later
  facts of it last until the next foreign run only.
- **`return ts($v)` and `yield ts($v)` with `$v` exposed** are given up, since a statement that
  reads more after its call is not one call. In a generator that yields by reference every local is
  forgotten at a statement that suspends, for the same reason.
- **A project call proven pure still counts as a foreign run** (§2.1).
- **Open: a reference to a property.** `$h->hold($o->p); $o->p = 5; $h->set(); ts($o->p);` is still
  a false positive: exposure is a set of locals, and the held cell is a slot of an object. The slot
  would need the same mark in the heap object, kept across a property write.
- **Open: userland code no call spells.** A property read or write that reaches `__get` or `__set`,
  an `ArrayAccess` read, `clone`, `count($o)`, a spread of an iterator, a conversion through
  `__toString`, a destructor and an error handler all run a body that may write an exposed name, and
  the statement is not a foreign run. This is the calibration `may_run_userland` already has at top
  level, where `strlen($t)` running a `__toString` is pinned as unseen. Closing it belongs in the
  shared predicate, for both rules at once.
- **Open: top level.** A top-level statement that runs userland code and reads a local after it
  (`pair(bump(), $v)`, with `bump` writing `$v` through `global`) is still judged against the entry
  fact. #762 forgets after the statement only. Treating every top-level local as exposed is the
  shared predicate's natural reading, and it changes that rule's output, so it is its own change.

## 7. Persisted formats

`Stmt` gains `uses`, appended last: per name the count of mentions, whether an expression writes
or unsets it, and the calls it is handed to with their argument slots; plus the number of calls the
statement makes. It rides on the trace payload, which is decoded only past the analyzer
fingerprint. The `symbols` shard holds names, sites and sets and the `summaries` rows hold
diagnostics and uncovered lines: neither holds a statement. No `SCHEMA_VERSION` bump.
