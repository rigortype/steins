//! The binding a call edge carries (issue #1275): where the call put the callee's
//! receiver and each of its parameters, keyed by the callee's parameter index, for every
//! kind of site that makes an edge; and the parameter a `writes-args` finding names.
//!
//! Nothing reads either yet: every output is what it was before them. These pin what
//! the own rows carry, through the same `fill_rows` the facts payload is built from.

use std::collections::BTreeSet;

use steins_db::{EffectsPolicy, PluginFacts};
use steins_syntax::{ArgPlace, Depth, RefTarget, SourceTree};

use super::Binding;
use crate::Sym;
use crate::facts::{FileFacts, facts_payload, fill_rows, read_facts};
use crate::project::{FileUnit, Index, LazyTree};
use crate::purity::{EffectOwnRow, ParamWrite};

use RefTarget::{ByRefParam, Local, ParamObject, This, Unplaced};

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
    assert_eq!(b.args, Some(vec![(0, LOCAL), (1, REF0)]));
}

/// A named argument binds the parameter of its name (D9 of #1261), in any order.
#[test]
fn a_named_argument_binds_the_parameter_of_its_name() {
    let src = with("function f(array &$r) { $x = [1]; return two(b: $r, a: $x); }");
    let b = one(&src, &func("f"), &func("two"));
    assert_eq!(b.args, Some(vec![(1, REF0), (0, LOCAL)]));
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
    assert_eq!(one(&src, &func("f"), &func("rest")).args, Some(vec![(0, LOCAL), (0, LOCAL)]));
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
    assert_eq!((b.recv, b.args), (This, Some(vec![(0, LOCAL)])));
    // A call on a parameter (`$b->helper($x)`) is no edge: its receiver is a declared
    // one (ADR-0067), read for its envelope alone.
    let src = with("function f() { $x = [1]; return (new Box)->helper($x); }");
    assert_eq!(one(&src, &func("f"), &method("box", "helper")).recv, Local);
}

/// A static call runs on the frame's `$this`.
#[test]
fn a_static_call_binds_the_receiver_as_this() {
    let src = with("function f() { $x = [1]; return Box::s($x); }");
    let b = one(&src, &func("f"), &method("box", "s"));
    assert_eq!((b.recv, b.args), (This, Some(vec![(0, LOCAL)])));
}

/// A `new` binds its arguments to the constructor's parameters, on an object nothing
/// held before.
#[test]
fn a_new_binds_the_constructor() {
    let src = with("function f(array &$r) { return new Box($r); }");
    let b = one(&src, &func("f"), &method("box", "__construct"));
    assert_eq!((b.recv, b.args), (Local, Some(vec![(0, REF0)])));
    let src = with("function f() { return new Box; }");
    assert_eq!(one(&src, &func("f"), &method("box", "__construct")).args, Some(Vec::new()));
}

/// `$f(...)` over a body-local closure binds the call's arguments to the closure's
/// parameters, on the frame's `$this`; over a named function, with no receiver.
#[test]
fn a_callback_call_binds_the_callee() {
    let src = with("function f() { $f = function (array &$v) { sort($v); }; $x = [1]; $f($x); }");
    let expected = Binding { recv: This, args: Some(vec![(0, LOCAL)]) };
    assert_eq!(closure_bindings(&src, &func("f")), [expected]);
    let src = with("function f() { $f = 'byref'; $x = [1]; $f($x); }");
    let b = one(&src, &func("f"), &func("byref"));
    assert_eq!((b.recv, b.args), (Unplaced, Some(vec![(0, LOCAL)])));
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
    assert_eq!(one(&src, &func("f"), &to_string), Binding::receiver(Local));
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
    assert_eq!(b.args, Some(vec![(0, at(Local, Unplaced, ParamObject(0)))]));
    let src = with("function f(Box $o) { byref($o); return takes($o); }");
    let b = one(&src, &func("f"), &func("takes"));
    assert_eq!(b.args, Some(vec![(0, at(Local, Unplaced, Unplaced))]));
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
    let mut writes: Vec<(String, Option<ParamWrite>)> =
        row.findings.iter().map(|f| (f.label.clone(), f.write)).collect();
    writes.sort();
    let pw = |param, depth| Some(ParamWrite { param, depth });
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
    let writes: Vec<Option<ParamWrite>> = row.findings.iter().map(|f| f.write).collect();
    assert_eq!(writes, [Some(ParamWrite { param: 0, depth: Depth::Whole })]);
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
