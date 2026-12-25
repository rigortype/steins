//! Which method PHP runs for a call, and that nothing else's body answers for it: the
//! table of `method_php_runs` in `dispatch.rs`, run on PHP 8.6.1.
//!
//! Every cell is a program with `m()` declared in one place and one call of it. PHP's
//! answer is a letter (`m()` ran) or `-` (`__call` or `__callStatic` answered, or an
//! `Error` did); it was the same with no magic method, with either, with both, and with
//! them declared on the parent, except for which of those `-` was.

use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Diagnostic, Folder, ID, check_with,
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
    fn boot_surface_function(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

fn findings(src: &str) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(src), &[], "test.php", &mut Boot)
}

/// `(call, where it is written, cells)`, `C extends P` and `D extends C` throughout. The
/// twelve cells are `public`, `protected` and `private`, each over `m()` an instance method
/// of `C`, one inherited from `P`, a static method of `C`, one inherited from `P`. `M`: PHP
/// runs `m()` and its body answers. `m`: PHP runs it, and the walk declines (a private one
/// in a scope it cannot name, or one an override may run instead of). `-`: PHP does not run
/// it, and the walk must not read it. The last two are a protected `m()` in a closure or a
/// trait method, whose class the walk does not know: `u` PHP runs, `e` it does not, and the
/// walk reads both alike, by lane:
///
/// | Lane | `u` and `e` |
/// | --- | --- |
/// | older than the walk of a call that passes nothing: `m(1)`, `$o->m()`, the declared return | read |
/// | that walk: `C::m()` with no declared return | not read |
///
/// So an `e` beside a magic method is read wrong by the first lane, as [`UNPROVEN`] shows.
const RUNS: &[(&str, &str, &str)] = &[
    ("$o", "outside", "MMMM ---- ----"),
    ("$o", "C", "MMMM MMMM M-M-"),
    ("$o", "static of C", "MMMM MMMM M-M-"),
    ("$o", "D", "MMMM MMMM ----"),
    ("$o", "P", "MMMM MMMM -M-M"),
    ("$o", "U", "MMMM ---- ----"),
    ("$o", "closure in C", "MMMM uuuu m-m-"),
    ("$o", "trait of C", "MMMM uuuu m-m-"),
    ("$o", "closure in U", "MMMM eeee ----"),
    ("$o", "trait of U", "MMMM eeee ----"),
    ("$o", "bound to U", "MMMM eeee ----"),
    ("C", "outside", "--MM ---- ----"),
    ("C", "C", "MMMM MMMM M-M-"),
    ("C", "static of C", "--MM --MM --M-"),
    ("C", "D", "MMMM MMMM ----"),
    ("C", "P", "--MM --MM ---M"),
    ("C", "U", "--MM ---- ----"),
    ("C", "closure in C", "mmMM mmuu m-m-"),
    ("C", "trait of C", "mmMM mmuu m-m-"),
    ("C", "closure in U", "--MM --ee ----"),
    ("C", "trait of U", "--MM --ee ----"),
    ("C", "bound to U", "--MM --ee ----"),
    ("self", "C", "mmmm mmmm M-M-"),
    ("self", "static of C", "--mm --mm --M-"),
    ("self", "D", "mmmm mmmm ----"),
    ("self", "P", "-m-m -m-m -M-M"),
    ("self", "closure in C", "mmmm mmmm m-m-"),
    ("self", "trait of C", "mmmm mmmm m-m-"),
    ("parent", "C", "-M-M -M-M ----"),
    ("parent", "D", "MMMM MMMM ----"),
    ("$this", "C", "mmmm mmmm M-M-"),
    ("$this", "D", "mmmm mmmm ----"),
    ("$this", "P", "-m-m -m-m -M-M"),
    ("$this", "closure in C", "mmmm mmmm m-m-"),
    ("$this", "trait of C", "mmmm mmmm m-m-"),
    ("static", "C", "mmmm mmmm m-m-"),
    ("static", "static of C", "--mm --mm --m-"),
    ("static", "D", "mmmm mmmm ----"),
    ("static", "P", "-m-m -m-m -m-m"),
    ("static", "closure in C", "mmmm mmmm m-m-"),
    ("static", "trait of C", "mmmm mmmm m-m-"),
];

