//! The binding a call edge carries (issue #1275): where the call put the callee's
//! receiver and each of its parameters, keyed by the callee's parameter index, for every
//! kind of site that makes an edge; and the parameter a `writes-args` finding names.
//!
//! Nothing reads either yet: every output is what it was before them. These pin what
//! the own rows carry, through the same `fill_rows` the facts payload is built from.

use std::collections::{BTreeSet, HashMap};

use steins_db::{EffectsPolicy, PluginFacts};
use steins_syntax::{ArgPlace, Depth, RefTarget, SourceTree};

use super::{Binding, BoundArg};
use crate::Sym;
use crate::facts::{FileFacts, facts_payload, fill_rows, read_facts};
use crate::project::{FileUnit, Index, LazyTree};
use crate::purity::{EffectOwnRow, WriteAt, propagate_effects};

use RefTarget::{ByRefParam, Fresh, Local, ParamObject, This, Unplaced};

/// The facts of one file `src`, own rows filled in.
fn facts(src: &str) -> FileFacts {
    let tree = SourceTree::parse(src);
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
    let lazy = LazyTree::borrowed(&tree);
    let units = [FileUnit { path: "src/a.php", tree: &lazy }];
    let index = Index::from_units(&units);
    let mut facts = vec![FileFacts::from_tree("src/a.php", &tree)];
    fill_rows(&mut facts, &units, &index, &PluginFacts::none(), &EffectsPolicy::none(), None);
    facts.pop().expect("one file")
}

/// The own row of `caller` in `src`.
fn row(src: &str, caller: &Sym) -> EffectOwnRow {
    let facts = facts(src);
    let rows = facts.rows.expect("filled");
    rows.effects
        .into_iter()
        .find(|(sym, _)| sym == caller)
        .unwrap_or_else(|| panic!("no row for {caller:?}"))
        .1
}

/// Whether `caller` has an edge to `callee`.
fn has_edge(src: &str, caller: &Sym, callee: &Sym) -> bool {
    let row = row(src, caller);
    row.edges.contains(callee) || row.untainting.contains(callee)
}

/// The bindings of the edge from `caller` to `callee`.
fn bindings(src: &str, caller: &Sym, callee: &Sym) -> BTreeSet<Binding> {
    let row = row(src, caller);
    assert!(
        row.edges.contains(callee) || row.untainting.contains(callee),
        "{caller:?} has no edge to {callee:?}: {:?}",
        row.edges
    );
    row.bindings.get(callee).cloned().unwrap_or_else(|| panic!("no binding to {callee:?}"))
}

/// The one binding of the edge from `caller` to `callee`.
fn one(src: &str, caller: &Sym, callee: &Sym) -> Binding {
    let all = bindings(src, caller, callee);
    assert_eq!(all.len(), 1, "{all:#?}");
    all.into_iter().next().unwrap()
}

/// The bindings of the one closure edge of `caller`.
fn closure_bindings(src: &str, caller: &Sym) -> Vec<Binding> {
    let row = row(src, caller);
    let closures: Vec<&Sym> = row.edges.iter().filter(|s| matches!(s, Sym::Closure(..))).collect();
    assert_eq!(closures.len(), 1, "{:?}", row.edges);
    row.bindings[closures[0]].iter().cloned().collect()
}

fn func(name: &str) -> Sym {
    Sym::Func(name.to_owned())
}

fn method(class: &str, name: &str) -> Sym {
    Sym::Method(class.to_owned(), name.to_owned())
}

const fn at(whole: RefTarget, path: RefTarget, object: RefTarget) -> ArgPlace {
    ArgPlace { whole, path, object }
}

/// An argument written as a bare variable, bound to parameter `param`.
const fn whole(param: u16, place: ArgPlace) -> BoundArg {
    BoundArg { param, depth: Depth::Whole, place }
}

/// A local `$x` written whole: the frame's own slot.
const LOCAL: ArgPlace = at(Local, Unplaced, Unplaced);

/// The caller's by-ref parameter 0, written whole.
const REF0: ArgPlace = at(ByRefParam(0), ByRefParam(0), Unplaced);

