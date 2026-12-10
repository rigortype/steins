//! Where a call-like site puts its receiver and each argument (issue #1275): the
//! [`CallPlaces`] a named call, a method or static call, a `new` and a `$f(...)` over a
//! body-local callback record, and the [`ArgPlace`] of one argument at each depth.
//!
//! The places are what a call edge reads to say where a callee's write lands in the
//! calling frame; the `whole` column is the argument's own [`RefTarget`], as a by-ref
//! builtin's `ref_targets` classify it.

use steins_syntax::{
    ArgPlace, CallPlaces, Depth, PlacedArg, RefTarget, SiteKind, SiteOrigin, SourceTree,
};

use RefTarget::{
    ByRefParam, Fresh, Global, Local, ParamObject, Static, Superglobal, This, Unplaced,
};

/// The sites of `K::f` with the parameters `params` and the body `body`.
fn sites(params: &str, body: &str) -> Vec<SiteOrigin> {
    let src = format!(
        "<?php\nclass K {{ public $p; public static $s; \
         public function f({params}) {{ {body} }} }}\n"
    );
    let tree = SourceTree::parse(&src);
    assert!(tree.parse_errors().is_empty(), "{body}: {:?}", tree.parse_errors());
    tree.classes()[0].methods[0].sites.clone()
}

/// The places of the first site of `body` that records any.
fn places(params: &str, body: &str) -> CallPlaces {
    sites(params, body)
        .into_iter()
        .find_map(|s| s.places)
        .unwrap_or_else(|| panic!("{body}: no site records places"))
}

/// The one argument of the first placed site of `g(<arg>);`.
fn arg(params: &str, prelude: &str, arg: &str) -> PlacedArg {
    let p = places(params, &format!("{prelude} g({arg});"));
    let args = p.args.unwrap_or_else(|| panic!("{arg}: the arguments are unread"));
    assert_eq!(args.len(), 1, "{arg}");
    args.into_iter().next().unwrap()
}

const fn at(whole: RefTarget, path: RefTarget, object: RefTarget) -> ArgPlace {
    ArgPlace { whole, path, object }
}

// ---- each depth ------------------------------------------------------------

/// One argument expression per row, in a frame whose parameters are `array &$a, $o`
/// and which writes nothing: the three places as the classifier answers them, and the
/// depth the expression itself reaches (ADR-0108 §2).
#[test]
fn an_argument_is_placed_at_each_depth() {
    let rows: [(&str, ArgPlace, Depth); 18] = [
        ("$x", at(Local, Unplaced, Unplaced), Depth::Whole),
        ("$x['k']", at(Unplaced, Unplaced, Unplaced), Depth::Path),
        ("$a", at(ByRefParam(0), ByRefParam(0), Unplaced), Depth::Whole),
        ("$a['k']", at(ByRefParam(0), ByRefParam(0), Unplaced), Depth::Path),
        ("$a[]", at(ByRefParam(0), ByRefParam(0), Unplaced), Depth::Path),
        ("$o", at(Local, Unplaced, ParamObject(1)), Depth::Whole),
        ("$o->p", at(ParamObject(1), ParamObject(1), Unplaced), Depth::Object),
        ("$o->p['k']", at(ParamObject(1), ParamObject(1), Unplaced), Depth::Deep),
        ("$o->p[]", at(ParamObject(1), ParamObject(1), Unplaced), Depth::Deep),
        ("$o->p->q", at(Unplaced, Unplaced, Unplaced), Depth::Deep),
        ("$x['k']->p", at(Unplaced, Unplaced, Unplaced), Depth::Deep),
        ("$this", at(This, This, This), Depth::Whole),
        ("$this->p", at(This, This, Unplaced), Depth::Object),
        ("$this->p[0]", at(This, This, Unplaced), Depth::Deep),
        ("self::$s", at(Static, Static, Unplaced), Depth::Whole),
        ("$_SESSION['k']", at(Superglobal, Superglobal, Unplaced), Depth::Path),
        ("new K()", at(Local, Unplaced, Fresh), Depth::Whole),
        ("[3, 1]", at(Local, Local, Local), Depth::Whole),
    ];
    for (expr, place, depth) in rows {
        let placed = arg("array &$a, $o", "", expr);
        assert_eq!(placed.place, place, "{expr}");
        assert_eq!(placed.depth, depth, "{expr}");
        assert_eq!(placed.name, None, "{expr}");
    }
}

/// `whole` is the argument's own classification, the one a builtin's `ref_targets`
/// carry: a named call records both, and they agree position by position.
#[test]
fn the_whole_place_is_the_ref_target() {
    let site = sites("array &$a, $o", "sort($a); g($x, $a['k'], $this->p, self::$s, $o);")
        .into_iter()
        .find(|s| matches!(&s.kind, SiteKind::Call { name, .. } if name.raw == "g"))
        .expect("the call of g");
    let targets = site.ref_targets.expect("a positional call classifies its arguments");
    let args = site.places.and_then(|p| p.args).expect("and places them");
    let wholes: Vec<RefTarget> = args.iter().map(|a| a.place.whole).collect();
    assert_eq!(wholes, targets);
}

