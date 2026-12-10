# A project callee's writes are judged at the call edge

**Status: §4's first three bullets are owner rulings of 2026-12-10, the first as amended after
review on PHP evidence, and so is its exclusion of the declared stratum; every other decision is
PENDING ratification, among them two that go beyond those rulings (§2's variadic reading, §4's
narrowed creation exemption).** Run #1261 (v0.2.0).
Slice S1 (#1275) records where each call put its receiver and arguments, and slice S2 (#1276)
judges a callee's writes with that record and lands this ADR. Slice S3 (a reference binding
read where it must hold) and slice S4 (an assignment through a by-reference parameter) amend it
when they land. Points at ADR-0107, ADR-0055, ADR-0063, ADR-0082, ADR-0067 and ADR-0092 (§9).

## 1. Context

ADR-0107 S3 named a by-reference write by where it lands in the frame that spells it:
`writes-this` for the frame's `$this`, `writes-args` for the frame's by-reference parameter,
`writes-global` for shared state, nothing for the frame's own binding, the gap `unplaced-write`
for anything else. Across a call to a project function, method or constructor the fixpoint
copied the callee's findings into the caller verbatim (`effects(u) = own(u) ∪ ⋃
effects(callee)`), so "writes its by-reference parameter" and "writes its `$this`" arrived in
the caller as facts about the **caller's** parameters and `$this`:

- `byref($x)` with `$x` the caller's own copy was `writes-args` in the caller, and
  `new Sorted([3, 1, 2])` was `writes-this` in a free function: false positives at `contracts`.
- `$this->helper($this->items)` was `writes-args` and `byref($_SESSION['k'])` was admitted by a
  declared `writes-args`: one spelling meaning two things, which ADR-0107 §3.4 rejected.
- ADR-0107 demoted `sort($o->items)` on an object parameter to the gap, because a definite label
  there would have been copied into callers that passed a fresh object.

Across the ten public projects, 95 of the 160 functions carrying `writes-args` or `writes-this`
held one only through a call edge (#1261 §1.3).

## 2. Decision: a write finding names its parameter; an edge carries a binding

A `writes-args` finding names which of its unit's parameters it writes. A write finding names
how deep it reaches below its root: `Whole` (the root itself, `sort($a)`), `Path` (through an
offset or append), `Object` (a property of the object the root holds, written whole:
`sort($o->items)`, `sort($this->items)`), or `Deep` (anything below a property, or a property
under an offset: `$o->items[0]`, `$o->inner->items`). `writes-this` carries `Object` or `Deep`; a
finding that names no depth reads as `Deep`. An argument expression that itself reaches `a`
below its root, bound to a parameter written at `d`, is written at `d` if `a` is `Whole`, at `a`
if `d` is `Whole`, at `Path` if both are, and at `Deep` otherwise. `writes-global` needs no
depth.

A call edge carries a **binding** (S1): the place of the object the callee's `$this` is, and,
for each argument, the callee parameter it binds (positional by position, named by name), the
depth the argument expression itself reaches, and its place at each depth the callee may write
it, the ADR-0107 S3 classifier asked three questions about one expression.

Crossing the edge, a write finding is re-placed in the caller's frame:

| Callee finding | Read from the binding | In the caller |
|---|---|---|
| any other label, `writes-global` included | nothing | unchanged |
| `writes-args`, parameter `i` at depth `d` | each argument bound to `i`, at its place for `d` (`Deep` reads the object place) | by the place, at `a ⊕ d`, below; nothing if the call supplies no argument for `i` |
| `writes-this` at `d` | the receiver's place | by the place, at `d`, below |
| `writes-args` naming no parameter | nothing | the gap |

| Place | In the caller |
|---|---|
| `Local` (the frame's own binding written whole, an object-free temporary) | dropped |
| `Fresh` (a `new`: receiver, constructor edge, operand, argument) | dropped at `Object`; the gap at `Deep` |
| `ByRefParam(j)` | `writes-args`, `j`, at the composed depth |
| `ParamObject(j)` | `writes-args`, `j`, at `Object` or `Deep` |
| `This` | `writes-this`, at `Object` or `Deep` |
| `Superglobal`, `Static`, `Global` | `writes-global` |
| `Unplaced`, an unreadable argument list (a spread, an invoker's callback, `__call`) | no finding; the gap `unplaced-write` on the caller |

The full place-by-depth table, one test per cell, is `steins_infer::site::edge`'s.

The place table is the one a builtin's by-reference argument is read with (`by_ref_label`), so
a write is labelled the same whether the caller spells it or a callee does. A translated finding
keeps its origin, line, path and attribution: `u2() has effect writes-args (via sort at line 3)`.
One judgement serves the fixpoint, the transitive report at a call site, and the strict floor,
which reports a gap the judgement makes as an own gap of the call (`effect.maybe-envelope-exceeded`
naming `unplaced-write`), since the callee's own row is exhaustive about the write.

A `Whole` write of a variadic parameter writes no argument: the array is the callee's own
(PHP 8.6: `array_pop($xs)` over `&...$xs` changes none). A write below it reaches the argument
at an index the finding does not carry, so it is dropped only where every argument bound to
the parameter is `Local` at its path place, and is otherwise the gap, never a finding. Known
imprecision: `vSecond($own, $own2)` is the gap although only a local changes, and
`vSecond($own, $this->b)`, which does write `$this->b`, is the gap and not a finding. PENDING
ratification, and beyond the owner rulings of 2026-12-10: it trades those two true definite
findings for no false one (no by-reference variadic is declared in the ten public projects).

**U2.** A property of the object a by-value parameter holds, and a path under it
(`sort($o->items)`, `preg_match($p, $s, $o->m['k'])`), is `ParamObject(j)`, so `writes-args`,
where no statement of the frame writes `$o`, the frame has no aliasing construct, and no call of
the frame may take `$o` by reference (callee resolution settles a builtin's targets as it settles
an edge's binding). A by-reference argument that reads a property straight off a variable
(`f($o->p)`) no longer counts as writing the variable: PHP fetches `$o` for reading there and
raises "Attempt to modify property" on `null` rather than rebinding it, while `f($a['k']->p)`
still writes `$a`'s element first. U2 lands with the edge, so `byref($o->items)` keeps its
definite finding and every caller of a U2 function is judged the day U2 is placed.

## 3. `writes-args` covers a by-value object parameter (PENDING ratification)

PHPStan 2.4 decides "local" per argument at the call site (`FunctionPurityCheck.php:322-362`,
`onlyWritesLocalArguments`): a by-reference parameter's argument is local, a `new` is local, and
any other by-value argument that may hold an object or a resource makes the call impure; its
`PgFetchRowSideEffectsExtension` writes `writes-args` for a by-value handle. So the label covers
"rebinds the caller's variable" and "mutates the object the caller handed in" alike, and Steins
spells U2 and `(string) $b` with it. This is the meaning ADR-0055 called `mutate.instance`.
Steins stays stricter at one point: a by-reference argument that is a variable is local upstream
whatever it is rooted at; here a by-reference parameter of the caller is not.

## 4. A `new` object's own properties are frame-private

Owner rulings of 2026-12-10, in substance:

- Owner ruling of 2026-12-10, as amended after review: a `new` object is frame-private in its
  own property slots, not in what they hold. `new Sorted(...)`, `(new Box)->sortOwn()`,
  `(string) new Box` and `u2(new Box)` carry no write label where the write replaces or
  rearranges a property whole. A write below a property (`$this->items[0]`, an object a
  property holds) lands in whatever the constructor stored, which may be the caller's
  reference element or object (PHP 8.6: `(new Box([&$z]))->popFirst()` changes `$z`), so it
  is the gap `unplaced-write`. The ruling as first worded ("frame-private") dropped both.
- A slot is the object's own unless code that ran on the object bound it by reference, and
  that code is a callee of the frame that wrote `new`. Each binding is a gap in the row of the
  function that spells it, the constructor included: ADR-0055 §13's creation exemption covers
  a value write to `$this->p` whole and a single append, and no longer a `&` binding on either
  side, a by-reference promoted parameter, a write or `unset` through an offset, or a
  by-reference `foreach` over the property. This departs from PHPStan's constructor exclusion,
  which the exemption mirrored; PHPStan never drops a write at an edge, so it needs no such
  line. PENDING ratification, and beyond the owner rulings of 2026-12-10: it narrows
  ADR-0055 §13's PHPStan-mirrored extent, and closes a hole that predates this run (a
  constructor's `$this->items[0] = 9` over a caller's reference element was silent on master);
  #313 owns the exemption.
- `__clone`, and `clone with`'s `__set`, run on an unplaced receiver: the copy shares the
  original's reference slots and reference elements, and what bound them need not be a callee.
- The constructor's own row keeps `writes-this`, which is what keeps `$this->__construct()` and
  `parent::__construct()` sound (the receiver is `$this` there). Exempting it from the
  constructor's own envelope (ADR-0055 §13) is #313's, at the `new` edge and the unit's check.
- The declared stratum is out of this run (#1279): `writes-args($p)` in the tag and attribute
  grammar stays reserved, and declared-lane labels imported from an interface envelope cross a
  call unjudged.

## 5. Summaries keep the bare label (PENDING ratification, D4)

Which parameter is written appears in messages only. `effects:` sets, `annotate` output and the
effect baseline keep `writes-args` bare, so the baseline stays version 3 and `annotate`'s shape is
unchanged.

## 6. Soundness, and the residue

Invariant: a write finding in `effects(u)` names a location relative to `u`'s frame. The own
rows establish it (ADR-0107 S3's table, and U2). The edge preserves it because PHP binds a
by-reference parameter to the argument's lvalue and a by-value parameter to the same object
handle, so "the callee writes its parameter `i` at depth `d`" is "the caller writes `ARG_i`,
`ARG_i[..]` or `ARG_i->p`", each classified by the table that classifies it when the caller
spells the write itself. A write is dropped only where no caller can reach what it wrote: the
frame's own binding written whole, a temporary, an argument the call does not supply, and a
property of a `new` object written whole. The last holds because a whole-property write leaves
the object only through a slot bound by reference, a property that is not a slot (a hook,
`__get`, an internal ancestor's storage), or a builtin that writes below its argument, and each
is a gap in a row the frame inherits through the `new` edge or the method edge of the same
expression. A `Path`, `Object` or `Deep` write over a local or a by-value argument reads that
argument's path or object place, which is `Unplaced` there, so it is the gap, never a drop.
Translation is a function of (finding, binding) with finitely many outcomes (labels, the
caller's parameters, four depths, the origins already present), so the fixpoint still only grows
and terminates, recursive and mutually recursive by-reference functions included.

Residue, each a line of §8: the unaliased-frame premise; an `ArrayAccess` object under
`$this->p[...]` (labelled by the state the path starts from); a by-reference `use (&$x)`
capture (unplaced); a local holding a fresh object or a clone (`$b = new Box; u2($b)`, a wither
`$c = clone $this; sort($c->items)`: the gap); the pointer functions on an object a property
holds (`end($this->o)` moves the caller's object's pointer; deprecated since PHP 8.1); a
constructor run again on an existing object (`$this->__construct()`), whose exempt writes stay
unreported (#313).
`PDOStatement::setFetchMode`'s row is `writes-this` on its receiver; a row answers only an exact
call (`parent::`, `C::`), which runs on `$this`, so the label is the frame's (a declared receiver
is the `open-method` gap).

## 7. Persisted formats

The trace payload's site places and the facts payload's `EffectFinding::write` and
`EffectOwnRow::bindings` landed in S1. S2 appends `Depth::Deep` and `RefTarget::Fresh` (last, so
no variant index moves), lets `EffectFinding::write` name a depth with no parameter (for
`writes-this`), and records the callee's variadic parameter on a binding. Both payloads are read
past the analyzer gate: no `SCHEMA_VERSION` bump. Label strings do not change; the effect
baseline stays version 3. A facts row with no binding for an edge reads as one that places nothing (the gap).

## 8. Rejected, and left open

Rejected: judging when the own row is built (an own row would read a callee's transitive
summary, which the facts licence's one-hop `affected` set does not cover, so warm would stop
equalling cold); an edge filter without parameters (loses `byref2($out, $own)` and `Object`
depth); demoting every write at every edge (demotes the true positives this run restores);
judging #1273's shapes at the edge (they are may-writes: a reference element is there only if
the caller built the array that way); restoring ADR-0107's demotion 5 (`preg_match($p, $s,
$o[])` on an `ArrayAccess` parameter writes the caller's object only for a class whose
`offsetGet` returns by reference; PHP 8.6 shows an `ArrayObject` append writing nothing).

Left open: the declared stratum (#1279); fresh-object tracking through a local; by-reference
captures; a callback an invoker calls with arguments of its own; #313's constructor carve-out;
the loop-to-`array_map` transform's region purity, which still joins callee labels unjudged
(conservative: it refuses more than it must).

## 9. Amendment pointers

| ADR | Says |
|---|---|
| 0107 | §4's by-reference bullet and §6's "until #1261": demotion 1 is restored by U2, 2-4 by §10 inside a binding's region; the fifth is a may-write and stays the gap |
| 0055 | `mutate.instance` "dissolves into the call-site judgement" is this ADR; `mutate.arg` gains its first project-side inference; §13's creation exemption narrows to a slot written whole and one append (§4, PENDING) |
| 0063 | §2.3's per-call-site out-parameter row now holds for a project callee; `@pure-unless-parameter-passed` is its declared twin |
| 0082 | §4: the parameter list stays reserved; this ADR names what it would mean |
| 0067 | declared-lane labels are imported unjudged; left open here |
| 0092 | the own row carries bindings; the licence argument still holds; no bump |
| 0001 | a reference binding the scan reads no longer gives a frame's write placement up; value tracking unchanged (§10) |

## 10. A reference binding is read where it must hold (S3, #1277)

ADR-0107 S3 placed nothing in a frame with any `&`: any name might be rebound. Write placement
now reads the bindings a structural scan can see. Value tracking (ADR-0001) still gives such a
frame up; only the place of a write moves.

**Recognised**, when they and `global`/`static` of plain names are the frame's only aliasing
constructs: `foreach (E as [$k =>] &$v)` anywhere in the frame, and a statement of the frame's
own list that is `$v = &E;`, `[&$v, ...] = E;` or `['k' => &$v, ...] = E;`, each with a plain
`$v`. Anything else that has a `&` leaves the frame aliased as before: an array literal's
`['k' => &$x]`, `$this->r = &$x`, `use (&$x)`, a binding inside a branch or a loop, a nested
destructuring, a destructuring `foreach` target. So does `extract()` or `$$v`. A frame with a
`goto` recognises nothing.

**Placed.** `$v` is placed as `E`'s root only where the binding must hold: inside the
`foreach` body, or in the statements after the binding statement. `$v = &E` is `E` itself,
written at `E`'s own depth. A `foreach` or destructuring binding is one element of `E`
(`E[k]`), so a write lands at `E`'s path place. The object an element holds is shared, so a
property of it is the gap. The depth a finding records composes the binding's depth below `E`'s
root with the write's depth below `$v`, by the table §2 uses at an edge. So
`foreach ($rows as &$r) { sort($r); }` over a by-ref `$rows` is `writes-args` at `Path`, and a
caller handing it `(new Bag)->rows` meets the gap, not a drop.

**Unplaced everywhere**, because the binding a write meets depends on the path taken:

- a name two constructs bind;
- a by-reference parameter (this corrects ADR-0107's cell, where `$a = &$b; sort($a)` over
  `&$a` was a false `writes-args`; PHP 8.6 leaves the caller unchanged);
- a `global` or `static` name;
- a name bound to a bound name's root;
- a name an `unset` unbinds **inside the binding's region** (PENDING ratification, D8).

The last item is PENDING ratification and goes beyond #1277's wording, which unplaced a name
on any `unset`: an `unset`
outside the region cannot change which binding a write inside it meets. That covers the
`unset($v)` after a by-reference `foreach` that the PHP manual recommends, and inside the body
every iteration binds afresh. An `unset` inside the region unplaces the name everywhere, even
for a write it follows. A loop inside the region can run the write again after the `unset`, and
after the `unset` the name is a fresh local (PHP 8.6: `unset($v); $v = [3, 1]; sort($v);` in the
body leaves the rows unchanged). Placing that write `Local` is sound and is left for later.

**A by-reference parameter** is `ByRefParam` only where nothing in the frame may bind its name
to anything but the caller's variable, wherever the write stands. Read without statement order,
`unset($a)` anywhere (the region rule above is for bound names and does not reach a parameter),
`$a = &E` anywhere, `$a` as a `foreach` or destructuring `&` target at any depth, and
`global $a`/`static $a` each make it unplaced at every occurrence: as a by-reference builtin's
argument, as the root of a binding's source, and as the place §11's assignment reads. PHP 8.6
leaves the caller unchanged after `unset($q); $q = [3, 1]; sort($q);`, and after the same
`unset` before a `foreach ($q as &$v)`, `$v = &$q` or `[&$v] = $q` that writes through `$v`.
The cost is a write the `unset` follows (`sort($q); unset($q);`), which is the gap though PHP
shows the caller sorted.

**Every other name** of a frame that binds a name this way is placed as in a frame with no
aliasing construct: no construct of the frame can rebind it. A frame with only
`global`/`static` keeps its other names unplaced as before. This slice does not widen that
cell.

Soundness: inside the region every path to a write has executed the binding, and nothing the
frame contains rebinds the name. A second binding, an `unset`, `global` or `static` would be the
cases above. A `goto` disables recognition, and every other `&` disables it too. So the write
lands where `E` is, and `E` is classified by the same table as a write the frame spells itself.
A by-value closure or arrow function in the region is a frame of its own and writes its copy.

Left open: a by-reference parameter that `extract(..., EXTR_REFS)` or `$$v = &$x` may rebind
is still placed `ByRefParam` as a builtin's argument; a recognised frame's by-value parameters
are still not `ParamObject` (their never-written test is value tracking); a write after an
in-region `unset`; a nested destructuring; `global`/`static` names after the write (ADR-0107's
over-approximation, which these regions could close).

## 11. An assignment through a by-reference parameter is `writes-args` (PENDING ratification)

Slice S4 (#1278), in the run by owner ruling of 2026-12-10; the decisions below are PENDING
ratification. PHP binds a by-reference parameter to the caller's variable, so a statement
writing through the parameter's own name writes the caller's variable. Until S4 only a
by-reference builtin's argument produced a write label, so
`function f(array &$a) { $a = []; }` and `$n++` on `int &$n` were `effects: {}`, exhaustive,
`#[\Steins\Pure]` over them was clean, and `transform effects-envelope` wrote
`@phpstan-all-methods-pure` over a class of such methods.

