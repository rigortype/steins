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
unbound in the store (heap binding, declared arms, resource, stored conditions and what they vouch
for). A lookup after that finds nothing in any lane, so no check asks the gate for a premise, and a
check added later passes it without knowing. What a forget must not do is lose something that
*silences* another finding; §2.3 is the rule for that. `enter_header` does the same for a header a
construct's walker evaluates (an `if` or loop condition, a `foreach` subject).

**L1, within a statement.** Where statement S may write local `n` and mentions `n` more than once,
`n` is forgotten at the start of S. One mention keeps the fact: in `sort($v)` the read is the
write's own slot. (The `sort($v)` row is vacuous today: `check_propagated_args` skips a by-reference
parameter, so no check judges it either way. The exception keeps the slot open for one that does.)
No evaluation order is used, because PHP reads a plain variable operand lazily
(`$i + ($i = 5)` is 10).

**L2, across statements.** A local is *exposed* while a reference to its cell may be held outside
the frame's own code. After every *foreign run* each exposed name is forgotten; inside S they are
forgotten at the start unless S is exactly one call, whose arguments PHP reads before the callee
runs. What re-minted the fact (an assignment, a guard, an `assert`, an out-parameter) makes no
difference.

- **Exposure.** A by-reference parameter of the frame, from entry. A name handed to a callee that
  may keep the reference (§4). A name a generator that yields by reference yields. It is monotone
  along a path and a join takes the union. An assignment does not end it, since it writes through
  the reference; §2.1 says what does.
- **Foreign run.** The statement suspends its generator, may run userland code
  (`rebind::may_run_userland`), calls an engine function that writes through a reference an
  earlier call kept (`mysqli_stmt_fetch`, the `oci_*` fetches and `oci_execute`), makes a call
  no list records, or iterates a subject not proven an array.
- **The frame's own write.** A held reference is a slot somewhere, and the frame may write that slot
  itself without a call (§2.2).
- **Order inside a construct.** A loop and a `try` run their parts more than once or out of order,
  so what any part exposes is exposed from the construct's start, and if any part is a foreign run
  no exposed name keeps its entry fact in the body, a handler, the `finally` or the successor.
  A condition's narrowing of an exposed name is dropped where the condition is a foreign run. A
  scope holding a `goto` label exposes from entry whatever it exposes anywhere.

The poisoned frame is skipped: it holds no fact (ADR-0001).

### 2.1 What ends exposure

An `unset($v)` that is a statement of its own, in a scope without a label. It detaches the name from
the cell, and it does so on every path that reaches the next statement of the same trace. Every
other form leaves some path on which the reference is still held:

| Form | Ends it |
| --- | --- |
| `unset($v);`, `unset($a, $v);`, the same inside a block or a structured branch | on that path; the join takes the union, so one branch is not enough and both are |
| inside a construct the walk does not structure (a `switch` that falls through, `declare(ticks=1) {…}`) | no: the record cannot say it ran |
| anywhere in a scope that holds a `goto` label | no: a jump may pass it, forwards or backwards |
| in a loop body or a `try` | inside, from that statement on; not for the next iteration, a handler or the successor |
| `unset($v[0])`, `$v = null` | no: neither detaches `$v` |

### 2.2 Writes through the holder

A property or element write on anything not proven unable to hold the reference is a write to every
exposed name. It lands after the statement's own reads when it is the statement
(`$h->q = 'x';`), and before any other read otherwise.

| Write | Reaches |
| --- | --- |
| `$o->p = e`, any operator, `++`, a static property, `$GLOBALS['k'] = e`, anything under one | every exposed name |
| the same places as a destructuring or `foreach` target | every exposed name |
| the same places by reference to a callee (`settype($o->p, 'int')`) | every exposed name |
| `$a['k'] = e` with `$a` not proven an array (neither an `array` parameter nor an `is_array` guard leaves a lane that proves it) | every exposed name: `offsetSet` |
| `$a['k'] = e` with `$a` an array whose entries the walk cannot all name (a call declared `: array`, a cast) | every other exposed name: `get_object_vars($h)`, `(array) $h` and a caller's array share the held cell |
| `$a[] = e` with `$a` an array; `$a['k'] = e` with `$a` an array the walk built, every entry known | none: the slot is fresh, or its frame would be poisoned |
| any write to one by-reference parameter | the other ones: `f($x, $x)` binds both to one variable |