/// The object a by-value parameter holds is the caller's only while the frame never
/// writes the name and has no aliasing construct; a variadic one is an array of them.
#[test]
fn a_parameter_object_needs_a_never_written_parameter_of_an_unaliased_frame() {
    let object = |params: &str, prelude: &str| arg(params, prelude, "$o").place.object;
    assert_eq!(object("$o", ""), ParamObject(0));
    assert_eq!(object("$x, $o", ""), ParamObject(1));
    assert_eq!(object("$o", "$o = clone $o;"), Unplaced, "rebound");
    assert_eq!(object("$o", "global $g;"), Unplaced, "an aliasing frame");
    assert_eq!(object("$o", "$y = &$z;"), Unplaced, "a reference assignment");
    assert_eq!(object("&$o", ""), Unplaced, "a by-ref parameter");
    assert_eq!(object("...$o", ""), Unplaced, "a variadic parameter");
    assert_eq!(object("$o", "foreach ($xs as $o) {}"), Unplaced, "a foreach binding");
    assert_eq!(object("$o", "$f($o);"), Unplaced, "an argument of a call nothing resolves");
    // A bare argument of a resolvable call is callee resolution's to rule out: the site
    // records the place, and the resolver unplaces it where the callee takes it by ref.
    assert_eq!(object("$o", "h($o);"), ParamObject(0), "handed to a named call");
}

/// A `global` or `static` name places as the shared cell at every depth but the
/// object's.
#[test]
fn a_global_name_is_placed_as_the_shared_cell() {
    let placed = arg("", "global $g;", "$g");
    assert_eq!(placed.place, at(Global, Global, Unplaced));
}

// ---- each site kind --------------------------------------------------------

/// A named call has no receiver of its own; a named argument keeps its name; a spread
/// leaves the arguments unread.
#[test]
fn a_named_call_records_its_arguments() {
    let p = places("", "g($x, b: $y);");
    assert_eq!(p.recv, Unplaced);
    let args = p.args.expect("no spread");
    assert_eq!(args.iter().map(|a| a.name.as_deref()).collect::<Vec<_>>(), [None, Some("b")]);
    assert_eq!(places("", "g(...$xs);").args, None, "a spread");
    assert_eq!(places("", "g($x, ...$xs);").args, None, "a spread after a positional");
    assert_eq!(places("", "g();").args, Some(Vec::new()));
}

/// A higher-order call records its places like any named call.
#[test]
fn a_higher_order_call_records_its_arguments() {
    let p = places("", "array_walk($xs, function (&$v) {});");
    assert_eq!(p.recv, Unplaced);
    assert_eq!(p.args.expect("positional").len(), 2);
}

/// A method call's receiver: `$this` is the frame's own, a never-written by-value
/// parameter holds the caller's object, a `new` is the fresh object it made, and anything
/// else is unplaced.
#[test]
fn a_method_call_places_its_receiver() {
    assert_eq!(places("", "$this->m($x);").recv, This);
    assert_eq!(places("", "$this?->m($x);").recv, This);
    assert_eq!(places("$o", "$o->m();").recv, ParamObject(0));
    assert_eq!(places("$o", "$o?->m();").recv, ParamObject(0));
    assert_eq!(places("", "(new K)->m();").recv, Fresh);
    assert_eq!(places("", "$this->p->m();").recv, Unplaced, "an object a property holds");
    let args = places("array &$a", "$this->m($a);").args.expect("positional");
    assert_eq!(args[0].place.whole, ByRefParam(0));
}

/// A static call runs on the frame's `$this`, if any.
#[test]
fn a_static_call_places_its_receiver_as_this() {
    for body in ["self::m($x);", "parent::m($x);", "K::m($x);"] {
        let p = places("", body);
        assert_eq!(p.recv, This, "{body}");
        assert_eq!(p.args.expect("positional").len(), 1, "{body}");
    }
}

/// A `new` constructs a fresh object (ADR-0108 §4); one with no argument list binds none.
#[test]
fn a_new_places_its_receiver_as_fresh() {
    let p = places("array &$a", "return new K($a, k: $x);");
    assert_eq!(p.recv, Fresh);
    let args = p.args.expect("no spread");
    assert_eq!(args[0].place.whole, ByRefParam(0));
    assert_eq!(args[1].name.as_deref(), Some("k"));
    assert_eq!(places("", "return new K;").args, Some(Vec::new()));
    assert_eq!(places("", "return new K(...$xs);").args, None);
}

/// A `$f(...)` over a body-local closure runs on the frame's `$this`; over a named
/// function it has none.
#[test]
fn a_callback_call_places_its_receiver() {
    let p = places("", "$f = function (array &$v) {}; $f($x);");
    assert_eq!(p.recv, This);
    assert_eq!(p.args.expect("positional")[0].place.whole, Local);
    assert_eq!(places("", "$f = 'strlen'; $f($x);").recv, Unplaced);
}

/// Every other kind of site records none.
#[test]
fn other_sites_record_no_places() {
    for body in ["echo $x;", "$o->$m();", "$f();", "throw new \\Exception();", "$x . $y;"] {
        let unplaced: Vec<SiteOrigin> = sites("", body)
            .into_iter()
            .filter(|s| !matches!(s.kind, SiteKind::New { .. }))
            .collect();
        assert!(unplaced.iter().all(|s| s.places.is_none()), "{body}: {unplaced:#?}");
    }
}
