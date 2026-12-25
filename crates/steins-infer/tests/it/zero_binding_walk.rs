//! The summary-only walk of a call that hands its callee nothing (ADR-0057 §3 T2, ADR-0109
//! §6, issue #1174). The rows are the predicate table of `descent/summary_walk.rs`; every
//! row was run on PHP 8.6.1: a `REPORTS` row raises the `Error` or `TypeError` its finding
//! names, a `SILENT` row runs to its end. A row that only declares `g()` was run with a call
//! of it. The two possibly rows say what each does.

use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Diagnostic, Folder, ID,
    TYPE_MAYBE_ARGUMENT_MISMATCH_ID, check_with,
};
use steins_syntax::{ArgValue, SourceTree};

/// The absence family's boot surface, with nothing of its own on it.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_function(&mut self, name: &str) -> Option<bool> {
        Some(["func_get_args", "func_num_args", "getenv", "random_int", "strlen", "strtoupper"].contains(&name))
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

const P: &str = "<?php
declare(strict_types=1);
final class User { public string $n = 'u'; public function name(): string { return 'u'; } }
class Base { public function name(): string { return 'b'; } }
class Sub extends Base { public function extra(): int { return 1; } }
class Magic { public function __call($a, $b) { return 1; } }
class Cell { public $v = 's'; }
function takesInt(int $i): void {}
function takesBool(bool $b): void {}
function takesUser(User $u): void {}
";

/// The findings of `src` after the prelude, less what the fixtures' own declarations earn:
/// the `untyped.*` surface, and a docblock written to contradict its body.
fn findings(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(&format!("{P}{src}"));
    check_with(&tree, &[], "test.php", &mut Boot)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped.") && d.id != "phpdoc.return-mismatch")
        .collect()
}

fn ids(src: &str) -> Vec<&'static str> {
    findings(src).into_iter().map(|d| d.id).collect()
}

const MK: &str = "function mk() { return new User(); }";
const MISSING: &str = "$u = mk(); $u->missing();";