The other two rules of §2.5 do not ask this question. At top level #762 is about `global`, which
only a body can spell, and a top-level name a callee holds is exposed like any other; in a generator
that yields by reference a yielded name is exposed. So all three frames answer it through exposure.

### 2.3 Premises and suppressions

What a forget removes is one of two things. A **premise** proves a finding: losing it can only
silence. A **suppression** keeps another finding silent: losing it can add one, or revive a side the
walk had proven dead. §5 classifies every entry. The two are not separate fields. `$has =
function_exists('x')` leaves a stored condition that proves one side of `if ($has)` dead *and*
vouches for `x()` in the other, and a `false` in the env is a premise for a type check and the
reason an `if` body is never judged. So no list of what may be dropped can be right by inspection,
and it would be wrong again when the store gains a field.

**The invariant: the gate never adds a finding. Against the same program walked without the gate,
the findings are a subset.** It holds by construction. When the gate forgot something in a scope,
the scope is walked a second time without it, and a finding stands only where both walks make it
(`file_walk::keep_ungated`). Findings are matched by id and place, not by wording. Every suppression
therefore survives the forget, in the ungated walk that holds it. What a scope's walk hands to later
passes keeps its silencing half in the same way:

| Side output | Read by | Kept |
| --- | --- | --- |
| dead regions | `class.undefined`, `constant.undefined`, the declaration fatals, the direct pass | a region either walk proves dead |
| `match` statements proven uncovered | `throw.undeclared` | those both prove |
| guards handed to a closure the scope creates | the closure's own walk | those of the ungated walk |

The debug surface is no finding: a dump answers what the gated walk knows.

The ungated walk must also be the walk the analyzer made before this ADR, or "subset" speaks of the
wrong set: a forget both walks share is one the comparison cannot see. So **every forget of this ADR
lives behind the gate**, and what the change touches outside `liveness.rs` forgets nothing:

| Outside the gate | Why it changes no finding |
| --- | --- |
| `Stmt::uses`, `Scope::keeps_ref_params`, `Store::exposed` and its seed and join | read by the gate alone; the store field is no lane |
| a header without a read position now has a record | its consumers judge read positions, of which it has none; its guard regions are left out, as before |
| the invalidation set, `may_run_userland`, the by-value lane | as before. What the gate asks beyond them, an anonymous class's constructor and a builtin that iterates, it asks itself (§2.5, §4) |
| `offset_base_may_be_object`, `suspension_reaches_every_local`, `mark_dead_sides` | the old conditions, named so that the gate can ask them |
| the walk's calls into the gate | no-ops with it off |

The alternative was to keep the stored condition as an undecided test that still vouches in one side
and forgets what it read in both. It answers for the stored condition alone, and leaves decided
values, narrowed marks and every later entry to be found one by one. What the second walk costs is
time, in the scopes where the gate forgets. What it gives up is a finding inside a side the ungated
walk calls dead by a stale value: `$v = false; g(); if ($v) { … }` with `$v` exposed is still not
judged, exactly as before this ADR.

**#762 is not held to it.** The top-level clear drops suppressions too, and
`$has = function_exists('x'); g(); if ($has) { x(); }` is a false positive at top level today. The
same second walk would silence it and, with it, every finding in
`$conn = null; require 'boot.php'; if ($conn !== null) { … }`, a side PHP does run and the
ungated walk calls dead. That changes #762's rule beyond the false positives, so it is its own
change.

### 2.4 Order of the two walks

The gated walk runs first and records whether it forgot anything; a scope where it did not is walked
once. Nor is a scope walked again where nothing it left can break the invariant: it reported
nothing, proved no `match` uncovered, holds no closure to seed, and no later pass that skips dead
regions reports inside it. The second walk mutes the harness observers. `without_fact_liveness` runs a whole check
without the gate, which is what the tests compare against.

### 2.5 One foreign-run predicate

Three rules ask "may other code write this frame's locals here", and differ in which locals:

