//! #1154 A4 (issue #1213): a binding descent binds the callee's **literal defaults**
//! for the parameters a positional call omits, once a supplied argument is bound.
//!
//! Every row was run on PHP 8.6.0 (`PHP_INI_SCAN_DIR=/nonexistent`, strict types); a
//! row's comment quotes the outcome. A `TypeError` row must report
//! `type.argument-mismatch`, an `OK` row must not. The possibly grade
//! (`type.maybe-argument-mismatch`, a strict-tier floor over the declared `string|int`
//! return) is not read here: this slice moves it only by upgrading it where the
//! default pins the value, and the corpus A/B classifies that.
//!
//! The prelude is the witness table's: `formatPair(string, int, string = "!"): string`,
//! `takesInt(int)`, `takesFloat(float)`.

use steins_infer::{Diagnostic, ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID, check};
use steins_syntax::SourceTree;

const PRELUDE: &str = "<?php\ndeclare(strict_types=1);\n\
    function formatPair(string $prefix, int $value, string $suffix = \"!\"): string \
    { return $prefix . $value . $suffix; }\n\
    function takesInt(int $value): void {}\n\
    function takesFloat(float $x): void {}\n";

fn definite(body: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(&format!("{PRELUDE}{body}\n"));
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php").into_iter().filter(|d| d.id == ID).collect()
}

/// One `type.argument-mismatch` on `takesInt`'s argument.
fn reports(body: &str) {
    let ds = definite(body);
    assert_eq!(ds.len(), 1, "expected one finding for:\n{body}\ngot {ds:?}");
    assert_eq!(ds[0].id, ID, "wrong id for:\n{body}\ngot {ds:?}");
}

fn silent(body: &str) {
    let ds = definite(body);
    assert!(ds.is_empty(), "expected silence for:\n{body}\ngot {ds:?}");
}

// The witness rows of #1213 (table A, A4).

/// `q10`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn q10_direct_call_in_argument_position() {
    reports(r#"takesInt(formatPair("id:", 42));"#);
}

/// `q11`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn q11_assigned_result() {
    reports(r#"$r = formatPair("id:", 42); takesInt($r);"#);
}

/// `q12`: PHP 8.6: OK
#[test]
fn q12_int_default_stays_int() {
    silent(r#"function opt(int $a, int $b = 5): int { return $a + $b; } takesInt(opt(1));"#);
}

/// `q13`: PHP 8.6: OK
#[test]
fn q13_constant_expression_default_is_not_bound() {
    silent(
        r#"function eol(int $a, string $s = PHP_EOL): string|int { return $s === "zzz" ? "s" : $a; }
takesInt(eol(1));"#,
    );
}

/// `q14`: PHP 8.6: OK
#[test]
fn q14_false_default_picks_the_int_arm() {
    silent(
        r#"function flag(int $a, bool $asString = false): string|int { return $asString ? "s" : $a; }
takesInt(flag(1));"#,
    );
}

/// `q15`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn q15_supplied_true_still_reports() {
    reports(
        r#"function flag(int $a, bool $asString = false): string|int { return $asString ? "s" : $a; }
takesInt(flag(1, true));"#,
    );
}

/// `q16`: PHP 8.6: OK
#[test]
fn q16_int_default_coerces_to_float() {
    silent(r#"function fl(int $a, float $f = 1): float { return $f; } takesFloat(fl(1));"#);
}

/// `q17`: PHP 8.6: OK
#[test]
fn q17_null_default() {
    silent(
        r#"function nd(int $a, ?string $s = null): int { return $s === null ? $a : 0; }
takesInt(nd(1));"#,
    );
}

/// `q18`: PHP 8.6: OK
#[test]
fn q18_empty_array_default() {
    silent(
        r#"function arr(int $a, array $o = []): int { return $o === [] ? $a : 0; }
takesInt(arr(1));"#,
    );
}

// Stay-silent and boundary rows of this slice.

/// `m01`: PHP 8.6: OK
#[test]
fn m01_self_constant_default_is_not_bound() {
    silent(
        r#"class K { const X = 5;
public static function m(int $a, int $b = self::X): string|int { return $b === 5 ? $a : "s"; } }
takesInt(K::m(1));"#,
    );
}

/// `m02`: PHP 8.6: OK
#[test]
fn m02_new_in_initializer_default_is_not_bound() {
    silent(
        r#"class C {}
function nw(int $a, ?C $c = new C): string|int { return $c instanceof C ? $a : "s"; }
takesInt(nw(1));"#,
    );
}

