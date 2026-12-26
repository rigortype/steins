//! What calling a callable value reports (ADR-0033's method-callable amendment, issues #1178
//! and #633). Every row was run on PHP 8.6.1 with no ini file: PHP throws at the marked call of
//! a reporting row, and runs a silent row to its end.

use steins_infer::{Diagnostic, Folder, check_with};
use steins_syntax::{ArgValue, SourceTree};

/// A ready boot surface with no resident homonyms, so the absence families speak.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, fqn: &str) -> Option<bool> {
        Some(fqn.trim_start_matches('\\').eq_ignore_ascii_case("closure"))
    }
    fn boot_surface_function(&mut self, fqn: &str) -> Option<bool> {
        Some(["rand", "method_exists", "is_callable"].contains(&fqn.trim_start_matches('\\')))
    }
}

const PRELUDE: &str = "<?php
final class User { public function name(): string { return 'u'; } }
class Repo {
    public $v = null;
    public function find(): User { return new User(); }
    public function inf() { return new User(); }
    public function get() { return $this->v; }
    public function str(): string { return 's'; }
    public function two(int $a, int $b): int { return $a; }
    public function ref(&$x): void { $x = 's'; }
    public function gen() { yield 1; }
    public function maybe(): ?User { return null; }
    private function hid() { return new User(); }
    public static function sf(): User { return new User(); }
    public function in() { $f = [$this, 'hid']; return $f()->missing(); }
    public function made() { $f = $this->hid(...); return $f()->missing(); }
}
class Sub extends Repo { public function find(): User { return new User(); } }
class Magic {
    private function hid() { return 1; }
    public function __call($n, $a) { return 1; }
    public static function __callStatic($n, $a) { return 's'; }
}
function user(): User { return new User(); }
function takesInt(int $i): int { return $i; }
function takesStr(string $s): string { return $s; }
function takesUser(User $u): User { return $u; }
function undecided() { return $GLOBALS['q']; }
function replace(&$f) { $f = fn() => 1; }
";

/// The findings of `function t() { <body> }`.
fn findings(body: &str) -> Vec<Diagnostic> {
    let src = format!("{PRELUDE}function t() {{ {body} }}\n");
    let tree = SourceTree::parse(&src);
    assert!(tree.parse_errors().is_empty(), "{src}: {:?}", tree.parse_errors());
    let last = u32::try_from(PRELUDE.lines().count()).unwrap();
    check_with(&tree, tree.functions(), "t.php", &mut Boot)
        .into_iter()
        .filter(|d| d.line > last && !d.id.starts_with("untyped.") && !d.id.starts_with("closure."))
        .collect()
}

fn ids(body: &str) -> Vec<&'static str> {
    findings(body).into_iter().map(|d| d.id).collect()
}

const MISSING: &str = "call.undefined-method";
const MISMATCH: &str = "type.argument-mismatch";

/// Where a callable value comes from, its creation, and its call.
const MADE: &[(&str, &str)] = &[
    ("$f = $r->find(...);", "$f()"),
    ("$f = $r->inf(...);", "$f()"),
    ("$f = [$r, 'find'];", "$f()"),
    ("$f = [1 => 'find', 0 => $r];", "$f()"),
    ("$f = Repo::sf(...);", "$f()"),
    ("$f = [Repo::class, 'sf'];", "$f()"),
    ("$f = ['Repo', 'sf'];", "$f()"),
    ("$f = ['\\\\Repo', 'sf'];", "$f()"),
    ("$f = 'Repo::sf';", "$f()"),
    ("$f = [$r, 'sf'];", "$f()"),
    ("", "(function () { return new User(); })()"),
    ("", "(fn (): User => new User())()"),
    ("", "user(...)()"),
    ("", "$r->find(...)()"),
    ("", "Repo::sf(...)()"),
    ("", "[$r, 'find']()"),
    ("", "[Repo::class, 'sf']()"),
    ("", "'Repo::sf'()"),
];

/// Where the call stands: a receiver, an assignment, an argument.
#[test]
fn a_call_of_a_callable_value_answers_as_its_target_does() {
    for (made, call) in MADE {
        let made = format!("$r = new Repo(); {made}");
        assert_eq!(ids(&format!("{made} {call}->missing();")), [MISSING], "{made} {call}");
        assert_eq!(ids(&format!("{made} $x = {call}; $x->missing();")), [MISSING], "{made} {call}");
        assert_eq!(ids(&format!("{made} takesInt({call});")), [MISMATCH], "{made} {call}");
        assert!(ids(&format!("{made} takesUser({call})->name();")).is_empty(), "{made} {call}");
        assert!(ids(&format!("{made} {call}->name();")).is_empty(), "{made} {call}");
    }
}