/// The project callees every fixture below calls.
const CALLEES: &str = "<?php\n\
    function byref(array &$a): int { sort($a); return 1; }\n\
    function two(array &$a, array &$b): int { sort($a); return 1; }\n\
    function rest(array &...$xs): int { return 1; }\n\
    function takes(Box $o): int { return 1; }\n\
    final class Box {\n\
        public array $items = [];\n\
        public function __construct(array &$a = []) {}\n\
        public function helper(array &$a): int { sort($a); return 1; }\n\
        public static function s(array &$a): int { return 1; }\n\
        public function __toString(): string { sort($this->items); return ''; }\n\
    }\n";

fn with(body: &str) -> String {
    format!("{CALLEES}{body}\n")
}

// ---- each site kind --------------------------------------------------------

/// A named call: a function has no receiver; each argument binds by its position.
#[test]
fn a_named_call_binds_by_position() {
    let src = with("function f(array &$r, $o) { $x = [1]; return two($x, $r); }");
    let b = one(&src, &func("f"), &func("two"));
    assert_eq!(b.recv, Unplaced);
    assert_eq!(b.args, Some(vec![whole(0, LOCAL), whole(1, REF0)]));
}

/// A named argument binds the parameter of its name (D9 of #1261), in any order.
#[test]
fn a_named_argument_binds_the_parameter_of_its_name() {
    let src = with("function f(array &$r) { $x = [1]; return two(b: $r, a: $x); }");
    let b = one(&src, &func("f"), &func("two"));
    assert_eq!(b.args, Some(vec![whole(1, REF0), whole(0, LOCAL)]));
    // A name the callee does not declare leaves the arguments unread.
    let src = with("function g() { $x = [1]; return byref(zz: $x); }");
    assert_eq!(one(&src, &func("g"), &func("byref")).args, None);
}

/// A spread hides which parameter each element binds: the arguments are unread, the
/// receiver still placed.
#[test]
fn a_spread_leaves_the_arguments_unread() {
    let src = with("function f(array $xs) { return byref(...$xs); }");
    assert_eq!(one(&src, &func("f"), &func("byref")), Binding::unread());
    let src = with("function f(array $xs) { return Box::s(...$xs); }");
    assert_eq!(one(&src, &func("f"), &method("box", "s")), Binding::receiver(This));
}

/// Arguments past a variadic parameter key by the variadic's index.
#[test]
fn arguments_into_a_variadic_key_by_its_index() {
    let src = with("function f() { $x = [1]; $y = [2]; return rest($x, $y); }");
    let b = one(&src, &func("f"), &func("rest"));
    assert_eq!(b.args, Some(vec![whole(0, LOCAL), whole(0, LOCAL)]));
}

/// A method call: `$this` is the frame's own receiver, and a `new` an object nothing
/// held before.
#[test]
fn a_method_call_binds_its_receiver() {
    let src = with(
        "final class C {\n\
             public function m() { $x = [1]; return $this->own($x); }\n\
             private function own(array &$a): int { return 1; }\n\
         }",
    );
    let b = one(&src, &method("c", "m"), &method("c", "own"));
    assert_eq!((b.recv, b.args), (This, Some(vec![whole(0, LOCAL)])));
    // A call on a parameter (`$b->helper($x)`) is no edge: its receiver is a declared
    // one (ADR-0067), read for its envelope alone.
    let src = with("function f() { $x = [1]; return (new Box)->helper($x); }");
    assert_eq!(one(&src, &func("f"), &method("box", "helper")).recv, Fresh);
}

/// A static call runs on the frame's `$this`.
#[test]
fn a_static_call_binds_the_receiver_as_this() {
    let src = with("function f() { $x = [1]; return Box::s($x); }");
    let b = one(&src, &func("f"), &method("box", "s"));
    assert_eq!((b.recv, b.args), (This, Some(vec![whole(0, LOCAL)])));
}

/// A `new` binds its arguments to the constructor's parameters, on the fresh object it
/// made.
#[test]
fn a_new_binds_the_constructor() {
    let src = with("function f(array &$r) { return new Box($r); }");
    let b = one(&src, &func("f"), &method("box", "__construct"));
    assert_eq!((b.recv, b.args), (Fresh, Some(vec![whole(0, REF0)])));
    let src = with("function f() { return new Box; }");
    assert_eq!(one(&src, &func("f"), &method("box", "__construct")).args, Some(Vec::new()));
}