/// `m03`: PHP 8.6: OK
#[test]
fn m03_global_constant_default_is_not_bound() {
    silent(
        r#"const LIM = 5;
function cn(int $a, int $b = LIM): string|int { return $b === 5 ? $a : "s"; }
takesInt(cn(1));"#,
    );
}

/// `m04`: PHP 8.6: OK
#[test]
fn m04_by_ref_default_is_not_bound() {
    silent(
        r#"function br(int $a, int &$n = 0): string|int { $n = 1;
return $n === 0 ? "s" : $a; }
takesInt(br(1));"#,
    );
}

/// `m05`: PHP 8.6: OK
#[test]
fn m05_by_ref_supplied_declines() {
    silent(
        r#"function br2(int $a, int &$n = 0): string|int { return $n === 0 ? "s" : $a; }
$z = 1;
takesInt(br2(1, $z));"#,
    );
}

/// `m06`: PHP 8.6: OK
#[test]
fn m06_variadic_is_not_bound() {
    silent(
        r#"function va(int $a, int ...$r): string|int { return count($r) > 0 ? "s" : $a; }
takesInt(va(1));"#,
    );
}

/// `m07`: PHP 8.6: OK
#[test]
fn m07_constructor_default_picks_other_branch() {
    silent(
        r#"class Cd { public string|int $v;
public function __construct(public int $a, bool $s = false) { $this->v = $s ? "s" : $a; } }
$o = new Cd(1);
takesInt($o->v);"#,
    );
}

/// `m08`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn m08_constructor_literal_default_reaches_the_property() {
    reports(
        r#"class Cs { public string|int $s;
    public function __construct(public int $a, string|int $x = "x") { $this->s = $x; } }
$o = new Cs(1); takesInt($o->s);"#,
    );
}

/// `m09`: PHP 8.6: OK
#[test]
fn m09_other_branch_live_default_picks_int() {
    silent(
        r#"function sw(int $a, int $mode = 0): string|int { if ($mode === 1) { return "s"; }
return $a; }
takesInt(sw(1));"#,
    );
}

/// `m10`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn m10_other_branch_live_supplied_reports() {
    reports(
        r#"function sw(int $a, int $mode = 0): string|int { if ($mode === 1) { return "s"; }
return $a; }
takesInt(sw(1, 1));"#,
    );
}

/// `m11`: PHP 8.6: OK
#[test]
fn m11_named_argument_declines_in_argument_position() {
    silent(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
takesInt(sk(1, c: 6));"#,
    );
}

/// `m12`: PHP 8.6: OK
#[test]
fn m12_named_argument_declines_assigned() {
    silent(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
$r = sk(1, c: 6);
takesInt($r);"#,
    );
}

/// `m13`: PHP 8.6: OK
#[test]
fn m13_spread_declines() {
    silent(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
$args = [1, "y", 6];
takesInt(sk(...$args));"#,
    );
}

/// `m14`: PHP 8.6: OK
#[test]
fn m14_all_supplied_assigned() {
    silent(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
$r = sk(1, "y", 6);
takesInt($r);"#,
    );
}

/// `m15`: PHP 8.6: OK
#[test]
fn m15_all_supplied_in_argument_position() {
    silent(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
takesInt(sk(1, "y", 6));"#,
    );
}

/// `m16`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn m16_later_default_reports() {
    reports(
        r#"function sk(int $a, string $b = "x", int $c = 5): string|int { return $c === 5 ? "s" : $a; }
takesInt(sk(1));"#,
    );
}

/// `m17`: PHP 8.6: OK
#[test]
fn m17_method_default_picks_int() {
    silent(
        r#"class Mm { public function m(int $a, bool $s = false): string|int { return $s ? "s" : $a; } }
$k = new Mm;
takesInt($k->m(1));"#,
    );
}

/// `m18`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn m18_method_supplied_true_reports() {
    reports(
        r#"class Mm { public function m(int $a, bool $s = false): string|int { return $s ? "s" : $a; } }
$k = new Mm;
takesInt($k->m(1, true));"#,
    );
}

/// `m19`: PHP 8.6: TypeError: takesInt(): Argument #1 ($value) must be of type int, string given
#[test]
fn m19_method_string_default_reports() {
    reports(
        r#"class Mm { public function m(int $a, string $s = "x"): string|int { return $s; } }
$k = new Mm;
takesInt($k->m(1));"#,
    );
}