/// The program of one cell on one line, so that a dump's line names it.
fn cell(call: &str, site: &str, at: usize, magic: &str, ret: &str, passed: &str) -> String {
    let visibility = ["public", "protected", "private"][at / 4];
    let (is_static, inherited) = (at % 4 >= 2, at % 2 == 1);
    let method = format!(
        "{visibility} {} function m($q = 0){ret} {{ $s = 'M'; return $s; }}",
        if is_static { "static" } else { "" }
    );
    let holds = |own: bool| if own { method.as_str() } else { "" };
    let (holder, names) = magic.split_once(' ').unwrap_or((magic, ""));
    let mut magics = String::new();
    if names != "callStatic" {
        magics += "public function __call($a, $b) { return 'c'; } ";
    }
    if names != "call" {
        magics += "public static function __callStatic($a, $b) { return 's'; }";
    }
    let magic = |on: &str| if holder == on { magics.as_str() } else { "" };
    let call = match call {
        "$o" => format!("$o = new C(); $x = $o->m({passed});"),
        "$this" => format!("$x = $this->m({passed});"),
        name => format!("$x = {name}::m({passed});"),
    };
    let run = match site {
        "closure in C" | "closure in U" => format!("function run() {{ $f = function () {{ {call} \\PHPStan\\dumpType($x); }}; }}"),
        "static of C" => format!("static function run() {{ {call} \\PHPStan\\dumpType($x); }}"),
        _ => format!("function run() {{ {call} \\PHPStan\\dumpType($x); }}"),
    };
    let run = if site == "bound to U" {
        format!("function run() {{ \\Closure::bind(function () {{ {call} \\PHPStan\\dumpType($x); }}, null, U::class)(); }}")
    } else {
        run
    };
    let on = |here: &[&str]| if here.contains(&site) { run.as_str() } else { "" };
    format!(
        "namespace N{at} {{ trait T {{ {} }}
         class P {{ {} {} {} }}
         class C extends P {{ {} {} {} {} }}
         class D extends C {{ {} }} class U {{ {} {} }} {} }}",
        on(&["trait of C", "trait of U"]),
        holds(inherited), magic("P"), on(&["P"]),
        if site == "trait of C" { "use T;" } else { "" },
        holds(!inherited), magic("C"), on(&["C", "static of C", "closure in C"]),
        on(&["D"]), if site == "trait of U" { "use T;" } else { "" }, on(&["U", "closure in U"]),
        on(&["outside", "bound to U"]),
    )
    .replace('\n', " ")
}

#[test]
fn a_body_answers_only_where_php_runs_it() {
    for (call, site, cells) in RUNS {
        let cells: Vec<char> = cells.chars().filter(|c| *c != ' ').collect();
        assert_eq!(cells.len(), 12, "{call} {site}");
        // The declared return is read by a resolver of its own.
        for (magic, ret, passed) in [
            ("", "", ""), ("C", "", ""), ("P", "", ""), ("C", ": string", ""),
            ("", ": string", ""), ("C call", "", ""), ("P callStatic", "", ""),
            ("", "", "1"), ("C", "", "1"), ("P", "", "1"), ("C", ": string", "1"),
        ] {
            let older_lane = *call == "$o" || !passed.is_empty() || !ret.is_empty();
            let program: Vec<String> =
                (0..12).map(|at| cell(call, site, at, magic, ret, passed)).collect();
            let found = findings(&format!("<?php\n{}", program.join("\n")));
            for (at, want) in cells.iter().enumerate() {
                let dump = found
                    .iter()
                    .find(|d| d.id == DEBUG_TYPE_ID && d.line == at as u32 + 2)
                    .unwrap_or_else(|| panic!("no dump: {call} {site} {at}"));
                let read = dump.message.contains("'M'") || dump.message.ends_with(": string");
                match want {
                    'u' | 'e' => assert_eq!(
                        read, older_lane, "{call} {site} {at} {magic} ({passed}): {}", dump.message,
                    ),
                    'M' => assert!(read, "{call} {site} {at} {magic}: {}", dump.message),
                    '-' => assert!(!read, "{call} {site} {at} {magic}: {}", dump.message),
                    // The walk may read an override's bound, which is still `m()`'s.
                    _ => assert!(!dump.message.contains("'M'"), "{call} {site} {at} {magic}"),
                }
            }
        }
    }
}

const P: &str = "<?php
declare(strict_types=1);
final class User { public function name(): string { return 'u'; } }
class Any { public function missing() {} }
function takesAny(Any $a): void {}
function takesInt(int $i): void {}
";