/// `$f(...)` over a body-local closure binds the call's arguments to the closure's
/// parameters, on the frame's `$this`; over a named function, with no receiver.
#[test]
fn a_callback_call_binds_the_callee() {
    let src = with("function f() { $f = function (array &$v) { sort($v); }; $x = [1]; $f($x); }");
    let expected = Binding { recv: This, args: Some(vec![whole(0, LOCAL)]), variadic: None };
    assert_eq!(closure_bindings(&src, &func("f")), [expected]);
    let src = with("function f() { $f = 'byref'; $x = [1]; $f($x); }");
    let b = one(&src, &func("f"), &func("byref"));
    assert_eq!((b.recv, b.args), (Unplaced, Some(vec![whole(0, LOCAL)])));
}

/// The closure bindings' receivers of method `name` of the witness class `A`.
fn rebound_closure_recvs(body: &str, name: &str) -> Vec<RefTarget> {
    let src = format!(
        "<?php\nfinal class B {{ public array $items = []; }}\n\
         final class A {{\n    public array $items = [];\n    {body}\n}}\n"
    );
    let row = row(&src, &method("a", name));
    row.edges
        .iter()
        .filter(|s| matches!(s, Sym::Closure(..)))
        .flat_map(|s| row.bindings[s].iter().map(|b| b.recv))
        .collect()
}

/// An aliasing construct may rebind a body-local closure's variable to a closure bound
/// to another object, which the single-assignment scan does not see: `$f()` is unplaced.
#[test]
fn a_closure_an_aliasing_construct_may_rebind_is_unplaced() {
    // A by-reference capture rebinds `$f` through `$g()` (witness w4).
    let by_ref_use = rebound_closure_recvs(
        "public function byRefUse(B $b): void {\n\
             $f = function (): void { $this->items[] = 1; };\n\
             $g = function () use (&$f, $b): void { $f = \\Closure::bind($f, $b, B::class); };\n\
             $g();\n\
             $f();\n\
         }",
        "byRefUse",
    );
    assert!(!by_ref_use.is_empty() && !by_ref_use.contains(&This), "{by_ref_use:?}");
    // `extract()` rebinds it from an array (witness w5).
    let extracted = rebound_closure_recvs(
        "public function aliased(B $b, array $v): void {\n\
             $f = function () { $this->items[] = 1; }; extract($v); $f();\n\
         }",
        "aliased",
    );
    assert!(!extracted.is_empty() && !extracted.contains(&This), "{extracted:?}");
    // A reference rebinds it through its alias.
    let referenced = rebound_closure_recvs(
        "public function referenced(\\Closure $c): void {\n\
             $f = function () { $this->items[] = 1; }; $r = &$f; $r = $c; $f();\n\
         }",
        "referenced",
    );
    assert!(!referenced.is_empty() && !referenced.contains(&This), "{referenced:?}");
}

/// A callback an invoker calls gets arguments of the invoker's choosing: no binding
/// reads them, and a closure still runs on the frame's `$this`.
#[test]
fn an_invoked_callback_binds_no_argument() {
    let src =
        with("function f(array $xs) { array_walk($xs, function (array &$v) { sort($v); }); }");
    assert_eq!(closure_bindings(&src, &func("f")), [Binding::receiver(This)]);
    let src = with("function f(array $xs) { return array_map('byref', $xs); }");
    assert_eq!(one(&src, &func("f"), &func("byref")), Binding::unread());
}

/// An operator's user method runs on the operand: a never-written parameter holds the
/// caller's object, a `new` one nothing held before, `$this` the frame's own.
#[test]
fn an_operator_binds_its_operand_as_the_receiver() {
    let to_string = method("box", "__toString");
    let src = with("function f(Box $b): string { return (string) $b; }");
    assert_eq!(one(&src, &func("f"), &to_string), Binding::receiver(ParamObject(0)));
    let src = with("function f(): string { return (string) new Box; }");
    assert_eq!(one(&src, &func("f"), &to_string), Binding::receiver(Fresh));
    let src = with(
        "final class C {\n\
             public function m(): string { return (string) $this; }\n\
             public function __toString(): string { return ''; }\n\
         }",
    );
    let b = one(&src, &method("c", "m"), &method("c", "__toString"));
    assert_eq!(b, Binding::receiver(This));
}

