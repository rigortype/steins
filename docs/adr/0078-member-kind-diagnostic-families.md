# Member-kind diagnostic families and the port-wave floor table

Issues #182–#200. Status: PENDING ratification (autonomous design under the
owner's post-hoc-ratification mode, per the ADR-0063/0067/0076/0077
precedent). Context: ADR-0022 (id registry), ADR-0050 (layers/profiles),
ADR-0062 A-G10 (surface floor), ADR-0049 §7 (warning-handler gate) and its
2026-08-08 amendment (stratum routing, dischargeable obstacles), ADR-0079
(parse-failure dam), the owner's zero-FP policy restatement of 2026-08-08,
and the measurement in `docs/notes/20260808-phpstan-rule-port-map.md`: of
PHPStan's ~500 identifiers, 86 ever fire over fourteen real applications
and nine cover 95% of the volume — the port is a ~twenty-id project, and
this ADR names the twenty.

## 1. The naming decision

The registry's families follow two axes today: the **premise** axis
(`type.*` = Verified native evidence, `phpdoc.*` = Asserted docblock
evidence — the paired-id precedent) and the **syntactic** axis (`call.*`,
`class.*`, `offset.*`, `throw.*`, `effect.*`). The port wave adds ids that
fit neither cleanly, and the decision is a third axis rather than a
stretch: **member-kind families**, where the first segment names what kind
of member or construct the finding is about — `property.*`, `constant.*`,
`variable.*`, `class-const.*`, `override.*`, `string.*`, `untyped.*`.

Bound conventions:

1. **No PHPStan identifier mirroring.** `property.notFound` is PHPStan
   vocabulary; Steins ids are `family.kebab-rule` and their meanings are
   Steins contracts (ADR-0022). The port map records the correspondence;
   the registry does not.
2. **Visibility is a rule name, not a family.** `call.inaccessible-method`,
   `property.inaccessible`, `class-const.inaccessible` — a `visibility.*`
   family would cut by *why* while every other family cuts by *what*.
3. **The `maybe-` sibling convention generalizes.** The possibly-grade twin
   of a definite id is spelled with a `maybe-` prefix on the rule name and
   floored at `strict` (`offset.missing` / `offset.maybe-missing` is the
   precedent pair). A `maybe-` sibling is **registered ahead of emission**
   (`REGISTERED_NOT_YET_EMITTED`, the `call.too-many-arguments` precedent)
   whenever its definite leg ships — registration is the mechanical
   enforcement of "the possibly-leg is named, never scoped out of
   existence."
4. **Gate boundaries and id boundaries coincide.** A warning-grade
   consequence and a fatal consequence never share an id, because the
   ADR-0049 §7 warning-handler gate demotes warning-grade findings under a
   declared `"null"` posture and an id must demote whole or not at all.
   This is why the string-context check below is two ids.
5. **A family prefix may span layers.** The layer is a registry attribute,
   not a prefix property (ADR-0050), so `phpdoc.*` carries both contract
   ids and the new mechanics hygiene ids. One consequence is user-visible
   and recorded here: a prefix pattern in `@steins-ignore` or a profile
   (`phpdoc.*`) matches ids across layers, but mechanics ids remain
   `disable`-proof regardless — the prefix match does not override the
   anti-rot channel.

## 2. The floor table

Layer and floor per id. "gate" marks warning-grade ids behind
`warning_handler_abort` (proof under the default `"abort"` posture,
demoted under `"null"`), per the `offset.missing` precedent. Every fatal
claim ships `php -r`-witnessed per the ADR-0049 point-10 discipline.

