//! Which callee says `never`, by the shape of the call and where the word is written
//! (ADR-0109 §2.1, issue #554).
//!
//! Every row puts one call `X` ahead of a site: `$w = $v; if (!is_string($w)) { X; }
//! takesString($v);` over an `int $v`. `P` is the possibly grade, so the call is marked; `D`
//! is the definite one, so it is not. A `!` says PHP 8.6.1 did not reach the site from any
//! int, each row in a file of its own. No row outside [`LIMITS`] has a `D!`.
//!
//! The first tables share one project ([`DECLS`]); [`ALONE`] gives each row the one
//! declaration it names, so nothing else of the project answers for it.

use steins_infer::{ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID};

use crate::every_arm_definite::{run, strict};

const DECLS: &str = r"
function stop(): never { throw new \Exception(); }
/** @return never */
function dstop() { throw new \Exception(); }
/** @return ($x is null ? never : int) */
function cstop(?int $x = null) { return $x ?? throw new \Exception(); }
function goes(): void {}
interface I {
    /** @return never */
    public function idn();
    public function inn(): never;
}
abstract class A {
    abstract public function an(): never;
    /** @return never */
    abstract public function adn();
}
trait T {
    /** @return never */
    public function tdn() { throw new \Exception(); }
    public function tn(): never { throw new \Exception(); }
}
class P {
    public function n(): never { throw new \Exception(); }
    /** @return never */
    public function dn() { throw new \Exception(); }
    public static function sn(): never { throw new \Exception(); }
    /** @return never */
    public static function sdn() { throw new \Exception(); }
    /** @return never */
    public function own() { throw new \Exception(); }
    public function hook(): void {}
    public function hides() {}
}
class C extends P implements I {
    use T { tdn as aliased; }
    public ?C $c = null;
    public ?object $i = null;
    public function dn() { throw new \Exception(); }
    public static function sdn() { throw new \Exception(); }
    /** @return void */
    public function own() {}
    public function idn() { throw new \Exception(); }
    public function inn(): never { throw new \Exception(); }
    public static function make(): static { return new static(); }
    HOST
}
final class Low extends C {
    public function hook(): never { throw new \Exception(); }
}
class Two { public function n(): never { throw new \Exception(); } public function goes() {} }
class Other { public function dn(): void {} public function n(): void {} public function __invoke(): void {} }
class Hides { public function hides(): never { throw new \Exception(); } }
class Ctor {
    /** @return never */
    public function __construct() { throw new \Exception(); }
}
class Get implements \ArrayAccess {
    public function __get($n): never { throw new \Exception(); }
    public function offsetGet($k): never { throw new \Exception(); }
    public function offsetExists($k): bool { return true; }
    public function offsetSet($k, $v): void {}
    public function offsetUnset($k): void {}
}
class SubCtor extends Ctor {}
class OverCtor extends Ctor { public function __construct() { throw new \Exception(); } }
";

/// Added for the rows that name one: an object nothing is known of may be any of them.
const INV: &str = r"
class Inv { public function __invoke(): never { throw new \Exception(); } }
class DInv {
    /** @return never */
    public function __invoke() { throw new \Exception(); }
}
class SubInv extends DInv { public function __invoke() { throw new \Exception(); } }
";

/// Added for the rows that name it: a class with a `__call` answers for any method.
const MAGIC: &str = r"
class Magic {
    public function __call($n, $a): never { throw new \Exception(); }
    public static function __callStatic($n, $a): never { throw new \Exception(); }
}
class SubMagic extends Magic {}
class DocMagic {
    /** @return never */
    public function __call($n, $a) { throw new \Exception(); }
}
class DMagic extends DocMagic { public function __call($n, $a) { throw new \Exception(); } }
";