/// `m20`: PHP 8.6: Deprecated: ni(): Implicitly marking parameter $b as nullable is deprecated, the explicit nullable type must be used instead
#[test]
fn m20_implicit_nullable_default() {
    silent(
        r#"function ni(int $a, int $b = null): int { return $b === null ? $a : 0; }
takesInt(ni(1));"#,
    );
}

/// `m21`: PHP 8.6: OK
#[test]
fn m21_negative_literal_default() {
    silent(
        r#"function neg(int $a, int $b = -1): string|int { return $b < 0 ? $a : "s"; }
takesInt(neg(1));"#,
    );
}

/// `m22`: PHP 8.6: OK
#[test]
fn m22_supplied_overrides_default() {
    silent(
        r#"function nstr(int $a, int $b = 5): string|int { return $b === 5 ? "s" : $a; }
takesInt(nstr(1, 6));"#,
    );
}

// Absence sentinels (architect ruling on #1213): a `null` default, and a `false` default
// of a type that is not exactly `bool`, mean "argument absent" and stay unbound.

const X_GUARDED: &str = r#"class Enc {
    private function build(object $parent, mixed $data, string $format, ?string $root = null): bool {
        if (!$parent->up) { return $this->append($parent, $data, $format, $root); }
        return $this->append($parent, $data, $format, 'data');
    }
    private function append(object $parent, mixed $data, string $format, string $name): bool {
        return true;
    }
"#;

/// `x3`: PHP 8.6: OK (`$node->up` is set, the guarded branch never runs). A `null` default
/// does not bind, so the omitted argument reports no definite finding; the possibly grade
/// stays.
#[test]
fn x3_null_default_behind_a_guard_stays_possible() {
    let body = format!(
        "{X_GUARDED}    public function select(object $node, mixed $val): bool \
         {{ return $this->build($node, $val, 'xml'); }}\n}}"
    );
    silent(&body);
    let maybe: Vec<Diagnostic> = {
        let tree = SourceTree::parse(&format!("{PRELUDE}{body}\n"));
        let functions = tree.functions().to_vec();
        check(&tree, &functions, "t.php")
            .into_iter()
            .filter(|d| d.id == TYPE_MAYBE_ARGUMENT_MISMATCH_ID)
            .collect()
    };
    assert_eq!(maybe.len(), 1, "the possibly grade stays: {maybe:?}");
}

/// `x2`: PHP 8.6: OK, and unchanged: an explicit `null` argument is a value and stays
/// definite (ADR-0031).
#[test]
fn x2_explicit_null_stays_definite() {
    let body = format!(
        "{X_GUARDED}    public function select(object $node, mixed $val): bool \
         {{ return $this->build($node, $val, 'xml', null); }}\n}}"
    );
    reports(&body);
}

/// `d2`: PHP 8.6: OK. `?Log $log = null` is "no logger"; the `call.on-null` use sits
/// behind the guard that correlates with the omission.
#[test]
fn d2_null_default_receiver_is_silent() {
    let src = r#"<?php
final class Log { public function info(string $m): void {} }
final class Svc {
    public bool $debug = false;
    public function run(string $tpl, ?Log $log = null, array $opts = [], int|false $limit = false): string {
        if ($this->debug) { $log->info($tpl); }
        if ($this->debug) { return $this->cut($tpl, $limit); }
        return $tpl;
    }
    private function cut(string $t, int $n): string { return $t; }
}
function caller(Svc $s): string { return $s->run('a'); }
"#;
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    let ds = check(&tree, &functions, "t.php");
    let bound: Vec<&Diagnostic> = ds
        .iter()
        .filter(|d| d.id == "call.on-null" || d.id == ID)
        .collect();
    assert!(bound.is_empty(), "expected no definite finding, got {bound:?}");
}

/// `d1s`: PHP 8.6: OK under strict types. `int|false $limit = false` is "no limit".
#[test]
fn d1s_false_default_of_a_union_is_silent() {
    silent(
        r#"final class Svc {
    public bool $debug = false;
    public function run(string $tpl, int|false $limit = false): string {
        if ($this->debug) { return $this->cut($tpl, $limit); }
        return $tpl;
    }
    private function cut(string $t, int $n): string { return $t; }
}
function caller(Svc $s): string { return $s->run('a'); }"#,
    );
}

/// An untyped `$x = false` is the same marker; a plain `bool $x = false` is a value
/// (`q14`) and `[]` binds (`q18`).
#[test]
fn untyped_false_default_is_silent() {
    silent(
        r#"function uf(int $a, $f = false): string|int { return $f ? "s" : $a; }
takesInt(uf(1));"#,
    );
}