- **The forms.** `$a = v`, a compound assignment (`$a .= v`, `$a ??= v`), `++`/`--`, a
  destructuring target (`[$a, $b] = v`, `list('k' => $a) = v`), a by-value `foreach` key or
  value target and a `catch (E $a)` write the name whole; `$a['k'] = v`, `$a[] = v` and their
  compound forms, and `unset($a['k'])`, write it at `Path`. Each is a site placed as a
  by-reference builtin's argument with the same root is (`ref_target_at`), so `writes-args`
  names the parameter and the depth, and S2's edge judges a caller's argument the same way
  whether the callee assigns its parameter or hands it to `sort`. A write in a branch or a loop
  is placed as one in straight-line code.
- **What writes nothing.** `unset($a)` unbinds the name; `$a = &$x`, `foreach ($xs as &$a)` and
  `[&$a] = $src` bind it to something else; a variadic `&...$xs` written whole is the array the
  callee built (PHP 8.6: the caller changes in none of these). A write to a property of the
  object the parameter holds (`$o->p = 1`) stays the property-write construct's
  `state-construct` gap: labelling it is ADR-0055 E2's `mutate.instance` question for by-value
  and by-reference parameters alike, not this slice's.
- **When the frame cannot vouch for the name, the gap.** An aliasing construct anywhere in the
  frame (ADR-0001's list, `global $a` and `static $a` included) and an `unset($a)` anywhere in
  it may have rebound the name before the write: PHP 8.6 leaves the caller unchanged after
  `$a = &$b; $a = [7];` and after `unset($a); $a = [9];`. Read without statement order, such a
  write is `unplaced-write`. A write below a variadic parameter is the gap too: an offset
  writes an argument, an append or an `unset` the callee's own array. A closure's `use (&$a)`
  of a by-reference parameter whose body writes `$a` is the gap at the capture, in the frame
  that captured it, since the closure's own row cannot tell the capture from a local. S3's
  bindings read where they must hold can narrow the aliasing cell when it lands.
- **One finding per write at a call.** A callee that declares `@pure-unless-parameter-passed`
  for a parameter it also assigns has the contract's write and the inferred one at every call
  passing it; the call reports the label once, the edge's (which names the origin).
- **Persisted formats.** The trace payload's `ConstructKind` and `EffectOrigin` gain a
  `ParamWrite` variant each, appended; `Target::Construct` carries the write in memory only. No
  `SCHEMA_VERSION` bump; the effect baseline stays version 3.
- **Left open.** A name bound to a by-reference parameter by `$b = &$a` and then assigned
  (`$b = []`) is neither a site nor a gap, `effects: {}` before and after this slice: the name
  is no parameter, and an assignment records nothing in an aliasing frame (S3's binding reading
  is where it would be placed). A by-reference builtin's own write after `unset($a)`
  (`unset($a); sort($a);`), left open here, is closed by §10: the gap.