/// The shapes that report, `(id, declarations, body, finding)`. On the base every one was
/// silent, except `method_exact`, whose receiver is seeded, and `nullable`, whose declared
/// arms said it.
const REPORTS: &[(&str, &str, &str, &str)] = &[
    // The callee kinds.
    ("A04", MK, MISSING, CALL_UNDEFINED_METHOD_ID),
    ("static", "class F { public static function mk() { return new User(); } }",
     "$u = F::mk(); $u->missing();", CALL_UNDEFINED_METHOD_ID),
    ("static_through_child",
     "class F { public static function mk() { return new User(); } } class G extends F {}",
     "$u = G::mk(); $u->missing();", CALL_UNDEFINED_METHOD_ID),
    ("method_exact", "class F { public function mk() { return new User(); } }",
     "$f = new F(); $u = $f->mk(); $u->missing();", CALL_UNDEFINED_METHOD_ID),
    ("final_class", "final class F { public function mk() { return new User(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", "", CALL_UNDEFINED_METHOD_ID),
    ("final_method", "class F { final public function mk() { return new User(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", "", CALL_UNDEFINED_METHOD_ID),
    ("private_this", "class F { private function mk() { return new User(); }
      public function g(): void { $u = $this->mk(); $u->missing(); } }", "",
     CALL_UNDEFINED_METHOD_ID),
    ("self_static", "class F { private static function mk() { return new User(); }
      public static function g(): void { $u = self::mk(); $u->missing(); } }", "",
     CALL_UNDEFINED_METHOD_ID),
    ("closure", "", "$f = function () { return new User(); }; $u = $f(); $u->missing();",
     CALL_UNDEFINED_METHOD_ID),
    ("arrow", "", "$f = fn() => new User(); $u = $f(); $u->missing();", CALL_UNDEFINED_METHOD_ID),
    ("first_class_callable", MK, "$f = mk(...); $u = $f(); $u->missing();",
     CALL_UNDEFINED_METHOD_ID),
    // What the call was written with.
    ("defaults_only", "function mk($a = 1, $b = null) { return new User(); }", MISSING,
     CALL_UNDEFINED_METHOD_ID),
    ("default_returned", "function mk($a = 's') { return $a; }", "$v = mk(); takesInt($v);", ID),
    ("variadic", "function mk(...$a) { return new User(); }", MISSING, CALL_UNDEFINED_METHOD_ID),
    ("variadic_is_empty", "function mk(...$a) { if ($a === []) { return 's'; } return 5; }",
     "takesInt(mk());", ID),
    ("by_reference_default", "function mk(&$a = null) { if ($a === null) { return 's'; } return 5; }",
     "takesInt(mk());", ID),
    // What it returns.
    ("chain", "function mk0() { return new User(); } function mk() { return mk0(); }", MISSING,
     CALL_UNDEFINED_METHOD_ID),
    ("chain_through_a_local",
     "function mk0() { return new User(); } function mk() { $x = mk0(); return $x; }", MISSING,
     CALL_UNDEFINED_METHOD_ID),
    ("held_elsewhere_as_well", "function mk() { $u = new User(); $all = [$u]; return $u; }",
     MISSING, CALL_UNDEFINED_METHOD_ID),
    ("value", "function mk() { $s = 'abc'; return $s; }", "$v = mk(); takesInt($v);", ID),
    ("implicit_null", "function mk() { $s = 1; }", "$v = mk(); takesInt($v);", ID),
    ("one_of", "function mk() { if (random_int(0, 1)) { return 'a'; } return 'b'; }",
     "$v = mk(); takesInt($v);", ID),
    // One path of two refuses: the possibly grade, on the strict surface alone. `nullable`
    // raises on every other run. `counter` never does: that its second call takes the first
    // branch is state the walk does not hold, and "may" is all it claims.
    ("counter", "final class F { private $n = 0; public function mk() { $this->n++;
      if ($this->n > 1) { return 5; } return 's'; } }
      function g(F $f): void { $f->mk(); $u = $f->mk(); takesInt($u); }", "",
     TYPE_MAYBE_ARGUMENT_MISMATCH_ID),
    ("nullable", "function mk(): ?int { if (random_int(0, 1)) { return null; } return 1; }",
     "takesInt(mk());", TYPE_MAYBE_ARGUMENT_MISMATCH_ID),
    // Where the result goes.
    ("Z1", MK, "takesBool(mk());", ID),
    ("Z1_native", "function mk(): User { return new User(); }", "takesBool(mk());", ID),
    ("Z1_contradicting_docblock", "/** @return bool */ function mk(): User { return new User(); }",
     "takesBool(mk());", ID),
    ("Z1_static", "class F { public static function mk() { return new User(); } }",
     "takesBool(F::mk());", ID),
    ("Z1_to_a_method",
     "class F { public function t(bool $b): void {} } function mk() { return new User(); }",
     "$f = new F(); $f->t(mk());", ID),
    ("Z1_with_an_argument", "function mk($a) { return new User(); }", "takesBool(mk(1));", ID),
    ("value_to_a_method", "class F { public function t(int $i): void {} }
      function mk($a) { $s = 'abc'; return $s; }", "$f = new F(); $f->t(mk(1));", ID),
    ("assigned_then_passed", MK, "$u = mk(); takesBool($u);", ID),
    ("value_passed", "function mk() { $s = 'abc'; return $s; }", "takesInt(mk());", ID),
    ("bound_into_a_call",
     "function mk() { $s = 'abc'; return $s; } function id($x) { return $x; }",
     "$v = id(mk()); takesInt($v);", ID),
];