/// The grade, the parameters after `int $v`, each with the value PHP ran it with, and the call,
/// which a `;;` parts from what runs before the guard.
type Row = (&'static str, &'static str, &'static str);

/// The letter of the one every-value finding of the row. A call that needs a class to be in
/// stands in a method of `C`, which is not final.
fn grade(params: &str, call: &str) -> char {
    let names = |class: &str| params.contains(class) || call.contains(class);
    let magic = if names("Magic") { MAGIC } else { "" };
    let inv = if names("Inv") { INV } else { "" };
    let (before, call) = call.split_once(";; ").unwrap_or(("", call));
    let params: Vec<String> = std::iter::once("int $v".to_owned())
        .chain(params.split(", ").filter(|p| !p.is_empty()).map(|p| {
            p.split_once(" = ").map_or(p, |(name, _)| name).to_owned()
        }))
        .collect();
    let f = format!(
        "function f({}): void {{ $w = $v; {before}; if (!is_string($w)) {{ {call}; }} takesString($v); }}",
        params.join(", "),
    );
    let hosted = ["$this", "self", "static::", "parent::"].iter().any(|k| f.contains(k));
    let (host, f) = if hosted { (format!("public {f}"), String::new()) } else { (String::new(), f) };
    let found = strict(&format!("{}{magic}{inv}{f}", DECLS.replace("HOST", &host)));
    let every: Vec<_> = found.iter().filter(|d| d.message.contains("$v to takesString()")).collect();
    match &every[..] {
        [d] if d.id == ID => 'D',
        [d] if d.id == TYPE_MAYBE_ARGUMENT_MISMATCH_ID => 'P',
        _ => '-',
    }
}

#[track_caller]
fn all(table: &[Row]) {
    let mut wrong = String::new();
    for (expected, params, call) in table {
        let got = grade(params, call);
        if !expected.starts_with(got) {
            wrong.push_str(&format!("{got}, not {expected}: {call}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_function_by_name() {
    all(&[
        ("P!", "", "stop()"),
        ("P!", "", "dstop()"),
        ("P!", "", "\\stop()"),
        ("P!", "", "cstop()"),
        ("P!", "", "$x = stop()"),
        ("D", "", "goes()"),
    ]);
}

#[test]
fn a_method_by_its_receiver() {
    all(&[
        ("P!", "", "$this->n()"),
        ("P!", "", "$this->dn()"),
        ("P!", "", "$this->idn()"),
        ("P!", "", "$this->inn()"),
        ("P!", "", "$this->tdn()"),
        ("P!", "", "$this->aliased()"),
        ("P!", "C $o = new C", "$o->n()"),
        ("P!", "C $o = new C", "$o->dn()"),
        ("P!", "C $o = new C", "$o->idn()"),
        ("P!", "C $o = new C", "$o->tn()"),
        ("P!", "C $o = new C", "$o->aliased()"),
        ("P!", "I $o = new C", "$o->idn()"),
        ("P!", "I $o = new C", "$o->inn()"),
        ("P!", "?C $o = new C", "$o?->dn()"),
        ("P!", "?C $o = new C", "$o?->n()"),
        ("P!", "C|Two $o = new Two", "$o->n()"),
        ("P!", "Other|Two $o = new Two", "$o->n()"),
        ("P!", "C $o = new C", "$this->c = $o;; $this->c->dn()"),
        ("P!", "C $o = new C", "$o->c = $o;; $o->c->dn()"),
        ("P!", "", "$o = new C();; $o->dn()"),
        ("P!", "", "$o = C::make();; $o->dn()"),
        ("P!", "", "(new C())->dn()"),
        ("P!", "", "(new C())->idn()"),
        // Any class may be behind an untyped receiver, and one method of the name says so.
        ("P!", "$o = new C", "$o->dn()"),
        ("P!", "$o = new C", "$o->n()"),
        ("P!", "object $o = new C", "$o->idn()"),
        ("P", "$o = new Other", "$o->dn()"),
        ("P!", "", "$o = new class extends C {};; $o->dn()"),
        ("P!", "", "$o = new class { public function z(): never { exit; } };; $o->z()"),
        // Only a class below the declared one says so.
        ("P!", "P $o = new Low", "$o->hook()"),
        ("P", "P $o = new P", "$o->hook()"),
        // The callee is known, and it says something else.
        ("D", "", "$o = new Other();; $o->dn()"),
        ("D", "", "(new Other())->n()"),
        ("D", "", "$o = new P();; $o->hook()"),
        ("D", "Other $o = new Other", "$o->dn()"),
        ("D", "C $o = new C", "$o->hides()"),
        ("D", "", "$this->own()"),
        ("D", "Two $o = new Two", "$o->goes()"),
        ("D", "$o = new Two", "$o->goes()"),
    ]);
}

#[test]
fn a_static_call_by_its_class() {
    all(&[
        ("P!", "", "self::sn()"),
        ("P!", "", "self::sdn()"),
        ("P!", "", "static::sn()"),
        ("P!", "", "static::sdn()"),
        ("P!", "", "$x = static::sdn()"),
        ("P!", "", "static::dn()"),
        ("P!", "", "parent::sn()"),
        ("P!", "", "parent::sdn()"),
        ("P!", "", "parent::dn()"),
        ("P!", "", "P::sn()"),
        ("P!", "", "P::sdn()"),
        ("P!", "", "C::sn()"),
        ("P!", "", "C::sdn()"),
        // `static` may be `Low`, and `self` and `parent` are not.
        ("P", "", "static::hook()"),
        ("D", "", "self::hook()"),
        ("D", "", "parent::hook()"),
        ("D", "", "static::hides()"),
        ("D", "", "C::make()"),
    ]);
}

#[test]
fn a_callable_value() {
    all(&[
        ("P!", "", "$f = function (): never { throw new \\Exception(); };; $f()"),
        ("P!", "", "$f = fn (): never => throw new \\Exception();; $f()"),
        ("P!", "", "$f = /** @return never */ function () { throw new \\Exception(); };; $f()"),
        ("P!", "", "$f = stop(...);; $f()"),
        ("P!", "", "$f = dstop(...);; $f()"),
        ("P!", "", "$f = exit(...);; $f()"),
        ("P!", "", "$f = 'stop';; $f()"),
        ("P!", "", "$f = 'C::sdn';; $f()"),
        ("P!", "", "$f = rand(0, 1) ? fn (): never => stop() : fn (): never => dstop();; $f()"),
        ("P!", "", "(function (): never { throw new \\Exception(); })()"),
        ("P!", "", "(fn (): never => throw new \\Exception())()"),
        ("P!", "", "stop(...)()"),
        ("P!", "", "'stop'()"),
        ("P!", "", "$o = new Inv();; $o()"),
        ("P!", "", "$o = new DInv();; $o()"),
        ("P!", "", "$o = new SubInv();; $o()"),
        ("P!", "Inv $o = new Inv", "$o()"),
        ("P!", "SubInv $o = new SubInv", "$o()"),
        ("P!", "$o = new Inv", "$o()"),
        ("P!", "", "call_user_func('stop')"),
        ("P!", "", "call_user_func_array(stop(...), [])"),
        ("P!", "", "call_user_func([$this, 'dn'])"),
        ("P!", "", "call_user_func(['C', 'sdn'])"),
        ("P!", "", "call_user_func([C::class, 'sdn'])"),
        ("P!", "C $o = new C", "call_user_func([$o, 'idn'])"),
        ("P!", "", "$f = stop(...);; call_user_func($f)"),
        ("P!", "", "call_user_func(new Inv())"),
        ("D", "", "$f = function (): void {};; $f()"),
        ("D", "", "$f = goes(...);; $f()"),
        ("D", "", "$o = new Other();; $o()"),
        ("D", "Other $o = new Other", "$o()"),
        ("D", "", "(function (): void {})()"),
        ("D", "", "call_user_func('goes')"),
        ("D", "", "$f = stop(...)"),
    ]);
}

#[test]
fn a_magic_method_and_a_constructor() {
    all(&[
        ("P!", "Magic $o = new Magic", "$o->nope()"),
        ("P!", "SubMagic $o = new SubMagic", "$o->nope()"),
        ("P!", "", "Magic::nope()"),
        ("P!", "", "SubMagic::nope()"),
        ("P!", "DMagic $o = new DMagic", "$o->nope()"),
        ("P!", "", "new Ctor()"),
        ("P!", "", "$x = new Ctor()"),
        ("P!", "", "new SubCtor()"),
        ("P!", "", "new OverCtor()"),
        ("D", "", "new Other()"),
        ("D", "", "new C()"),
    ]);
}

#[test]
fn a_parameter_whose_signature_says_so() {
    let grade = |sig: &str| {
        let found = strict(&format!(
            "/** @param {sig} $c */ function f(int $v, callable $c): void {{
                 $w = $v; if (!is_string($w)) {{ $c(); }} takesString($v); }}"
        ));
        assert_eq!(found.len(), 1, "{sig}: {found:?}");
        found[0].id
    };
    assert_eq!(grade("callable(): never"), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
    assert_eq!(grade("\\Closure(): never"), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
    assert_eq!(grade("callable(): void"), ID);
}

/// A name inside a namespace that may still be the global function, one declared twice, and
/// one declared in another file.
#[test]
fn a_function_name_that_may_be_one_of_two() {
    let grade = |decls: &str, call: &str| {
        let body = format!(
            "<?php declare(strict_types=1); namespace N {{ {decls} function f(int $v): void {{ $w = $v; if (!is_string($w)) {{ {call}; }} \\takesString($v); }} }}
             namespace {{ function g(): never {{ throw new \\Exception(); }} function h(): void {{}} function takesString(string $s): void {{}} }}"
        );
        let found = run(&body);
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        found[0].id
    };
    let (marked, not) = (TYPE_MAYBE_ARGUMENT_MISMATCH_ID, ID);
    assert_eq!(grade("", "g()"), marked);
    assert_eq!(grade("", "h()"), not);
    assert_eq!(grade("function g(): void {}", "g()"), marked, "N\\g may not be loaded");
    assert_eq!(grade("function g(): void {}", "namespace\\g()"), not);
    assert_eq!(grade("function h(): never { \\g(); }", "h()"), marked);
    assert_eq!(grade("use function g as k;", "k()"), marked);
    assert_eq!(
        grade("if (rand()) { function k() {} } else { /** @return never */ function k() {} }", "k()"),
        marked,
        "one of the two says so",
    );
}

/// In a trait's body `$this`, `self`, `static` and `parent` are the importer's, and a class
/// declared twice is not one the walk picks: every method of the name is asked.
#[test]
fn a_class_the_walk_cannot_name() {
    let grade = |decls: &str, before: &str, call: &str| {
        let found = strict(&format!(
            "{decls} public function f(int $v): void {{
                 {before} $w = $v; if (!is_string($w)) {{ {call}; }} takesString($v); }} }}"
        ));
        let every: Vec<_> = found.iter().filter(|d| d.message.contains("$v to takes")).collect();
        assert_eq!(every.len(), 1, "{call}: {found:?}");
        every[0].id
    };
    let host = "abstract class B { /** @return never */ static function dn() { exit; } }
                class K extends B { use U; } trait U {";
    for call in ["$this->dn()", "self::dn()", "static::dn()", "parent::dn()"] {
        assert_eq!(grade(host, "", call), TYPE_MAYBE_ARGUMENT_MISMATCH_ID, "{call}");
    }
    assert_eq!(grade(host, "", "$this->f(1)"), ID);
    let twice = "if (rand()) { class K { function m() {} } }
                 else { class K { /** @return never */ function m() { exit; } } } class H {";
    assert_eq!(grade(twice, "$o = new K();", "$o->m()"), TYPE_MAYBE_ARGUMENT_MISMATCH_ID);
}

/// A call the lowering names no callee of may be any `never` of the project.
#[test]
fn a_callee_the_lowering_does_not_name() {
    all(&[
        ("P!", "", "$x = C::make()->dn()"),
        ("P!", "C $o = new C", "$a = ['k' => $o];; $x = $a['k']->dn()"),
        ("P!", "C $o = new C", "$m = 'dn';; $x = $o->$m()"),
        ("P!", "C $o = new C", "$x = $o::sdn()"),
        ("P!", "", "$x = (clone $this)->dn()"),
        ("P!", "", "$x = new class extends Ctor {}"),
        ("P!", "", "$k = 'Ctor';; $x = new $k()"),
        ("P!", "", "(new Inv())()"),
        ("P!", "C $o = new C", "$o->i = stop(...);; ($o->i)()"),
        ("P!", "", "$this->dn(...)()"),
        ("P!", "", "$f = $this->dn(...);; $f()"),
        ("P!", "", "[new C(), 'dn']()"),
        ("P!", "", "$x = 1 |> stop(...)"),
        ("P!", "", "$x = match (true) { is_string($w) => 1, default => stop() }"),
        // The price: the same shapes where the callee returns.
        ("P", "", "$x = C::make()->hook()"),
        ("P", "Two $o = new Two", "$m = 'goes';; $x = $o->$m()"),
        ("P", "", "$k = 'Other';; $x = new $k()"),
        ("P", "callable $f = 'goes'", "$f()"),
        ("P", "", "$x = 'goes' |> strlen(...)"),
    ]);
}

/// What nothing is asked of (ADR-0109 §2.1's limits, #1311): the site is not reached, and the
/// finding is definite, as it is after a callee that says nothing.
const LIMITS: &[Row] = &[
    ("D!", "", "$x = array_map('stop', [1])"),
    ("D!", "Get $o = new Get", "$x = $o->nope"),
    ("D!", "Get $o = new Get", "$x = $o['k']"),
];

/// The same calls as a statement of their own: nothing is held past one, so nothing is said.
#[test]
fn an_unlowered_call_that_is_a_statement_forgets_what_was_held() {
    all(&[
        ("-!", "", "C::make()->dn()"),
        ("-!", "C $o = new C", "$m = 'dn';; $o->$m()"),
        ("-!", "C $o = new C", "$o::sdn()"),
        ("-!", "", "new class extends Ctor {}"),
        ("-!", "", "$k = 'Ctor';; new $k()"),
        ("-!", "", "1 |> stop(...)"),
    ]);
}

#[test]
fn what_calls_without_a_call_is_a_limit() {
    all(LIMITS);
}

/// The grade, the declarations, the parameters and the call: a file with those and no more.
type Alone = (&'static str, &'static str, &'static str, &'static str);

const ALONE: &[Alone] = &[
    // Every candidate held: each is asked.
    ("P!", "function a(): never { exit; } function b(): never { exit; }", "", "$f = $v > 2 ? 'a' : 'b';; $f()"),
    ("P!", "function a(): never { exit; } function b(): never { exit; }", "", "$f = $v > 2 ? a(...) : b(...);; $f()"),
    ("P!", "function a(): never { exit; }", "", "$f = a(...); $g = $f;; $g()"),
    ("P!", "function a(): never { exit; }", "", "$f = 'a'; $g = $f;; $g()"),
    ("P!", "function a(): never { exit; }", "", "$f = a(...);; $f->__invoke()"),
    ("P!", "class O {}", "", "$f = function (): never { exit; };; $f->call(new O)"),
    ("P!", "function a(): never { exit; }", "", "call_user_func(callback: 'a')"),
    ("P!", "use function call_user_func as cuf; function a(): never { exit; }", "", "cuf('a')"),
    ("D", "function a(): never { exit; } function b() {} function c() {}", "", "$f = $v > 2 ? 'b' : 'c';; $f()"),
    ("D", "function a(): never { exit; } function b() {}", "", "$f = b(...);; $f->__invoke()"),
    ("D", "function a(): never { exit; } function b() {}", "", "call_user_func(callback: 'b')"),
    ("D", "function a(): never { exit; }", "", "$f = fn () => 1;; $f()"),
    ("P", "function a(): never { exit; } /** @param callable(): int $c */", "callable $c = 'time'", "$c()"),
    // A candidate not held: any `never` of the project, wherever it is written.
    ("P!", "class M { function m(): never { exit; } }", "", "$f = [new M, 'm'];; $f()"),
    ("P!", "class M { static function s(): never { exit; } }", "", "$f = [M::class, 's'];; $f()"),
    ("P!", "function a(): never { exit; }", "", "$f = Closure::fromCallable('a');; $f()"),
    ("P!", "function a(): never { exit; }", "", "$f = ['k' => a(...)];; $f['k']()"),
    ("P!", "function mk(): Closure { return function (): never { exit; }; }", "", "$f = mk();; $f()"),
    ("P!", "function mk(): Closure { return fn (): never => exit; }", "", "$x = mk()()"),
    ("P!", "function mk() { return /** @return never */ function () { exit; }; }", "", "$f = mk();; $f()"),
    ("P!", "function mk() { return g(/** @return never */ function () { exit; }); } function g($f) { return $f; }", "", "$f = mk();; $f()"),
    ("P!", "function a(): never { exit; } class O { public $f; }", "", "$o = new O; $o->f = a(...); $f = $o->f;; $f()"),
    ("P!", "function a(): never { exit; }", "callable $f = 'a'", "$f()"),
    ("P!", "/** @return never */ function a() { exit; }", "Closure $f = a(...)", "$f->__invoke()"),
    ("P!", "function a(): never { exit; }", "Closure $f = a(...)", "call_user_func_array($f, [])"),
    ("P!", "enum E { case A; function f(): never { exit; } }", "", "$x = E::A->f()"),
    ("P!", "class M { /** @return never */ function __construct() { exit; } }", "string $c = 'M'", "$x = new $c()"),
    ("P", "function a(): never { exit; }", "callable $f = 'time'", "$f()"),
    ("P", "function a(): never { exit; } function mk() { return new ArrayObject([]); }", "", "$x = mk()->count()"),
    ("D", "function mk() { return new ArrayObject([]); }", "", "$x = mk()->count()"),
    ("D", "", "callable $f = 'time'", "$f()"),
    ("D", "/** @param array<never, never> $a */ function e(array $a): void {}", "callable $f = 'time'", "$f()"),
    ("D", "/** This never returns null. @return int never negative */ function e(): int { return 1; }", "callable $f = 'time'", "$f()"),
    // Only a signature says so.
    ("P!", "function nv() { exit; } /** @param callable(): never $f */", "callable $f = 'nv'", "$f()"),
    ("P!", "function nv() { exit; } /** @param (callable(int): never)|(callable(string): int) $f */", "callable $f = 'nv'", "$f()"),
    ("P!", "function nv() { exit; } /** @param array{f: callable(): never} $a */", "array $a = ['f' => 'nv']", "$a['f']()"),
    ("P!", "function nv() { exit; } /** @param array{f: callable(): never} $a */", "array $a = ['f' => 'nv']", "$f = $a['f'];; $f()"),
    ("P!", "function nv() { exit; } /** @param ($v is int ? callable(): never : callable(): int) $f */", "callable $f = 'nv'", "$f()"),
    ("P!", "function nv() { exit; } /** @phpstan-type Nv never */ class Al {} /** @param callable(): never $f */", "callable $f = 'nv'", "call_user_func($f)"),
    // `@return` by an alias, `@method`, `@mixin`, and a trait's method the class writes again.
    ("P!", "/** @phpstan-type Nv never */ class Al { /** @return Nv */ function al() { exit; } }", "", "(new Al)->al()"),
    ("P!", "/** @phpstan-type A never
 * @phpstan-type B A */ class Al { /** @return B */ function al() { exit; } }", "", "(new Al)->al()"),
    ("P!", "/** @phpstan-type Nv never
 * @return Nv */ function al() { exit; }", "", "al()"),
    ("D", "/** @phpstan-type Nv int */ class Al { /** @return Nv */ function al() { return 1; } function b(): never { exit; } }", "", "(new Al)->al()"),
    ("P!", "/** @method never doc() */ class Mm { function __call($n, $a) { exit; } }", "", "(new Mm)->doc()"),
    ("P!", "/** @method static never doc() */ class Mm { static function __callStatic($n, $a) { exit; } }", "", "Mm::doc()"),
    ("P!", "/** @method never doc() */ interface Mi {} class Mm implements Mi { function __call($n, $a) { exit; } }", "", "(new Mm)->doc()"),
    ("P!", "/** @method never doc() */ trait Mt {} class Mm { use Mt; function __call($n, $a) { exit; } }", "", "(new Mm)->doc()"),
    ("P!", "class To { function doc(): never { exit; } } /** @mixin To */ class Mm { function __call($n, $a) { (new To)->$n(); } }", "", "(new Mm)->doc()"),
    ("D", "/** @method int doc() */ class Mm { function __call($n, $a) { return 1; } function b(): never { exit; } }", "", "(new Mm)->doc()"),
    ("P!", "trait T { /** @return never */ abstract function ta(); } class Ut { use T; function ta() { exit; } }", "", "(new Ut)->ta()"),
    ("P!", "", "", "$o = new class { /** @return never */ public function z() { exit; } };; $o->z()"),
    // The engine's classes: what the project says of others is not said of them.
    ("P!", "", "", "$i = new EmptyIterator;; $x = $i->current()"),
    ("P!", "class Sub extends EmptyIterator {}", "Sub $i = new Sub", "$x = $i->key()"),
    ("D", "class Proxy { function __call($n, $a): never { exit; } }", "", "$d = new DateTimeImmutable;; $x = $d->getTimestamp()"),
    ("D", "class Proxy { function __call($n, $a): never { exit; } }", "DateTimeInterface $d = new DateTimeImmutable", "$x = $d->getTimestamp()"),
    ("D", "class Proxy { static function __callStatic($n, $a): never { exit; } }", "", "$x = DateTimeImmutable::createFromFormat('U', '0')"),
    ("D", "class Gone { /** @return never */ function __construct() { exit; } }", "", "$x = new RuntimeException('x')"),
    ("D", "class Gone { /** @return never */ function __construct() { exit; } } class MyEx extends RuntimeException {}", "", "$x = new MyEx('x')"),
    ("D", "class Proxy { function __call($n, $a): never { exit; } } class MyEx extends RuntimeException {}", "MyEx $e = new MyEx", "$e->getMessage()"),
    ("P!", "class Cn implements Countable { function count(): never { exit; } }", "Countable $c = new Cn", "$x = $c->count()"),
    ("P!", "class Dt extends DateTime { function __call($n, $a): never { exit; } }", "DateTimeInterface $d = new Dt", "$x = $d->nope()"),
    ("P", "class Cn { function count(): never { exit; } }", "Countable $c = new ArrayObject", "$x = $c->count()"),
    // `new self` and its kin, which the lowering keeps no call of.
    ("P!", "class Ca { /** @return never */ function __construct() { exit; } } class A extends Ca { function __construct() {} static function mk() { return new A; } HOST }", "", "$x = new parent()"),
    // A private method is the one called from its class, whatever a class below names so.
    ("D", "class A { private function pv() {} HOST } class B extends A { private function pv(): never { exit; } }", "", "$this->pv()"),
    ("D", "class A { private function pv() {} HOST } class B extends A { public function pv(): never { exit; } }", "A $o = new B", "$o->pv()"),
    ("P!", "class A { private function pv() {} } class B extends A { public function pv(): never { exit; } }", "A $o = new B", "$o->pv()"),
    ("P!", "class A { private function pv(): never { exit; } HOST } class B extends A { public function pv() {} }", "A $o = new B", "$o->pv()"),
    ("P!", "class A { private function pv() {} HOST } class Z { function pv(): never { exit; } }", "$o = new Z", "$o->pv()"),
    ("D", "class A { private function __construct() {} static function mk() { return new A; } HOST } class Z { /** @return never */ function __construct() { exit; } }", "", "$x = new self()"),
    ("P!", "class A { function __construct(int $q = 0) {} static function mk() { return new A; } HOST } class B extends A { /** @return never */ function __construct() { exit; } }", "", "$x = new static()"),
];

fn alone(decls: &str, params: &str, call: &str) -> char {
    let (before, call) = call.split_once(";; ").unwrap_or(("", call));
    let params: Vec<String> = std::iter::once("int $v".to_owned())
        .chain(params.split_once(" = ").map(|(name, _)| name.to_owned()))
        .collect();
    let f = format!(
        "function f({}): void {{ $w = $v; {before}; if (!is_string($w)) {{ {call}; }} takesString($v); }}",
        params.join(", "),
    );
    let source = if decls.contains("HOST") { decls.replace("HOST", &f) } else { format!("{decls} {f}") };
    let found = strict(&source);
    let every: Vec<_> = found.iter().filter(|d| d.message.contains("$v to takesString()")).collect();
    match &every[..] {
        [d] if d.id == ID => 'D',
        [d] if d.id == TYPE_MAYBE_ARGUMENT_MISMATCH_ID => 'P',
        _ => '-',
    }
}

#[track_caller]
fn all_alone(table: &[Alone]) {
    let mut wrong = String::new();
    for (expected, decls, params, call) in table {
        let got = alone(decls, params, call);
        if !expected.starts_with(got) {
            wrong.push_str(&format!("{got}, not {expected}: {decls} | {params} | {call}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_callee_whose_never_is_the_only_one() {
    all_alone(ALONE);
}

/// How each way to spell a trait adaptation, a docblock, a tag and a `new` is read (ADR-0109
/// §2.1): by the tree and the phpdoc parser, so nothing beside a word hides or makes one.
const SPELLINGS: &[Alone] = &[
    // An adaptation: any case, any trait and method name, a comment or a line break in it.
    ("P!", "trait T { function s(): never { exit; } } class K { use T { s AS h; } }", "", "(new K)->h()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { T::S As H; } }", "", "(new K)->h()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { s /* x */ as h; } }", "", "(new K)->h()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { s as h /* use; as */; } }", "", "(new K)->h()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { s as // not; this
 h; } }", "", "(new K)->h()"),
    ("P!", "trait UserLock { function deny(): never { exit; } } class K { use UserLock { UserLock::deny as halt; } }", "", "(new K)->halt()"),
    ("P!", "trait UserLock { function deny(): never { exit; } } class K { use UserLock { UserLock::deny as protected p; UserLock::deny as public halt; } }", "", "(new K)->halt()"),
    ("P!", "trait T { function useStop(): never { exit; } } class K { use T { useStop as halt; } }", "", "(new K)->halt()"),
    ("P!", "trait T { function s(): never { exit; } } class Up { function h() {} } class K extends Up { use T { s AS h; } }", "Up $o = new K", "$o->h()"),
    ("P!", "trait UserT { function every($n, $a): never { exit; } } class K { use UserT { UserT::every as __call; } }", "", "(new K)->m()"),
    ("P!", "trait UserT { function s(): never { exit; } }", "", "$o = new class { use UserT { UserT::s AS h; } };; $o->h()"),
    // What only looks like one: the name is nobody's `never`.
    ("D", "trait T { function n() {} } trait U { function n(): never { exit; } } class K { use T, U { T::n INSTEADOF U; } } class R { function u() {} }", "", "(new R)->u()"),
    ("D", "trait T { function s(): never { exit; } } class K { use T { s as protected; } } class R { function protected() {} }", "", "(new R)->protected()"),
    ("D", "class Z { function s(): never { exit; } } class R { function h() { return '{ s as h; }'; } } class G { function __call($n, $a) {} }", "", "(new R)->h()"),
    // A docblock PHP's reflection reads and the declaration does not adopt (ADR-0029).
    ("P!", "#[At]
/** @return never */ function nv() { exit; }", "", "nv()"),
    ("P!", "function /** @return never */ nv() { exit; }", "", "nv()"),
    ("P!", "/** @return never */
// x
/* y */ #[At] function nv() { exit; }", "", "nv()"),
    ("P!", "class K { /** @return never */
// x
function m() { exit; } }", "", "(new K)->m()"),
    ("P!", "class K { public /** @return never */ function m() { exit; } }", "K $o = new K", "$o->m()"),
    ("P!", "/** @return never */ #[At] /** Leaves. */ function nv() { exit; }", "", "nv()"),
    ("P!", "/** @method never doc() */ /* x */ class K { function __call($n, $a) { exit; } }", "", "(new K)->doc()"),
    ("P!", "class K /** @method never doc() */ { function __call($n, $a) { exit; } }", "", "(new K)->doc()"),
    ("P!", "", "", "$f = static /** @return never */ function () { exit; };; $f()"),
    ("P!", "", "", "$f = #[At] /** @return never */ fn () => exit();; $f()"),
    ("P!", "", "", "$o = new class { /** @return never */ /* x */ #[At] public function z() { exit; } };; $o->z()"),
    ("P!", "", "", "$o = new /** @method never z() */ class { function __call($n, $a) { exit; } };; $o->z()"),
    ("D", "/** @return never */ class C0 {} function nv() {}", "", "nv()"),
    ("D", "function nv(/** @return never */ int $a = 0) {}", "", "nv()"),
    ("D", "const DOC = '/** @return never */ function z() {}'; class R { function z() {} }", "$o = new R", "$o->z()"),
    ("D", "const DOC = '/** @param callable(): never $f */';", "callable $f = 'time'", "$f()"),
    // A `@method` tag: a template list, `static` in any case, any white space, more than one.
    ("P!", "/** @method never doc<T>(T $a) */ class K { function __call($n, $a) { exit; } }", "", "(new K)->doc(1)"),
    ("P!", "/** @method static never doc<T>(T $a) */ class K { static function __callStatic($n, $a) { exit; } }", "", "K::doc(1)"),
    ("P!", "/** @method  Static	never	doc() */ class K { static function __callStatic($n, $a) { exit; } }", "", "K::doc()"),
    ("P!", "/** @method int other()
 * @phpstan-method never doc() */ class K { function __call($n, $a) { exit; } }", "", "(new K)->doc()"),
    ("D", "/** @method int doc() never returns null */ class K { function __call($n, $a) {} } class Z { /** @method never other() */ }", "", "(new K)->doc()"),
    ("D", "/** @method static never() */ class K { static function __callStatic($n, $a) {} }", "", "K::never()"),
    // The hint, and the words for `never`, in any case and beside a comment.
    ("P!", "function nv(): /* x */ NEVER { exit; }", "", "nv()"),
    ("P!", "function nv()
:
never // x
{ exit; }", "", "nv()"),
    ("P!", "/** @return no-return */ function nv() { exit; }", "", "nv()"),
    ("P!", "/** @return NoReturn */ function nv() { exit; }", "", "nv()"),
    ("P!", "/** @return never-returns */ function nv() { exit; }", "", "nv()"),
    ("P!", "/**
 * Leaves.
 *
 * @phpstan-return never why
 */ function nv() { exit; }", "", "nv()"),
    ("D", "/** @return 'never' */ function nv() { return 'never'; }", "", "nv()"),
    ("D", "/** @param 'never'|'always' $x */ function g($x) {}", "callable $f = 'time'", "$f()"),
    ("D", "/** @return neverland */ function nv() {} class neverland {}", "", "nv()"),
    // `new self` and its kin.
    ("P!", "class A { function __construct(int $q = 0) {} static function mk() { return (new ReflectionClass('C'))->newInstanceWithoutConstructor(); } HOST } class C extends A { /** @return never */ function __construct() { exit; } }", "", "$x = new /* x */ STATIC()"),
    ("P!", "class A { function __construct(int $q = 0) {} static function mk() { return (new ReflectionClass('C'))->newInstanceWithoutConstructor(); } HOST } class C extends A { /** @return never */ function __construct() { exit; } }", "", "$x = new
 static"),
    ("D", "class A { function __construct() {} static function mk() { return (new ReflectionClass('C'))->newInstanceWithoutConstructor(); } HOST } class C extends A { /** @return never */ function __construct() { exit; } }", "", "$x = new/**/self()"),
    // The builtins that call their first argument, by name: not a function that shares it.
    ("P!", "function a(): never { exit; }", "", "\\CALL_USER_FUNC('a')"),
    ("D", "function a(): never { exit; } class R { static function call_user_func($f) {} }", "", "R::call_user_func('a')"),
];

#[test]
fn a_word_is_read_where_the_parser_puts_it() {
    all_alone(SPELLINGS);
}

/// The ways to call a member of a class `K`: what else is declared, the parameter and the call,
/// for a method `M`. Each comes to one routine, and answers alike on each of [`STATES`].
const ENTRIES: &[Alone] = &[
    ("", "", "", "(new K)->M()"),
    ("", "", "", "$o = new K;; $o->M()"),
    ("", "", "K $o = new K", "$o->M()"),
    ("", "", "?K $o = new K", "$o?->M()"),
    ("", "", "", "call_user_func([new K, 'M'])"),
    ("", "", "", "$o = new K;; call_user_func([$o, 'M'])"),
    ("", "", "K $o = new K", "call_user_func_array([$o, 'M'], [])"),
    ("", "class A extends K { HOST }", "", "$this->M()"),
    ("", "class A extends K { HOST }", "", "call_user_func([$this, 'M'])"),
    ("static ", "", "", "K::M()"),
    ("static ", "", "", "call_user_func('K::M')"),
    ("static ", "", "", "call_user_func(['K', 'M'])"),
    ("static ", "", "", "call_user_func([K::class, 'M'])"),
    ("static ", "", "", "$f = 'K::M';; $f()"),
    ("static ", "class A { HOST }", "", "forward_static_call(['K', 'M'])"),
    ("static ", "class A extends K { static function mk() { return new A; } HOST }", "", "self::M()"),
    ("static ", "class A extends K { static function mk() { return new A; } HOST }", "", "static::M()"),
    ("static ", "class A extends K { static function mk() { return new A; } HOST }", "", "parent::M()"),
];

/// What `K` may hold under `M`, by what answers for it, with `S` for `static ` and `X` for the
/// magic method of the call.
const STATES: &[(&str, &str)] = &[
    // Reachable.
    ("P!", "class K { public S function M(): never { exit; } }"),
    ("D", "class K { public S function M() {} } class Z { function M(): never { exit; } }"),
    // Unreachable: the tag, then the mixin, then the magic method.
    ("P!", "/** @method S never M() */ class K { private S function M() {} public X { exit; } }"),
    ("P!", "/** @method S never M() */ class K { protected S function M() {} public X { exit; } } class Z { S function M() {} }"),
    ("P!", "/** @mixin N */ class K { private S function M() {} public X { (new N)->M(); } } class N { function M(): never { exit; } }"),
    ("P!", "class K { private S function M() {} public X: never { exit; } }"),
    ("P!", "/** @method S int M() */ class K { private S function M() {} public X: never { exit; } }"),
    ("D", "class K { private S function M(): never { exit; } public X {} }"),
    // Absent: the same three.
    ("P!", "/** @method S never M() */ class K { public X { exit; } }"),
    ("P!", "/** @mixin N */ class K { public X { (new N)->M(); } } class N { function M(): never { exit; } }"),
    ("P!", "class K { public X: never { exit; } }"),
    ("D", "class K { public X {} } class Z { function M(): never { exit; } }"),
];

/// Every entry of [`ENTRIES`] on every state of [`STATES`], for a method that has no other
/// meaning and, by an object, for `__invoke`.
#[test]
fn every_way_to_call_a_member_asks_the_same() {
    let mut rows: Vec<(String, String, String)> = Vec::new();
    for (of_class, host, param, call) in ENTRIES {
        let magic = if of_class.is_empty() { "__call" } else { "__callStatic" };
        let magic = format!("{of_class}function {magic}($n, $a)");
        // `$this` is no value of a parameter, and a protected method is one `A` reaches.
        let below = host.contains("extends");
        for (expected, state) in STATES.iter().filter(|(_, k)| !below || !k.contains("protected")) {
            for method in ["m", "__invoke"] {
                if method == "__invoke" && !of_class.is_empty() {
                    continue;
                }
                let decls = state.replace("X", &magic).replace("S function", &format!("{of_class}function"));
                let decls = decls.replace("@method S ", &format!("@method {of_class}"));
                let decls = format!("{decls} {host}").replace("M(", &format!("{method}("));
                let call = call.replace("M(", &format!("{method}(")).replace("M'", &format!("{method}'"));
                let got = alone(&decls, param, &call);
                if !expected.starts_with(got) {
                    rows.push((format!("{got}, not {expected}"), decls, call));
                }
            }
        }
    }
    assert!(rows.is_empty(), "{rows:#?}");
}

/// The entries that have no other spelling: an object called, a `new`, and a closure's own
/// methods, whichever way they are written.
const OWN_ENTRIES: &[Alone] = &[
    ("P!", "class K { function __invoke(): never { exit; } }", "K $o = new K", "$o()"),
    ("P!", "class K { function __invoke(): never { exit; } }", "K $o = new K", "call_user_func($o)"),
    ("P!", "class K { function __call($n, $a): never { exit; } }", "K $o = new K", "$o->__invoke()"),
    ("P!", "/** @return never */ class K { /** @return never */ function __construct() { exit; } }", "", "new K"),
    ("P!", "class Up { /** @return never */ function __construct() { exit; } } class K extends Up { function __construct() { parent::__construct(); } }", "", "new K"),
    ("D", "class K { function __construct() {} function __call($n, $a): never { exit; } } class Z { /** @return never */ function __construct() { exit; } }", "", "new K"),
    // `$c->__invoke()` and `$c->call()` run the closure, and so do their pairs.
    ("P!", "", "", "$c = function (): never { exit; };; call_user_func([$c, '__invoke'])"),
    ("P!", "function a(): never { exit; }", "", "$c = a(...);; call_user_func([$c, '__INVOKE'])"),
    ("P!", "function a(): never { exit; }", "Closure $c = a(...)", "call_user_func([$c, '__invoke'])"),
    ("P!", "function a(): never { exit; }", "Closure $c = a(...)", "$f = [$c, '__invoke'];; $f()"),
    ("P!", "function a(): never { exit; }", "", "call_user_func([a(...), '__invoke'])"),
    ("P!", "class O {}", "", "$c = function (): never { exit; };; call_user_func([$c, 'call'], new O)"),
    ("P!", "function a(): never { exit; }", "$c = a(...)", "[$c, '__invoke']()"),
    ("D", "function a(): never { exit; } function b() {}", "", "$c = b(...);; call_user_func([$c, '__invoke'])"),
    ("D", "function a(): never { exit; } class O {}", "", "$c = function () {};; $c->call(new O)"),
    // A callable taken from a member is a value the walk does not hold the target of: open.
    ("P!", "class K { function m(): never { exit; } }", "", "$f = (new K)->m(...);; $f()"),
    ("P", "class K { function m() {} } class Z { function m(): never { exit; } }", "", "$f = (new K)->m(...);; $f()"),
    ("P", "class K { static function m() {} } class Z { function m(): never { exit; } }", "", "$f = K::m(...);; $f()"),
    // So is a pair the walk holds no value of, once it is a variable's.
    ("P!", "class K { function m(): never { exit; } }", "K $o = new K", "$f = [$o, 'm'];; $f()"),
    ("P", "class K { function m() {} } class Z { function m(): never { exit; } }", "K $o = new K", "$f = [$o, 'm'];; $f()"),
    // `[$x, 'm']` with `$x` a class's name.
    ("P!", "class K { static function __callStatic($n, $a): never { exit; } }", "$c = 'K'", "call_user_func([$c, 'm'])"),
];

#[test]
fn an_entry_of_its_own_asks_what_php_runs() {
    all_alone(OWN_ENTRIES);
}

/// ADR-0109 §2.1's axes, a class of cells to a row: what the receiver is, how the member is
/// declared, where the word is, and what stands beside it in the type.
const MATRIX: &[Alone] = &[
    // The receiver: a class of one declaration, exactly it and at least it.
    ("P!", "class N { function m(): never { exit; } }", "", "(new N)->m()"),
    ("P!", "class N { function m(): never { exit; } }", "N $o = new N", "$o->m()"),
    ("D", "class R { function m() {} } class Z { function m(): never { exit; } }", "", "(new R)->m()"),
    ("D", "class R { function m() {} } class Z { function m(): never { exit; } }", "R $o = new R", "$o->m()"),
    // A class declared twice, or known by an alias alone: open.
    ("P!", "if (PHP_VERSION_ID > 1) { class K { function m(): never { exit; } } } else { class K { function m() {} } }", "K $o = new K", "$o->m()"),
    ("P", "if (PHP_VERSION_ID > 1) { class K { function m() {} } } else { class K { function m() { return 1; } } } class Z { function m(): never { exit; } }", "K $o = new K", "$o->m()"),
    ("D", "if (PHP_VERSION_ID > 1) { class K { function m() {} } } else { class K { function m() { return 1; } } } class Z { function q(): never { exit; } }", "K $o = new K", "$o->m()"),
    ("P!", "class N { function m(): never { exit; } } class_alias('N', 'Al');", "Al $o = new N", "$o->m()"),
    ("P!", "if (PHP_VERSION_ID > 1) { abstract class Up { /** @return never */ abstract function m(); } } else { abstract class Up {} } class K extends Up { function m() { exit; } }", "K $o = new K", "$o->m()"),
    // The engine's: its two are asked by the constant, whatever the project declares.
    ("P!", "", "Iterator $i = new EmptyIterator", "$x = $i->current()"),
    ("P!", "", "Iterator $i = new EmptyIterator", "$x = $i->key()"),
    ("P!", "", "Traversable $i = new EmptyIterator", "$x = $i->key()"),
    ("P!", "", "$i = new EmptyIterator", "$x = $i->key()"),
    ("P!", "", "ArrayIterator|EmptyIterator $i = new EmptyIterator", "$x = $i->key()"),
    ("P!", "class Y { function q(): never { exit; } }", "Iterator $i = new EmptyIterator", "$x = $i->current()"),
    ("P", "", "Iterator $i = new ArrayIterator([1])", "$x = $i->current()"),
    ("D", "", "Iterator $i = new ArrayIterator([1])", "$x = $i->valid()"),
    ("D", "", "ArrayIterator $i = new ArrayIterator([1])", "$x = $i->current()"),
    ("D", "class Cn { function count(): never { exit; } }", "", "$d = new ArrayObject;; $x = $d->count()"),
    // A `@mixin` is not followed: past one, the names answer.
    ("P!", "class N { function m(): never { exit; } } /** @mixin N */ class K { function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class N { function m(): never { exit; } } /** @phpstan-mixin N */ class K { function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class N { function m(): never { exit; } } /** @psalm-mixin N */ class K { function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class N { function m(): never { exit; } } /** @mixin N */ abstract class Up { function __call($n, $a) { (new N)->$n(); } } class K extends Up {}", "K $o = new K", "$o->m()"),
    ("P!", "class N { function m(): never { exit; } } /** @mixin N */ trait T {} class K { use T; function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class N { function m(): never { exit; } } /** @mixin N */ interface J {} class K implements J { function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class G { function __call($n, $a): never { exit; } } /** @mixin G */ class K { function __call($n, $a) { (new G)->$n(); } }", "", "(new K)->m()"),
    ("P!", "class N0 {} class N extends N0 { function m(): never { exit; } } /** @mixin N0 */ class K { function __call($n, $a) { (new N)->$n(); } }", "", "(new K)->m()"),
    ("P", "class Z { function m(): never { exit; } } class R { function m() {} } /** @mixin R */ class K { function __call($n, $a) { (new R)->$n(); } }", "", "(new K)->m()"),
    ("D", "class Z { function q(): never { exit; } } class R { function m() {} } /** @mixin R */ class K { function __call($n, $a) { (new R)->$n(); } }", "", "(new K)->m()"),
    ("D", "class Z { function m(): never { exit; } } class R { function m() {} } /** @mixin R */ class K { function m() {} }", "", "(new K)->m()"),
    // An anonymous class, an enum's case.
    ("P!", "", "", "$o = new class { function m(): never { exit; } };; $o->m()"),
    ("P", "class Z { function m(): never { exit; } }", "", "$o = new class { function m() {} };; $o->m()"),
    ("P!", "enum E { case A; function m(): never { exit; } }", "E $o = E::A", "$o->m()"),
    ("P!", "enum E { case A; function m(): never { exit; } }", "", "$o = E::A;; $o->m()"),
    ("P", "enum E { case A; function m() {} } class Z { function m(): never { exit; } }", "E $o = E::A", "$o->m()"),
    // `$this`, `self`, `static`, `parent`, with the word on the member, below it and above it.
    ("P!", "class A { function m(): never { exit; } HOST }", "", "$this->m()"),
    ("P!", "class A { function m() {} HOST } class B extends A { function m(): never { exit; } }", "", "$this->m()"),
    ("P!", "class A { static function m() {} HOST } class B extends A { static function m(): never { exit; } }", "", "static::m()"),
    ("D", "class A { static function m() {} HOST } class B extends A { static function m(): never { exit; } }", "", "self::m()"),
    ("P!", "class Up { /** @return never */ static function m() { exit; } } class A extends Up { /** @return int */ static function m() { return 1; } HOST }", "", "parent::m()"),
    ("D", "class Up { static function m() {} } class A extends Up { static function m(): never { exit; } HOST }", "", "parent::m()"),
    ("P!", "class Up { /** @return never */ function m() { exit; } } class A extends Up { function m() { exit; } HOST }", "", "$this->m()"),
    ("D", "class Up { /** @return never */ function m() { exit; } } class A extends Up { /** @return int */ function m() { return 1; } HOST }", "", "$this->m()"),
    // A method a trait gives, under its own name and another; one the class writes again.
    ("P!", "trait T { function m(): never { exit; } } class K { use T; }", "", "(new K)->m()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { s as h; } }", "", "(new K)->h()"),
    ("P!", "trait T { function s(): never { exit; } } class K { use T { T::s as public h; } }", "K $o = new K", "$o->h()"),
    ("P!", "trait T { function s(): never { exit; } } trait U { use T { s as h; } } class K { use U { h as i; } }", "", "(new K)->i()"),
    ("P!", "trait T { function s(): never { exit; } }", "", "$o = new class { use T { s as h; } };; $o->h()"),
    ("D", "trait T { function s() {} function n(): never { exit; } } class K { use T { s as h; } }", "", "(new K)->h()"),
    ("D", "trait T { function s() {} } class K { use T { s as h; } function m() {} } class Z { function m(): never { exit; } }", "", "(new K)->m()"),
    ("D", "trait T { function s() {} } class K { use T { s as h; } } class Z { /** @return never */ function __construct() { exit; } }", "", "new K"),
    // A private or protected method the call may not reach: PHP runs the magic one.
    ("P!", "class K { private function m() {} function __call($n, $a): never { exit; } }", "K $o = new K", "$o->m()"),
    ("P!", "class K { protected function m() {} function __call($n, $a): never { exit; } }", "K $o = new K", "$o->m()"),
    ("P!", "class K { protected function m() {} /** @return never */ function __call($n, $a) { exit; } }", "", "(new K)->m()"),
    ("P!", "class K { private static function m() {} static function __callStatic($n, $a): never { exit; } }", "", "K::m()"),
    ("P!", "class K { protected static function m() {} static function __callStatic($n, $a): never { exit; } }", "", "K::m()"),
    ("P!", "class K { protected function m() {} function __call($n, $a): never { exit; } }", "", "call_user_func([new K, 'm'])"),
    ("P!", "class K { private function m() {} function __call($n, $a): never { exit; } } class A { HOST }", "K $o = new K", "$o->m()"),
    ("P!", "class K { private function m() {} function __call($n, $a): never { exit; } } class A extends K { HOST }", "", "$this->m()"),
    ("D", "class K { private function m(): never { exit; } function __call($n, $a) { return 1; } }", "K $o = new K", "$o->m()"),
    ("D", "class K { protected function m(): never { exit; } function __call($n, $a) { return 1; } }", "K $o = new K", "$o->m()"),
    ("D", "class A { private function m() {} function __call($n, $a): never { exit; } HOST }", "", "$this->m()"),
    ("D", "class K { protected function m() {} function __call($n, $a): never { exit; } } class A extends K { HOST }", "", "$this->m()"),
    ("P!", "class Up { protected function m() {} } class X extends Up { protected function m(): never { exit; } } class A extends Up { HOST }", "X $o = new X", "$o->m()"),
    ("P!", "class A { protected function m() {} HOST } class X extends A { protected function m(): never { exit; } }", "X $o = new X", "$o->m()"),
    ("P!", "class K { protected function m(): never { exit; } } class A extends K { function k() { return function ($o) { $o->m(); }; } HOST }", "", "$this->k()(new K)"),
    // None of the name: the magic method, where there is one.
    ("P!", "class K { function __call($n, $a): never { exit; } }", "K $o = new K", "$o->m()"),
    ("P!", "class Up { function __call($n, $a) {} } class K extends Up { function __call($n, $a): never { exit; } }", "Up $o = new K", "$o->m()"),
    ("P!", "/** @method int m() */ class K { function __call($n, $a): never { exit; } }", "", "(new K)->m()"),
    ("D", "class K { function __call($n, $a) {} } class Z { function m(): never { exit; } }", "K $o = new K", "$o->m()"),
    ("D", "class K { function __call($n, $a) {} } class Z { function __call($n, $a): never { exit; } }", "", "(new K)->m()"),
    // The arms: each is asked by itself, and by the class the call is in.
    ("P!", "class R { function m() {} } class N { function m(): never { exit; } }", "R|N $o = new N", "$o->m()"),
    ("P!", "class R { function m() {} } class N { function m(): never { exit; } }", "?N $o = new N", "$o?->m()"),
    ("P!", "class R { function m() {} } class N { function m(): never { exit; } }", "null|R|N $o = new N", "$o?->m()"),
    ("D", "class R { function m() {} } class S { function m() {} } class Z { function m(): never { exit; } }", "R|S $o = new S", "$o->m()"),
    ("D", "class R { function m() {} } class Z { function m(): never { exit; } }", "?R $o = new R", "$o?->m()"),
    ("P!", "interface I {} interface J { /** @return never */ function m(); } class K implements I, J { function m() { exit; } }", "I&J $o = new K", "$o->m()"),
    ("P!", "interface I {} interface J { function m(); } class K implements I, J { function m(): never { exit; } }", "I&J $o = new K", "$o->m()"),
    ("D", "interface I {} interface J { function m(); } class K implements I, J { function m() {} } class Z { function m(): never { exit; } }", "I&J $o = new K", "$o->m()"),
    ("P!", "class A { private function m() {} HOST } class N { function m(): never { exit; } }", "A|N $o = new N", "$o->m()"),
    ("P!", "class A { private function m() {} HOST } class N { function m(): never { exit; } }", "A|null|N $o = new N", "$o?->m()"),
    ("P!", "class A { private static function m() {} HOST } class N { function m(): never { exit; } }", "A|N $o = new N", "$o->m()"),
    ("P!", "class A { private function m() {} HOST } class G { function __call($n, $a): never { exit; } }", "A|G $o = new G", "$o->m()"),
    ("P!", "class A { private function m() {} HOST } class D2 { private function m() {} function __call($n, $a): never { exit; } }", "A|D2 $o = new D2", "$o->m()"),
    ("P!", "interface I {} class A implements I { private function m() {} HOST } class N implements I { function m(): never { exit; } }", "I $o = new N", "$o->m()"),
    ("P!", "interface I {} class A implements I { private function m(): never { exit; } HOST }", "I $o = new A", "$o->m()"),
    ("D", "class A { private function m() {} HOST } class R { function m() {} } class Z { function m(): never { exit; } }", "A|R $o = new R", "$o->m()"),
    ("D", "class A { private function m() {} HOST } class B extends A { function m(): never { exit; } }", "A|B $o = new B", "$o->m()"),
    ("D", "class A { private function m() {} HOST } class B extends A { function m(): never { exit; } }", "", "call_user_func([$this, 'm'])"),
    // A value known by a callable type is open, whatever return the type writes.
    ("P!", "function a(): never { exit; } /** @param callable(): int $f */", "callable $f = 'a'", "$f()"),
    ("P!", "function a(): never { exit; } /** @param callable(): mixed $f */", "callable $f = 'a'", "$f()"),
    ("P!", "function a(): never { exit; } /** @param Closure(): bool $f */", "Closure $f = a(...)", "$f()"),
    ("P!", "function a(): never { exit; } /** @param callable(): (never|null) $f */", "callable $f = 'a'", "$f()"),
    ("P!", "function a(): never { exit; } /** @return Closure(): int */ function mk() { return a(...); }", "", "$f = mk();; $f()"),
    ("P!", "function a(): never { exit; } class V { function __invoke() {} }", "callable|V $f = a(...)", "$f()"),
    ("D", "class V { function __invoke() {} } class W { function __invoke(): never { exit; } }", "V $f = new V", "$f()"),
    // A value that calls the callable it is given.
    ("P!", "function a(): never { exit; }", "", "call_user_func('call_user_func', 'a')"),
    ("P!", "function a(): never { exit; }", "", "$f = 'call_user_func';; $f('a')"),
    ("P!", "function a(): never { exit; }", "", "$f = call_user_func(...);; $f('a')"),
    // A docblock that is wrong about the class of what a function returns, whose body the
    // walk reads for its summary (issue #1174); and where the body says nothing either.
    ("P!", "class R { function m() {} } class N { function m(): never { exit; } } /** @return R */ function mk() { return new N; }", "", "$o = mk();; $o->m()"),
    ("D!", "class R { function m() {} } class N { function m(): never { exit; } } /** @return R */ function mk() { return $GLOBALS['n']; }", "", "$o = mk();; $o->m()"),
];

#[test]
fn a_closed_arm_is_asked_and_an_open_one_is_marked() {
    all_alone(MATRIX);
}

/// The rest of ADR-0109 §2.1's limits, each with nothing else to answer for it.
const ALONE_LIMITS: &[Alone] = &[
    // Nothing says `never`: the callee is one that says nothing.
    ("D!", "function nv() { exit; }", "", "nv()"),
    ("D!", "function a(): never { exit; }", "", "$f = fn () => a();; $f()"),
    ("D!", "function nv() { exit; }", "callable $f = 'nv'", "$f()"),
    ("D!", "", "callable $f = 'exit'", "$f()"),
    ("D!", "", "", "$x = intdiv(1, 0)"),
    // An alias another class-like declares.
    ("D!", "/** @phpstan-type Nv never */ class Al {} /** @phpstan-import-type Nv from Al */ class Im { /** @return Nv */ function al() { exit; } }", "", "(new Im)->al()"),
    // A callback another function runs, and a method the engine calls.
    ("D!", "function a(): never { exit; }", "", "$q = [1, 2];; $x = usort($q, 'a')"),
    ("D!", "class S { function __toString(): never { exit; } }", "S $s = new S", "$x = 'x' . $s"),
    ("D!", "class It implements IteratorAggregate { function getIterator(): never { exit; } }", "It $i = new It", "$x = [...$i]"),
    // A callee held as a value that is the engine's, with no `never` in the project.
    ("D!", "", "", "$f = (new EmptyIterator)->current(...);; $f()"),
    // A body that runs for another reason than a call: a default, a generator's, a property hook.
    ("D!", "class Ct { /** @return never */ function __construct() { exit; } } function g($x = new Ct) {}", "", "g()"),
    ("D!", "function a(): never { exit; } function g() { a(); yield 1; }", "", "foreach (g() as $_) {}"),
    ("D!", "function a(): never { exit; } class H { public int $p { get { a(); } } }", "H $o = new H", "$x = $o->p"),
    // A call PHP refuses: no such method, or one the call may not reach, and no magic one.
    ("D!", "class K {} class Z { function m(): never { exit; } }", "K $o = new K", "$o->m()"),
    ("D!", "class K { private function m() {} } class Z { function m(): never { exit; } }", "K $o = new K", "$o->m()"),
];

#[test]
fn a_callee_that_says_nothing_is_a_limit() {
    all_alone(ALONE_LIMITS);
}

/// A docblock is not enforced: what follows a call it is wrong about is walked and reported.
#[test]
fn a_lying_docblock_prunes_and_silences_nothing() {
    let lies = "
        /** @return never */ function lies() {}
        class L {
            /** @return never */ public function __construct() {}
            /** @return never */ public static function s() {}
            /** @return never */ public function m() {}
            /** @return never */ public function __invoke() {}
        }
        class M extends L { public function m() {} }
        function f(int $v, L $l, $u): void { CALL; $n = 5; takesString($n); takesString($v); }";
    for call in [
        "lies()", "L::s()", "$l->m()", "(new M())->m()", "$u->m()", "$l()", "new L()",
        "$g = lies(...); $g()", "$g = /** @return never */ function () {}; $g()", "lies(...)()",
        "call_user_func('lies')",
    ] {
        let found = strict(&lies.replace("CALL", call));
        let ids: Vec<_> = found.iter().map(|d| d.id).collect();
        assert_eq!(ids, [ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID], "{call}: {found:?}");
    }
}