/// A parameter object the site recorded is unplaced where a call of the frame may take
/// the parameter by reference: the object it holds may be another by then.
#[test]
fn a_parameter_object_a_by_ref_call_may_rebind_is_unplaced() {
    let src = with("function f(Box $o) { return takes($o); }");
    let b = one(&src, &func("f"), &func("takes"));
    assert_eq!(b.args, Some(vec![whole(0, at(Local, Unplaced, ParamObject(0)))]));
    let src = with("function f(Box $o) { byref($o); return takes($o); }");
    let b = one(&src, &func("f"), &func("takes"));
    assert_eq!(b.args, Some(vec![whole(0, at(Local, Unplaced, Unplaced))]));
}

/// Two calls of one callee in different shapes are two bindings; the same shape twice
/// is one.
#[test]
fn each_call_shape_is_a_binding() {
    let src = with("function f(array &$r) { $x = [1]; byref($x); byref($r); byref($x); }");
    assert_eq!(bindings(&src, &func("f"), &func("byref")).len(), 2);
}

// ---- the parameter a write names ---------------------------------------------

/// A by-ref builtin writing a by-ref parameter names it, at the depth the argument
/// reaches below it; one writing anything else names none.
#[test]
fn a_writes_args_finding_names_its_parameter() {
    let src = "<?php\nfunction w(array &$a, array &$b, $c) {\n\
        sort($a);\n\
        sort($b['k']);\n\
        preg_match('/x/', 's', $b);\n\
        global $g; sort($g);\n\
    }\n";
    let row = row(src, &func("w"));
    let mut writes: Vec<(String, Option<WriteAt>)> =
        row.findings.iter().map(|f| (f.label.clone(), f.write)).collect();
    writes.sort();
    let pw = |param, depth| Some(WriteAt { param: Some(param), depth });
    let args = |write| ("writes-args".to_owned(), write);
    assert_eq!(
        writes,
        [
            args(pw(0, Depth::Whole)),
            args(pw(1, Depth::Whole)),
            args(pw(1, Depth::Path)),
            ("writes-global".to_owned(), None),
        ]
    );
}

/// A `@pure-unless-parameter-passed` contract's write names its parameter as a catalog
/// out-parameter's does.
#[test]
fn a_contract_write_names_its_parameter() {
    let src = "<?php\n\
        /** @pure-unless-parameter-passed $out */\n\
        function contract(string $s, ?array &$out = null): int { return 1; }\n\
        function w(array &$a) { $v = []; contract('x', $v); return contract('x', $a); }\n";
    let row = row(src, &func("w"));
    let writes: Vec<Option<WriteAt>> = row.findings.iter().map(|f| f.write).collect();
    assert_eq!(writes, [Some(WriteAt { param: Some(0), depth: Depth::Whole })]);
}

// ---- the payload -------------------------------------------------------------

/// The bindings and the written parameters ride the facts payload and come back as
/// they went.
#[test]
fn bindings_and_writes_round_trip_the_payload() {
    let src = with(
        "function f(array &$r, Box $o) {\n\
             $x = [1]; two(b: $r, a: $x); byref(...$x); $o->helper($r); sort($r);\n\
             return (string) $o . (string) new Box;\n\
         }",
    );
    let original = facts(&src);
    let rows = original.rows.as_ref().expect("filled");
    let (_, f) = rows.effects.iter().find(|(s, _)| *s == func("f")).expect("f's row");
    assert!(f.bindings.len() >= 4, "{:#?}", f.bindings);
    assert!(f.findings.iter().any(|x| x.write.is_some()), "{:#?}", f.findings);
    let decoded = read_facts(&facts_payload(&original)).expect("the payload decodes");
    assert_eq!(decoded, original);
}

// ---- the depth an argument already reaches -------------------------------------

/// The `(param, depth)` of each argument the one edge from `f` to `byref` binds.
fn byref_depths(body: &str) -> Vec<(u16, Depth)> {
    let args = one(&with(body), &func("f"), &func("byref")).args.expect("placed");
    args.iter().map(|a| (a.param, a.depth)).collect()
}