// The argument frame (review of #1239): a callee that reads it can tell an omitted argument
// from a bound default, so nothing binds. And `''` is an absence sentinel for a string.

/// The definite `type.argument-mismatch` findings of a whole source (no prelude).
fn definite_of(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php").into_iter().filter(|d| d.id == ID).collect()
}

/// `t02b`: PHP 8.6: `c()` returns `a`; `func_num_args() > 1` is false on the omission.
#[test]
fn t02b_func_num_args_guard_binds_nothing() {
    let src = r#"<?php
function at(string $name, int $rev): string { return $name . '@' . $rev; }
function load(string $name, string $rev = ''): string {
    if (func_num_args() > 1) { return at($name, $rev); }
    return $name;
}
function c(): string { return load('a'); }
"#;
    let ds = definite_of(src);
    assert!(ds.is_empty(), "expected silence, got {ds:?}");
}

/// `t07`: PHP 8.6: the same through `count(func_get_args())`, written with a namespaced
/// fallback and in upper case.
#[test]
fn t07_func_get_args_guard_binds_nothing() {
    let src = r#"<?php
namespace N;
function at(string $name, int $rev): string { return $name . '@' . $rev; }
function load(string $name, string $rev = 'x'): string {
    $args = \FUNC_GET_ARGS();
    if (count($args) === 2) { return at($name, $rev); }
    return $name;
}
function c(): string { return load('a'); }
"#;
    let ds = definite_of(src);
    assert!(ds.is_empty(), "expected silence, got {ds:?}");
}

/// `func_get_arg` and `debug_backtrace` read the frame too; a method body is scanned alike.
#[test]
fn func_get_arg_and_debug_backtrace_bind_nothing() {
    for read in ["func_get_arg(1)", "debug_backtrace()[0]['args'][1]"] {
        let src = format!(
            "<?php\nfinal class R {{\n\
             public function load(string $name, string $rev = 'x'): string {{\n\
             if ({read} === 'x') {{ return $this->at($name, $rev); }}\n\
             return $name; }}\n\
             private function at(string $n, int $r): string {{ return $n; }}\n}}\n\
             function c(R $r): string {{ return $r->load('a'); }}\n"
        );
        let ds = definite_of(&src);
        assert!(ds.is_empty(), "expected silence for {read}, got {ds:?}");
    }
}

const T01: &str = r#"<?php
final class Repo {
    public bool $byRev = false;
    public function load(string $name, string $rev = ''): string {
        if ($this->byRev) { return $this->at($name, $rev); }
        return $name;
    }
    private function at(string $name, int $rev): string { return $name . '@' . $rev; }
}
"#;

/// `t01`: PHP 8.6 (weak mode): OK. `''` marks "no revision"; the flag guards its use.
#[test]
fn t01_empty_string_default_is_silent() {
    let ds = definite_of(&format!("{T01}function c(Repo $r): string {{ return $r->load('a'); }}\n"));
    assert!(ds.is_empty(), "expected silence, got {ds:?}");
}

/// `t01e`: an explicit `''` is a value and stays as base reports it (a definite finding).
#[test]
fn t01e_explicit_empty_string_is_unchanged() {
    let ds = definite_of(&format!("{T01}function c(Repo $r): string {{ return $r->load('a', ''); }}\n"));
    assert_eq!(ds.len(), 1, "expected the base's one finding, got {ds:?}");
}

/// `t05`: PHP 8.6: OK. The `''` marker reaching a typed contract behind a flag.
#[test]
fn t05_empty_string_marker_reaching_a_contract_is_silent() {
    let src = r#"<?php
final class B {
    public bool $on = false;
    public function run(string $s, string $n = ''): int {
        if ($this->on) { return $this->need($n); }
        return 1;
    }
    private function need(int $x): int { return $x; }
}
function c(B $b): int { return $b->run('x'); }
"#;
    let ds = definite_of(src);
    assert!(ds.is_empty(), "expected silence, got {ds:?}");
}

/// A non-empty string default of a `string` parameter still binds (`q10`'s `'!'`), and an
/// empty one of a `string|int` parameter is a value, not the marker.
#[test]
fn non_empty_and_union_string_defaults_bind() {
    reports(r#"function pre(int $a, string $s = "p"): string|int { return $s; } takesInt(pre(1));"#);
    reports(r#"function un(int $a, string|int $s = ""): string|int { return $s; } takesInt(un(1));"#);
}