/// A `return` is judged as the written call's is, a value the callee's body proves.
#[test]
fn a_returned_call_of_a_callable_value_is_judged() {
    for made in ["$f = $r->str(...);", "$f = [$r, 'str'];", "$f = fn () => 's';"] {
        let src = format!("{PRELUDE}function t(): int {{ $r = new Repo(); {made} return $f(); }}\n");
        let tree = SourceTree::parse(&src);
        let found = check_with(&tree, tree.functions(), "t.php", &mut Boot);
        assert!(found.iter().any(|d| d.id == "type.return-mismatch"), "{made}: {found:?}");
    }
}

/// A declared receiver, whose arms are what is known of it.
#[test]
fn a_declared_receiver_is_held_by_its_type() {
    for made in ["$r->find(...)", "[$r, 'find']"] {
        let src = format!(
            "{PRELUDE}final class Last extends Repo {{}}\nfunction t(Last $r) {{ $f = {made}; $f()->missing(); }}\n"
        );
        let tree = SourceTree::parse(&src);
        let found = check_with(&tree, tree.functions(), "t.php", &mut Boot);
        assert!(found.iter().any(|d| d.message.contains("User::missing()")), "{made}: {found:?}");
    }
}

/// Rows PHP runs to the end, or whose call it never reaches.
const SILENT: &[&str] = &[
    // The object is read where the callable is made, its state where it is called.
    "$r = new Repo(); $r->v = 1; $f = $r->get(...); $r = new Repo(); $r->v = 's'; takesInt($f());",
    "$r = new Repo(); $r->v = 1; $f = [$r, 'get']; $r = null; takesInt($f());",
    "$r = new Repo(); $r->v = 's'; $f = $r->get(...); $r->v = 1; takesInt($f());",
    "$r = new Repo(); $r->v = 's'; $f = [$r, 'get']; $o = $r; $o->v = 1; takesInt($f());",
    "$r = new Repo(); $r->v = 1; $f = $r->get(...); $x = $f($r = new Repo()); takesInt($x);",
    // An array is a value the body may write, a callable one it may replace.
    "$r = new Repo(); $f = [$r, 'str']; $f[1] = 'find'; takesUser($f());",
    "$r = new Repo(); $f = [$r, 'str']; replace($f); takesInt($f());",
    "$r = new Repo(); $f = $r->str(...); replace($f); takesInt($f());",
    "$r = new Repo(); $f = [$r, 'str']; $g = &$f; $g = [$r, 'find']; takesUser($f());",
    "$r = new Repo(); $f = $r->str(...); if (undecided()) { $f = $r->find(...); } echo $f();",
    // The other iteration's callable is not this one's.
    "$g = null; foreach ([1, 's'] as $v) { $r = new Repo(); $r->v = $v; $f = $r->get(...);
     if ($g) { takesInt($g()); } $g = $f; }",
    "$r = new Repo(); $f = $r->str(...);
     foreach ([1, 2] as $i) { if ($i === 2) { takesUser($f()); } $f = $r->find(...); }",
    // Guards: of the callable, of the method, of the result, of what the value is.
    "$r = new Repo(); $f = [$r, 'nope']; if (is_callable($f)) { $f(); }",
    "$r = new Repo(); $f = [$r, 'nope']; if (!is_callable($f)) { return; } $f();",
    "$r = new Repo(); if (is_callable([$r, 'nope'])) { $f = [$r, 'nope']; $f(); [$r, 'nope'](); }",
    "$r = new Repo(); $f = [$r, 'nope']; if (method_exists($r, 'nope')) { $f(); }",
    "$r = new Repo(); if (method_exists($r, 'nope')) { $f = $r->nope(...); $f(); }",
    "$r = new Repo(); $f = [$r, 'find']; if ($f instanceof Closure) { $f()->missing(); }",
    "$r = new Repo(); $f = $r->find(...); if (!$f instanceof Closure) { $f()->missing(); }",
    "$f = user(...); if (!$f instanceof Closure) { $f()->missing(); }",
    "$r = new Repo(); $f = $r->find(...); if (is_array($f)) { $f()->missing(); }",
    "$r = new Repo(); $f = $r->maybe(...); if ($f() !== null) { $f()->missing(); }",
    "$r = new Repo(); $f = $r->maybe(...); if ($f() !== null) { takesUser($f()); }",
    // A class a value names forwards no `$this`, and `self::m` is no callable: PHP throws at
    // the call, which nothing here says.
    "$f = [Repo::class, 'find']; $f()->missing();",
    "$f = 'self::sf'; $f()->missing();",
    "$r = new Repo(); $f = [$r, 'parent::sf']; $f()->missing();",
    // Magic.
    "$m = new Magic(); $f = [$m, 'hid']; takesInt($f()); $f = $m->zip(...); takesInt($f());",
    "$f = ['Magic', 'zip']; takesStr($f()); $f = Magic::zip(...); takesStr($f());",
    // Generators, references, captures.
    "$r = new Repo(); $f = $r->gen(...); foreach ($f() as $v) { takesInt($v); }",
    "$r = new Repo(); $x = 1; $f = [$r, 'ref']; $f($x); takesStr($x);",
    "$x = 1; (function (&$a) { $a = 's'; })($x); takesStr($x);",
    "$q = 's'; $x = (function ($z) use ($q) { return $q; })($q = 1); takesStr($x);",
    "$r = new Repo(); $r->v = 1; (function () use ($r) { $r->v = 's'; })(); takesStr($r->v);",
];