/// An argument written through an offset or a property binds at that depth: a callee's
/// whole write to the parameter is a path (or property) write in the caller.
#[test]
fn an_argument_binds_at_the_depth_it_is_written() {
    let path = byref_depths("function f(array &$b) { return byref($b['k']); }");
    assert_eq!(path, [(0, Depth::Path)]);
    let object = byref_depths("function f(Box $o) { return byref($o->items); }");
    assert_eq!(object, [(0, Depth::Object)]);
    let src = with("function f(array &$b) { return byref($b); }");
    assert_eq!(one(&src, &func("f"), &func("byref")).args, Some(vec![whole(0, REF0)]));
}

// ---- the receiver table ([`Binding::recv`]), one test per row ---------------------

/// The classes the receiver rows run on.
const HOOKS: &str = "\
    class Base { public function bm(): int { return 1; } }\n\
    final class Kid extends Base {\n\
        public function m(): int { return self::own() + parent::bm() + static::two(); }\n\
        private function own(): int { return 1; }\n\
        private function two(): int { return 1; }\n\
    }\n\
    final class Magic {\n\
        public function __call($n, $a) { return 1; }\n\
        public static function __callStatic($n, $a) { return 1; }\n\
    }\n\
    final class Bag { public function __get($n) { return 1; } }\n\
    final class Arr implements ArrayAccess {\n\
        public function offsetGet(mixed $o): mixed { return 1; }\n\
        public function offsetSet(mixed $o, mixed $v): void {}\n\
        public function offsetExists(mixed $o): bool { return true; }\n\
        public function offsetUnset(mixed $o): void {}\n\
    }\n\
    final class It implements Iterator {\n\
        public function rewind(): void {}\n\
        public function valid(): bool { return false; }\n\
        public function current(): mixed { return 1; }\n\
        public function key(): mixed { return 1; }\n\
        public function next(): void {}\n\
    }\n\
    final class Agg implements IteratorAggregate {\n\
        public static ?It $shared = null;\n\
        public function getIterator(): It { return self::$shared; }\n\
        public function walk(): void { foreach ($this as $v) {} }\n\
    }\n\
    final class Cl { public function __clone() {} }\n\
    final class D { public function __destruct() {} }\n\
    function str(string $s): int { return 1; }\n\
    /** @pure-unless-callable-is-impure $cb */\n\
    function runs(callable $cb): void { $cb(); }\n";

fn hooks(body: &str) -> String {
    with(&format!("{HOOKS}{body}"))
}

/// `self::` and `parent::` forward the frame's `$this`; `static::` is late-bound, a gap.
#[test]
fn a_static_form_binds_the_frames_this() {
    let src = hooks("");
    let m = method("kid", "m");
    assert_eq!(one(&src, &m, &method("kid", "own")).recv, This);
    assert_eq!(one(&src, &m, &method("base", "bm")).recv, This);
    assert!(!has_edge(&src, &m, &method("kid", "two")), "`static::` is a dynamic callee");
}

/// `new class(...) extends C {}` runs the constructor it inherits on the object `new` made.
#[test]
fn an_anonymous_class_constructor_binds_a_fresh_object() {
    let src = with(
        "class Seed { public function __construct(array $a) {} }\n\
         function f() { return new class([1]) extends Seed {}; }",
    );
    let b = one(&src, &func("f"), &method("seed", "__construct"));
    assert_eq!(b.recv, Fresh);
}

/// A first-class callable of a function called through its variable: no receiver.
#[test]
fn a_first_class_callable_binds_no_receiver() {
    let src = with("function f() { $g = byref(...); $x = [1]; return $g($x); }");
    let b = one(&src, &func("f"), &func("byref"));
    assert_eq!((b.recv, b.args), (Unplaced, Some(vec![whole(0, LOCAL)])));
}

/// A closure a contract callee calls may be rebound first: nothing is placed.
#[test]
fn a_closure_a_contract_calls_is_unplaced() {
    let src = hooks("function f() { runs(function () { }); }");
    assert_eq!(closure_bindings(&src, &func("f")), [Binding::unread()]);
}