/// The shapes that run clean, `(id, declarations, body)`: silent before and after.
const SILENT: &[(&str, &str, &str)] = &[
    ("K1", MK, "$u = mk(); $u->name(); takesUser($u); takesUser(mk());"),
    ("K2", "function mk(): Base { return new Sub(); }", "$u = mk(); $u->extra();"),
    ("K3", "function mk() { return new Magic(); }", "$u = mk(); $u->anything();"),
    ("K4_global", "function mk() { global $g; return $g; }", MISSING),
    ("K4_static_property", "class R { public static $i; public static function cur() { return self::$i; } }",
     "R::$i = new Magic(); $u = R::cur(); $u->missing();"),
    ("K4_lazy", "class R { public static $i; public static function cur() {
      if (self::$i === null) { self::$i = new User(); } return self::$i; } }",
     "R::$i = new Magic(); $u = R::cur(); $u->missing();"),
    ("K5", "function mk(): ?User { if (random_int(0, 1)) { return null; } return new User(); }",
     "$u = mk(); if ($u !== null) { $u->name(); }"),
    ("K5_unguarded", "function mk(): ?User { if (getenv('NOPE')) { return null; } return new User(); }",
     "$u = mk(); $u->name();"),
    ("K6", "function mk() { if (random_int(0, 1)) { return mk(); } return new User(); }",
     "$u = mk(); $u->name();"),
    ("K6_mutual", "function a() { if (random_int(0, 1)) { return b(); } return new User(); }
      function b() { return a(); }", "$u = a(); $u->name(); $u = b(); $u->name();"),
    ("static_variable", "function mk() { static $o; if ($o === null) { $o = new User(); return $o; }
      $o = new Magic(); return $o; }", "mk(); $u = mk(); $u->missing();"),
    // The dispatch guards.
    ("overridden", "class F { public function mk() { return new User(); } }
      class G extends F { public function mk() { return new Magic(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", ""),
    ("abstract", "abstract class F { abstract public function mk(); }
      class G extends F { public function mk() { return new Magic(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", ""),
    ("interface", "interface F { public function mk(); }
      class G implements F { public function mk() { return new Magic(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", ""),
    ("declared_twice", "if (random_int(0, 0)) { function mk() { return new User(); } }
      else { function mk() { return new Magic(); } }", MISSING),
    ("final_over_an_overridable", "class F { final public function mk() { return $this->h(); }
      public function h() { return new User(); } }
      class G extends F { public function h() { return new Magic(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); }", ""),
    ("late_static_helper", "class F { public static function mk() { return static::h(); }
      public static function h() { return new User(); } }
      class G extends F { public static function h() { return new Magic(); } }",
     "$u = G::mk(); $u->missing();"),
    ("new_static", "class F { public static function mk() { return new static(); } }
      class G extends F { public function q(): int { return 1; } }", "$u = G::mk(); $u->q();"),
    ("late_static_constant", "class F { const X = 'a'; final public function mk() { return static::X; } }
      class G extends F { const X = 5; }
      function g(F $f): void { $u = $f->mk(); takesInt($u); }", ""),
    // State the walk does not hold.
    ("func_get_args", "function mk() { $a = func_get_args(); return $a[0]; }",
     "$u = mk(5); takesInt($u);"),
    ("property_default", "final class F { public $n = 's'; public function mk() { return $this->n; } }
      function g(F $f): void { $u = $f->mk(); takesInt($u); }", ""),
    ("default_decides_the_branch", "function mk($a = null) { if ($a === null) { return 5; } return 's'; }",
     "takesInt(mk()); $v = mk(); takesInt($v);"),
    ("default_replaced", "function mk($a = 's') { return $a; }
      function g($z): void { takesInt(mk($z)); }", "g(5);"),
    ("default_null_under_a_hint", "function mk(?int $a = null, float $b = 1) {
      if ($a === null && is_float($b)) { return 5; } return 's'; }",
     "$v = mk(); takesInt($v);"),
    ("default_documented_otherwise", "/** @param string $a */ function mk($a = 5) { return $a; }",
     "takesInt(mk()); $v = mk(); takesInt($v);"),
    ("generator", "function mk() { $x = 's'; yield $x; return 5; }",
     "$u = mk(); foreach ($u as $z) {} takesInt($u->getReturn());"),
    ("array", "function mk(): array { return ['a' => 1]; }", "$u = mk(); takesInt($u['a']);"),
    ("finally", "function mk() { try { return 's'; } finally { return 5; } }",
     "$u = mk(); takesInt($u);"),
    // An argument the caller holds no value of: what its parameter declares names arms the
    // argument cannot have, so the call is left as it was.
    ("argument_excludes_null", "function mk(?string $a, $b = 0) { if ($a === null) { return null; } return 5; }
      function g(string $x): void { $y = mk($x); takesInt($y); }", "g('q');"),
    ("argument_of_a_type", "function mk($a) { if ($a === null) { return 's'; } return 5; }
      function g(int $x): void { $u = mk($x); takesInt($u); }", "g(1);"),
    ("argument_narrowed", "function mk($a) { if ($a === null) { return 's'; } return 5; }
      function g(?int $x): void { if ($x === null) { return; } takesInt(mk($x)); }", "g(1);"),
    ("argument_tested_by_type", "function mk($a) { if (is_int($a)) { return 5; } return 's'; }
      function g(int $x): void { takesInt(mk($x)); }", "g(1);"),
    ("argument_of_no_parameter", "function mk() { if (func_num_args() > 0) { return 5; } return 's'; }
      function g($x): void { takesInt(mk($x)); }", "g(1);"),
    // A default the walk cannot read decides a test as surely as one it can.
    ("default_new", "function mk($z = 1, $a = new Cell()) { if ($a instanceof Cell) { return 5; } return 's'; }",
     "$x = mk(); takesInt($x);"),
    ("default_constant", "const Q = 1; function mk($a = Q) { if ($a === 1) { return 5; } return 's'; }",
     "takesInt(mk());"),
    ("default_class_constant", "class R { const Q = null; }
      function mk(?int $a = R::Q) { if ($a === null) { return 5; } return 's'; }", "takesInt(mk());"),
    ("default_enum_case", "enum S { case A; case B; }
      function mk(S $a = S::A) { if ($a === S::A) { return 5; } return 's'; }", "takesInt(mk());"),
    ("default_array_of_a_constant", "const Q = 1;
      function mk($a = [Q]) { if ($a[0] === 1) { return 5; } return 's'; }", "takesInt(mk());"),
    ("counted_arguments", "function mk() { if (func_num_args() === 0) { return 5; } return 's'; }",
     "takesInt(mk());"),
    // An object the caller holds under another name.
    ("by_reference", "function mk(&$o) { $c = new Cell(); $o = $c; return $c; }
      function g($w): void { $u = mk($w); $w->v = 5; takesInt($u->v); }", ""),
    ("by_reference_variadic", "function mk(&...$o) { $c = new Cell(); $o[0] = $c; return $c; }
      function g($w): void { $u = mk($w); $w->v = 5; takesInt($u->v); }", ""),
    ("a_parameter", "function mk($o) { $o->v = 't'; return $o; }
      function g($w): void { $u = mk($w); $w->v = 5; takesInt($u->v); }", ""),
    ("a_typed_parameter", "function mk(Cell $o) { $o->v = 't'; return $o; }
      function g($w): void { $u = mk($w); $u->v = 't'; $w->v = 5; takesInt($u->v); }", ""),
    ("this", "class F { public $v; final public function me() { $this->v = 't'; return $this; } }
      function g(F $f): void { $u = $f->me(); $u->v = 't'; $f->v = 5; takesInt($u->v); }", ""),
    ("stored_and_written", "class R { public static $i; public static function mk() {
      $c = new Cell(); $c->v = 't'; self::$i = $c; return $c; } }
      function g(): void { $u = R::mk(); R::$i->v = 5; takesInt($u->v); }", ""),
];

/// The body runs in a function: at top level every call may rebind the frame (issue #762).
fn row(decls: &str, body: &str) -> String {
    format!("{decls}\nfunction body(): void {{ {body} }}\n")
}

#[test]
fn the_reporting_rows_report() {
    for (id, decls, body, want) in REPORTS {
        assert_eq!(ids(&row(decls, body)), [*want], "row {id}");
    }
}

#[test]
fn the_keep_rows_stay_silent() {
    for (id, decls, body) in SILENT {
        assert_eq!(ids(&row(decls, body)), [] as [&str; 0], "row {id}");
    }
}

/// PHP raises an `ArgumentCountError` and never enters the body, so what the body returns
/// says nothing: the arity finding stands alone.
#[test]
fn a_call_the_callee_refuses_has_no_result() {
    let src = row("function mk($a) { return new User(); }", MISSING);
    assert_eq!(ids(&src), ["call.too-few-arguments"]);
}

/// Which calls PHP enters the body of, and which this walk answers: `(parameters, arguments,
/// PHP, answered)`. A parameter with a default before one without is required, so the count
/// is the position of the last parameter without one. `$u->missing()` is reported where the
/// body's object is known: by this walk with no argument, by the binding descent with a
/// literal one.
const ENTERED: &[(&str, &str, &str, bool)] = &[
    ("", "", "enters", true),
    ("$a = null, $b = null", "", "enters", true),
    ("$a", "", "ArgumentCountError", false),
    ("$a = null, $c", "", "ArgumentCountError", false),
    ("?User $a = null, $b = null, $c", "", "ArgumentCountError", false),
    ("?User $a = null, $b = null, $c", "$z", "ArgumentCountError", false),
    ("?User $a = null, $b = null, $c", "$z, $z", "ArgumentCountError", false),
    ("?User $a = null, $b = null, $c", "$z, $z, $z", "enters", false),
    ("$a, $b = 1", "$z", "enters", false),
    ("$a, $b", "$z", "ArgumentCountError", false),
    ("...$r", "", "enters", true),
    ("$a, ...$r", "", "ArgumentCountError", false),
    ("$a = 1, ...$r", "", "enters", true),
    ("...$r", "$z", "enters", false),
    ("&$a", "", "ArgumentCountError", false),
    ("&$a = 1", "", "enters", true),
    ("&$a", "$z", "enters", false),
    ("&...$r", "", "enters", true),
    ("&...$r", "$z", "enters", false),
    ("?int $a = null", "", "enters", true),
    ("int $a = null", "", "enters", true),
    ("$a = PHP_INT_MAX", "", "enters", false),
    ("$a = null, $b = null", "b: 1", "enters", false),
    ("$a, $b = null", "b: 1", "ArgumentCountError", false),
    ("$a = null, $b", "b: 1", "ArgumentCountError", false),
    ("$a = null", "...[]", "enters", true),
    ("$a = null", "...$z", "enters", false),
    ("$a", "...[]", "ArgumentCountError", false),
    ("$a", "...[$z]", "enters", false),
    ("$a = null, $c", "...[$z]", "ArgumentCountError", false),
];

#[test]
fn a_walk_is_made_only_where_php_enters_the_body() {
    for (params, args, php, answered) in ENTERED {
        assert!(!answered || *php == "enters", "({params}) with ({args})");
        for (mk, call) in [
            (format!("function mk({params}) {{ return new User(); }}"), format!("mk({args})")),
            (
                format!("class F {{ public static function mk({params}) {{ return new User(); }} }}"),
                format!("F::mk({args})"),
            ),
        ] {
            let src = format!("{mk}\nfunction g($z): void {{ $u = {call}; $u->missing(); }}\n");
            let got = ids(&src).contains(&CALL_UNDEFINED_METHOD_ID);
            assert_eq!(got, *answered, "({params}) with ({args}): {call}");
        }
    }
}

/// The callee's own finding is its own scope pass's, said once and in its words, however
/// many calls walk it.
#[test]
fn the_walk_says_nothing_of_its_own() {
    let decls = "function mk() { takesInt('x'); return new User(); }";
    let alone = findings(decls);
    assert_eq!(alone.len(), 1, "{alone:?}");
    assert!(alone[0].message.starts_with("argument \"x\" to takesInt()"), "{alone:?}");
    let called = findings(&row(decls, "$u = mk(); $u->name(); $w = mk(); takesUser(mk());"));
    assert_eq!(called, alone);
}

/// A discarded walk's descents must not stand for the caller's: `f($y)` under `outer(1)` is
/// made by `mk()` as well, first and unheard, and the caller's own still reports.
#[test]
fn a_discarded_descent_does_not_answer_for_one_that_reports() {
    let src = |mk: &str| {
        // The caller stands first, so that the walk of `mk()` it keeps is made inside its own.
        row(&format!("function first(): void {{ outer(1); }}
            function f($x) {{ takesBool($x); return 1; }}
            function mk() {{ $z = {mk}; return $z; }}
            function outer($y) {{ $a = mk(); $b = f($y); return $a; }}"), "")
    };
    let bound = |src: &str| {
        findings(src).iter().filter(|d| d.message.contains("bound at outer(1) call")).count()
    };
    assert_eq!((bound(&src("1")), bound(&src("f(1)"))), (1, 1));
}

/// The answer a call gets does not depend on what the file asked before it: a cycle cut
/// from one side is not what the other side is answered.
#[test]
fn the_order_of_the_calls_does_not_choose_the_answer() {
    let decls = "function a() { $y = b(); $s = 'a'; return $s; }
        function b() { $v = a(); return $v; }
        function leaf() { $s = 'z'; return $s; }
        function l1() { return leaf(); } function l2() { $x = l1(); return $x; }";
    let dump = |f: &str| format!("$x = {f}(); \\PHPStan\\dumpType($x);");
    // The asking function stands first, before the callees' own scope passes ask anything.
    let answer = |body: &str| -> Vec<String> {
        findings(&format!("function first(): void {{ {body} }}\n{decls}"))
            .into_iter()
            .filter(|d| d.id == DEBUG_TYPE_ID)
            .map(|d| d.message)
            .collect()
    };
    for pair in [["a", "b"], ["leaf", "l2"], ["l1", "l2"]] {
        let (first, second) = (dump(pair[0]), dump(pair[1]));
        let forward = answer(&format!("{first} {second}"));
        let mut backward = answer(&format!("{second} {first}"));
        backward.reverse();
        assert_eq!(forward, backward, "{pair:?}");
    }
    assert_eq!(answer(&dump("b")), ["dumped type: 'a'"]);
    assert_eq!(answer(&dump("l2")), ["dumped type: 'z'"]);
}

/// Recursion that only a fold's argument carries begins no tree of its own, so it is cut
/// like any other. Before the walks kept what is open, the one-argument form overflowed
/// the stack.
#[test]
fn recursion_through_a_folds_argument_ends() {
    for decls in [
        "function mk() { if (random_int(0, 1)) { return 'z'; } return strtoupper(mk()); }",
        "function mk($x = 'q') { if (random_int(0, 1)) { return 'z'; } return strtoupper(mk($x)); }",
        "function one($x) { if (random_int(0, 1)) { return 'z'; } return strtoupper(one($x . 'a')); }
         function mk() { return one('a'); }",
    ] {
        assert_eq!(ids(&row(decls, "$v = mk(); strlen($v);")), [] as [&str; 0], "{decls}");
    }
}

/// A chain longer than the depth bound ends in the declared floor, not in a guess.
#[test]
fn a_chain_past_the_depth_bound_answers_nothing() {
    let chain = |n: usize| {
        let mut src = "function f0() { return new User(); }\n".to_owned();
        for i in 1..=n {
            src += &format!("function f{i}() {{ return f{}(); }}\n", i - 1);
        }
        row(&src, &format!("$u = f{n}(); $u->missing();"))
    };
    assert_eq!(ids(&chain(7)), [CALL_UNDEFINED_METHOD_ID]);
    assert_eq!(ids(&chain(8)), [] as [&str; 0]);
}

/// Value position reads what the assignment binds.
#[test]
fn a_dump_reads_a_call_without_arguments() {
    let src = row("function mk() { $s = 'abc'; return $s; }", "\\PHPStan\\dumpType(mk());");
    let dumps: Vec<String> = findings(&src).into_iter().map(|d| d.message).collect();
    assert_eq!(dumps, ["dumped type: 'abc'"]);
}