#[test]
fn what_php_runs_stays_silent() {
    for body in SILENT {
        assert!(findings(body).is_empty(), "{body}: {:?}", findings(body));
    }
}

/// A method the call resolves is reported at the call, in the source's words; one the creation
/// resolves is reported there, and once.
#[test]
fn an_absent_or_hidden_method_is_reported_once() {
    let found = findings("$r = new Repo(); $f = [$r, 'hid'];\n$f();");
    let [d] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!(d.id, "call.inaccessible-method");
    assert_eq!(ids("$r = new Repo(); $f = [$r, 'nope']; $f();"), [MISSING]);
    assert_eq!(ids("$f = [Repo::class, 'nope']; $f();"), [MISSING]);
    assert_eq!(ids("$f = 'Repo::nope'; $f();"), [MISSING]);
    assert_eq!(ids("$r = new Repo(); [$r, 'nope']();"), [MISSING]);
    let made = findings("$r = new Repo();\n$f = $r->nope(...);\n$f();");
    let [d] = made.as_slice() else { panic!("{made:?}") };
    assert_eq!((d.id, d.line), (MISSING, u32::try_from(PRELUDE.lines().count()).unwrap() + 2));
    let few = "call.too-few-arguments";
    assert_eq!(ids("$r = new Repo(); $f = $r->two(...); $f(1);"), [few]);
    assert_eq!(ids("$r = new Repo(); $f = [$r, 'two']; $f(1);"), [few]);
    assert_eq!(ids("$r = new Repo(); $r->two(...)(1);"), [few]);
    assert_eq!(ids("$r = new Repo(); $f = [$r, 'two']; $f(1, 'x');"), [MISMATCH]);
    for body in ["$f = [$r, 'nope']; $f();", "$f = [$r, 'two']; $f(1, 'x');"] {
        let found = findings(&format!("$r = new Repo(); {body}"));
        assert!(found.iter().all(|d| !d.message.contains('\0')), "{found:?}");
    }
}

/// Inside the class a private method is callable either way: both bodies of the prelude report
/// what `hid()` returns, and nothing about reaching it.
#[test]
fn a_private_method_is_reached_from_its_class() {
    let tree = SourceTree::parse(PRELUDE);
    let found: Vec<Diagnostic> = check_with(&tree, tree.functions(), "t.php", &mut Boot)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped."))
        .collect();
    assert_eq!(found.iter().map(|d| d.id).collect::<Vec<_>>(), [MISSING, MISSING], "{found:?}");
}

/// The receiver a callable holds is an object the walk may not lose sight of: another name's
/// write reaches the call.
#[test]
fn a_write_through_the_receiver_reaches_the_call() {
    let body = "$r = new Repo(); $f = $r->get(...); $r->v = new User(); $x = $f();";
    assert!(findings(&format!("{body} takesUser($x);")).is_empty());
    assert!(findings("$r = new Repo(); $r->v = 's'; $f = $r->get(...); $s = $r->v; $r->v = 1; $x = $f(); takesInt($x);").is_empty());
}

/// `$f instanceof K` where `class_alias('Closure', 'K')` may have run.
#[test]
fn an_alias_of_closure_decides_nothing() {
    let of = |test: &str, alias: &str| {
        let src = format!(
            "{PRELUDE}{alias}\nfunction t() {{ $f = user(...); $x = $f instanceof {test} ? 1 : 's'; takesInt($x); }}\n"
        );
        let tree = SourceTree::parse(&src);
        let found = check_with(&tree, tree.functions(), "t.php", &mut Boot);
        found.iter().filter(|d| d.id == MISMATCH).count()
    };
    assert_eq!(of("K", "class_alias('Closure', 'K');"), 0);
    assert_eq!(of("K", "class_alias(Closure::class, 'K');"), 0);
    assert_eq!(of("Closure", ""), 0);
    assert_eq!(of("Repo", ""), 1);
}

/// PHP reads a string callable as fully qualified, whatever the namespace of the call.
#[test]
fn a_string_callable_names_no_namespace() {
    let src = "<?php
namespace { final class User {} function one() { return new User(); } }
namespace App {
    function one() { return 1; }
    function a() { $f = 'one'; $f()->missing(); }
    function b() { $f = 'App\\\\one'; $f()->missing(); }
}
";
    let tree = SourceTree::parse(src);
    let found: Vec<_> = check_with(&tree, tree.functions(), "t.php", &mut Boot)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped."))
        .map(|d| (d.line, d.id))
        .collect();
    assert_eq!(found, [(5, MISSING), (6, "call.on-non-object")]);
}