/// `(id, source, findings)`: rows the matrix above does not hold. Each was run on PHP: the
/// ones that report nothing run clean, and the others raise what the finding names.
const ROWS: &[(&str, &str, &[&str])] = &[
    // A magic method answers for a method the call cannot see, whatever it passes.
    ("static_magic", "class F { protected static function mk() { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } }
      function g(): void { $u = F::mk(); $u->missing(); takesAny(F::mk()); }", &[]),
    ("static_magic_with_an_argument", "class F { protected static function mk($q) { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } }
      function g(): void { $u = F::mk(1); $u->missing(); takesAny(F::mk(1)); }", &[]),
    ("static_magic_of_a_value", "class F { protected static function mk() { $r = 's'; return $r; }
      static function __callStatic($a, $b) { return 5; } }
      function g(): void { $u = F::mk(); takesInt($u); takesInt(F::mk()); }", &[]),
    ("inherited_static_magic", "class F { protected static function mk() { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } } class G extends F {}
      function g(): void { $u = G::mk(); $u->missing(); takesAny(G::mk()); }", &[]),
    ("final_class_magic", "final class F { protected function mk() { return new User(); }
      function __call($a, $b) { return new Any(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); takesAny($f->mk()); }", &[]),
    ("final_method_magic", "class F { final protected function mk() { return new User(); }
      function __call($a, $b) { return new Any(); } }
      function g(F $f): void { $u = $f->mk(); $u->missing(); takesAny($f->mk()); }", &[]),
    // The same methods where the call does see them.
    ("seen_from_the_class", "class F { protected static function mk() { return new User(); }
      static function __callStatic($a, $b) { return new Any(); }
      static function g(): void { $u = F::mk(); $u->missing(); } }", &[CALL_UNDEFINED_METHOD_ID]),
    ("seen_from_a_subclass", "class F { protected static function mk() { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } }
      class G extends F { static function g(): void { $u = F::mk(); $u->missing(); } }",
     &[CALL_UNDEFINED_METHOD_ID]),
    ("public_beside_magic", "class F { public static function mk() { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } }
      function g(): void { $u = F::mk(); $u->missing(); }", &[CALL_UNDEFINED_METHOD_ID]),
    // An override is judged against the class it overrides: a sibling sees it.
    ("seen_from_a_sibling", "class R { protected function mk() { return new Any(); } }
      class F extends R { protected function mk() { return new User(); } }
      class G extends R { function g(): void { $f = new F(); $u = $f->mk(); $u->missing(); } }",
     &[CALL_UNDEFINED_METHOD_ID]),
    ("a_sibling_of_no_common_declaration", "class R {}
      class F extends R { protected function mk() { return new User(); }
        function __call($a, $b) { return new Any(); } }
      class G extends R { function g(): void { $f = new F(); $u = $f->mk(); $u->missing(); } }", &[]),
    ("a_private_one_above_is_another_method", "class R { private function mk() { return new Any(); } }
      class F extends R { protected function mk() { return new User(); }
        function __call($a, $b) { return new Any(); } }
      class G extends R { function g(): void { $f = new F(); $u = $f->mk(); $u->missing(); } }", &[]),
    // A private method of the calling class runs whatever a subclass declares.
    ("the_scope_s_own_private", "class R { private function mk() { return new Any(); }
      function g(): void { $f = new F(); $u = $f->mk(); $u->missing(); takesAny($f->mk()); } }
      class F extends R { public function mk() { return new User(); } }", &[]),
    ("the_scope_s_own_private_answers", "class R { private function mk() { return new User(); }
      function g(): void { $f = new F(); $u = $f->mk(); $u->missing(); } }
      class F extends R { public function mk() { return new Any(); } }", &[CALL_UNDEFINED_METHOD_ID]),
    // `C::m()` has no such rule.
    ("a_static_call_has_no_such_rule", "class R { private static function mk() { return new Any(); }
      static function g(): void { $u = F::mk(); $u->missing(); } }
      class F extends R { public static function mk() { return new User(); } }",
     &[CALL_UNDEFINED_METHOD_ID]),
    // A closure, an arrow function and a trait method run in a class the walk cannot name.
    ("argument_in_a_closure", "class F { protected static function mk(int $a) {}
      static function g(): void { $f = function () { F::mk('x'); }; $f(); } }", &[ID]),
    ("constructor_in_a_closure", "class F { protected function __construct(int $a) {}
      static function g(): void { $f = function () { new F('x'); }; $f(); } }", &[ID]),
    ("constructor_beside_magic", "class F { protected function __construct(int $a) {}
      function __call($a, $b) { return 1; } static function __callStatic($a, $b) { return 1; }
      static function g(): void { $f = function () { new F('x'); }; $f(); } }", &[ID]),
    ("constructor_from_outside", "class F { protected function __construct(int $a) {} }
      function g(): void { new F('x'); }", &["call.inaccessible-method"]),
    ("arrow", "class F { protected static function mk($a) { $r = 's'; return $r; }
      static function g(): void { $f = fn() => takesInt(F::mk(1)); $f(); } }", &[ID]),
    ("trait_method", "trait T { static function g(): void { $u = F::mk(1); $u->missing(); } }
      class F { use T; protected static function mk($a) { return new User(); } }",
     &[CALL_UNDEFINED_METHOD_ID]),
    ("declared_return", "class F { protected static function mk($a): User { return $a; }
      static function g(): void { $f = function ($z) { $u = F::mk($z); $u->missing(); }; $f(new User()); } }",
     &["call.undefined-method"]),
    ("bound_to_the_class", "class F { protected static function mk($a) { return new User(); } }
      function g(): void { $f = Closure::bind(function () { $u = F::mk(1); $u->missing(); }, null, F::class);
        $f(); }", &[CALL_UNDEFINED_METHOD_ID]),
    ("a_value_seen_from_the_class", "class F { protected static function mk() { $r = 's'; return $r; }
      static function g(): void { takesInt(F::mk()); } }", &[ID]),
];

/// As [`ROWS`], for a protected method called from a class the walk cannot name while a
/// magic method answers. Every program runs clean on PHP, so what is reported is wrong. The
/// lanes older than issue #1174 report it, as they did; no lane it added does.
const UNPROVEN: &[(&str, &str, &[&str])] = &[
    ("the_receiver_of_a_call", "class F { protected static function mk($a) { return new User(); }
      function __call($a, $b) { return new Any(); } } class G {}
      function g(): void { Closure::bind(function () { $u = F::mk(1); $u->missing(); }, new F(), G::class)(); }",
     &[CALL_UNDEFINED_METHOD_ID]),
    ("a_value_as_an_argument", "class F { protected static function mk($a) { $r = 's'; return $r; }
      static function __callStatic($a, $b) { return 5; } }
      class G { static function g(): void { $f = fn() => takesInt(F::mk(1)); $f(); } }", &[ID]),
    ("an_object_as_an_argument", "class F { protected static function mk($a) { return new User(); }
      function __call($a, $b) { return new Any(); } } class G {}
      function g(): void { Closure::bind(function () { takesAny(F::mk(1)); }, new F(), G::class)(); }", &[]),
    ("a_subclass_has_the_magic", "class F { final protected function mk($a) { return new User(); } }
      class H extends F { function __call($a, $b) { return new Any(); } }
      class G { function g(): void { $f = function (F $c) { takesAny($c->mk(1)); }; $f(new H()); } }", &[]),
    ("nothing_passed", "class F { protected static function mk() { $r = 's'; return $r; }
      function __call($a, $b) { return 5; } } class G {}
      function g(): void { Closure::bind(function () { takesInt(F::mk()); }, new F(), G::class)(); }", &[]),
    ("nothing_passed_to_a_subclass", "class F { final protected function mk() { $r = 's'; return $r; } }
      class H extends F { function __call($a, $b) { return 5; } }
      class G { function g(): void { $f = function (F $c) { takesInt($c->mk()); }; $f(new H()); } }", &[]),
    // The method is read where nothing is judged, and its object is judged elsewhere.
    ("an_object_handed_on", "class F { protected static function mk($a) { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } } function same($x) { return $x; }
      class G { function g(): void { $f = function () { $u = F::mk(1); takesAny(same($u)); }; $f(); } }", &[]),
    ("an_object_from_a_body_inside", "class F { protected static function mk($a) { return new User(); }
      static function __callStatic($a, $b) { return new Any(); } }
      function make($x) { $f = function () { return F::mk(1); }; return $f(); }
      function g(): void { takesAny(make(1)); }", &[]),
    ("a_value_from_a_body_inside", "class F { protected static function mk($a) { $r = 's'; return $r; }
      static function __callStatic($a, $b) { return 5; } }
      function make() { $f = function () { $r = F::mk(1); return $r; }; $s = $f(); return $s; }
      function g(): void { takesInt(make()); }", &[]),
    ("a_value_from_a_trait_method", "class F { protected static function mk($a) { $r = 's'; return $r; }
      static function __callStatic($a, $b) { return 5; } }
      trait T { static function make() { $r = F::mk(1); return $r; } } class G { use T; }
      function g(): void { takesInt(G::make()); }", &[]),
];

#[test]
fn the_rows_beside_the_matrix_answer_as_php_does() {
    for (id, src, want) in ROWS.iter().chain(UNPROVEN) {
        let got: Vec<&str> = findings(&format!("{P}{src}"))
            .iter()
            .map(|d| d.id)
            .filter(|id| !id.starts_with("untyped."))
            .collect();
        assert_eq!(got, *want, "row {id}");
    }
}
