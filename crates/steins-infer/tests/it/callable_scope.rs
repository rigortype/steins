//! Which `$this` and which scope a method call finds, for the written call and each callable
//! value. Every row was run on PHP 8.6.1 with no ini file.

use steins_infer::{Folder, check_with};
use steins_syntax::{ArgValue, SourceTree};

struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
}

const MISSING: &str = "call.undefined-method";
const HIDDEN: &str = "call.inaccessible-method";

/// The absence and visibility findings of each line of `rows` that is `(line, expected)`, the
/// line put in `source` at `%`.
fn check_rows(source: &str, rows: &[(&str, &[&str])]) {
    for (row, expected) in rows {
        let src = source.replace('%', row);
        let tree = SourceTree::parse(&src);
        assert!(tree.parse_errors().is_empty(), "{src}: {:?}", tree.parse_errors());
        let found: Vec<_> = check_with(&tree, tree.functions(), "t.php", &mut Boot)
            .into_iter()
            .map(|d| d.id)
            .filter(|id| [MISSING, HIDDEN].contains(id))
            .collect();
        assert_eq!(&found, expected, "{row}");
    }
}

/// A `C::m()` that finds no method, or a hidden one, runs the `__call` of `C` where `$this` is
/// a `C`. A class held by a value finds no `$this`.
#[test]
fn a_static_call_finds_the_call_magic_of_this() {
    let source = "<?php
class A { % }
class C extends A {
    public function __call($n, $a) { return 1; }
    private static function hid() { return 1; }
}
class P {}
class Q extends P { public function __call($n, $a) { return 1; } }
";
    check_rows(source, &[
        ("function t() { C::zap(); }", &[]),
        ("function t() { return C::zap(); }", &[]),
        ("function t() { echo C::zap(); }", &[]),
        ("function t() { $f = C::zap(...); $f(); }", &[]),
        ("function t() { 'C::zap'(); }", &[]),
        ("function t() { ('C' . '::zap')(); }", &[]),
        ("function t() { C::hid(); }", &[]),
        ("function t() { 'C::hid'(); }", &[]),
        ("function t() { (function () { C::zap(); })(); }", &[]),
        ("function t() { (static function () { C::zap(); })(); }", &[MISSING]),
        ("function t() { (fn () => C::zap())(); }", &[]),
        ("function t() { (static fn () => C::zap())(); }", &[MISSING]),
        ("function t() { $h = function () { C::zap(); }; $h(); }", &[]),
        ("function t() { $h = static function () { C::zap(); }; $h(); }", &[MISSING]),
        ("function t() { $h = function () { 'C::zap'(); }; $h(); }", &[]),
        ("function t() { $h = static function () { 'C::zap'(); }; $h(); }", &[MISSING]),
        // The inner closure holds no `$this` until it is bound: `$k->call(new C)` runs.
        ("function t() { (static function () { $k = function () { C::zap(); }; $k->call(new C); })(); }", &[]),
        ("function t() { $f = 'C::zap'; $f(); }", &[MISSING]),
        ("function t() { $f = ['C', 'zap']; $f(); }", &[MISSING]),
        ("function t() { ['C', 'zap'](); }", &[MISSING]),
        ("function t() { [C::class, 'zap'](); }", &[MISSING]),
        ("function t() { $f = 'C::hid'; $f(); }", &[HIDDEN]),
        ("function t() { [C::class, 'hid'](); }", &[HIDDEN]),
        // No `$this`, or one that is no `C`.
        ("static function t() { C::zap(); }", &[MISSING]),
        ("static function t() { 'C::zap'(); }", &[MISSING]),
        ("static function t() { C::hid(); }", &[HIDDEN]),
        ("} function t() { C::zap(); } class A2 {", &[MISSING]),
        ("} class U { function t() { C::zap(); }", &[MISSING]),
        ("} class U { function t() { 'C::zap'(); C::hid(); }", &[MISSING, HIDDEN]),
        // The `__call` is the named class's, not the object's.
        ("} class R extends Q { function t() { P::zap(); }", &[MISSING]),
        ("} class R extends Q { function t() { Q::zap(); }", &[]),
    ]);
}

/// A private method of the calling scope runs on any object of that class, whatever a subclass
/// declares under the name.
#[test]
fn the_private_method_of_the_scope_wins() {
    let source = "<?php
class A { private function m() { return 1; } private static function s() { return 1; } % }
class B extends A { private function m() { return 2; } private static function s() { return 2; } }
class D extends A {}
class U { private function m() { return 3; } }
";
    check_rows(source, &[
        ("static function t() { $o = new B; $o->m(); }", &[]),
        ("static function t() { $o = new B; return $o->m(); }", &[]),
        ("static function t() { $o = new B; [$o, 'm'](); }", &[]),
        ("static function t() { $o = new B; $f = [$o, 'm']; $f(); }", &[]),
        ("static function t() { $o = new B; $f = $o->m(...); $f(); }", &[]),
        ("static function t() { $o = new B; $o->s(); }", &[]),
        ("static function t() { $o = new D; $o->m(); }", &[]),
        ("static function t() { (new B)->m(); }", &[]),
        ("function t() { $o = new B; $f = [$o, 'M']; $f(); }", &[]),
        // A static call looks in the named class alone.
        ("static function t() { B::s(); }", &[HIDDEN]),
        ("static function t() { [B::class, 's'](); }", &[HIDDEN]),
        // The scope is no ancestor of the object's class, or has no private `m`.
        ("static function t() { $o = new U; $o->m(); }", &[HIDDEN]),
        ("static function t() { $o = new U; $f = [$o, 'm']; $f(); }", &[HIDDEN]),
        ("} class V { static function t() { $o = new B; $o->m(); }", &[HIDDEN]),
        ("} class V extends A { static function t() { $o = new B; $o->m(); }", &[HIDDEN]),
        ("} function t() { $o = new B; $o->m(); } class W {", &[HIDDEN]),
    ]);
}