| id | layer / floor | notes |
| --- | --- | --- |
| `property.undefined` | proof / Default, gate | undefined property **read**; `__get`/`#[AllowDynamicProperties]`/`stdClass` descent are A14 obstacles |
| `property.uninitialized` | proof / Default | fatal; a typed property read before it holds a value (the 2026-12-26 amendment on D29) |
| `property.maybe-undefined` | proof / Strict | declared-shape possibly leg; emitting since ADR-0081 §7 — the §8 ladder proves the property absent on some union arms and declared on the rest |
| `property.on-non-object` | proof / Default, gate | property fetch on proven non-object |
| `property.inaccessible` | proof / Default | fatal; visibility from the resolver that already computes it |
| `class-const.undefined` | proof / Default | fatal; enum cases and interface constants are member sources |
| `class-const.inaccessible` | proof / Default | fatal |
| `constant.undefined` | proof / Default | fatal since 8.0; global constants; computed `define()` dams |
| `variable.undefined` | proof / Default, gate | never-bound in scope; `extract`/`compact`/`$$` dam the scope |
| `variable.maybe-undefined` | proof / Strict | some-paths-only; emitting since ADR-0081 — the binding-presence pass is the reachability foundation it waited on |
| `phpdoc.maybe-undefined` | contract / Contracts | the same question from a declared premise (ADR-0087 §4): a read of a top-level `@var T\|unset $x`. Not a member of this family's proof-layer ladder — it sits on the contract layer because the premise is the author's assertion, and shares only ADR-0081's presence engine |
| `call.inaccessible-method` | proof / Default | fatal; `__call` is an A14 obstacle |
| `call.on-non-object` | proof / Default | fatal; sibling of `call.on-null`, whose meaning is unchanged |
| `call.non-string-method-name` | proof / Default | fatal; a computed method name that is no string, a `Stringable` included (the 2026-12-26 amendment on D26) |
| `call.printf-too-few-arguments` | proof / Default | format-string-derived arity; distinct from signature-derived `call.too-few-arguments` so the M2 internal-arity slice stays clean |
| `class.abstract-unimplemented` | proof / Default | load-time fatal |
| `class.extends-final` | proof / Default | load-time fatal |
| `class.trait-property-conflict` | proof / Default | load-time fatal; two declarations of one property a class-like composes (the 2026-12-26 amendment) |
| `override.final` | proof / Default | load-time fatal |
| `override.static-mismatch` | proof / Default | load-time fatal, both directions |
| `override.visibility-weakened` | proof / Default | load-time fatal |
| `override.parameter-variance` | proof / Default | native signatures only in v1; any Asserted premise is silence, twin deferred until ADR-0032 carry settles the generics vocabulary |
| `override.return-variance` | proof / Default | same v1 boundary |
| `foreach.non-iterable` | proof / Default, gate | single-id family, `readonly.reassigned` precedent |
| `string.non-stringable` | proof / Default | fatal: object without `__toString` in string context |
| `string.array-conversion` | proof / Default, gate | warning: array in string context |
| `type.invalid-operand` | proof / Default | binary/unary/comparison in one id; fatal rows only, version-sensitive rows ask the sidecar |
| `type.return-missing` | proof / Default | fall-through past a non-void native return type **with no `return`/`throw`/`exit` anywhere in the body** — a stub, an empty body, pure side effects, where every execution fatals; the reachability tracer — *added here beyond the approved table, flagged for ratification* |
| `type.return-maybe-missing` | proof / **Strict** | the same fatal where the body *does* exit somewhere but not on every path (a no-`default` `switch` whose every case returns, an `if` with no `else`). §1.3's `maybe-` sibling, emitted with its definite leg rather than deferred. The **layer** is the definite leg's — one consequence, one layer — and only the floor differs; the first proof-layer id at `strict`, on the 2026-08-08 gate measurement (phpstan-src's own `src/` carries two and passes its own missing-return rule) |
| `preg.invalid-pattern` | proof / Default, gate | PCRE refusal witnessed by the sidecar; joins the preg-slice vocabulary |
| `array.duplicate-key` | mechanics / Default | works but drops a value silently — intent/behaviour drift, the anti-rot shape |
| `syntax.unparsable` | mechanics / Default | ADR-0079 |
| `phpdoc.unparsable` | mechanics / Default | docblock does not parse (within the read tag set only) |
| `phpdoc.stale-param` | mechanics / Default | `@param` names a parameter the signature lacks |
| `phpdoc.stale-var` | mechanics / Default | `@var` names an absent or different variable (merges PHPStan's variableNotFound/differentVariable) |
| `phpdoc.misplaced-var` | mechanics / Default | `@var` where nothing adopts it |
| `phpdoc.throws-not-throwable` | mechanics / Default | `@throws` names a non-Throwable |
| `closure.unused-use` | mechanics / Default | `use ($x)` never read |
| `untyped.parameter` | contract / Contracts | no native type and no docblock claim |
| `untyped.return` | contract / Contracts | |
| `untyped.property` | contract / Contracts | |
| `untyped.class-constant` | contract / **Pedantic** | moved off the family floor by the 2026-08-09 owner ruling: a constant is inherently static — its initializer is a constant expression, so the type is pinned whether or not one is written — making it the only arm whose silence withholds nothing. Inheritance can still overwrite a constant with a differently shaped value; that risk is accepted knowingly, and unlike a property Steins does not ask for the declaration. Not `Strict` either, which asks a different question (is a weaker some-paths-only claim worth seeing?): demanding the declaration is a house-style ask, so it takes the `Pedantic` rung no built-in reaches by rung, and the `pedantic` branch names it in `enable` |
| `untyped.iterable-value` | contract / Contracts→Strict by measurement | `array` with no value type |
| `untyped.generics` | contract / Contracts→Strict by measurement | generic class used bare |

`untyped.*` is deliberately not `phpdoc.*`: the phpdoc family reports a
claim that *disagrees* with the code; `untyped.*` reports a claim the code
*does not make*. The lint boundary holds because an absent claim is debt,
not style — the contract layer's exact definition.

## 3. Deferred, by name

Recorded so the registry's silence is named (ADR-0049 point 10 shape):

- **The unbound-variable guard trio** (`isset`/`empty`/`??` on a
  never-bound name): legal PHP, constant-false guard. Mechanics would make
  it un-disableable against defensive-coding house styles — a crying-wolf
  risk — and it is neither breakage nor declared debt. No id; triage
  measures the shape first (issues #50/#194).
- **Dynamic property write** (`property.dynamic-write` shape): deprecation
  today, fatal at PHP 9.0. Ask-the-real-thing forbids calling it proof
  while the project's PHP tolerates it; when the sidecar reports ≥ 9.0 it
  becomes a proof id. Designed, not registered.
- **Undeclared static property access** (`C::$prop`, issue #197): a fatal
  `Error` (`Access to undeclared static property C::$nope`, witnessed at
  8.5.9), so §1.4 forbids it riding `property.undefined`'s warning-grade
  id and it would need a row of its own. The trace IR carries no
  static-property *read* site either — `Node::StaticPropertyAccess` is
  collected only as a class reference, for `class.undefined` — so the
  slice is a lowering change, not a ladder change. Named here rather than
  minted.
- **The property family's phpdoc twin.** A13 routes an Asserted
  declared-receiver *method* claim to `phpdoc.undefined-method`; the
  property family has no such id in the table above, so an Asserted arm is
  simply silence for `property.undefined` (issue #197's calibration
  boundary). Adding the twin is a registry addition, and waits on
  measurement asking for one.
- **`class.undefined` contract twins** (`instanceof` on a missing class,
  docblock class references): contract-layer by consequence, named at
  slice time under this ADR's vocabulary (issue #182 follow-up). *The
  docblock half is named by the 2026-12-26 amendment:
  `phpdoc.undefined-class`.*
- **`override.*` phpdoc twins**: after ADR-0032 generics carry.

## 4. Consequences

- The registry grows by ~30 entries across two waves; the totality test
  and `REGISTERED_NOT_YET_EMITTED` discipline apply unchanged. Each
  family's first PR seeds its fp-gate expectations, and every
  warning-grade id wires the same `warning_handler_abort` gate the offset
  family built — no second mechanism.
- Issues #182–#200 carry these ids in their acceptance criteria; the port
  map note records the PHPStan correspondence for readers arriving from
  that side.
- `CONTEXT.md` gains the session's four terms (member-kind family,
  dischargeable obstacle, maybe- sibling, warning-handler gate).

## 5. The reachability foundation and its seam (issue #199)

`type.return-missing` is the one row in §2 that is not a rule port. It is
the **tracer** of a foundation the port map needed three separate times
and could not scope: a per-scope terminality judgment. The foundation
landed with it, and this section records the seam so the deferred
consumers do not each invent their own.

**The judgment.** `steins_syntax::BodyEnd` — `Terminates` /
`FallsThrough` / `Unknown` — is computed per statement at lowering time,
from the CST, and carried on `Stmt::end`; `body_end(&[Stmt])` folds a
statement list to the same three-valued answer. It is deliberately
computed from the CST rather than from the trace IR, because the IR
erases every loop, `try` and `switch` into one undifferentiated
`StmtKind::Opaque` and `goto` into a `StmtKind::Barrier` — the two
distinctions the judgment lives on. It is env-free, index-free and
project-free: a **syntactic** control-flow reading, where a branch
condition is non-deterministic and only a construct with no exit edge at
all (`return`, `throw`, `exit`, an `unhandled` `match`, a `while (true)`
with no `break`) terminates.

**The asymmetry, which is the point.** `Unknown` is not a defect to be
smoothed away; it is the honest verdict for a construct whose exit edges
the judgment does not bound. Its *safe side differs by consumer*, and
each consumer must name which side it takes:

| consumer | the accusation | safe reading of `Unknown` | predicate |
| --- | --- | --- | --- |
| `type.return-missing` | "this body runs off its end" | **terminating** — silence | `provably_falls_through()` |
| the level-4 dead-code family (`UnreachableStatementRule`, `CatchWithUnthrownExceptionRule`, the unused-private trio) | "the statement after this never runs" | **not terminal** — silence | `provably_terminates()` |
| `variable.maybe-undefined` (#194), some-paths-only | "this path reaches a read with no write" | not terminal — the path stays live, so no claim | `provably_terminates()` |

Both predicates exist precisely so that no consumer writes
`!= Terminates` or `!= FallsThrough`: each negation is correct for one
consumer and inverts the other's safe side, and that is the mistake the
type exists to prevent.

**The second question, and the definite/possibly split.** `body_end`
answers *does control reach the end*; `body_has_terminator` answers *does
the body exit the function anywhere*, reading a `Stmt::has_terminator`
the lowering computed over the whole CST subtree (so a `return` inside a
`foreach` body or a `try` block counts, though the trace IR erased the
construct). The pair splits a falling-through body into the two
populations §1.3's `maybe-` convention exists for: **no exit anywhere** is
unconditional and stays `type.return-missing` at `Default`; **an exit that
does not cover every path** is `type.return-maybe-missing` at `Strict`.
One predicate routes the finding, so the two ids are disjoint by
construction and no site can report both.

**Named silences of the foundation**, so its quiet is measured rather
than assumed: `try`/`catch`/`finally` was excluded whole until ADR-0027's
2026-10-11 amendment (issue #943), which judges it instead: it terminates
when its `finally` does or when its block and every live `catch` do, and
a `try` holding a `goto` or a label stays undecided;
`goto` and labels are unbounded jumps; a `switch` whose case body runs
into the next case is not modelled; a provably-infinite loop containing a
`break` whose target is unresolved is undecided. A call to a callee
proven never to return is not the judgment's business either — it needs
the project index — so `type.return-missing` applies that refinement
itself, at the emitter, and the undeclared never-returner (a helper that
calls `exit` without declaring `: never`) is its one named over-report
risk. Inferring `never` from a callee's own `BodyEnd` is the obvious next
consumer of this seam.

## 6. The `pedantic` rung and branch (2026-08-09 owner ruling)

`untyped.class-constant` forced a distinction the ladder did not have a
place for, and §2's table now records the result. The finding itself is
unchanged — same id, same layer, same emission conditions — but the rung
that asks for it is new, and so is the built-in that reaches it.

**The ruling.** A constant is inherently static: its initializer is a
constant expression, so the declaration pins the type whether or not one
is written. Every other arm of the `untyped.*` family names information
that is genuinely lost — a parameter, property or return with no type is
`mixed` — while this arm's silence costs nothing. Inheritance can still
overwrite a constant with a differently shaped value, and that risk is
accepted knowingly: unlike a property, Steins does not ask for the
declaration. Teams that *do* want to require it must still be able to,
so the check is calibrated rather than deleted — the standing rule that
zero-FP means calibrated defaults, not omitted checks.

**Why not `Strict`.** The strict rung asks one question: is a weaker,
some-paths-only claim worth seeing? Its whole population is `maybe-`
siblings and shapes that defensive house styles produce on purpose. A
team opting into that has not thereby asked to be told how to write its
constants. Parking a house-style ask there would make every `strict` user
inherit a style opinion the analyzer does not hold — the same objection
that took the id off `contracts`, one rung higher.

**The amendments.** Two prior decisions are narrowed:

- **ADR-0062 A-G10** wrote `surface_floor ∈ {default, contracts, strict}`
  and "profiles are the cumulative ladder `default ⊂ contracts ⊂
  strict`". The floor set gains a fourth member, `pedantic`, and stays a
  total order — `Default < Contracts < Strict < Pedantic` — because
  `floor(id) <= rung` depends on it. What is narrowed is the second
  clause: the *rungs* remain a cumulative chain, but the *built-in
  profiles* are not one, which was already true when A-G10 was written
  (`throws-direct` branches off `default` via `enable`) and is now true
  by design rather than by exception.
- **ADR-0050 §5 / G1 amendment** ships a fifth built-in, `pedantic` =
  `contracts` plus the pedantic-floor ids named in its `enable` list. Its
  rung is `Floor::Contracts`; it reaches above its rung exactly the way
  `throws-direct` does. No built-in carries `Floor::Pedantic` **as a
  rung**, and a test pins that: an id parked at that floor is off every
  built-in surface until something names it.

**What this costs, accepted.** There is no built-in meaning "everything
on" — `pedantic` and `strict` are incomparable, each holding what the
other lacks (measured: 62 ids and 65 ids, over a shared 61). A project
wanting the union writes `extends = "strict"` with the pedantic ids in
its own `enable`. The second cost is that a baseline captured under
`pedantic` tags its entries `contracts`, its rung — the same
under-reporting `throws-direct` already produces, and harmless for the
same reason: the staleness predicate is `captured <= rung && surfaces_id`,
and the second conjunct is what actually gates.

**The per-id path is unchanged and remains the finer one.** `enable` was
always orthogonal to the rung, so a project can take one pedantic id
without the profile:

```toml
[profile.house-style]
extends = "contracts"
enable = ["untyped.class-constant"]
```

## 7. Protected visibility is judged against the member's root class (2026-10-03, issue #942)

Status: PENDING ratification (post-hoc, as above).

`call.inaccessible-method` and `property.inaccessible` ran the protected leg
against the class that *redeclares* the member. PHP asks the member's **root**:
the class that first introduced it in the inheritance line (for a method,
`zend_get_function_root_class` reads the prototype's scope). With `Base {
protected h() }`, `A extends Base` redeclaring `h()`, and `B extends Base`,
`(new A)->h()` from `B` is legal, because `B` is in `Base`'s hierarchy. Judging
against `A` found `B` unrelated and reported a call that runs.

**The version split, witnessed on PHP 7.4 through 8.5.** The root rule holds for
**methods**, instance and `static`, on every minor 7.4 to 8.5. For **properties**
it exists only from PHP 8.4, whose `zend_object_handlers.c` checks
`property_info->prototype->ce`: 7.4 to 8.3 check `property_info->ce`, the
redeclaring class, and fatal on the same read (instance, typed, untyped, promoted,
`readonly` and `static` properties alike; 8.4 and later allow it).

**The rule.** In the already-enumerated member chain, start at the node that
declares the member the site reaches and walk up:

- a node that declares a **non-private** member of that name becomes the new
  root, and a node that declares nothing is walked through (methods match
  case-insensitively, instance and `static`; properties are instance properties
  matched exactly);
- a **private** declaration ends the walk, because a private ancestor member is a
  different member that the nearer one does not override. `class Base { private
  h() } class A extends Base { protected h() }` keeps `A` as the root, and
  `(new A)->h()` from a sibling `B` still raises `Call to protected method A::h()
  from scope B` (witnessed);
- a **constructor's** prototype link is conditional and transitive
  (`zend_inheritance.c`: the parent's prototype, else the parent, is linked only
  when that is abstract). The ordinary walk finds the topmost non-private
  constructor `top`: if it is `abstract` the root is `top`, and otherwise the root is
  the declaring class itself. An abstract constructor can only sit at the top of a
  declaration line, so this is exact. It keys on the method being `__construct`,
  which covers `$a->__construct()` as well as `new A`.

`protected_invisible` then runs, unchanged, against the root. It stays bidirectional
and keeps its definite-`No` discipline.

**The property gate.** A property is judged against the root unless the declared
PHP target puts the whole analysed interval below 8.4 (`ceiling < 8.4`), where it is
judged against the redeclaring class as before. An undeclared, open or straddling
target takes the root, which only reports less (the same direction as ADR-0049
A12/A22's boundary-straddling declines). A method takes the root on every target.

**The exception: class constants.** PHP fatals on a `protected` constant redeclared in
`A` and fetched as `A::K` from a sibling `B` (`Cannot access protected constant A::K`)
on every supported minor 7.4 to 8.5 (witnessed), so `class-const.inaccessible` keeps
judging against the declaring class and its finding stands.

**What this does not touch.** The reach is unchanged: only exact receivers and named
classes are subjects, so no new site is claimed. No static-property fetch (`A::$sp`)
has an inaccessibility id; the rule would apply there from 8.4 if one is added. The
change only removes findings: a protected member whose root is a common ancestor of
the site's scope.

## Amendment (2026-10-03): the never-bound guard reads its own condition, a terminating `if`, and a disjunction, by polarity (issue #929)

**Status: PENDING ratification.** `variable.undefined` (#194) shielded a
read only under a bare `isset`/`empty` (optionally negated) that
*enclosed* it: the arms of `isset($x) ? … : …`, the body of
`if (empty($x)) { … }`. A name that is never bound makes every such test
constant (`isset` false, `empty` true), so a read that only the other
outcome reaches is dead code, and PHP runs it without the warning. Three
shapes stood in front of such a read without enclosing it, and the id
reported all three.

The enclosing-arm rule is unchanged, either polarity and containment
rather than reachability. The three rules below are different: each asks
**which outcome of the condition reaches the read**, and shields a name
only where that outcome proves it bound. `bound_when(cond, outcome)`
(`lower_scope.rs`) is the presence pass's `guard_bound_names` polarity:

- `isset($x)` proves `$x` bound when true, and `empty($x)` when false.
  `!` flips the outcome. An offset or property chain proves its root
  (`isset($x['a'])` proves `$x`).
- `&&` when true and `||` when false hold both operands, so their names
  add.
- `&&` when false and `||` when true hold *either* operand, so one
  operand's names prove nothing alone. A name is then shielded only when
  **every** operand proves something, and only while every name any
  operand proves is never bound (`Shield::joint`, decided by
  `VarUsage::settle` once the scope's bindings are known; a read under
  several disjunctions is discharged by any one of them). "Never bound"
  is the scope's syntactic binding set **widened** by what that set omits:
  the root of every function-call argument (a callee can bind it by
  reference: `preg_match($p, $s, $y)`, `parse_str($q, $y['k'])`) and the
  names PHP supplies (the superglobals, `$GLOBALS`, `$this`). This is the one
  place the disjunction rule survives the move to polarity, and it is
  needed there: `if (isset($x) || isset($y)) { echo $x; }` runs its body
  when `$y` is bound, with `$x` unbound. An operand that proves nothing
  (`$y > 0`, `empty($y)`) can hold on its own and voids the whole.

The rules:

1. **A short-circuit operand.** The right operand of `&&`/`and` takes
   `bound_when(lhs, true)`, and of `||`/`or` takes `bound_when(lhs,
   false)`. `isset($x) && $x > 1`, `!isset($x) || print($x)` and
   `empty($x) || print($x)` are silent.
2. **A compound condition's arms.** The then-arm of an `if` or `?:` takes
   `bound_when(cond, true)` and the `elseif`/`else` clauses and the
   else-arm take `bound_when(cond, false)`, in addition to the bare tests
   above. `isset($x) && $c ? $x : null` and the three disjunction shapes
   of the issue (`isset($x) || isset($y)` as the condition) are silent.
3. **A terminating `if`.** An `if` with no `elseif` and no `else`, whose
   body provably terminates (`BodyEnd::provably_terminates`, so a `goto`
   or a `switch` that cannot be structured never counts, and a `try` counts
   only where ADR-0027's 2026-10-11 rule terminates it), shields
   the statements after it in the same statement list with
   `bound_when(cond, false)`, the only outcome that reaches them:
   `if (!isset($x)) { return; } print($x);`. The shield stops at the end
   of the list and does not reach a statement before the `if`.

**The `goto` exception.** "Only this outcome reaches here" holds for a
fall-through and not for a jump: a forward `goto` lands after a guard, or
inside an `if` body, without evaluating the condition. A scope that holds
any `goto` or label therefore takes neither rule 3 nor the sided arms of
rule 2 for an `if` (a `?:` arm cannot be jumped into and keeps its side).
Rule 1 needs no exception: its right operand is reached only by evaluating
the left one.

**What stays reported**, each witnessed to warn on PHP 8.5.11 with `$x`
never bound: `isset($x) || print($x)`, `!isset($x) && print($x)`,
`if (isset($x)) { return 1; } return $x;`,
`if (!isset($x) && $c) { return; } print($x);`, the else-arm of
`isset($x) && $c ? null : $x`, `if (isset($x)) {} echo $x;`, and a
disjunction one of whose names is bound.

**The presence pass, accurately.** `variable.maybe-undefined` judges each
unit against the flowing state, and `presence_leaf` shields a unit by every
name an `isset`/`empty` anywhere in it tests (`collect_presence_shield`).
That subsumes the shields `scan_var_usage` now raises inside a unit, so the
pass's own judgments do not move. What does move is its gate: the pass
runs only when the definite pass's `reads` hold a read of a *bound* name
(`has_presence_candidate`), and a read withheld by these shields is no
longer in `reads`. A scope whose only such candidate sits in a shielded
region therefore no longer runs the pass, which can withhold a
`variable.maybe-undefined` finding the pass would have made. No witness
of that was found (the `unset`-after-guard shapes are silent on the base
too), the same gate already behaved so for the bare `if`/`?:` shield, and
the public-corpus A/B shows no movement.

## Amendment (2026-10-11): engine ancestors are read through `reflected_class`, and a tentative return is silence (issues #939, #1051)

**Status: PENDING ratification.** The declaration fatals (#183, #184)
enumerated the project's own class graph: an `extends` naming a class no
project file declares ended the claim, and an `implements` naming one was
dropped. `class Y implements Countable {}`, `class F extends FilterIterator {}`,
`class E extends Exception { function getMessage() {} }` and
`class C extends Closure {}` are load-time fatals on PHP 8.5.11 and were
silent.

The ancestry now continues into `Folder::reflected_class` for an engine
parent and for engine interfaces named by a project class or interface. This
lifts the 2026-08-09 "resolves, does not convict" ruling for these ids only:
each verdict below is premised on a fatal PHP raised on the witness run, and
the reflected declaration is the analysing PHP's own, not a bundled table. The
gate is `absence_family_available` (a live engine inside the declared target
range with no runtime-redefinition extension); without it the pass behaves
exactly as before. The gate is shut on any project whose `config.platform.php`
pins a version the analysing PHP is outside of (issue #28's version-skew
gate; `steins doctor` says so), which is common on libraries: composer pins
7.2.5 and phpunit 8.4.1, so neither sees these checks under an 8.5 engine.
That is by design, not a gap of this amendment. A reflection must be of an internal class-like to count,
a name a project file declares (even conditionally) is never asked of the
engine, and the engine's answer is memoised per name by the folder.

| engine ancestor | check | verdict |
| --- | --- | --- |
| parent, final class (`Closure`, `Generator`, `WeakMap`) | `class.extends-final`; every other check declines | judge |
| parent, not a plain class | any | decline |
| parent's abstract method not implemented (`FilterIterator::accept`) | `class.abstract-unimplemented`; a concrete reflected method discharges | judge |
| interface method not implemented (`Countable`, `JsonSerializable`, `Stringable`, `IteratorAggregate`, a project interface extending one) | `class.abstract-unimplemented` | judge |
| final method overridden | `override.final` | judge |
| static / non-static flipped | `override.static-mismatch` | judge |
| visibility narrowed | `override.visibility-weakened` | judge |
| parameter count: required above the engine's, or fewer than the engine's with no variadic | `override.parameter-variance` | judge |
| parameter type | none: reflection carries counts, not types | silence |
| return type, tentative | none: a deprecation (D7) | silence |
| return type, real | none: not parsed from the reflected string | silence |
| `Throwable`, `Traversable`, `DateTimeInterface`, `UnitEnum`, `BackedEnum` named directly; `Iterator` with `IteratorAggregate` | each is its own fatal | decline |
| class absent from the analysing PHP, or no engine | any | silence |

A return type that differs from an engine *tentative* return type is a
deprecation, not a fatal (`ArrayObject::count(): int` overridden as `: string`,
an untyped `IteratorAggregate::getIterator()`): it loads, and the notice
reaches `set_error_handler`, so it is neither clean nor a fatal. The pass says
nothing about it and `override.return-variance` is never premised on a
reflection; the tentative-return residue is a separate, unscheduled finding
family. The declarer a message names is climbed from the reflected class while
the parent reflects the same member shape (reflection carries no declaring
class), so `RecursiveFilterIterator` reports `FilterIterator::accept`, as PHP
does; the name is display only and never changes a verdict. The arity verdict
reuses `override.parameter-variance` because a count incompatibility is the
same `Declaration … must be compatible` fatal; the message states the counts.

## Amendment (2026-10-11): compile-time return fatals are `return.compile-fatal` (issues #952, #1051)

**Status: PENDING ratification.** `type.return-missing` judges a body that
falls off its end, and `type.return-mismatch` a returned value against the
hint. Three `return` statements fall under neither because PHP refuses them
before any code runs, and they were silent: `function f(): void { return 5; }`,
`function f(): int { return; }`, `function f(): never { return; }`. One new id,
`return.compile-fatal`, proof layer, `Default` floor: the premise is a written
hint and the statement's form, both syntactic, and the verdict never demotes.
It is env-free, folder-free and has no dead-region filter, because the
compiler judges dead code as it judges live code (`if (false) { return 5; }`
in a `: void` body is the same fatal). Each row was run on PHP 8.5.11.

| written hint | `return` form | verdict |
| --- | --- | --- |
| `: void` | `return <expr>;`, `return null;` included | fire: "A void function must not return a value" |
| `: void` | `return;` | silent |
| `: never` | `return;` or `return <expr>;` | fire: "A never-returning function must not return" |
| `: never` arrow function | the body expression | silent: it compiles |
| `: void` arrow function | the body expression | fire |
| any other written hint (`int`, `?int`, `mixed`, `array`, `static`, `self`, `null`, `false`, `true`, a class, a union) | `return;` | fire: "A function with return type must return a value" |
| the same hints | `return <expr>;`, `return null;` included | silent: `return null;` under `: int` is `type.return-mismatch`'s |
| `: ?void`, `: int\|void` | any | decline: a different fatal ("Void can only be used as a standalone type") |
| a generator body | any | decline: a different fatal |
| a constructor or destructor with no hint | `return 5;` | silent: it compiles |
| a property hook body | any | decline |
| trait, enum and anonymous-class methods | any | silent: their bodies have no scope yet (#1051, R1) |

PHP says "method" for a method and "function" for a function or closure; the
message quotes the sentence for the scope's own kind. The rule is per scope: a
closure inside a `: void` body is judged by its own hint. The syntax layer
carries the statement's form as `Scope::returns` (a `ReturnSite` per `return`,
found on the syntax tree rather than the trace, so dead code and constructs the
trace leaves opaque are covered); an arrow function's body is one
`ReturnForm::ArrowBody`.

## Amendment (2026-10-27): the containment shield of `if` and `?:` is retracted without a `goto` (issue #1108, run #1114 slice S10) — PENDING ratification

Designed in run #1114, slice S10 (#1108); landed in #1119.

The 2026-10-03 amendment (#929) kept the enclosing-arm rule "unchanged, either polarity
and containment": `scan_var_usage` shields a read under a bare `isset`/`empty` test of
its name in **both** arms of an `if` or `?:`, which withholds the read without deciding
which arm the guard protects. The sided `bound_when` rule that amendment added is
applied on top and decides that on its own, so the containment only costs findings:
`if (empty($u)) { echo $u; }` and `if (!isset($u)) { echo $u; }` over a never-bound `$u`
are PHP warnings and are silent.

Decision (owner decision 4 of #1114): for `Node::If` and `Node::Conditional`, when the
scope holds no `goto` or label, the shield is no longer extended with the names the
condition tests; the sided `bound_when` of rules 1 and 2 is the rule. The body of
`if (isset($u))`, the true arm of `isset($u) ? $u : 0` and the false arm of
`empty($u) ? 0 : $u` stay silent because the sided rule proves `$u` bound there. A
scope with a `goto` keeps today's containment, since the sided shields are disabled
there (the `goto` exception). The `&&`/`||` operands, `??` and the maybe leg are
unchanged, `isset($x) || print($x)` keeps reporting, and a name bound anywhere in the
scope stays on the maybe leg. This adds default-floor `variable.undefined` findings,
which are true positives only together with the dead-arm rule below.

ADR-0081's decision 5 ("this narrows `guard_tested_names`' both-arms shield to the
actual protected arm, for this pass only; the definite pass and the walk keep their
existing shields unchanged") is superseded for the definite pass in the same terms: the
definite pass takes the sided rule for `if` and `?:` when no `goto` is present.

The retraction alone was not conservative, as #1119's review found. It exposed reads in
an arm that is dead because a second name the arm's guard proves bound is never bound in
the scope: `if (!isset($u)) { if (isset($v)) { echo $u; } }` over never-bound `$u` and
`$v` would report, and PHP never runs the inner arm. So the slice also lands a dead-arm
rule. Each name an arm's `bound_when` proves bound also carries an any-name shield, and
`settle` withholds every read in that arm when the name is never bound in the scope,
since the arm is unreachable. The rule runs in the definite pass only (`dead_arms`), is
off under a `goto` like the sided shields, and can only remove findings. It also removes
a default-floor false positive that predates the slice: `if (isset($v)) { echo $u; }` and
`isset($v) ? $u : 1` over a never-bound `$v` reported `$u`. The `&&`/`||` right operand
does not take the rule, so `isset($v) && print($u)` over a never-bound `$v` still reports.

## Amendment (2026-12-08): `#[\Override]` with nothing to override is `override.no-parent-member` (issues #1184, #1154) — PENDING ratification

**Status: PENDING ratification.** PHP checks its own `#[\Override]` when it links a
class: a method from 8.3, a property from 8.5 and a class constant or enum case from
8.6 that carries the attribute while no parent class or interface declares a member
of that name is a fatal ("C::m() has #[\Override] attribute, but no matching parent
method exists", "… parent property …", "… parent constant …"). These were silent.
One new id, `override.no-parent-member`, proof layer, `Default` floor, the same
consequence and the same declaration graph as the rest of the `override.*` family.
One implementation serves the three member kinds; #1154's constant and enum-case
form lands here.

**Version gate.** The run's analysis floor (ADR-0049's window amendment) decides:
the member kind is judged only when the floor is at or above the minor that checks
it. Below it PHP 8.2 ignores the attribute and 8.3 to 8.5 refuse an unknown target
with a different fatal ("Attribute "Override" cannot target property (allowed
targets: method)"), which this id would misname. A floor that is unknown (no
declared target and no engine, or a declaration the parser cannot read) is silence.

**Closure.** The requirement walks drop an interface nothing declares, since it can
only add a requirement. An `#[\Override]` asks whether any ancestor declares the
member, so this id enumerates under a total closure (`overrides::Closure::Total`):
an interface that no project file declares and the analysing PHP cannot answer ends
the claim, as an unknown parent does for every id of the family. Engine ancestors
are read through `reflected_class` under the 2026-10-11 amendment's gate; a
reflected member counts unless it is private.

Each row was run with `php -n` on 8.2.33, 8.3.33, 8.4.25, 8.5.10 and 8.6.0.

| subject | verdict |
| --- | --- |
| method, property or constant no ancestor declares | fire from 8.3 / 8.5 / 8.6 |
| the same over a **private** parent member only | fire: not inherited |
| a public, protected, static or abstract parent member; an interface member; an engine parent's or interface's member; a member a parent holds through a trait | silent |
| a property an interface requires (`public int $x { get; }`) or a parent declares hooked | silent: the interface's property names are now lowered (`ClassDecl::interface_properties`) |
| a promoted constructor property; every item of `public int $x, $y` | judged as a property |
| an enum method, constant or case | judged against the enum's interfaces |
| `__toString` with no `Stringable` written | decline: PHP adds `Stringable` |
| `__construct` over a concrete parent constructor, a project or an engine one (`Exception`) | fire: a constructor overrides only an abstract or interface constructor; the message names the concrete constructor rather than saying no parent declares one |
| `__construct` over a final parent constructor | skipped: PHP raises "Cannot override final method" first, which `override.final` reports |
| `__construct` over an abstract or interface constructor | silent |
| a subject that uses a trait | decline: a trait's abstract method satisfies the attribute, and a trait method's own attribute is checked at the importer |
| an interface or trait subject, an anonymous class | not judged in v1 |
| a property subject whose ancestor uses a trait | decline: a trait's hooked property is not lowered |
| an unknown or ambiguous ancestor, a misshapen edge, a declining trait composition, a duplicate subject | decline |
| a project class named `Override` (a polyfill stub) | judged as without it: every kind is judged from 8.3, where the class is the engine's and declaring it is itself a fatal ("Cannot redeclare class Override") |
| a namespaced `#[Override]` with no import | silent: it names `Ns\Override` (PHP runs it clean) |
| a declaration in a proven-dead region | skipped, as the family skips it |

The attribute is read at lowering: a member's `override_attr` is set when an
attribute name resolves, as a class name does through the namespace and its `use`
imports, to the global `Override`. The finding sits at the member's name (a
property's at its declaration) and the message names the member as PHP does.

## Amendment (2026-12-08): an `elseif` takes its own condition's side, and the guard reads through a boolean comparison and a short-circuit operand (issues #1120, #1128) — PENDING ratification

**Status: PENDING ratification.** The default-floor `variable.undefined` false
positives of the sided rule (the 2026-10-03 and 2026-10-27 amendments) that #1120
and #1128 list are decided row by row: three rules land, the rest are left open. Every row was run with `php` 8.6.0, the never-bound names never bound,
each function called with both values of its `bool` parameter.

1. **`elseif` (#1120).** An `elseif` body takes `bound_when` of its own condition on
   the true side, with its dead-arm shields, on top of the false sides of every
   earlier condition; each later `elseif` and the `else` accumulate the false side of
   every condition before them. `if ($c) {} elseif (isset($u)) { echo $u; }` and
   `if ($c) {} elseif (!isset($u)) {} elseif (true) { echo $u; }` are silent;
   `elseif (!isset($u)) { echo $u; }`, the `else` after `elseif (isset($u))`, and the
   `else` after `if (isset($a)) {} elseif (isset($b)) {}` reading `$a` or `$b` still
   report (a false `isset` proves nothing). A scope with a `goto` is unchanged: the
   `elseif` takes no sided shield there.
2. **A comparison with a boolean literal (#1128).** `bound_when` reads `X === true`,
   `X == true`, `X !== false`, `X != false` and `X <> false`, in either order, as `X`,
   and the `false`/`!==`-`true` spellings as `!X`. This is exact because every `X`
   the rule proves anything of is `bool` (an `isset`, an `empty`, a `!`, a `&&`/`||`
   or another such comparison); any other operand proves nothing either way. It
   reaches every user of `bound_when`: the `if` and `?:` arms, the terminating `if`
   (`if (isset($u) === false) { return; } echo $u;`) and the short-circuit operand.
   `isset($u) === false`, `isset($u) !== true`, `isset($u) == false`, and
   `empty($u) === true` guarding a read of `$u` still report.
3. **The short-circuit right operand (#1128).** The operand takes the dead-arm
   shields as the `if` and `?:` arms do, so `isset($v) && print($u)` and
   `!isset($v) || print($u)` over a never-bound `$v` are silent. This supersedes the
   last sentence of the 2026-10-27 amendment. Unlike those arms it keeps them under a
   `goto`, as it keeps its sided shield (rule 1 of the 2026-10-03 amendment): a jump
   cannot land inside an expression, and "never bound" is the whole scope's. The
   other outcome (`isset($v) || print($u)`, `!isset($v) && print($u)`), a read after
   the operator, and a `$v` bound elsewhere in the scope, by assignment or a by-ref
   argument (in a loop PHP warns on the second iteration), still report.
**Left open**, each running clean in PHP 8.6 and still reported:

- A name bound only inside the arm its own guard makes dead,
  `if (isset($v)) { $v = 1; echo $u; }` (and the by-ref
  `isset($v) && preg_match($p, $s, $v) && print($u)`). The dead-arm rule asks
  whether the scope binds `$v` anywhere; telling a binding inside the arm from one
  outside it needs the region of every binding, which this walk does not record.
- `isset(Obj::$q)` as the guard. It proves nothing about a local, and the arm runs
  whenever the property is non-null, so the read is reported as before; the finding is
  sound when the arm runs, and the class decides that.
- A boolean-valued ternary, `if (isset($u) ? true : false) { echo $u; }`, and a
  comparison with a non-boolean literal (`isset($u) == 1`): not comparison spellings
  the rule reads.
- The dead-arm rule on a terminating `if`:
  `if (!isset($v)) { return; } echo $u;` over a never-bound `$v`.
- `isset($http_response_header)` as the guard,
  `if (isset($http_response_header)) { echo $u; }`. PHP 8.6 mints the name only in a
  frame that ran an HTTP stream read, so in a scope that runs none the arm is dead.
  But code runs in the frame with no call node to show for it: a pipe into a
  first-class callable, a string or a variable (`$url |> file_get_contents(...)`), a
  `new` in a parameter default, an output handler on `echo`; after each, the guarded
  read warns in PHP. "The scope runs no request" cannot be read off the text, and the
  false positive
  is too contrived to buy with lost true positives: `settle` keeps counting the name
  as possibly bound, through `always_bound`. A plain read of the name stays silent,
  though PHP 8.6 warns on it with no request made (and deprecates it).
- A `goto` scope keeps its containment for the `if` and `?:` arms, as before.

## Amendment (2026-12-26): two declarations of one composed property are `class.trait-property-conflict` (issue #545) — PENDING ratification

**Status: PENDING ratification.** PHP copies a trait's properties into the class-like
that `use`s it. Where that class-like already holds a property of the name, its own or
another trait's, the two must agree, and `trait A { public string $p; } trait B { public
int $p; } class C { use A, B; }` is a fatal: "A and B define the same property ($p) in
the composition of C. However, the definition differs and is considered incompatible.
Class was composed". It was silent. One new id, `class.trait-property-conflict`, proof
layer, `Default` floor, beside `class.extends-final`: the same consequence, off native
declarations alone. No dataflow, no sidecar, no dam gate; a subject declared under a
condition is re-dammed as the family's are (ADR-0049 A2i).

The rule is the engine's composition rule and not its inheritance rule. Each row was run
on PHP 8.3.33 (where its syntax exists), 8.4.25, 8.5.10 and 8.6.1, with the two declarations
in two traits, in a trait and the importing class, in a trait reached through a trait, in
a trait and a trait that uses it, and under an abstract class. Those compositions agree on
every row but the `self` ones.

| the two declarations | PHP | verdict |
| --- | --- | --- |
| visibility, `static` or `readonly` differs | fatal | fire |
| typed and untyped, `mixed` and untyped included | fatal | fire |
| types not each a subtype of the other (`string`, `int`; `int`, `?int`; `K`, `S` with `S extends K`) | fatal | fire |
| one type in two spellings: `?int` and `int\|null`, members in another order, `iterable` and `Traversable\|array`, an imported alias, another case, a `class_alias` | loads | silent |
| equivalent unions and intersections: `K` and `K\|S`, `I&J` and `J` with `J implements I` | loads | silent |
| a class member beside `object`, which only `iterable` can bring (its `Traversable`): `iterable\|object` and `array\|object` | loads | silent |
| `iterable\|object` against `object`, `iterable`, `array`, `iterable\|Iterator`, `array\|object\|null` or `mixed` | fatal | fire |
| a class nothing declares, in both under one name | loads | silent |
| the same, against a hint that differs in a built-in member (`int`, `?Nope`) | fatal | fire |
| defaults not identical under `===` (`1` and `2`, `'1'` and `1`, `[1, 2]` and `[1, 3]`, another key order) | fatal | fire |
| `= 1` and `= 1.0` on a `float` property | loads | silent |
| a default and none on a typed property, `?int $p = null` and `?int $p` included | fatal | fire |
| `= null` and none on an untyped property | loads | silent |
| either has a hook, whatever else agrees | fatal: "… define the same hooked property ($p) … Conflict resolution between hooked properties is currently not supported" | fire |
| set-visibility (`private(set)`, `protected(set)`), `final`, attributes or the docblock differ | loads | silent |
| a promoted parameter against a trait's property | the promoted property has no default, whatever the parameter's is | judged so |
| one trait named twice, or one declaration reached through two traits | loads | silent |
| an `insteadof` or `as` adaptation | names methods; the property fatal stands | judged as without it |

**The subject.** The finding stands at the name of the class-like whose `use` list meets
the two, once per property, and names the declaring traits (not the trait that passed one
on, as PHP does) and the first thing that differs. A trait's own composition is judged at
the trait, because PHP refuses the trait before anything imports it, and is not repeated at
its importers. An enum is judged too: PHP names the conflict before it says that an enum
holds no property. An anonymous class is judged at its `new class`; the fatal comes when
that expression runs, as for `class.extends-final`.

**Limits**, each a possible missed fatal and never a guess:

| shape | why silent |
| --- | --- |
| two class names of which one is not declared in the project or the catalogue, or is a `class_alias` of an engine class | they may be one class through an alias nothing here shows |
| a type with `self` or `parent` against a class name or another `self` | `self` in a trait and in its importer is one type up to 8.4 and two from 8.5; `self\|X` and `X\|self` in two traits are refused on all |
| `C&Stringable` against `C`, where `C` is the composing class and takes `__toString` from a trait | PHP compares before `C` is `Stringable`, and refuses; the ancestry read here is the finished class's. For a class composed earlier, or a `__toString` of `C`'s own, PHP loads it |
| a default that is not a literal (`1 + 1`, `X`, `self::X`, `E::A`, `Foo::class`) against another default | the value needs evaluation, in the composing class's scope |
| one hooked declaration, or one `self\|X` hint or `NAN` default, reached through two traits | PHP compares the declaration with itself and refuses it; "one declaration is one property" is kept whole |
| a trait's property against one the class inherits from its parent | another rule from 8.5 (the inheritance rule: a default may differ), and this one up to 8.4 |
| a readonly class whose first trait gives a property that is not readonly | another fatal: "Readonly class C cannot use trait with a non-readonly property" |
| a used name that no trait or several traits declare, or one declared under a condition (ADR-0105 C7), a trait that reaches itself, a trait in a file that does not parse | that trait is left out; a pair the others make is still judged |

**Known over-reach.** A `class_alias` is read without the condition it stands under, so
`if (!trait_exists('A')) class_alias('T1', 'A');` makes `A` the trait `T1`, and a `use A`
that meets another `A` at run time is judged by `T1`'s declarations: the finding is false
there. `class.extends-final` reads an alias the same way; the posture is the family's.

**Reading.** A property's lowered type drops the hints its value checks do not read
(`array`, `mixed`, `self`), so the declaration also carries the hint split as the engine
stores it, built-in members and class members (`PropertyDecl::hint_shape`), and an
anonymous class's edge carries the body's properties when the body imports a trait. Both
live in the trace payload, which is decoded past the analyzer gate, so the generation
schema does not move. A warm run follows the trait graph through the class surface
(`class_surface.rs`), which holds every property declaration as text.

## Amendment (2026-12-26): a class only a docblock names is `phpdoc.undefined-class` (issue #542, run #1288 slice S10) — PENDING ratification

§3 deferred the docblock half of `class.undefined`'s contract twins to the slice that
would name it. This is that slice, for the member tags.

1. **The id.** `phpdoc.undefined-class`, contract layer, `contracts` floor: a class-like
   a phpdoc type names that provably does not exist. The word pair is
   `phpdoc.undefined-method`'s. It is not `class.undefined` with a docblock position
   added: that id is proof layer and on the default surface, and a comment breaks
   nothing at run time.
2. **The id is for every docblock type position; the member tags are read first.**
   `@mixin`, the type of `@property`, `@property-read` and `@property-write`, and the
   return and parameter types of `@method`, on a class, interface, trait or enum.
   `@param`, `@return`, `@var`, `@throws` and the `@template` bounds are to come under
   the same id, measured separately: they are far more common than the member tags.
3. **One ladder.** `undefined_class_evidence` is the ladder of ADR-0049 point 5, taken
   out of the `class.undefined` pass and run by both: absent from the index, from the
   catalog and from the analysing PHP, the dam clear, the absence family available, no
   proven-dead region around the class-like. A dependency that is not installed is
   therefore reported exactly where `class.undefined` reports it.
4. **A name that can be something else is silent**: vocabulary, a template of the
   docblock or of the `@method`, a type alias the docblock declares or imports
   (whether or not its body reads), a name inside a tag that does not read whole. The
   vocabulary is PHPStan's in any case and Psalm's in the case it reads (`real`, not
   `Real`). Templates and aliases count under every tag spelling either tool reads,
   `@phan-template` and `@phan-type` included; a template also from a docblock stacked
   before the class-like's own, and an alias from any earlier docblock of the file,
   because Psalm keeps aliases for the rest of the file. The
   `@method` grammar is phpdoc-parser's, so `@method foo(): Bar`, which it rejects,
   names nothing.
   A name whose last segment is all capitals is silent too, because PHPStan looks it
   up as a global constant once no class has it (`TypeNodeResolver::mightBeConstant`):
   `int<0, PHP_INT_MAX>`. It is judged where no constant can stand: as the whole
   target of `@mixin`, a generic's base, or the `FOO` of `FOO::BAR`. Constants are not
   resolved, so this costs no index and no footprint edge.
5. **The subject is untouched.** ADR-0049 A14 still reads the tag for presence and
   subject only: a class with `@mixin Missing` stays an obstacle to the absence family,
   because its author says that members come from somewhere.
6. **Position**: the tag's `@`, one finding per name per tag, as
   `phpdoc.unknown-vocabulary` does.
7. **Replay.** The footprint of a file emits the names this id judges as the id
   resolves them. The docblock leg it had reads a type's text against the namespace and
   not against the imports, so a class imported by `use` and named only in a comment
   had no edge.

**Known silences and reach.** A tag wrapped across lines, a tag of another tool's prefix
(ADR-0030 §1), `namespace\Foo`, and a template's bound are not read. A type alias declared
outside the file's docblocks, as PHPStan's `typeAliases` configuration does, reads as an
absent class, because Steins reads no other tool's configuration. A missing class with an
all-capitals name (`@property PDF $p`) is missed. A class of a PECL extension that the
analysing PHP lacks is reported unless the class catalog has it, as `class.undefined`
reports it. PHP takes a comment for a docblock only where white space follows the `/**`,
so `/**@mixin X */` names nothing.

## Amendment (2026-12-26): a computed method name that is no string is `call.non-string-method-name`; a computed property or variable name is a string context (issue #1190, D26) — PENDING ratification

**Status: PENDING ratification.** `$o->{$n}()`, `$o->{$n}` and `$$n` were silent whatever
`$n` held. PHP has two rules here, and D26 keeps them apart. A method name is **not**
converted: any value but a string is `Error: Method name must be a string`, a `Stringable`
included, and `__call` never sees it. That is one new id, `call.non-string-method-name`,
proof layer, `Default` floor. A property name and a variable name **are** converted, which
makes each one more string context: `string.non-stringable` and `string.array-conversion`
report there under the rules they have, and the message names the position.

Each row was run on PHP 8.6.1, with and without `strict_types`, which changes none.

| the name | `$o->{$n}()`, `$o?->{$n}()`, `$o->{$n}(...)`, `C::{$n}()`, `C::$n()` | `$o->{$n}`, `$$n` |
| --- | --- | --- |
| a string | — | — |
| an object with no `__toString`, an enum case, a closure | `Error`: `call.non-string-method-name` | `Error`: `string.non-stringable` |
| an object with `__toString` | `Error`: `call.non-string-method-name` | converted, silent |
| an array | `Error`: `call.non-string-method-name` | `Warning`: `string.array-conversion` |
| `null`, an int, a float, a bool | `Error`: `call.non-string-method-name` | converted, silent |

**When PHP looks at the name.** The `Error` comes before the arguments run and before
PHP looks at the object, so a site has one finding, the name's:

| the operand on the left | PHP | verdict |
| --- | --- | --- |
| `null->{$n}()`, `1->{$n}()`, `null->{$n}` read or written | the name's error (a write adds its own over it) | fire |
| `null?->{$n}()`, `null?->{$n}` | nothing evaluated | fire only where the left side is provably not `null` |
| `isset`, `empty`, `??`, `??=`, `unset` of `$o->{$n}`, `$o` not an object | the name is not looked at | fire only where the left side is provably an object |
| `Missing::{$n}()`, `$c::{$n}()` | the class is resolved first, and its error stands | fire only for a class the catalogue holds or the project declares outright (not under a condition), for `self` and `static`, and for `parent` in a class that has one |

A property name is judged in every access mode: read, written, compound, by `isset`,
`empty`, `??`, `unset`, as a destructuring target, and on a class with `__get`.

**Evidence.** A bound on what the name holds, every arm of which PHP refuses: a proven
value, or a native declared type as narrowed. The bound is the one
`call.on-non-object` reads (the declared arm lane, every arm `Verified`, together with the
types a docblock keeps off it) and, for a parameter that still holds what the caller
passed, its native hint. A docblock alone is no proof, on either layer. `mixed`,
`callable`, `iterable` and a union with `string` are silent for a method name. For a
property name an open class is silent, since a subclass may declare `__toString`; for a
method name it is an object like any other. The `__toString` ladder is `echo`'s, not a
second one; an enum and `Closure` need none, because PHP refuses to compile an enum with
a `__toString` and `Closure` is final without one.

**Flow is unchanged.** What follows a refused name is walked as before, as ADR-0104's
pipes are, though PHP does not reach it.

**Limits**, each a possible missed error and never a guess:

| shape | why silent |
| --- | --- |
| a name in the arm of a `?:`, `&&`, `\|\|` or `??`, in an `isset` operand after the first, or after a `?->` earlier in its chain | the position is `Conditional` (ADR-0104): PHP may not evaluate it, and the arm may test the name. A later `isset` operand is judged as the right side of `&&` is, so an error PHP does raise there is not reported |
| an assignment as the name, `{$n = e}` | the name is what `$n` holds after it, and a reference to a typed property converts `e`: with `string $s` behind `$n`, `{$n = 5}` is `"5"`. No sign of the reference need be in the function |
| `{new C}` as the name, where `C` has a constructor, is the engine's, is declared under a condition or cannot be instantiated | the `new` may throw first. A property default of `C` that fails when `C` is first used is not looked for, so `{new C}` is reported there though that error comes first |
| the property or variable names in the target of `T = e` and in the base of `T[e]`, where `e` throws or exits | PHP reads the ones on the chain of accesses that starts at the target or base (`$o->{$n}['k'][e]`) after `e`. Any other name in there, in an index, an argument, an array or an operand (`$a[$o->{$n}] = throw …`, `$a[$o->{$n}][exit(0)]`, `f($o->{$n})[exit(0)]`, `[$o->{$n}][exit(0)]`), it reads before `e`, and those go silent too |
| another expression as the name (`{$n + 1}`, `{!$n}`, `{clone $n}`), and a class computed at run time (`$o::{$n}()`) | not lowered to a value |
| a variadic parameter (`Not ...$n`) as the name | the hint is each element's, and the array is not read off it |
| a name in a `switch` subject, in a `declare` block, or in a body after a `yield` statement, a `static` declaration or a write to `$GLOBALS` | the walk does not judge the first two, and knows no value after the others |
| a property name that may be an array **or** an object | two consequences, one of them a warning |
| a native union with `array`, `iterable` or `callable` in it (`array\|K`) | the hint is not lowered to arms |
| a name that is a constant holding an enum case (`$o->{K::CASE}`) | no constant is resolved to a case anywhere |
| a name off a call result, a property or an element | no declared type is read for those here; a local that holds a proven value is |
| `$$n` where `$n` is a local, or after another `$$x`, `extract`, `eval`, a reference or a label | the scope binds no value; a declared parameter is still judged up to the scope's first such construct |
| a name in a scope that takes a reference (`$r = &$o->{$n}`), for the same reason | as above |
| `foreach (… as $o->{$n})`, `C::{$n}` (constant), `C::$$n` (static property), `$n()` | not recorded, or another error |
| under `--no-php`, a property or variable name that is an object | the `__toString` ladder asks the runtime for homonyms, as for `echo` |

**Known over-reach.** The finding says which error PHP raises at the name, and does not
prove that PHP gets there where something else in the statement throws first:
`undef()->{$n}()` and `$o->{undef()}->{$n}()` fail on the function, `$o->{$n} = undef()`
on the value, and `['a' => $o->{$n}] = $t` on a `$t` that is an object. A write to
`null->{$n}` raises "Attempt to assign property" with the name's error behind it. The
function does not complete in any of them. A `throw` or an `exit` written as an operand is
seen: no name after it is judged.

**Reading.** The names are a read position of their own (ADR-0104, `ReadKind::DynName`),
appended to the enum; the position list is in the trace payload, which is decoded past the
analyzer gate, so the generation schema does not move.

**Two carriers corrected.** ADR-0104's table read every operand of `isset(a, b)` as
evaluated, though PHP stops at the first that is not set, and read on past an operand that
is a `throw` or an `exit`. `isset($a, $b[$null->m()])` and `[throw $e, $null->m()]` were
`call.on-null`, and are silent now, for every check that reads the positions: an `isset`
operand after the first is `Conditional`, and so is a plain read or an argument after a
`throw` or an `exit`. A read under `@`, a class constant under `isset` and a compound
assignment keep their carriers there, because `Conditional` claims that a callee exists and
those do not. For the same reason a call that is both conditional and under `@` is
`Suppressed` now: `@($q && nope())` is silent, as `@nope()` is.

## Amendment (2026-12-26): a typed property read before it holds a value is `property.uninitialized` (issue #1290, D29) — PENDING ratification

**Status: PENDING ratification.** A typed property with no default holds no value after
`new`, and reading it is `Error: Typed property U::$name must not be accessed before
initialization`. D29 is one new id, `property.uninitialized`, proof layer, `Default`
floor, claimed at the read. It is not `property.undefined`: that property is not declared,
warns, and is answered by `__get`. This one is declared, throws, and does not ask `__get`
unless the slot was `unset()`.

```php
final class U { public string $name; }
$u = new U();
echo $u->name;
```

**The rule reads no initializer; it refuses anything that could be one.** A slot gets its
first value in more ways than a list can hold, so the claim rests on two questions.

*At the `new`: which slots does the class leave without a value?* The whole chain must be
the project's, each class one declaration and none under a condition.

| the property, or its class | PHP 8.6.1 after `new` | verdict |
| --- | --- | --- |
| typed, no default; `mixed`, `?T` and `readonly` included | no value | claimed |
| untyped (`null`), or with a default, a subclass's included | a value | silent |
| promoted, or hooked | the argument, or what the hook does | silent |
| private to an ancestor, or not accessible from the scope | another slot, or another `Error` | silent |
| read, written or promoted by the constructor that runs, a parent's promotion of a property the child redeclares included | may hold a value | silent |
| the constructor does anything the list below does not hold, or is a trait's | may hold a value | silent, every property |
| a file of the class or of its traits has a parse error | unknown | silent |
| the class imports a trait with an adaptation, an `as` rename included (ADR-0105 declines the composition) | not read | silent |
| an ancestor that is the engine's | it may answer the read itself (`ArrayObject`) | silent |

The constructor is read off its lowered body, by an allowlist, because `$this` leaves it by
more ways than a list can hold: `self::m()` with a comment in it, `debug_backtrace()` in
anything it calls, a callback, a hook, a magic method, a parameter's default. It may hold:

- an assignment to a local that is no parameter, or to `$this->p`, and a read of
  `$this->p`, where `p` is declared and no class of the chain hooks it. A declared property
  asks no `__get` or `__set` unless it was `unset()`, which is not on the list;
- `if`, `return`, `throw` and `exit`; a literal, an array of these values, `? :`, `??`;
- an operator that calls nothing: `===`, `!`, `&&`, `||`, `instanceof`, `isset($x)`. Those
  that may turn an object into a string (`.`, `==`, `<`, a cast) need operands proven no
  object, a literal or a by-value parameter whose type is scalar throughout (`array` is
  not). In a file without `strict_types` an assignment to a `string` property needs the
  same, and the `new` must give every `string` parameter a literal;
- a call, as a statement or a whole right-hand side, of a builtin on the folding list that
  takes no callable, over such operands.

A `new`, a project function, `$this->m()`, `parent::__construct()`, a loop, an `echo`, a
by-reference parameter or a parameter default that is a constant is outside it, and the
class keeps no claim.

*From there to the read: does every mention of the variable leave the slot alone?* Two
mentions do: a read of a plain declared property's value, and an assignment statement to
one, which ends the claim for that property only. Any other ends it for the object: a call
on it or with it, a copy, an array, a closure, a reference, `clone`, `unset`, a computed
name, a destructuring or `foreach` target, `++`, `.=`, `??=`, `[] =`, and a read or a
write of a property that may run a hook, a `__get` or a `__set`. So do `isset`, `empty`
and `??`, which ask the very question.

The mentions are counted in the source text and matched by position to the reads the
lowering recorded, so one the trace does not spell ends the claim too. A branch, a loop, a
`switch` or a `try` is read whole before the walk enters it: a write on any path in it ends
the claim on all of them, in whatever order they run. A local reached without its name
(`compact`, `extract`, `$$n`, a reference, `include`) is in a scope that binds nothing, a
statement that spells one of those or `get_defined_vars` in any case ends every claim, a
file that imports one under an alias makes none, and a parameter is never claimed, since `func_get_args()` and a callee's `debug_backtrace()`
hand its current value back. In a script, a call of project code ends every claim, because the locals are the globals
(issue #762).

**Where the read counts.** At the carriers the property value family judges (ADR-0104),
which are plain reads and by-value arguments of a resolved function, and under `@`, which
does not suppress an `Error`. A read that something else decides on (an arm, the right of
`&&`, a later `isset` operand, what follows a `throw`) is silent, and so is a by-reference
argument: PHP initializes a nullable slot there, and raises another `Error` on the others. For
the same reason a function that returns by reference (`function &f()`), a property hook
and a method of an anonymous class are not judged at all: `return $u->name` may initialize.

**One finding.** The read has no value, so `property.undefined`, `property.on-non-object`
and `property.inaccessible` are not asked, and no fact is bound for it. What follows is
walked as before, though PHP does not reach it.

**Out of scope**, each a possible missed error:

| shape | why |
| --- | --- |
| a static property, `U::$last` | any code that ran before may have written it |
| `$this->p` in a constructor before the write | `$this` is not an object this walk saw built, and a subclass may have written it first |
| a constructor that calls `parent::__construct()`, a method or a project function, or builds an object | no summary says which slots a call writes |
| an object from a factory or a `clone`, or read through a copy of the variable | the claim is about one variable and its `new` |
| a read in a loop's condition or a `switch` subject, or after a loop that writes another property | the loop rules forget the object |
| an argument of a method or a constructor | the parameter may be by reference (ADR-0104, D5) |

**Known over-reach.** What the family already accepts: a destructor, an autoloader, an error
handler or a tick function that finds the object through `global` or `debug_backtrace()`; a
call in the same statement that never returns (`[nev(), $u->name]`); and `assert($u->name)`, which is
read as if assertions ran.
