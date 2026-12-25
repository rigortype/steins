# The every-arm verdict is a definite finding, and a receiver is judged as the binding of its expression

**Status: every decision here is PENDING ratification.** Run #1288 (reducing the
php-typing-conformance fails). Slice S1a (#554) lands §2 and §3 and this ADR. §4 lands with
slice S1b (#1289), §5 with slice S3, and §6 with slices S3, S4a and S4b; each is written as
decided and amends this ADR when it lands. Supersedes issue #291's ruling, points at
ADR-0043, ADR-0052, ADR-0057, ADR-0063, ADR-0081 and ADR-0099 (§9), and rests on ADR-0110:
a fact is judged here only while the variable still holds the value it describes.

## 1. Context

An argument or a returned value is judged against a native type by a ladder: the exact rung
(`is_type_error`, one proven value), the finite rung (`finite_verdict`, a `OneOf` member by
member), then the abstract rung (a type: `Refined`, `General`, `Union`, or the declared-arm
lane). The abstract rung has always computed three verdicts, `Every`, `Partial` and `Nothing`,
and returned silence for its strongest one. `function f(int $v): void { takesString($v); }`
under `strict_types=1` raises a `TypeError` on every call, and Steins said nothing at any
profile.

That silence was issue #291's ruling: measured, `Every` was empty on every public source, so it
was not built. It was a judgment about yield, never about soundness, and three things have moved
since:

- ADR-0043's 2026-10-11 amendment (decision D6 of #1051) already made the finite case definite:
  a `OneOf` whose every member is refused is `type.argument-mismatch`.
- ADR-0081's 2026-10-27 amendment (#1099) reports `Every` at the `Asserted` stratum as the
  possibly grade, so the weaker premise spoke where the stronger one was silent.
- ADR-0043's amendment on #950 gave the return seam a virtual binding: `return f($x);` is judged
  as `$v = f($x); return $v;`. The receiver seam has no such rule, so one program has two
  answers depending on whether a call result was named first.

Re-measured with the verdict reported (`--profile contracts`): 0 findings added and 0 lost over
the ten pinned public packages and over phpstan-src's `nsrt` fixtures, and
one php-typing-conformance test (`properties_promoted_property_hook_body`) passes that failed. An
empty corpus population is evidence of low noise, not of low value: the shape is a call that
always throws, which working code does not keep.

## 2. Decision 1: one verdict, three grades (PENDING ratification)

| Verdict of the abstract rung | Stratum | Control reaches the site | Finding |
|---|---|---|---|
| `Every` | `Verified` | whenever it reaches the mint | the seam's definite id: `type.argument-mismatch`, `type.return-mismatch` |
| `Every` | `Verified` | past a condition point (§2.1) | the possibly grade: `type.maybe-argument-mismatch`, `type.maybe-return-mismatch` |
| `Every` | `Asserted` | either | the possibly grade: the `phpdoc.maybe-*` twin (#1099), unchanged |
| `Partial` | either | either | the possibly grade, unchanged |
| `Nothing` | either | either | silent |

No id is minted. The message names the type, since there is no folded value to name: `argument $v
to takesString() cannot become string $v — every value of int raises a TypeError (strict mode)`.

An abstract premise over-approximates the values that reach the point where it was minted. A
definite verdict needs two things of the site: every inhabitant is refused, and the site is reached
whenever the mint point is. The first is the coercion table (§3). The second fails exactly at a
condition point the premise's own guard did not decide, because that condition may be one no
inhabitant satisfies. There the verdict is the possibly grade. It also needs the premise to still
be the variable's value, which is fact liveness (L1 and L2 of ADR-0110), a property of the walk and
not of this verdict.

**Order of the rungs.** The abstract rung runs after the exact and the finite rungs in one walk, so
the strongest applicable rung of that walk wins, and a definite abstract finding takes the place of
the docblock check on the same argument or `return` as the exact rung's does. Nothing removes a
finding later. A walk a call binds (`f(5)`) judges the bound value, and leaves the type-level claim
to the body's own walk, which makes it for every caller: `function f(int $v) { takesString($v); }
f(5);` has two findings on one argument, "every value of `int`" and "`5`, bound at this call". They
are two claims on two premises. A pass that kept one of them would need to tell them apart after a
warm run has replayed one file's findings, and it lost a true finding where a spread puts two
arguments on one column.

### 2.1 The path rule

A **condition point** is where control goes on only if a condition the walk did not decide came out
one way. Every fact and lane is marked there.

| Construct | Condition point | The marks after it |
|---|---|---|
| `if`, `elseif`, `else`, `match` and `switch` arms, `default` | the entry of a side the walk takes under `Maybe` | the ones held before, where every side arrives and none can exit |
| a side that exits, a `match` with no `default` | what runs after it | stay |
| a statement or header with an exit in an operand (`f($o ?? throw …, $v)`, `f($v) or die()`) | the whole of it, and what runs after it | stay |
| a call that may resolve to a callee declared `never`, by its hint or a docblock, its own or inherited (table below) | what runs after it, and the statement around it where it is only an operand | stay |
| `assert(T)`, a call declared `@phpstan-assert` | what runs after it | stay |
| `while`, `for`, `do`-`while` | the body, and what runs after the loop, under an undecided header | stay |
| `foreach` | the body: zero iterations are possible | the ones held before, for the names the body leaves alone and where it cannot exit |
| `try` | a `catch`, and what runs after the `try` | stay |
| `goto` | the label | stay |
| a ternary arm, the right operand of `&&`, `\|\|` and `??`, what follows `?->` | not a site: the abstract rung does not judge a call PHP may skip | |
| a closure, arrow or hook body | none: parameters and captures are minted there | |

**A name the guard narrowed exactly is exempt (D14).** `if (is_int($v)) { takesString($v); }` over
`mixed $v`, `if ($v !== null)` over `?int`, and `if (!is_int($v)) { return; }` are definite after the
guard: the parameter admits a value that comes that way, and PHP refuses it. That needs what is held
after the guard to be exactly the values that pass it, not merely to cover them. `ctype_upper($s)`
past `is_numeric($s)` leaves `numeric-string` held, and no string passes both. On a side of a guard,
a name is exempt where:

- **E1.** It is a **parameter still holding what the caller passed** (D18), and the walk holds
  something of it: a fact, a declared-arm lane, or **declared top**, which is a parameter with no
  type or `mixed`. A parameter the walk holds nothing of is not top: nothing is held of `array $v`,
  and `is_int($v)` on it mints an `int` no value may stand behind.
- **E2.** Every atom reads that name and nothing else, and one the walk has not decided for that
  side narrows it. With `$w = $v`, `is_string($w) && $v > 0` exempts nothing.
- **E3.** Asked again of what the name holds on that side, each such atom is decided for that side.
- **E4.** What it holds is not empty.

Exactness is the second ask and not a list of guards. A narrowing is sound, so what is held covers
the values that pass; the second ask says it covers no other; and it is not empty, so one passes. E1 is what makes that one arrive.
A guard the engine cannot decide on what it left is not exact: `ctype_*`, `str_starts_with`,
`class_exists`, `instanceof`, `==`, a user's predicate. An atom already decided for the side asks for
nothing, so `is_int($v)` twice over `mixed $v` is exempt.

Composition follows from which operands the side needs:

| Guard | Asked |
|---|---|
| the false side; what runs after `if (T) { return; }`; `!T` | the same rule with the side set to false |
| `A && B` that holds, `A \|\| B` that fails | both operands, of the state the whole guard leaves |
| `A \|\| B` that holds, `A && B` that fails | the whole guard, of the state the two leave joined |
| nested `if`, a second guard, `elseif`, `switch (true)`, `match (true)`, `assert` | each guard by itself, over what the last one left |
| `match ($v)` | an arm by its labels less the earlier ones; `default` by none of them |
| `switch ($v)` | never exempt: the comparison is loose |

**Why a parameter and nothing else (D18).** A caller may pass any value of the declared type. Every
other fact is an upper bound, true of each value and silent on which occur: `strlen($s . 'a')` is
never the `0` its `int<0, max>` admits, and `function g(): int|string` may never return an `int`. A
guard may then leave exactly the values no run has. The root is recorded when the frame is entered
and nowhere else, so a test does not make one: `$r = g(); if (is_int($r))` is marked.

| The name | Root | Why |
|---|---|---|
| a by-value parameter: native, `mixed` or untyped, a native union, a promoted one, a closure's own, the typed `$value` of a `set` hook | yes | the caller, or the assignment, chooses the value |
| the same after `$v = …`, `foreach (… as $v)`, `[$v] = …`, `$v['k'] = …`, `unset`, a by-reference hand-off or a liveness forget, or after a join one side of which had one | no | it may hold another value |
| a call's result, project or engine; a property or an element read; an operator's result | no | an envelope |
| a constant | no | one value, which the exact rung reads |
| a copy of a parameter, a `use` capture | no | what it holds was passed to another name, whose guards it does not know; the mark is the safe answer |
| a by-reference parameter, `global`, `static` | no | another holder of the variable may write it |
| a variadic parameter, a `foreach` target, a `catch` variable, `$this` | no | elements, or an object of a class the walk only bounds |

An unguarded site asks for no root: `$l = strlen($s); takesString($l);` is definite.

An exempt name goes back to the mark it had before the guard, not to none, so an inexact guard is
not repaired by an exact one after it. §2.5 has the tables.

**The rule does not look at what the condition reads.** `if ($c) { takesString($v); }` with an
unrelated `bool $c` throws whenever `$c` is true, and is the possibly grade. Listing the conditions
that can depend on a premise was tried and leaks: `gettype($v) === 'string'`, the same test stored
in a variable first, `$v !== $v`, a test of a copy. Telling an unrelated condition apart is a later
refinement that needs the copies and derivations a condition reads.

**Accepted noise (D17).** Past a condition point the possibly grade is reported on a side no value
enters, under `strict` alone: `if (gettype($v) === 'string') { takesString($v); }` over `int $v`, and
`$w = $v; if (is_string($w)) { takesString($v); }`. The possibly grade already did that before this
slice: `int|string $v; $w = $v; if (is_array($w)) { takesInt($v); }` was one, at a call never made.
Silence where the held fact refutes the side is #1310.

**Reaching is judged inside the function (D16): a call returns unless its declaration says `never`.**
The hint or the docblock's `@return` counts, in every spelling the contract grammar reads
(`no-return` and its kin), and so does a conditional type with a `never` side, and an alias
(`@phpstan-type Nv never`) that the same docblock or its class-like's declares. An imported alias is a
limit: what it stands for is in another file, and the words that say `never` are gathered file by
file. Where the callee is a value or has no name in the source, a declaration may still be behind it,
so the call returns only if the walk holds every candidate and none says `never`. It marks and never prunes, because a docblock may be
wrong; ending the walk stays with the written hint (#599). A callee that throws on every path and does not say so is not seen, and the finding is
definite at a call that is not made. The exact rung has always answered the same way at the same
place:

| Shape | `int $v` | `$v = 5` in its place |
|---|---|---|
| `bail(); takesString($v);`, `bail()` always throws, undeclared | definite | `type.argument-mismatch` |
| `$w = $v; if (!is_string($w)) { bail(); } takesString($v);` | definite | `type.argument-mismatch` |
| `onlyString($v); takesString($v);` | definite on both | on both |
| `$x = intdiv(1, 0); takesString($v);`, any error of the engine's own | definite | `type.argument-mismatch` |
| the first two with `bail(): never` | silent; possibly | silent |
| the first two with `@return never` | possibly | `type.argument-mismatch` |

A summary that infers "never returns" would close them: #1311.

**Which declaration is the callee's (D19).** A mark only takes a definite finding down to the possibly
grade, so every declaration the call may resolve to is asked, and one that says `never` is enough.
**A call's candidates are closed only by declarations whose edits the replay digest already follows.
Every other call is open, and the project's names answer for it.** The order is the cost, too:

1. **The names.** Is a method of that name, or the magic one that would stand in for it, declared
   `never` anywhere in the project, or by the engine (`EmptyIterator::current` and `key` are its two)?
   One hash lookup, and where it says no, no class is read.
2. **The arms.** The receiver is read as arms, and each class of a union, a nullable or an
   intersection is asked by itself. The call is marked if one arm is.
3. **The arm.** An open arm is marked: the names have answered. A closed one is asked what PHP would
   run there. A class's answer, and its docblock, are read once in a run.

| Receiver | Arm |
|---|---|
| `(new C)->`, `$o` allocated here, `C::`, `self::`, `parent::`, `new C`, `new self` | closed: `C` and no other |
| `$this->`, `static::`, `new static`, `$o` of a declared type or a test, an enum among them | closed: the class and every one below it; open where an anonymous one is |
| an engine class | closed: the engine's own |
| `$o` declared an engine class or interface | the names, for any class may extend it; and the constant where `EmptyIterator` is below it: `Iterator`, `Traversable` |
| untyped, `object`, a call's result, a property, an ambiguous or unknown name, `$this` and `self` in a trait, a closure or an anonymous class | open |
| `null` | none: PHP calls nothing |

| Going up from the class, the first of | Answer |
|---|---|
| the member with a hint or a `@return` | that word, if the call may reach the member |
| the member with neither | the word it inherits, from a parent, an interface or the trait whose method it writes again |
| the member `private` or `protected`, and the call out of its scope | the next three rows, of the class and those above it: a tag, a mixin, then the magic method, which is what PHP runs; where the scope is not known, the member's word too |
| a `@method` tag for it | the tag's type; past one that is not `never`, the magic method's |
| a `@mixin`, `@phpstan-mixin` or `@psalm-mixin` tag on the class, its traits or an interface | open: the target is not followed |
| an `as` that gives that name, or two traits' methods of it | open; `use T { stop as halt; }` makes `halt` a name wherever `stop` is one |
| a class declared twice, or by nobody | open |
| none of these | `__call`, `__callStatic`, else nothing |

A `private` method of the class the call is in is the one PHP runs on that class's objects, whatever
a class below declares: that is decided for each arm, and says nothing of an arm that is another
class. A member declared below the tag, where the call reaches it, is what PHP runs, so a `@mixin`
above it opens nothing.

**Every spelling of a call comes to that one table, in that order.** A spelling decides the arms and
which magic method may stand in, and nothing else:

| Spelling | Arms | Magic |
|---|---|---|
| `$o->m()`, `$o?->m()`, `[$o, 'm']`, `$o->__invoke()`, `[$o, '__invoke']` | the receiver's | `__call` |
| `[$x, 'm']` with `$x` of no known class, which may be a class's name | open | both |
| `C::m()`, `'C::m'`, `['C', 'm']`, `[C::class, 'm']`, and `self`, `static`, `parent` in place of `C` | the class | `__callStatic`, and `__call`, which PHP runs where the call has a `$this` of the class |
| `new C`, `new self`, `new static`, `new parent` | the class | none |
| `$o()` | the value's | none, and an `__invoke` of any visibility is run |

A pair and a string callable are called by `$f()`, `call_user_func`, `call_user_func_array` and the
two `forward_static_call`s alike. `__invoke` and `call`, spelled as a call or in a pair, run the
closure where the receiver may be one. `$o->m(...)`, and a pair with an object once a variable holds
it, are values the walk keeps no target of, and open.

**What is read as text.** An adaptation, a `new self`, a docblock and what it stands on come from the
syntax tree, and what a docblock says from the phpdoc scanner and the type parser. For this question
alone, a declaration has two docblocks beside each other: the one the contracts read, and the last one
that stands between its first token, an attribute or a modifier included, and its name (a closure's
`(`, a named class's `{`), or, where none does, the nearest before its first token with nothing but
white space and comments between. PHP's reflection reads those positions too, and more: it keeps a
docblock past other tokens, which this does not follow (the limits below). One raw search is left. It
asks whether a text spells `never` or `no(-)return` at all, before anything is parsed.

| Where the `never` is | exact | bound | open |
|---|---|---|---|
| the member, a parent, an interface, a trait, a `@method` tag, the magic method that runs | M | M | M |
| an override below | · | M | M |
| an unrelated class, under the same name | · | · | M |
| nowhere under that name | · | · | · |

M is marked, `·` is not. PHP leaves by every M but the last column's, where a class nobody named may
be the one. The other callees:

| Callee | Asked |
|---|---|
| `f()`, `\f()`, an imported name | every function of the name, and the global one PHP falls back to |
| a value, every candidate held: a closure, an arrow function, `f(...)`, `'f'`, `'C::m'`, one of several strings, an object's `__invoke` | each candidate |
| a value known by a callable type (`callable $f`, `Closure(): int $f`, a result declared so), a property, an element, `$o->m(...)`, `call_user_func` itself as a value | any: a `never` callable is a subtype of `callable(): int` |
| no name or class kept: `g()->m()`, `$o->$m()`, `$o::m()`, `E::A->m()`, `new $c`, `new class`, `e \|> f(...)`, a call in a `match` arm | any |
| `exit(...)`, the one builtin function declared `never` | marked |

A value is called by `$f()`, `(…)()`, `$f->__invoke()`, `$f->call($o)`, `call_user_func`,
`call_user_func_array` and the two `forward_static_call`s, their callback by position or by name.
"any" is marked whenever the project declares any `never` at all: a function, a method, a closure, or
a signature in a docblock (`@param callable(): never $f`; `array<never, never>` is not one). That is
recall given up, and only where the project writes the word: with `never` nowhere, nothing past
`$f()` is lowered.

The limits. In each the callee is one that says nothing, or there is no call in the source, and the
finding is definite at a call that is not made:

| Callee | Why |
|---|---|
| a function, method or closure that always leaves and declares nothing, `fn () => stop()` and `fn () => throw …` included; `trigger_error(…, E_USER_ERROR)`; `include` and `eval`, likewise | nothing says `never` |
| `exit(...)`, or `(new EmptyIterator)->current(...)`, held as a value the walk lost, in a project that writes no `never` | the same |
| an error of the engine's own, a call it refuses included: no such method, or one out of scope, and no magic one | the same |
| `@return Nv` with `Nv` imported by `@phpstan-import-type`, or declared by a parent alone | another class-like says so (above) |
| a docblock with another token between it and the declaration, which PHP's reflection may still give it: before `if (…) {` around a function or a class, before `$o =` of a `new class`, before a member such as `use T;`, after an abstract method's `)`, before a stray `;`; and one before an anonymous class's `extends` or `{` | a docblock is taken from the declaration's own tokens, or from right before them |
| `/** @var callable(): never $f */ $f = function () { throw …; };`, or `$f = 'leave';`, and then `$f()` | the callable held is the one asked, and it declares nothing; an inline `@var` is not a declaration this reading asks |
| `never` in a spelling the type reading does not take for it: `never\|never`, `never\|no-return`, `never&never`, `\never`; and a tag the scanner does not read: its type on the next line, `@Return` or `@Mixin` in another case, `@phan-return`, `@method never m` without parentheses, `@method never &m()` | the parser and the scanner are the ones every docblock goes through |
| `@return R` on a function that returns something else, in a body the walk cannot say so of | the declared class is the arm; a wrong docblock is believed here as anywhere |
| `array_map('f', $a)`, `usort`, `array_reduce`, `iterator_apply`, a closure handed to any function but the four above, `ReflectionMethod::invoke`, `Fiber::start` | who calls it, and whether, is the callee's |
| `$o->p` through `__get` or a hook, `$o['k']` through `offsetGet`, `__toString`, an iterator's methods, any method the engine calls | not a call in the source |
| `foreach (g() as $_)`, `$g->send(1)`: a generator's body; `new K` in a parameter's default | it runs at a place that does not spell it |
| a class or function outside the analysed files, or a class that reaches the declared one only through such a class | not read |

As a statement of its own, a call with no name kept forgets what was held, and nothing is reported.
The limits are #1311's too: a callee that says nothing needs a summary. `declared_never.rs` runs the
cells, each row with its PHP outcome and in a file of its own.

**What a replayed file depends on.** No mark reads a declaration that an edit could change without
this file being walked again, once the receiver's type is settled. That is what closes an arm, kind
by kind:

| Read | An edit is followed by |
|---|---|
| the names, and those an adaptation gives | a field of the universe digest: one that comes or goes in any file moves it, and nothing is replayed |
| a member of the class, its hint and docblock | the change of the class's file, which the affected set takes to every file that names the class and, where a declaration moved, on to the callers of those until no file is left to add (#1316) |
| a member of a parent, an interface or a used trait | the same change, through the `extends`, `implements` and `use` edges up |
| a class docblock's `@method` tag, its own type alias, and whether it has a `@mixin` | the same: it is text of that class's file |
| the classes below a bound | the same edges, those a changed or deleted file *had* among them; a class whose own base nobody declares is below nothing, since no edge says when that changes |
| whether a name has one declaration, none or several | none: the names a changed file gives and drops; several: a name one side of the edit alone declares is looked up for its other declarations, and those are followed too (#1316) |

A `@mixin` target is in none of these rows, nor is an imported alias's owner, so a mark reads
neither.

The type of the receiver itself is the walk's, and is as fresh as any type the walk holds. Two edits
move it and leave the file replayed, for a mark as for every other finding: the return type of a
function the file names only as a value (`$f = mk(...); $o = $f();`, #1318), and an alias the file
imports with `@phpstan-import-type` (#1320).

### 2.2 The mark is a property of the path

`Known::guarded` is a second bit beside `Known::thinned` (ADR-0043, D6), carried by the declared-arm
lane as well (`ContractArm::guarded`). The finite rung reads `thinned` and this verdict reads
`guarded`. The table is `guarded`'s alone. It describes the path to a binding, never its fact:
**whatever is computed from a binding carries it, and only an unconditional mint is clear.** One
constructor, `Known::derive`, makes a binding out of another.

**`thinned` moves exactly as ADR-0043 moved it (D15).** A guard's mint does not inherit it: `if (!$v)
{ return; } if (in_array($v, [1, 2], true)) { takesString($v); }` keeps its finite finding. This
knowingly keeps a false positive that verdict had, a mint over a fact an earlier guard thinned to
values the second cannot hold (#1309).

| Operation | `guarded` of the result |
|---|---|
| a parameter, a capture, a literal assigned | none |
| `$x = e`, an element or a property written, a closure's captures | those of every name `e` mentions |
| the result of a call | those of its arguments, and set past any condition point: the condition may have tested the same call, `if (is_string(g())) { takesString(g()); }` |
| a refinement, a type test's mint, an assertion tag's mint | that of the binding it refines, or of the path where there was none. Not `thinned` (D15) |
| a shape or a list built from a binding, a `foreach` target | those of the binding or the subject |
| a lane narrowed, or an arm absorbed | each arm its own; an absorbed arm adds its bit |
| a join | the union of the sides |
| a join every side reaches, none able to exit | the bits before the construct, for names no side writes |
| `unset`, a drop by the liveness gate | the binding is gone; the next one takes the path's (`Store::past_condition`) |

### 2.3 The two walks of a gated scope

A scope in which the liveness gate forgot something is walked twice, and a finding stands only
where both walks make it (ADR-0110 §2.3). The two may grade one site differently. The gate forgets a
name that a condition point had marked and a guard mints it again, decided by that guard: definite
in the gated walk and possibly in the other. Or the gate forgets it before a guard that then has
nothing to narrow: the other way round. **The possibly finding stands, whichever walk made it.** The
definite claim holds the weaker one, so the weaker one is what both walks make, and the rule that a
finding needs both walks is kept. Silence in either walk is silence.

### 2.4 Readers and states

Every reader of a premise the every-arm verdict can rest on, against every way the fact can stand.
D is the definite id, P the possibly grade, and "own" that the bit is not read.

| Reader | minted, clear | past a condition point | decided exactly by its own guard | narrowed inexactly by its own guard | tested while nothing is held | joined | re-minted | forgotten by the gate | the two walks differ |
|---|---|---|---|---|---|---|---|---|---|
| argument, value lane | D | P | the bit it had: D or P | P | P | union; D where handed back | the new premise's bits | silent | P |
| argument, declared-arm lane | D | P | the bit it had | P | n/a: no lane | union over arms; D where handed back | as above | silent | P |
| argument of a builtin | D | P | the bit it had | P | P | as above | as above | silent | P |
| argument that is a call's result | D | P | P: a guard decides a name, not a call | P | P | D where handed back, else P | n/a | the callee's envelope: D or P by the path | P |
| `return $v`, value lane | D | P | the bit it had | P | P | as the argument | as above | silent | P |
| `return $v`, declared-arm lane, object arms included | D | P | the bit it had | P | n/a: no lane | as the argument | as above | silent | P |
| `return f()` | D | P | P | P | P | D where handed back, else P | n/a | as the argument | P |
| any of these in a statement with an exit in an operand | P | P | P | P | P | P | P | silent | P |
| any of these in a walk a call binds | silent | silent | silent | silent | silent | silent | silent | silent | n/a |
| any of these on an `Asserted` premise | `phpdoc.maybe-*` | the same | the same | the same | the same | the same | the same | silent | the same |
| finite rung | own: `thinned` | own | own | own | own | own | own | silent | P |
| exact rung | own | own | own | own | own | own | own | silent | exact finding of both walks |
| every other consumer of a fact or a lane | own | own | own | own | own | own | own | as ADR-0110 says | as ADR-0110 says |

"Walked ungated" is the last column: the ungated walk alone decides nothing.

### 2.5 What a guard exempts, cell by cell

Guard by what the walk held of `$v` before it. Three letters: the side where the guard holds, the
side where it fails, and what runs after `if (!guard) { return; }`. D is an every-value finding on
the definite id, so the name is exempt; P is the possibly grade, so it is marked; X is a finding of
the exact or the finite rung, which does not ask; `-` is none. `!` says PHP 8.6 never came to the
site, over a pool of values of every type. No D carries one. The table is a test
(`exact_guard.rs`), as are the composed guards and their PHP outcomes.

`nothing` is `array $v`; `read` is `$a['k'] ?? null`; `lane` is `int|string`, and `lane?` with
`null`; `bool` is `int|bool`; `finite` is `1|'a'`; `exact` is `mixed` past `is_string` and
`is_numeric`; `inexact` is `string` past `ctype_alpha`.

```text
guard                        nothing  read     mixed    untyped  ?int     int      string   ?string  lane     lane?    bool     callable finite   exact    inexact
is_int($v)                   P!-P!    P-P      D-D      D-D      DPD      D-!D     -!D-!    -!D-!    DDD      DDD      DDD      P!-P!    XXX      -!D-!    -!P-!
is_string($v)                P!-P!    P-P      D-D      D-D      -!D-!    -!D-!    D-!D     DPD      DDD      DDD      -!D-!    P-!P     XXX      D-!D     P-!P
is_numeric($v)               -!--!    ---      ---      ---      DPD      D-!D     DPD      DPD      PPP      PPP      DDD      -!--!    XXX      D-!D     P!PP!
is_bool($v)                  P!-P!    P-P      D-D      D-D      -!D-!    -!D-!    -!D-!    -!D-!    -!D-!    -!P-!    DDD      P!-P!    -!X-!    -!D-!    -!P-!
is_null($v)                  X!-X!    X-X      X-X      X-X      XDX      -!D-!    -!D-!    XDX      -!D-!    XDX      -!D-!    X!-X!    -!X-!    -!D-!    -!P-!
is_scalar($v)                -!--!    ---      ---      ---      DPD      D-!D     D-!D     DPD      D-!D     D-D      D-!D     --!-     X-!X     D-!D     P-!P
is_callable($v)              -!--!    ---      ---      ---      -!D-!    -!D-!    PPP      PPP      PPP      PPP      -!D-!    --!-     -!--!    P!PP!    PPP
$v !== null                  -X!-     -X-      -X-      -X-      DXD      D-!D     D-!D     DXD      D-!D     DXD      D-!D     -X!-     X-!X     D-!D     P-!P
isset($v)                    --!-     ---      ---      ---      DPD      DP!D     DP!D     DPD      DP!D     DPD      DP!D     --!-     X-!X     DP!D     PP!P
$v !== ''                    -X!-     -X-      -X-      -X-      D-!D     D-!D     DXD      DXD      PXP      PXP      D-!D     -X!-     X-!X     D-!D     P-!P
$v !== 'a'                   -X!-     -X-      -X-      -X-      D-!D     D-!D     PXP      PXP      PXP      PXP      D-!D     -X!-     XXX      D-!D     PXP
$v !== 0                     -X!-     -X-      -X-      -X-      PXP      PXP      D-!D     D-!D     PXP      PXP      PXP      -X!-     X-!X     D-!D     P-!P
$v > 0                       --!-     ---      ---      ---      PPP      DDD      PPP      PPP      PPP      PPP      PPP      --!-     --!-     PPP      PP!P
$v                           ---      ---      ---      ---      PPP      PPP      DPD      DPD      PPP      PPP      PPP      --!-     X-!X     DPD      PP!P
$v != null                   ---      ---      ---      ---      PPP      PPP      PPP      PPP      PPP      PPP      PPP      --!-     X-!X     PP!P     PP!P
in_array($v, [1, 'a'], true) X!-P!    X-P      X-P      X-P      XPX      XPX      XPX      XPX      XPP      XPP      XPP      X!-P!    X-!X     -!P-!    XPX
ctype_upper($v)              -!--!    ---      ---      ---      P!PP!    P!PP!    PPP      PPP      PPP      PPP      P!PP!    ---      -!--!    P!PP!    PPP
str_starts_with($v, 'x')     -!-!-!   ---      ---      ---      P!P!P!   P!P!P!   PPP      PPP      PPP      PPP      P!P!P!   -!--!    -!--!    P!PP!    PPP
class_exists($v)             -!-!-!   ---      ---      ---      P!P!P!   P!P!P!   PPP      PPP      PPP      PPP      P!P!P!   -!--!    -!--!    P!PP!    PPP
strlen((string) $v) > 3      --!-     ---      ---      ---      PPP      PPP      PPP      PPP      PPP      PPP      PPP      --!-     -!--!    PPP      PPP
$v instanceof Tagged         -!--!    -!--!    -!--!    -!--!    -!D-!    -!D-!    -!D-!    -!D-!    -!P-!    -!P-!    -!P-!    -!--!    -!X-!    -!D-!    -!P-!
isStr($v)                    -!--!    ---      ---      ---      -!--!    -!--!    --!-     ---      ---      ---      -!--!    --!-     ---      --!-     --!-
gettype($v) === 'string'     -!--!    ---      ---      ---      P!PP!    P!PP!    PP!P     PPP      PPP      PPP      P!PP!    --!-     ---      PP!P     PP!P
```

By where the value comes from (D18), in the same notation. `call` returns `int|string` and never an
`int`; `strlen` is `strlen($s . 'a')`.

```text
guard           int      mixed    union    call     strlen   prop     elem     const    arith    copy     copyint  byref    refmix   capture  foreach  catch    static   global
is_int($v)      D-!D     D-D      DDD      P!PP!    P-!P     P-!P     P-P      X-!X     P-!P     P-P      P-!P     P-!P     P-P      P-P      P-P      -!--!    --!-     -!--!
is_string($v)   -!D-!    D-D      DDD      PP!P     -!P-!    P!-P!    P-P      -!X-!    P!-P!    P-P      -!P-!    P!-P!    P-P      P-P      P-P      -!--!    -!--!    -!--!
is_numeric($v)  D-!D     ---      PPP      P!PP!    P-!P     --!-     ---      X-!X     --!-     ---      P-!P     --!-     ---      ---      ---      -!--!    --!-     -!--!
$v !== null     D-!D     -X-      D-!D     P-!P     P-!P     -X!-     -X-      X-!X     -X!-     -X-      P-!P     -X!-     -X-      -X-      -X-      --!-     --!-     -!--!
$v !== ''       D-!D     -X-      PXP      PX!P     P-!P     -X!-     -X-      X-!X     -X!-     -X-      P-!P     -X!-     -X-      -X-      -X-      --!-     --!-     --!-
$v > 0          DDD      ---      PPP      PP!P     PP!P     --!-     ---      X-!X     ---      ---      PPP      ---      ---      ---      ---      --!-     --!-     -!--!
$v              PPP      ---      PPP      PP!P     PP!P     --!-     ---      X-!X     ---      ---      PPP      ---      ---      ---      ---      --!-     --!-     -!--!
```

## 3. Decision 2: the premise ladder (PENDING ratification)

1. **Stratum.** The fact is `Verified`: a native declaration, a runtime test, a reflected builtin
   envelope. An `Asserted` fact never reaches the definite id (ADR-0052 §5).
2. **Mode.** The file's own mode, through the existing witness set (`native_rejects_base`). There
   is no second coercion table. In a coercive file only a cell that refuses every inhabitant
   qualifies: `int` into `string` is accepted, and `string` into `int` accepts `'5'`, so both are
   silent there.
3. **Carrier.** The possibly grade's own carriers and no more. A property fetch is not one (#421).
4. **Liveness and path.** Whatever drops a fact keeps it dropped, the liveness gate included
   (ADR-0110). A fact that stands is judged by the path rule of §2.1.
5. **Null.** An implicit-nullable default and the internal-null carve-out (ADR-0056 §9.3) admit
   `null` as they do today. `?int` into `int` is `Partial`.
6. **Float.** A fact with a `float` arm declines: the value domain's `float` admits integers, so
   it is not the runtime's `float`. So does a declared-arm lane a docblock kept a type out of
   (#1289): what is left is not every value there is.
7. **Object arms.** The return seam reads a class arm where the class can have no subclass, and an
   all-refused list of them is definite. The argument seam has no class-arm reading. It gets one
   in a follow-up slice, from the sufficient condition that needs no hierarchy: against a native
   type made of `int`, `float`, `bool` and `null`, and of `string` in a strict file, no object
   binds whatever its class.
8. **Generics.** A template-typed parameter has no `Verified` fact, so it stays on the possibly
   grade.

## 4. Decision 3: the receiver fold (PENDING ratification; landed with S1b, #1289)

A method call on a declared receiver fails when every arm of the receiver fails. A class arm
fails under the closure ladder it is judged by today (descendants enumerated, no `__call`, no
magic docblock member). A **non-class arm is a failing arm** rather than a reason to decline:
`null` where the call is not nullsafe, a scalar or an array always, since `?->` does not excuse
one. With `?->` a `null` arm passes, so the call is `Partial` and silent. The id follows the
lane's minimum stratum, as today. The property lane is unchanged: a property read on `null` is a
warning, a different consequence.

## 5. Decision 4: virtual receiver binding (PENDING ratification; landed with S3b, #945)

A member call whose receiver is itself a call carries that receiver as the assignment that would
bind it, and the call is judged as a call on the variable: `e->m()` and `$v = e; $v->m()` produce
the same finding at the same grade, in every lane at once (undefined method, declared receiver,
null and non-object receiver, the outer call's arguments and arity). There is one binding, the
assignment's, and one set of receiver checks, the variable's.

- **Scope.** A function, static or method call, a chain of them, `?->` included, and a call on
  `(new C)`. A property or element receiver (`$this->repo->find()`, `$a[0]->m()`), an in-place
  callee and a pipe's result keep their silence (#945).
- **The binding is on a copy.** It is made from the env and store the statement is entered with,
  after the liveness gate (ADR-0110), and dropped: the statement that follows sees what it saw
  while the receiver was opaque. The value of the outer call is still unknown, so `$x = e->m()`
  binds nothing new.
- **`e` is judged as an assignment's call.** Its own arguments draw what `$v = e` draws, which is
  more than a nested call draws today (`phpdoc.param-mismatch`).
- **Null-safe.** A `?->` call binds nothing (ADR-0075 §3.1), so nothing is known past one. PHP
  short-circuits the rest of the chain there, so the two programs differ and silence is right.
- **A pipe into `f()->m(...)`** is that member call and is judged as the written one is.

**A receiver the body also tests is not judged** (D24, PENDING ratification). `e->m()` is judged
when every *other* `e` of the enclosing body starts a chain of method calls that is a statement,
its value dropped. Beside any other use, `e->m()` is left as opaque as it was: no binding, no
finding. `if (method_exists(e(), 'm')) { e()->m(); }`, `if (e()->has('m')) { e()->m(); }` and
`if (e()) { e()->m(); }` are how a program asks a library what it offers. Where `e()` is known to
fail the test, PHP never enters the branch, and a finding there reports a program that runs
cleanly.

- What reads the value does not matter, so there is no list of tests to keep complete: a
  condition, an assignment, an argument, a `return`, an operand. A chain with a `?->` in it
  counts even as a statement, since the `?->` decides what runs.
- **A chain a statement prints whole is dropped too** (D27, #1345, 2026-12-26, PENDING
  ratification): a whole operand of `echo` or `<?= ?>`, or of a `print` that is itself a
  statement, parentheses or not. No later code reads what is printed, unless the program
  reads its own output back (below), so `echo e->a(); echo e->b();` judges both. A larger
  operand (`echo e->a() ? 1 : 2;`, `echo 'x' . e->a();`, `echo f(e->a());`), a `?->` in the
  chain, `echo e;` and a `print` used as a value are still read.
- A use does not test itself. `e->a(); e->b();` judges both; `$x = e->a(); e->b();` judges `a`
  alone; two uses that are read judge neither.
- The same `e` is the same source text, up to spacing, comments, case and quote style. The body
  is the outermost function, method or hook with everything nested in it; the file's top level
  is one body. The tables are on `steins-syntax`'s `lower_tested`, computed once a file.
- It is an exception to the invariant that only removes findings: `if (e()) { $v = e();
  $v->m(); }` still reports. It stands in for the rule that a condition proven false ends its
  branch (#1324), under which neither form would.

Its known reach. Each of these leaves a guarded receiver judged, so a finding can stand in code
PHP never runs, until #1324:

- A guard on `e` spelled another way: `0x1` for `1`, `array()` for `[]`, a heredoc for a quoted
  string, a named argument for a positional one, an alias of the object (`$that = $this`), an
  imported name for its qualified one, a pipe (`if (1 |> f(...)) { f(1)->m(); }`).
- A guard in a helper the body calls, or in its caller.
- A dropped chain that does not return. After `e()->fail();` with `fail(): never`, `e()->m();` is
  dead code. A `never` method called on a variable ends the path; one called on a call's result
  does not. The commoner form is a method that throws without saying so, an assertion written as
  a statement: after `e()->assertHas('m');`, `e()->m();` is reported, as its written twin is.
  Printing may not return either: it may run a `__toString` that throws or exits, or throw on a
  value that has no string form.
- Output read back (D27). `ob_start(); echo e()->has('m'); if (ob_get_clean()) { e()->m(); }` tests
  `e()` through what it printed, and `e()->m();` is reported, as its written twin is.

Two more exceptions to the invariant, both silence:

- **Code in the arguments of `e` may write what `e` reads.** `$o->b($o->set())->m()` runs
  `set()` before `b()` is entered, and an assignment binds `b()`'s value from the heap as it was
  before both, so `$r = $o->b($o->set()); $r->m();` can report `null` where PHP holds an object.
  The binding of a call receiver forgets the heap first and does not inherit that. Any expression
  that may run code counts, a pipe, a property hook, a string conversion or an anonymous class
  among them, and so does one left of `e` in the same statement. An `echo` prints each operand
  before it evaluates the next, and printing an object runs its `__toString`, so there any
  operand counts but a literal, a signed number, a magic constant and `X::class` on a written
  name. That is read off the syntax alone, so findings stay lost behind an operand that holds
  no object: `echo $i, $o->b()->m();` and `echo PHP_EOL, $o->b()->m();` do not report a `null`
  that `$o` is known to hold, though `$i` is an integer.
- **A receiver nested in the arguments of more than 16 others is not judged**, which keeps the
  cost of `f(f(…)->m())->m()` in proportion to its length.

What else stays short of the written twin, silence each time:

- The value of `e->m()` is unknown, so `g(e->m())` checks nothing against `g`'s parameter, where
  `g($v->m())` does.
- A finding about the receiver itself (`null`, a non-object, an undefined method) is silent where
  `e->m()` stands in a `switch` subject, a `case` label or an `unset`, under `@`, or in the arm of
  a `match`.
- `e?->missing()` draws nothing, as `$v?->missing()` draws nothing.
- Property and element receivers, in-place callees and pipe results are left to #945.

Staged exception to ADR-0099's "a site resolves once": the effect, purity and throw lanes still
see an opaque callee there, and their output is unchanged. ADR-0099's receiver form removes the
exception when it covers a call receiver (#945).

## 6. Decision 5: feeders (PENDING ratification; lands with S3, S4a and S4b)

- **A summary walk needs no binding** (S3a, #1174). A call with no argument to propagate still
  walks the callee's body for its summary, once, and its findings are discarded. This ratifies
  ADR-0057 §3 T2 as built; what was built is that ADR's 2026-12-25 amendment. An object of proven
  class that a call returns is judged at a declared parameter as the `new` it stands for, whether
  or not the call has arguments. A call's result as the receiver itself (`mk()->m()`) is §5's.
- **The pipe operator is judged as the call it is, and changes no flow** (S4a, D23). `e |> f(...)`
  is judged as `f(e)`, from a second reading of the statement or header that stands beside the
  one the lowering keeps. The walk takes from it the findings that point inside a pipe and the
  value a plain `$x = …` binds, and nothing else; a call declared `never` binds nothing. Every
  flow question reads the statement as it was with the pipe unread, so a pipe statement is still
  a barrier that falls through, keeps nothing and is a call with no name kept (the table above),
  and `e |> exit(...)` ends no path. Ending one at a pipe is left to the change that gives
  `never` one treatment in every position.
- **Callable values** (S4b): a method first-class callable, an array callable and an in-place
  callee resolve to the method or closure they name.

## 7. Not decided here

Left open: a guard's mint in the exact and finite rungs is not asked whether it is exact (#1309); a
side the held fact refutes is reported as possibly rather than not at all (#1310); no summary says
that a callee never returns unless it declares it, and some callees run without a call to read
(#1311).

The top-level rule (ADR-0063's amendment) is untouched; #840 carries its own decision. The
`strict` floor of the possibly grade is untouched.

## 8. Consequences

- New definite findings on the default surface, each on code that raises a `TypeError` whenever the
  function's own premise reaches it.
- New `strict` findings: where the every-arm verdict stands past a condition point it was silent and
  is now the possibly grade. `if (gettype($v) === 'string') { takesString($v); }` over `int $v` is
  one, on a call that never runs. "May" is what is claimed there, as with every possibly finding
  behind a guard the walk does not decide (D17).
- A true finding behind a guard that proves something of a string without being decided by it
  (`ctype_upper($s)`, `str_starts_with($s, 'x')`), behind the truthiness of a `?int`, or behind
  `is_string` over `callable`, is the possibly grade: the guard is not exact.
- So is one behind any guard of a name that is not a parameter (D18): `$x = g(); if ($x !== null) {
  takesString($x); }` over `g(): ?int`, `$w = $v; if (is_int($w))`, a tested property or element
  read. That holds even where the value does occur, or where the guard could not have failed.
- Where a docblock repeats the native type, a `phpdoc.param-mismatch` or
  `phpdoc.return-mismatch` becomes the definite `type.*` finding at the same place.
- A true always-throwing call under an unrelated condition, or after an undecided early return, is
  seen under `strict` only. That is recall given up for a rule with nothing to enumerate.
- So is one past a call whose callee the walk does not hold, in a project that declares any `never`
  (§2.1).
- So is one past `current()` or `key()` on an `Iterator`, which may be an `EmptyIterator`, in any
  project.
- A name that a second file starts or stops declaring walks every file again on a warm run.
- php-typing-conformance gains one pass with S1a.

## 9. Amendment pointers

| ADR | Says |
|---|---|
| 0043 | the 2026-10-11 table's `Union`, `Refined`, `General` row: refused in every arm at `Verified` is definite (§2) |
| 0081 | §A1 and amendment B's "all-arms-rejected verdict" silence, and the 2026-10-27 amendment's "not reopened", are superseded at `Verified` (§2); the `Asserted` rows stand |
| 0052 | §5's consumption rule is what §3.1 applies |
| 0057 | §3 T2 is ratified as built by §6 |
| 0063 | the top-level amendment is untouched (§7) |
| 0099 | §5's recorded exception is staged against its receiver form |

## 10. Witness appendix (S1a)

Outcomes from PHP 8.6. A strict-mode file unless noted; `takesX` has one native parameter of type
`X`. "Before" is 0.2.0 under `contracts`. The tests are `every_arm_definite.rs`,
`exact_guard.rs`, `undecided_exit.rs` and `declared_never.rs`.

| Id | Shape | PHP | Before | Now |
|---|---|---|---|---|
| E01 | `f(int $v) { takesString($v); }` | TypeError | silent | reports |
| E02 | `f(string $s) { takesInt($s); }` | TypeError, `'5'` and `'abc'` alike | silent | reports |
| E05 | `f(int\|bool $v) { takesString($v); }` | TypeError on both arms | silent | reports |
| E06 | `f(int $v): string { return $v; }` | TypeError | silent | reports |
| E08 | `$l = strlen($s); takesString($l);` | TypeError | silent | reports |
| E10 | `$w = $v; takesString($w);` with `int $v` | TypeError | silent | reports |
| Hook | `public int $n { set { takesString($value); } }` | TypeError | silent | reports |
| N25 | `try { takesString($v); } catch (\TypeError) {}` | TypeError raised, caught | silent | reports, as `takesString(5)` in the same `try` does |
| N27 | `takesString(...[$v])` | TypeError | silent | reports |
| spread | `two(...[$v, 'x'])` with `two(string $a, int $b)` | TypeError | one | both arguments, on one column |
| g9 | `try { takesString($v); } finally { c(); }` | TypeError | silent | reports |
| g10 | `?int $v`: `if ($v !== null) { takesString($v); }` | TypeError | silent | reports |
| g11 | `mixed $v`: `if (is_int($v)) { takesString($v); }` | TypeError | silent | reports |
| g12 | `mixed $v`: `if (!is_int($v)) { return; } takesString($v);` | TypeError | silent | reports |
| join | `if ($c) { c(); } takesString($v);`, with an `else`, a `match`, a `foreach` | TypeError | silent | reports |
| g8 | `int $v, bool $c`: `if ($c) { takesString($v); }` | TypeError when `$c` | silent | `strict`: possibly |
| control | `if ($c) { return ''; } return $v;` | TypeError unless `$c` | silent | `strict`: possibly |
| h12, copied, called with | a fact refined, copied or passed on after an undecided exit | TypeError unless `$c` | silent | `strict`: possibly |
| f1, f2, f4 | `gettype($v) === 'string'`, `get_debug_type($v) === 'string'` before the call or `return` | clean | silent | `strict`: possibly |
| f3 | `$w = $v; if (is_string($w)) { takesString($v); }` | clean | silent | `strict`: possibly |
| g2, g3 | the test stored first; `$v !== $v` | clean | silent | `strict`: possibly |
| a1, a2 | `is_string($w) && $v > 0` in either order | clean | silent | `strict`: possibly |
| D14 | `string $s`: `if (!is_numeric($s)) { return; } if (ctype_upper($s)) { takesInt($s); }` | never called | silent | `strict`: possibly |
| D18 | `$l = strlen($s . 'a'); if ($l < 1) { takesString($l); }`; `$r = g(); if (is_int($r)) { takesString($r); }` where `g(): int\|string` returns no `int`; the same of a typed property | never called | silent | `strict`: possibly |
| nothing held | `array $v`: `if (is_int($v)) { takesString($v); }` | never called | silent | `strict`: possibly |
| nested | `mixed $v`: `is_int($v)` twice, then `takesString($v)` | TypeError | silent | reports |
| operand | `int $v`: `$w = $v; pair(is_string($w) ? 1 : throw …, $v);` with `pair(mixed $a, string $b)` | leaves before the call | silent | `strict`: possibly |
| D16 | `bail(); takesString($v);`, `bail()` declared `@return never` | never called | silent | `strict`: possibly |
| D16, undeclared | the same with no declaration | never called | silent | reports (§2.1) |
| cast, `=== true` | `$v === (string) $v`, `is_string($v) === true` | clean | silent | `strict`: possibly |
| exits | `$w = $v`, then an exit every `int` takes, then `takesString($v)` | leaves before the call | silent | `strict`: possibly |
| call | `if (is_string(g())) { takesString(g()); }` with `g(): int` | clean | silent | `strict`: possibly |
| walks | §2.3, one function for each direction | TypeError | silent | `strict`: possibly |
| direct | `is_string($v)`, `is_scalar($v) && !is_int($v)`, `match (true)`, `in_array`, `instanceof`; the call as an operand of `&&`, `\|\|`, `?:`, `??` | clean | silent | silent |
| N02 | `f(int $v) { takesFloat($v); }` | clean | silent | silent |
| N03 | `f(Open $o) { takesTagged($o); }` | TypeError for `Open`, clean for a subclass implementing `Tagged` | silent | silent |
| N05 | `if (is_string($v)) { takesString($v); }` with `int $v` | clean | silent | silent |
| N06 | `$v = (string) $v; takesString($v);` | clean | silent | silent |
| N07 | `mutate($v); takesString($v);` with `mutate(&$x)` | clean | silent | silent |
| N08 | `$r = &$v; $r = 'x'; takesString($v);` | clean | silent | silent |
| N13 | `while (c()) { takesString($v); $v = 'x'; }` | the first pass throws | silent | silent: the join is partial |
| N14 | `f(int $v) { takesIntOrString($v); }` | clean | silent | silent |
| N18 | `f(?int $v) { takesInt($v); }` | TypeError for `null` only | silent (`strict`: possibly) | unchanged |
| N23 | `if (c()) { $v = 'x'; } takesString($v);` | TypeError on one path | silent (`strict`: possibly) | unchanged |
| N24 | `$f = function () use (&$v) { $v = 'x'; }; $f(); takesString($v);` | clean | silent | silent |
| N28 | `f(mixed $v) { takesString($v); }` | depends on the value | silent | silent |
| N29 | `extract(['v' => 'x']); takesString($v);` | clean | silent | silent |
| E01c | E01 in a coercive file | clean | silent | silent |
| E02c | E02 in a coercive file | `'5'` clean, `'abc'` TypeError | silent | silent |
| G1 | coercive `takesString(new \GMP(5))` | clean (cast handler) | silent | silent |
| G2 | coercive `takesInt(new \GMP(5))` | TypeError | reports | reports |
