# Object/method world: native object acceptance over a trinary is-a oracle

Motivation, measured: 100% of the legacy monorepo's 405 phpdoc.* sites are method
calls (Transform #2 measurement), and 9 of the 18 triaged conformance
fails share one root cause — non-scalar types lower to `None` and are
never checked. Method call-site *resolution* already exists (all six
receiver forms, chain walk, final/private override guard, arg check,
descent); this milestone gives it types to check.

1. **Object types join `NativeType`**, not a parallel type:
   `TypeMember::Instance(fqn)` (namespace-resolved at lowering) sits
   beside the scalars, so `Foo|null`, `Foo|false`, `A|B` are one union
   shape and ADR-0042 failure arms extend to object-returning builtins
   unchanged. `self`/`static`/`parent` remain unlowered (silent) —
   late-static-binding is not v1.
2. **Enums become class-likes**: `ClassDecl { is_enum }` with cases as
   members; `ArgValue::EnumCase(class, case)` (an object value of the
   enum class) and `ArgValue::ClassConst(class, konst)` replace the
   `Other` erasure. Class-const *value* resolution imports only literal
   initializers in v1; anything else stays unproven.
3. **The is-a oracle is trinary** — Yes / No / Unknown — and **No
   requires a completely enumerated hierarchy**: every ancestor edge
   (parent chain + transitive `implements`) resolved inside the project
   or found in the catalog's builtin hierarchy, and the target absent
   from that closed set. A chain that leaves the project into an
   uncatalogued builtin, an ambiguous class, or a trait-using region
   yields Unknown (silent). This is the Certainty discipline applied to
   subtyping: membership is provable, non-membership only under closure.
   `instanceof` evaluation and catch matching move onto the same oracle;
   the existing exact-class heap (ADR-0036) supplies the value's class,
   and instanceof still binds no exactness fact (membership is not
   exactness).
4. **Acceptance**: `is_type_error` gains a definite-No arm — object
   value whose exact class is-a-No against every union member. The
   phpdoc side opens `contract_touches_class` on the same oracle. The
   four-layer domain stays object-free (ADR-0035/0038 extensionality);
   objects ride the CVal/heap path, as today.
5. **Gate discipline for the opening**: object acceptance can surface
   *true* positives on the corpus where the expectation is zero
   proof-layer diagnostics. Every new corpus finding is triaged verbatim
   (5-sample minimum per class); false positives are fixes, true
   positives are reported to the orchestrator with the triage before
   any expectation-table change. Silence-by-default (Unknown) is the
   safety valve at every stage boundary.
6. **Transforms unlock last**: method sweeps key on `Sym::Method`, the
   eligibility split reuses the `final_or_private` predicate
   (promotable) vs everything else (`method-inheritance` refusal per
   ADR-0041), and the legacy monorepo's 405-site re-measurement is the milestone's
   closing number.

Staging (each boundary gate-verified): (1) lowering only — enums,
`Instance` members, new `ArgValue` forms, zero behavior change; (2) the
is-a oracle + instanceof/catch migration; (3) native acceptance
definite-No + corpus triage; (4) phpdoc-side class contracts (tripwire
management); (5) transforms to methods + re-measurement.

## Amendment (2026-07-24): return-position `static`/`self`/`parent` — the minimum-bound check

§1's sentence — "`self`/`static`/`parent` remain unlowered (silent) —
late-static-binding is not v1" — covered two different problems with one
posture, and only one of them is hard. General LSB (resolving *which*
class `static` names at a use site: `new static`, `static::` dispatch,
`static` flowing through phpdoc into call-result types) needs
receiver-tracking machinery v1 does not have; that half stands. Return-
**position** checking needs none of it: a downward-closure lemma turns
the check into a plain is-a question the landed trinary oracle already
answers, so the ADR-0030 registry entry-3 deferral is discharged and the
position comes into v1 scope. Empirical anchor (PHP 8.5.8, `php -r`,
both modes — object return checks are strict/coercive-independent): a
`: static` method returning an object not is-a the *declaring* class
throws `TypeError` on **every** receiver, including the declaring class
itself; returning `new self()` from an open class throws only on
proper-descendant receivers.

1. **The minimum-bound lemma (the soundness core).** A method of class
   `C` declared `: static` must return an instance of the late-bound
   class `T` — the class the method was called on. Every possible `T`
   satisfies `is_a(T, C) = Yes` (only `C` and its descendants inherit
   the method). Is-a is transitive, so for a returned value of **exact**
   class `V`: `is_a(V, C) = No` implies `is_a(V, T) = No` for every
   valid `T` — a value that fails the declaring class fails every
   possible late-bound class. `C` is therefore a *necessary* bound, and
   violating it is a proven `TypeError` on every execution of that
   return, for every receiver: no assumption about which subclass is
   live is ever made, so the ADR-0002 worst-case refusal is not touched.
   The same argument covers `: self` (bound = `C` directly, not even
   late-bound) and `: parent` (bound = the resolved parent) — strictly
   easier cases of the same shape.

2. **The lowering (the only code change).** Return position only: a
   native return hint that is bare `self`/`static`/`parent` — or the
   `?`-nullable of one — lowers to an ordinary `TypeMember::Instance`
   of its **bound**: the enclosing class for `self`/`static`, the
   resolved `extends` parent for `parent` (no parent, or an
   unresolvable one, leaves the hint unlowered — silent). Concretely:
   `lower_method` records the keyword shape (it has no class context),
   and the FQN-stamping pass in `SyntaxTree::build` — which owns the
   enclosing class's resolved name — synthesizes `MethodDecl.ret`;
   `display` carries the source-cased resolved FQN, so the message
   renders the bound class (PHPStan message parity: "should return
   BrokenBuilder"). Everything else keeps §1's silence, each leg
   deliberate: the keywords inside a union type (`static|Foo` — legal
   PHP) stay unlowered v1; parameter and property positions stay
   unlowered (out of this amendment's scope, not blocked by it);
   closure `: static` stays unlowered (closures lower without class
   context); phpdoc `@return static` stays `ContractTy::Opaque`
   (ADR-0029 side unchanged — a contract-layer bound could ride the
   same lemma later, taken up on demand).

3. **The check is the existing check.** No new registry id, no new
   emitter: `type.return-mismatch` fires through the landed return-site
   pipeline, and every fact strength the lemma requires is already
   gated there:
   - **Exactness** — the object definite-No arm consumes only
     allocation-proven exact classes (`ArgValue::New` / `EnumCase` via
     `proven_object_class`); a membership-only class never reaches it.
     This is load-bearing, not incidental (the e0b0472 G1 discipline):
     for a value known only as lower bound `L`, the runtime class `R`
     may sit *between* `C` and `L` (`R` extends `C` extends `L`), so
     `is_a(L, C) = No` proves nothing about `R` — the No is licensed
     only by an exact class.
   - **`$this` is silent by construction** — `return $this` (the
     universal fluent shape) resolves to no exact allocation, and
     rightly so: `$this` *is* a late-bound instance and satisfies
     `: static` on every receiver.
   - **Oracle discipline** — the is-a `No` requires the completely
     enumerated hierarchy (§3); any open edge yields Unknown → silent.
   - **Stratum** — the native return check already requires all-
     Verified premises (ADR-0052 §5); an Asserted-derived value stays
     silent.
   - **Descent guard-blindness** — `object_world_guard_blind` applies
     unchanged; the check runs only in the plain per-scope pass.
   Scalar returns against the lowered bound come for free and are
   equally sound: `return 42` from `: static` is an unconditional
   `TypeError` in both modes (no scalar coerces to an object;
   `member_accepts_*` already rejects scalars against `Instance`
   members).

4. **The refusal, anchored — `new self()` under `: static` in an open
   class.** Verified above: it runs clean when called on the declaring
   class and breaks only on proper-descendant receivers — a
   works-but-worst-case shape, exactly what ADR-0002 refuses ("the
   program works" outranks the worst-case static reading). PHPStan
   reports it by worst-casing the declared type; Steins is silent *by
   construction*, not by special case: `is_a(C, C) = Yes`, and the
   check tests only the necessary bound (point 1). A contract-layer
   (`phpdoc.*`-style) reading was considered and refused: `: static`
   is a per-receiver *family* of contracts, and `new self()` satisfies
   the family member actually exercised on the declaring class — even
   "declared contract violation" over-claims. If demand materializes
   it is a policy-profile candidate (ADR-0050's named-stage lane),
   never core. No conformance case requires it: the suite's fixture
   class is `final`, where no conditional shape can exist.

5. **Sufficiency is never checked.** The lowered bound is
   necessary-only: Yes (a subclass instance, `$this`) and every
   Unknown are silent. A `: static` method returning an exact
   *sibling-branch* subclass instance breaks on some receivers and not
   others — the same conditional family as point 4, the same refusal.

6. **One-slice implementation, gates.** One slice: (a) steins-syntax —
   `MethodDecl` gains the recorded return-keyword shape (kind +
   nullability), captured in `lower_method` for bare/nullable
   `Hint::Static`/`Hint::Self_`/`Hint::Parent`; the `SyntaxTree::build`
   FQN-stamping loop synthesizes `ret` (parent leg consults
   `ClassDecl.parent`, skipping when absent); (b) steins-infer —
   **zero changes**; (c) tests pinning: the fixture shape (final class,
   `return new Unrelated()`) → one `type.return-mismatch` at the return
   line; `return $this` silent; `new self()` in an open `: static`
   class silent (the point-4 refusal); subclass return silent;
   open-hierarchy (uncatalogued parent on the returned class) silent;
   `?static` + `return null` silent; `static|Foo` union silent;
   `return 42` from `: static` reported; the honesty transform
   unmoved on `: static` methods (`decide_return` already skips
   `Instance`-bearing rets — the `has_instance` filter — so the
   transform sees exactly the pre-amendment `None` behavior). Gates:
   workspace tests, clippy `-Dwarnings`, fp-gate (proof-layer zero
   expectation stands; any monorepo hit is a §5 verbatim-triage — a
   true `: static`-vs-unrelated-class return is a genuine runtime
   fatality, reported to the orchestrator before any expectation-table
   change), conformance rerun (`objects_static_return_mismatch` closes:
   the harness tag group accepts the single return-site finding; zero
   flips elsewhere).

## Amendment (2026-10-03): class identity is resolved, not spelled — PENDING ratification

**Status: PENDING ratification.** Designed autonomously under the owner's standing
direction (issues #926 and #917, the default-surface false-positive sweep #963).

§3's oracle compared two class names as spellings: `Real` is-a `Alias` was `No`
whenever `Alias` was not literally on `Real`'s supertype closure. Two names for one class
reach the walk from two places, and both were proven false positives under `strict_types`
and in `throw.undeclared` (PHP accepts every one of them):

- a project's `class_alias(Real::class, 'Alias')`, which the index already folded for
  existence (the alias name resolves to the target's declaration site) but the is-a walk
  never consulted; and
- php-src's one class-level stub `@alias`: `DOMException` is also `Dom\DOMException`, and
  `ReflectionClass::getName()` answers `DOMException` for either.

**The rule.** Names meet as **identities**. `Cx::class_identity(name)` is the project
declaration's own lowercase FQN when `find_class` answers `Unique` (an alias edge shares
its target's site, so alias and target answer one declaration); else, for a name no
project file declares, the declared name of the catalog class it is a second name of
(`steins_catalog::builtin_class_alias`); else the name itself. `supertype_walk` compares
the identity of every visited node with the identity of the target, so the reflexive
`Yes`, the `seen` set and the `Stringable` special case all speak identity. An ambiguous
name is its own identity for the reflexive check; a `No` against it holds only when the
walk enumerated none of the identities the name can bind to (the index keeps them:
`alias_candidates`). Enumerating one — PHP-Parser's BC shim
`class_alias(NewItem::class, OldItem::class)` beside `if (false) { class OldItem extends
NewItem {} }`, or a conditional alias to two targets — answers `Unknown`. A name no
enumerated class can be keeps its `No`: a third class passed to the ambiguous alias still
reports.

**The alias fold is a candidate-set fixpoint.** The index mints `class_alias` edges from
the edge multiset, never from call order. A textual name's identity set is itself; for
every surviving edge, `cand[alias] ∪= ident(target)`, where `ident(t)` is `{t}` when `t` is
textual (declared, unique or ambiguous) and `cand[t]` otherwise; the sets only grow and are
bounded by the textual names, so the loop ends, and a cycle no declaration stands under ends
with empty sets and names nothing. Each name is then finalized from its set: the name is
itself a textual declaration, or has two candidates, or one that is textually ambiguous →
**ambiguous** (the index keeps the sorted textual candidates, `alias_candidates`); exactly
one candidate unique in the project → that declaration's site; an empty set mints nothing.
So `class_alias(Real::class, 'A1'); class_alias('A1', 'A2');` resolves in either order, and a
name two routes bind to different classes (`class_alias('Z', 'Y'); class_alias(T::class,
'Y');` with `Z` an alias of `W`) is ambiguous instead of the first route's class, which a
round-by-round snapshot got wrong (the member lane then proved an absence on it). Two
edges to one class name it uniquely. The fold reads the edge multiset, not call order:
across files a target resolves through autoload; a same-file `class_alias` written before
its target exists fails at runtime and the fold still mints it, which can lose a
`TypeError` proof and never make one. The affected-set declaration table repeats its alias
pass to the same fixpoint, so a file naming the end of a chain still reaches the declaring
file in one hop.

**A catalog name cannot be minted.** A `class_alias` whose alias name the catalog declares
(`Stringable`, `Dom\DOMException`, any engine class-like, enums included) mints nothing: PHP
refuses to redeclare an engine class and `class_alias` returns false, so the catalog keeps
the name's identity. A guarded polyfill (`if (PHP_VERSION_ID < 80000) {
class_alias(MyStringable::class, 'Stringable'); }`) therefore no longer shadows `Stringable`
for every class with a `__toString`. A textual polyfill class of the same name keeps the
issue #67 precedence (the project's declaration speaks over the catalog's).

**An unseen target declines.** In the main pass's contexts, a walk that would answer `No`
for a target resolved in neither the project (ambiguous names included) nor the catalog,
while the dam is not clear (a dynamic `class_alias`, an `eval`, an unprovable include),
answers `Unknown`: the runtime-minted class might be the target, and might be the class the
walk enumerated. A known class's mismatch still proves, since an alias renames nothing that
exists, and in a clear universe a name nothing declares stays a proven `No`,
`class.undefined`'s case. The throw lane's own rows are built under the auxiliary empty dam
and do not decline yet (#970).

**The catalog learns aliases.** `extract_hierarchy.py` reads a class-level `/** @alias X */`
docblock (the docblock directly above the declaration; method- and function-level `@alias`
tags are other things) and emits `aliases = [...]` on the declared class's row; at
`php-8.5.11` that is exactly `Dom\DOMException` on `DOMException`. `gen-catalog` renders
`class_aliases_generated.rs`, a second name is no row of the hierarchy or display tables, and
`builtin_class_supers` and `builtin_class_display` answer through `builtin_class_alias`, so
no name has two answers. The sidecar's `ReflectedClass.name` as a second source, for classes
the pinned stubs do not declare (PECL), is a follow-up.

Witnessed on PHP 8.5.11:

- `takes(\Dom\DOMException $e)` accepts `new \DOMException`; a `catch (\Dom\DOMException)`
  catches a thrown `\DOMException` and the converse; `is_a(new DOMException,
  'Dom\DOMException')` is true; an alias passed where its target (or another alias of it)
  is declared is accepted in strict mode, for classes, interfaces and enums.
- a11: `if (PHP_VERSION_ID < 80000) { class_alias(MyStringable::class, 'Stringable'); }` is
  not executed, and `f(Stringable $s)` accepts `new T()` where `T` has a `__toString`: `ok`.
- a40: with `class_alias(W::class,'Z'); class_alias('Z','Y'); class_alias(T::class,'Y');
  class_alias('Y','X');`, `f(X $x)` accepts `new W()` (the second alias to `Y` fails, so
  `X` is `W`): `ok`; the fold reads the edge multiset, so it calls `X` ambiguous and
  declines, which is sound and loses nothing.
- shim: PHP-Parser's `NewItem`/`OldItem` pair across two files, `legacy(\Lib\OldItem $i)`
  called with `new \Lib\NewItem()`: prints `Lib\NewItem`.
- a4: `if (PHP_VERSION_ID > 0) { class_alias(Real::class, 'Alias'); } else {
  class_alias(Other::class, 'Alias'); }`: `f(new Real())` is accepted, and `g(new Alias())`
  against `Other $o` is a `TypeError`, the one proof the ambiguous alias now declines.

Controls that stay findings: an unrelated class against a param typed with an alias of
`Real`, an alias of `Real` against a param typed `Other`, a class without `__toString`
against `Stringable`, a third class against an ambiguous alias, and, under a dynamic
`class_alias`, a known class's mismatch (while a param typed with an unknown name declines).

## Amendment (2026-10-11): the value relation's openings — null, arrays, closures and the parameter tops — PENDING ratification

**Status: PENDING ratification.** Slice S1 of the type/arity reproduction run (#1051),
for issues #951, #941 a/b and #952 l1. Designed under the owner's standing direction.

§4's acceptance kept three deliberate silences: `null` against an object-bearing type
(to sidestep the `T $p = null` idiom), every array argument (left to the phpdoc
relation), and every closure. Each is a definite `No` in PHP with no coercion in either
mode, and the `= null` idiom has had its own guard (`implicit_null_accepted`, #391)
since. Every cell below was run on PHP 8.5.11 at the argument, the return and the
typed-property seam in both modes; the three seams agree on every one, and only the
scalar-into-scalar cells (unchanged here) differ between the modes.

**The `NativeType` side** (`arg_check::is_type_error`, whose doc comment carries the
whole table):

- `null` is rejected by every type without a `null` member — a class, an interface, an
  intersection and a DNF type as much as a scalar. The `= null` default still widens a
  parameter, and the internal-null carve-out still covers a builtin's scalar position
  in coercive mode.
- An array literal is rejected by every `NativeType`: no member accepts an array, and a
  hint that names `array` or `iterable` lowers to no `NativeType` at all. An array is an
  array whatever its elements hold, so `[$x]` is judged too.
- A closure is an object of the final, interface-less class `Closure`, and is judged as
  one through §4's object arm: accepted by `Closure`, rejected by any other class,
  interface or intersection and by `int`/`float`/`bool`; a `string` member rejects it in
  strict mode only, since the `__toString` rule is not specialised to `Closure`. A
  first-class callable `f(...)` is judged only when `f` resolves, since an unresolved
  name throws an `Error` first.
- At the typed-property seam a value written in place is judged whole: an array, a
  closure, a `new` (#952 l1) and an enum case, besides the literals it judged already.
  `new C` is rejected only under §3's completely enumerated hierarchy.

**The parameter tops** (`value_tops::top_is_type_error`). A parameter hinted with a bare
`array`, `object`, `iterable` or `callable`, or one of them widened by `null`, now
carries a `ParamTop` beside its (absent) `NativeType`, the parameter-side twin of the
return lane's `EnforcedTop` (#603). A union of a top with anything else still lowers to
neither and stays silent. The table: every scalar and a non-nullable `null` is rejected
by all four; an array is accepted by `array`/`iterable` and rejected by `object`; a
closure is accepted by `object`/`callable` and rejected by `array`/`iterable`; `new C` is
rejected by `array`, by `iterable` when C is-a `Traversable` is `No`, and by `callable`
when C's chain is enumerated with no `__invoke` (nor `__call`).

**`callable` names convict only through the absence family.** A string, a `C::m` string
or an array pair is rejected only when the existence ladder ADR-0049 runs for a call
would prove its target absent: the same legs in the same order (`call.undefined-function`'s
for a function name, `class.undefined`'s for a class, `call.undefined-method`'s, walked
for both call kinds, for a method), so a run without a live sidecar, with the dam
standing or with a boot-surface homonym declines. An array that is not a pair at all
(not exactly two elements at keys `0` and `1`, a non-string method, a scalar target) is
rejected outright. A builtin class's members are never proven absent — a reflected
declaration refutes and does not convict — so `["stdClass", "nope"]` and
`new stdClass()` decline. The names are read off a **written** argument only: a name
that reached the argument through a variable may sit under an `is_callable($name)` guard
the walk does not model.

**`null` at a builtin position the native relation does not lower** (`object`, `array`,
`callable`, a class, `Traversable|array`) is a `TypeError` in both modes: the
internal-null carve-out is scalar-only (`spl_object_id(null)`, `iterator_to_array(null)`).
A position mixing a scalar with a non-scalar (`array|string`) follows the scalar rule.

**What stays as it was.** The possibly grade keeps the object-bearing `null` silence
(`possibly_null_rejected`): reading the new row there would turn a partial rejection
into #291's unemitted all-arms verdict and drop findings the base reports. Inside a
binding descent a closure and an array join `object_world_guard_blind`, and a top is not
judged, because a rebound value may sit under an unmodeled `is_array()`,
`is_callable()` or `instanceof` guard. A by-reference parameter is skipped and a
variadic one ends the positional walk, as before. The return seam judges the new
`NativeType` rows but not the tops (#727 remains open for `: array` returning a
scalar), and a typed property has no top.

**Review rows (#1060).** Five shapes reported a `TypeError` on code PHP runs cleanly, and
the rule for each is fixed where the base shares the defect:

- A literal `is_callable('f')`, `is_callable('C::m')` or `is_callable(['C', 'm'])`, with
  `syntax_only` absent or a literal `false` (by position or by name), vouches the symbol on
  the side where it holds, as `function_exists` and `method_exists` do,
  including the negated early return; `call.undefined-function` reads the same vouch. A
  callable name is judged by the propagation pass, which holds the branch's vouches,
  never by the env-free direct pass.
- A type test over a value the walk holds exactly is decided where PHP's answer follows
  from the value: `isset($x)`, the `is_*` family, `is_countable`, and `is_a` /
  `is_subclass_of` over anything but a string that may name a class
  (`cond::eval_literal_type_test`) — and only where every PHP from the 7.4 floor up
  answers alike, measured on 7.4.33, 8.0.28 and 8.5.11: `is_numeric` over a string with
  trailing whitespace (false on 7.4, true from 8.0) stays undecided, every other cell
  agrees. One it still cannot decide (`ctype_*`,
  `method_exists`, `get_debug_type($x) === …`, `$x ?? d`, `$x?->p`, an offset `isset`,
  `is_callable` or `is_a` over a string) forgets the value **inside** the guarded sides
  only, since either may be the side PHP never enters; a type test changes no value, so
  the binding comes back at the join when every side falls through, and stays forgotten
  after a join reached through one side alone (`if (!T) { return; }`). The table is on
  `branch::unmodelled_tests`. This fixes the scalar rows the base misjudged under the same
  guards, and loses none of master's findings after such a guard (the #1060 re-review).
- A property write is not judged when it can miss the typed slot: another class's private
  property (a dynamic property from a child), a protected or readonly one from an unrelated
  scope, and any chain declaring `__set` — itself, through a used trait (read by name, as
  trait methods are not lowered), or possibly through an unresolvable ancestor or trait
  (`unset()` routes the write to `__set`). This covers the scalar rows too.
- A class name that only an unminted literal `class_alias` names (an alias of an engine
  class, which the index does not mint) rejects no object. A name nothing aliases keeps
  the class-identity amendment's proof; the alias resolution itself is a follow-up.

**Measured.** The two coercion grids now agree with PHP on every cell (the `array` row
and the class/`null` cell were their named divergences). On the ten public corpora the
movement is one finding: PHPUnit's end-to-end TypeError fixture
(`$this->dateTime = new DateTime` into a `DateTimeImmutable` property), a true positive
pinned in the fp-gate ledger.

## Amendment (2026-10-11): a returned call and a finite fact with several members — PENDING ratification

**Status: PENDING ratification.** Slice S2 of the type/arity reproduction run (#1051), for
issue #950 and decision D6. Designed under the owner's standing direction.

**`return f(args)`.** The return check read a returned call through
`resolve_literal_strat_ex` alone, which answers a nullary constant function and a
builtin fold. A project call with arguments, a method and a static call reached neither
the call's return summary nor its declared floor, so `return s(1)` into `: int` was
silent while `$x = s(1); return $x;` reported. The returned call is now bound by the very
function an assignment runs (`assign::apply_assign`, over a copy of the env and store,
into a reserved slot, fed the statement's own call summary and declared arms) and the
return seam judges that slot: the native proof, the `@return` contract and the possibly
grade all read the binding, so the two spellings cannot disagree. The value as written is
still tried first, so nothing the base reported is lost. The rule table is on
`return_call`; the parity tests pin each row against its assignment spelling.

**The builtin floor, narrowed by a literal.** Returning a call made the declared floor of a
builtin reachable at the return seam, and with it a floor imprecision: `var_export($v,
true)` and `print_r($v, true)` return a string, but their declared floors (`string|null`,
`string|true`) are per name. A literal `true` as the second argument of `print_r`,
`var_export`, `highlight_string` or `highlight_file` now narrows the floor to `string`
(`builtin_returns::builtin_return_floor_for_call`), at the return, the assignment and the
argument seam alike. Four corpus findings were this shape and are gone.

**A `OneOf` is judged member by member** (`finite_verdict`, whose doc comment carries the
table). The exact rung judges one literal and the possibly grade declined every finite
fact "because the exact rung judged it", so `$b = $r ? null : 1; ti($b)` fell between
them. Each member now goes through `is_type_error`, in the file's mode, so there is no
second coercion table:

| fact | members refused | verdict |
| --- | --- | --- |
| `Singleton` | 1 of 1 | the exact rung's definite finding, unchanged |
| `OneOf` | all | the definite `type.argument-mismatch` / `type.return-mismatch`: every path throws (D6) |
| `OneOf` | some | `type.maybe-argument-mismatch` / `type.maybe-return-mismatch` (`Floor::Strict`) |
| `OneOf` | none | silent |
| `Union`, `Refined`, `General` | any | unchanged (issue #291's ruling keeps all-refused silent; superseded at `Verified` by ADR-0109 §2, which makes it definite) |

A `null` member is admitted where the position admits it on its own: a `?T` type, an
implicit-nullable default, and the internal-null coercive carve-out (§9.3). An `Asserted`
premise never reaches the proof layer, so an every-refused `OneOf` at that stratum is
silent and a some-refused one rides the `phpdoc.*` id (ADR-0052 §5); no source seeds such
a fact on the value lane today. The carriers are a variable holding the fact and a call
whose proven summary is one; a `OneOf` read from a declared arm list, a builtin envelope
or a shape stays declined.

**A guard over a `OneOf` is decided member by member** (`oneof_guard`, whose doc comment
carries the table; the #1071 review). A definite verdict over a set is valid only when every
member that reaches the point really reaches it, and a `Singleton`'s guard is folded while a
`OneOf`'s used to evaluate `Maybe`, so `$x = $c ? 'a' : 'b'; if (ctype_alpha($x)) { return 1; }
return $x;` into `: int` reported a definite `TypeError` on a dead fall-through. The condition
is now evaluated once per member with that member bound as a `Singleton`: all members decided
prunes the side none reaches and narrows a mixed set to the members of each side, one
undecidable member forgets the variable inside both sides (restored at the join when every
kept side falls through), and a condition reading two `OneOf` variables forgets both. A type
predicate and a strict `in_array` over literals are decided the way their fact-level narrowers
decide them. `highlight_file($f, true)` keeps its `false` arm (a missing file); only `print_r`,
`var_export` and `highlight_string` narrow to `string`.

**The path rule (the #1071 re-review).** The per-member decision cannot see a guard on a copy
(`$y = $x; if (ctype_alpha($y)) { return 1; } return $x;`), on a derived boolean or on an
array holding the set, and the third round on one predicate is the signal to stop adding
guard shapes. "Every member refused" is a proof only when every member reaches the site, so a
`OneOf` binding is *thinned* (`Known::thinned`) once the walk passes an undecided `if` with a
live side that does not fall through, or a loop, a `try` or a `match`; a binding the guard
decided member by member keeps its flag, and a rebinding starts a new one. The flag lives on every binding and an assignment inherits it from every variable its
right-hand side mentions, so a set stored in a shape or captured by a closure before the exit
is thinned when it comes back out after it. A thinned set
drops the every-refused row to the possibly grade and leaves the other rows alone. A
ternary whose arm is a `OneOf` variable its own condition reads binds the members that reach
each arm when the condition is decided per member, the common base when it is not and the
arms agree on one, and nothing when the bases differ. The same
backstop would apply to the `Singleton` guards of #1073, and would also silence every
`Singleton` verdict after an unrelated early exit; that choice is left to #1073.

Every cell was run on PHP 8.5.11 in both modes: `ti(null)`, `ti([])` and `ti("abc")` throw
in both; `ti("5")` throws strictly and converts coercively; `tf(1)` runs and `tf("1")`
throws strictly; `strlen(null)` is a deprecation coercively and a `TypeError` strictly.

**Effect on the pinned tests.** Five fixtures pinned "a `OneOf` is silent" for two bad
literals joined by an `if`, a ternary or a `match`; they now report, which is the point of
D6. Two others (`$w = "abc"; if ($c) { $w = 5; } width($w)`, and the `$this instanceof`
fixture) report the possibly grade for the path that throws, still no definite claim.