/// `__call` runs on the object the method was called on; `C::missing()` on `$this`.
#[test]
fn a_magic_call_binds_the_called_object() {
    let src = hooks("function f() { return (new Magic)->missing(); }");
    assert_eq!(one(&src, &func("f"), &method("magic", "__call")), Binding::receiver(Fresh));
    let src = hooks("function f() { return Magic::missing(); }");
    assert_eq!(one(&src, &func("f"), &method("magic", "__callStatic")).recv, This);
}

/// The property hooks run on the operand.
#[test]
fn a_magic_property_binds_the_operand() {
    let src = hooks("function f(Bag $b) { return $b->x; }");
    let b = one(&src, &func("f"), &method("bag", "__get"));
    assert_eq!(b, Binding::receiver(ParamObject(0)));
}

/// The `offset*` methods run on the operand.
#[test]
fn an_offset_access_binds_the_operand() {
    let src = hooks("function f(Arr $a) { return $a['k']; }");
    let b = one(&src, &func("f"), &method("arr", "offsetGet"));
    assert_eq!(b, Binding::receiver(ParamObject(0)));
}

/// An `Iterator`'s methods run on the operand.
#[test]
fn an_iterator_binds_the_operand() {
    let src = hooks("function f(It $i) { foreach ($i as $v) {} }");
    for name in ["rewind", "valid", "current", "key", "next"] {
        let b = one(&src, &func("f"), &method("it", name));
        assert_eq!(b, Binding::receiver(ParamObject(0)), "{name}");
    }
}

/// `getIterator` runs on the operand, and the iterator it returns may be held elsewhere:
/// its methods are unplaced, whatever the operand is.
#[test]
fn an_aggregate_binds_the_operand_and_not_its_iterator() {
    let src = hooks("function f() { foreach (new Agg as $v) {} }");
    let get = method("agg", "getIterator");
    assert_eq!(one(&src, &func("f"), &get), Binding::receiver(Fresh));
    assert_eq!(one(&src, &func("f"), &method("it", "current")), Binding::unread());
    let walk = method("agg", "walk");
    assert_eq!(one(&src, &walk, &get), Binding::receiver(This));
    assert_eq!(one(&src, &walk, &method("it", "next")), Binding::unread());
}

/// `__clone` runs on the copy, which shares the original's reference slots and elements:
/// unplaced (ADR-0108 §4).
#[test]
fn a_clone_binds_an_unplaced_copy() {
    let src = hooks("function f(Cl $c) { return clone $c; }");
    assert_eq!(one(&src, &func("f"), &method("cl", "__clone")), Binding::unread());
}

/// A conversion at an argument runs `__toString` on the operand.
#[test]
fn a_coerced_argument_binds_the_operand() {
    let src = hooks("function f(Box $b) { return str($b); }");
    let b = one(&src, &func("f"), &method("box", "__toString"));
    assert_eq!(b, Binding::receiver(ParamObject(0)));
}

/// A method call on a declared receiver and a destructor make no edge to bind.
#[test]
fn a_declared_receiver_and_a_drop_make_no_edge() {
    let src = hooks("function f(Box $b) { $x = [1]; return $b->helper($x); }");
    assert!(!has_edge(&src, &func("f"), &method("box", "helper")));
    let src = hooks("function f() { $d = new D; unset($d); }");
    assert!(!has_edge(&src, &func("f"), &method("d", "__destruct")));
}

// ---- a written parameter across an edge ------------------------------------------

/// A callee's parameter index means nothing in its caller: a `writes-args` finding
/// crossing an edge names the caller's parameter its argument binds (ADR-0108).
#[test]
fn a_crossing_write_names_the_caller_s_parameter() {
    let facts = facts(&with("function f(int $n, array &$r) { return byref($r); }"));
    let rows: HashMap<Sym, EffectOwnRow> =
        facts.rows.expect("filled").effects.into_iter().collect();
    let syms: Vec<Sym> = rows.keys().cloned().collect();
    let sets = propagate_effects(&syms, &rows, &EffectsPolicy::none());
    let writes = |sym: &Sym| -> Vec<Option<WriteAt>> {
        let set = &sets[sym].findings;
        set.iter().filter(|f| f.label == "writes-args").map(|f| f.write).collect()
    };
    let whole = |param| [Some(WriteAt { param: Some(param), depth: Depth::Whole })];
    assert_eq!(writes(&func("byref")), whole(0));
    assert_eq!(writes(&func("f")), whole(1));
}