| Frame | Locals such code reaches |
| --- | --- |
| the top-level one, whose locals are the globals (#762) | every one |
| a generator that yields by reference (#1048) | every one, at a suspension |
| any other | the exposed ones |

They share `may_run_userland` and `suspension_reaches_every_local` in `rebind.rs`; `foreign_run`
adds to the first the suspension, the retained-reference writers and the unrecorded call.
`iterator_to_array`, `iterator_count` and `iterator_apply` run the iterator they are handed, and
`foreign_run` alone asks that too. The top-level rule does not: its clear drops suppressions
without a second walk (§2.3), so a new "yes" there adds false positives.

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
| constructor argument of `new class(…) {}` | **no** | **stale** | forgotten, there and after, unless by value (§4) |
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
| a project function; a method or constructor whose body the site fixes, inherited or not | by value where the parameter is, or beyond the parameter list; else once, or *kept* where the body may keep it |
| the constructor of `new class(…) {}`: the class's own, else a trait's (at any depth of `use`), else the nearest up the `extends` chain | by value where the parameter is, or where there is none; else kept, as is one a `use` adaptation may rename and one a name does not resolve to |
| a closure value the walk proved (`$f = fn(int $q) => …; $f($v)`) | as the function it is |
| a method whose declaration alone is known | by value where the declaration says so (PHP refuses an override that changes it, a constructor's aside); else kept |
| a builtin function | by value or once, from the mined arginfo; kept for the hand-kept `mysqli_stmt_bind_*`, `oci_bind_*` and `oci_define_by_name`, and for `array_walk`, whose callback is handed the elements by reference |
| a function declared more than once, or beside a builtin of its name (a polyfill, a package of stubs) | the furthest any of the declarations, and the builtin, goes |
| an engine constructor with a mined row; an engine method the pinned engine declares, on the class or interface that declares it | by value, the methods reflection says take a reference aside (`NumberFormatter::parse`, `mysqli_stmt::bind_result`, `PDOStatement::bindColumn`); those are kept |
| anything else: dynamic callee, unresolved class, a method the engine class does not have (a subclass may) | kept |

A body can keep the reference its parameter `$p` binds in these ways, and the default for a body
that is not read is that it does:

| In the callee | Read as |
| --- | --- |
| `$this->q = &$p`, `self::$q = &$p`, `$GLOBALS['q'] = &$p`, `$a['k'] = &$p`, `[&$p]`, `$r = &$p` | the body is poisoned: kept |
| `static $s`, `global $g`, `use (&$p)`, a closure returned with it, `foreach ($p as &$e)`, `$$n`, `extract` | the same |
| a promoted parameter: `__construct(private mixed &$p)` | `Scope::keeps_ref_params`: kept, for a child class without a constructor too |
| `return $p;` in `function &f(mixed &$p)` | `Scope::keeps_ref_params`: kept, whatever the call is handed to |
| the frame of a generator | kept |
| `get_defined_vars()`, a variadic parameter's array | kept |
| `$p` handed on: to a parameter taken by reference, a callee that does not resolve, `f($p, ?)`, a constructor, `Closure::fromCallable(…)` called with it | kept |
| `$p` captured by value or by `fn`, `compact()`, `func_get_args()`, `debug_backtrace()`, an exception's trace | not kept: PHP 8.6 copies |

## 5. Table B: everything a forget removes, and what becomes of it

"Premise" and "suppression" are §2.3's. Every suppression survives in the ungated walk.

| Entry | Lives in | As a premise | As a suppression |
| --- | --- | --- | --- |
| value fact, its stratum, provenance and array shape | `env` | every type, operand and argument check | a decided test proves the other side dead; a key proven present answers `offset.maybe-missing` |
| proven closure value | `env` | arity and argument checks of `$f(…)` | none |
| declared-type lane: arms, records, non-class arms (#1289) | store `contract` | receiver and `maybe` families | arms a guard removed (`is_string($s)`) no longer do |
| the marks of that lane | `narrowed` | none | tells a guarded lane from the bare declaration |
| `OneOf` taint, path cap | `suspect`, `paths_capped` | none | withholds a proof over a value of uncertain origin |
| heap binding, and the class, properties and type arguments read through it | `refs`, `heap` | property, method and receiver checks | a decided `instanceof` or property test |
| an enum case (#1296) | `cases` | `->value` and `->name` literals | a decided test of the case; a `match` proven covered |
| resource handle | `resources` | closed-handle checks | an open handle |
| guarded member classes | `members` | member checks | an `instanceof` guard of a member |
| stored condition of the name, and those that read it | `guard_vars` | a decided `if ($b)`, the narrowing it carries | everything the condition vouches for: functions, classes, constants, methods, extensions, `isset` |
| `method_exists` and `property_exists` vouch of a variable | `vouched` | none | yes |
| remembered call result (ADR-0102) | `remembered` | the result's fact | a decided test of the call; the narrowing a guard put on it |
| values an `if` hands back after its join | local to `walk_if` | as the value | as the value |
| dead sides, uncovered `match`es, closure seeds | the walk's side outputs | uncovered `match`es | dead sides and seeds: §2.3's table |

Not removed, so not gated: the statement's own out-parameter seed and `assert` facts, which describe
the value after the run and are applied after it; vouches that name a symbol rather than a variable
(`if (function_exists('x'))`); and a property reached through a reference to it (§6).

## 6. What the rule gives up, and what it leaves open

- **D9 (#1288): a read before the write in the same argument list.** `pair2($v, mutate($v))` is a
  `TypeError` PHP throws and Steins no longer reports. An ordered exception for by-value argument
  slots that precede the write is the possible follow-up. The same exception would keep a builtin's
  own by-value slot (`preg_match($p, $m[0], $m)`).
- **A name handed to a method whose body is not fixed is held for the rest of the scope.** Later
  facts of it last until the next foreign run only. What a loop or a `try` exposes is read ahead of
  the walk, so a receiver bound inside is known only where a `$p = new C;` comes first with nothing
  in between that may write `$p` (`try { $p = new PharData($t); $p->buildFromIterator($i, $v); }`);
  one bound by a call is not. Outside a construct a receiver that was itself passed to another
  method (`$n->m($o); $o->m($v);`) has lost its class, so `$v` is exposed even where that class is
  `final`.
- **A `foreach` subject is read as the loop leaves it.** The loop iterates the array it was handed at
  entry, but where the body hands `$rows[$i]` to a callee that passes the reference on, `$rows` is
  exposed for every iteration and `$row` has no fact from it.
- **`return ts($v)` and `yield ts($v)` with `$v` exposed** are given up, since a statement that
  reads more after its call is not one call. So is a read in a nested call: `$v = new R($v->n());`
  with a by-reference `$v` reads it before either runs, and the statement holds two. In a generator
  that yields by reference every local is forgotten at a statement that suspends, for the same
  reason.
- **A project call proven pure still counts as a foreign run** (§2.5).
- **Two by-reference parameters are taken to share a variable**, and a property write to reach every
  exposed name, on no more evidence than that they may.
- **An engine method the return table has no row for is taken to keep its argument** (a `void`
  method, or one read through a child class that does not redeclare it), so a name handed to one by
  value is exposed.
- **Open: a property slot (#1305).** `$h->hold($o->p); $o->p = 5; $h->set(); ts($o->p);` is still a
  false positive: exposure is a set of locals, and the held cell is a slot of an object. So is a
  slot that shares a local's cell (`$o = new Prom($v); $v = 'x'; ts($o->r);`), and a slot the same
  statement writes before it reads (`pair($o->set(), $o->q)`, `pair($p->q = 'x', $o->q)`): L1 and
  L2 are both rules about locals.
- **Open: userland code no call spells.** A property read that reaches `__get`, an `unset` that
  reaches `__unset` or a nested `offsetUnset`, an `ArrayAccess` read, `clone`, `count($o)`, a spread
  of an iterator (`[...$gen]`), a conversion through `__toString`, a destructor, an error handler and
  an `ob_start` callback under `ob_end_flush` all run a body that may write an exposed name, and the
  statement is not a foreign run. This is the calibration `may_run_userland` already has at top
  level, where `strlen($t)` running a `__toString` is pinned as unseen. Closing it belongs in the
  shared predicate, for both rules at once.
- **Open: `clone($h, ['q' => 'x'])`** writes the property of the copy, and with it the cell a held
  reference in `$h->q` shares. It is read as a call that writes nothing it was not handed.
- **Open: top level.** A top-level statement that runs userland code and reads a local after it
  (`pair(bump(), $v)`, with `bump` writing `$v` through `global`) is still judged against the entry
  fact. #762 forgets after the statement only. Treating every top-level local as exposed is the
  shared predicate's natural reading, and it changes that rule's output, so it is its own change. So
  is the guard the top-level clear loses (§2.3).

## 7. Persisted formats

`Stmt` gains `uses`, appended last: per name the count of mentions, whether an expression writes or
unsets it, and the calls it is handed to with their argument slots; plus the number of calls the
statement makes and the places other than locals it writes. `Scope` gains `keeps_ref_params`. Both
ride on the trace payload, which is decoded only past the analyzer fingerprint. The `symbols` shard
holds names, sites and sets and the `summaries` rows hold diagnostics and uncovered lines: neither
holds a statement. No `SCHEMA_VERSION` bump.
