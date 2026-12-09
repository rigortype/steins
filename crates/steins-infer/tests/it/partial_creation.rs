//! Issue #1212 (#1154 A1): a partial application is judged where it is created. PHP 8.6
//! binds the written arguments when it builds the closure, so a missing function, too few
//! or too many arguments (the at-most rule a call does not have), an unknown named hole
//! and a bound argument of the wrong type throw at the creation site. One row per row of
//! witness table A that A1 owns; every PHP outcome was run on 8.6.0 with
//! `PHP_INI_SCAN_DIR=/nonexistent`, in a `strict_types=1` file.

use steins_infer::{
    CALL_TOO_FEW_ARGUMENTS_ID, CALL_TOO_MANY_ARGUMENTS_ID, CALL_UNDEFINED_FUNCTION_ID,
    CALL_UNKNOWN_NAMED_ARGUMENT_ID, Diagnostic, ID as TYPE_ARGUMENT_MISMATCH_ID, check_with,
};
use steins_syntax::SourceTree;

use crate::arity::Boot;

const TOO_MANY: &str = CALL_TOO_MANY_ARGUMENTS_ID;
const MISMATCH: &str = TYPE_ARGUMENT_MISMATCH_ID;
const TOO_FEW: &str = CALL_TOO_FEW_ARGUMENTS_ID;
const UNKNOWN: &str = CALL_UNKNOWN_NAMED_ARGUMENT_ID;
const UNDEFINED: &str = CALL_UNDEFINED_FUNCTION_ID;

/// The prelude of the witness runs. The body follows on line 11, one statement per line.
const PRELUDE: &str = r#"<?php
declare(strict_types=1);
function formatPair(string $prefix, int $value, string $suffix = "!"): string { return $prefix . $value . $suffix; }
function takesInt(int $value): void {}
function two(int $a, int $b): int { return $a + $b; }
function vari(int $a, string ...$rest): int { return $a; }
function loose($a, $b = 1) { return $a; }
function opt($a = 1, $b = 2, $c = 3) {}
function byref(array &$a, int $n): void { $a[] = $n; }
function nully(?int $a, int $b = 5): int { return $b; }
function mk(): array { return []; }
class K { const X = 'k'; }
class Q {
    public readonly array $ro;
    public array $hk { get => []; }
    public array $hs = [] { set(array $v) { $this->hs = $v; } }
}
abstract class AbsA { abstract public array $v { get; } }
function br(array &$a, int $n): void {}
function brv(int $a, array &...$r): void {}
function brm(int $a, array &$b = [], int ...$r): void {}
function dk(int $a, string $s = K::X, ?int $n = PHP_INT_MAX): void {}
$v = [];
"#;

/// The ids the creation judgement owns, with the line each sits on, in report order.
fn judged(body: &str) -> Vec<(u32, String)> {
    let src = format!("{PRELUDE}{body}\n");
    let tree = SourceTree::parse(&src);
    let found: Vec<Diagnostic> = check_with(&tree, &[], "test.php", &mut Boot::ready());
    found
        .into_iter()
        .filter(|d| [TOO_FEW, TOO_MANY, UNKNOWN, UNDEFINED, MISMATCH].contains(&d.id))
        .map(|d| (d.line, d.id.to_owned()))
        .collect()
}

/// A body of one statement reports exactly `want` (empty: silent), on its own line.
fn row(id: &str, body: &str, want: &[&str]) {
    let got = judged(body);
    let line = PRELUDE.lines().count() as u32 + 1;
    let expected: Vec<(u32, String)> = want.iter().map(|w| (line, (*w).to_owned())).collect();
    assert_eq!(got, expected, "{id}: {body}");
}

#[test]
fn bound_argument_types_report_at_creation() {
    row("p09", r#"$f = formatPair(123, ?);"#, &[MISMATCH]);
    row("p10", r#"$f = formatPair("a", "b", ?);"#, &[MISMATCH]);
    row("p38", r#"$n = null; $f = formatPair($n, ?);"#, &[MISMATCH]);
    row("named", r#"$f = formatPair(?, value: "x");"#, &[MISMATCH]);
    row("named-hole", r#"$f = formatPair(value: "x", prefix: ?);"#, &[MISMATCH]);
    row("rest", r#"$f = two(b: "a", ...);"#, &[MISMATCH]);
    row("rest-positional", r#"$f = formatPair(1, ...);"#, &[MISMATCH]);
    row("fqn", r#"$f = \formatPair(123, ?);"#, &[MISMATCH]);
}

#[test]
fn a_hole_is_no_value() {
    row("hole-only", r#"$f = formatPair(?, ?);"#, &[]);
    row("hole-wrong-slot", r#"$f = formatPair(?, 5);"#, &[]);
    row("hole-named", r#"$f = formatPair(value: 7, prefix: ?);"#, &[]);
    // An optional parameter takes its own default; a bound argument is the only value.
    row("p20", r#"$f = formatPair(?, 5);"#, &[]);
    row("implicit-null", r#"$f = nully(null, ?);"#, &[]);
}

#[test]
fn too_few_arguments_report_at_creation() {
    row("p11", r#"$f = formatPair(?);"#, &[TOO_FEW]);
    row("named-missing", r#"$f = two(b: ?);"#, &[TOO_FEW]);
    row("named-bound-missing", r#"$f = formatPair(prefix: "a", suffix: ?);"#, &[TOO_FEW]);
    row("untyped", r#"$f = loose(b: ?);"#, &[TOO_FEW]);
    row("bound-short", r#"$f = formatPair("a", suffix: ?);"#, &[TOO_FEW]);
}

#[test]
fn a_rest_leaves_the_remaining_parameters_to_the_closure() {
    row("p06", r#"$f = formatPair("id:", ...);"#, &[]);
    row("rest-named", r#"$f = two(b: ?, ...);"#, &[]);
    row("rest-all", r#"$f = two(1, 2, ...);"#, &[]);
    row("rest-required", r#"$f = two(1, ...);"#, &[]);
    row("rest-mixed", r#"$f = two(1, b: 2, ...);"#, &[]);
    row("rest-holes", r#"$f = two(?, ?, ...);"#, &[]);
}

#[test]
fn too_many_arguments_report_at_creation() {
    row("p12", r#"$f = formatPair(?, ?, ?, ?);"#, &[TOO_MANY]);
    row("p13", r#"$f = formatPair("a", 1, "c", "d", ?);"#, &[TOO_MANY]);
    row("holes", r#"$f = two(?, ?, ?);"#, &[TOO_MANY]);
    row("bound-then-hole", r#"$f = two(1, 2, ?);"#, &[TOO_MANY]);
    row("hole-then-bound", r#"$f = two(?, 1, 2);"#, &[TOO_MANY]);
    row("six", r#"$f = two(?, ?, ?, 1, 1, 1);"#, &[TOO_MANY]);
    row("untyped", r#"$f = loose(?, ?, ?);"#, &[TOO_MANY]);
    // The at-most rule holds under `...` too: the bound arguments alone are too many.
    row("rest-too-many", r#"$f = two(1, 2, 3, ...);"#, &[TOO_MANY]);
    row("optional", r#"$f = opt(?, ?, ?, ?);"#, &[TOO_MANY]);
}

#[test]
fn at_most_is_not_judged_past_a_variadic() {
    row("variadic-many", r#"$f = vari(?, ?, ?, ?);"#, &[]);
    row("variadic-one", r#"$f = vari(?);"#, &[]);
    row("variadic-bound-named", r#"$f = vari(?, rest: 1);"#, &[]);
    row("variadic-unknown-bound", r#"$f = vari(?, c: 1);"#, &[]);
}

#[test]
fn unknown_named_holes_and_arguments_report_at_creation() {
    row("p14", r#"$f = formatPair(nope: ?);"#, &[UNKNOWN]);
    row("p15", r#"$f = formatPair(nope: 1, ...);"#, &[UNKNOWN]);
    row("after-too-many", r#"$f = two(?, ?, x: 1);"#, &[UNKNOWN]);
    row("unknown-over-too-many", r#"$f = two(?, ?, ?, x: 1);"#, &[UNKNOWN]);
    row("unknown-over-too-few", r#"$f = two(b: ?, x: 1);"#, &[UNKNOWN]);
    row("unknown-hole-variadic", r#"$f = vari(?, x: ?);"#, &[UNKNOWN]);
    // `b` is no parameter of `vari`: a named hole is never collected by a variadic.
    row("unknown-hole-rest", r#"$f = vari(b: ?, ...);"#, &[UNKNOWN]);
    row("unknown-bound-then-hole", r#"$f = two(x: 1, y: ?);"#, &[UNKNOWN]);
}

#[test]
fn a_missing_function_reports_at_creation() {
    row("p57", r#"$f = nope(1, ?);"#, &[UNDEFINED]);
    row("p57-holes", r#"$f = nope(?, ?, ?, ?);"#, &[UNDEFINED]);
    row("p57-rest", r#"$f = nope(...);"#, &[UNDEFINED]);
}

/// An `Error` PHP raises while it binds the named arguments, in written order, precedes the
/// type of every bound argument (and any other verdict written after it).
#[test]
fn a_binding_error_precedes_every_type_check() {
    // q06, o02: a name overwriting a placeholder.
    row("q06", r#"$f = formatPair(?, ?, ?, ?, prefix: 1);"#, &[]);
    row("o02", r#"$f = formatPair(?, prefix: 1, nope: 1);"#, &[]);
    // o05: a name overwriting a bound argument, past the parameter count.
    row("o05", r#"$f = two(1, 2, 3, ?, a: "x");"#, &[]);
    // o06: a name twice, the bound values both of the wrong type.
    row("o06", r#"$f = formatPair("a", ?, suffix: 1, value: ?, suffix: 2);"#, &[]);
    // o01: the overwrite is raised before the positional TypeError.
    row("o01", r#"$f = formatPair(123, ?, prefix: "a");"#, &[]);
    // q08: the unknown name is written first, so it is the verdict: no type finding.
    row("q08", r#"$f = formatPair(?, nope: 1, prefix: 1);"#, &[UNKNOWN]);
    // Written order decides between an unknown name and an overwrite.
    row("unknown-first", r#"$f = formatPair(?, nope: 1, prefix: 2);"#, &[UNKNOWN]);
    row("overwrite-first", r#"$f = formatPair(?, prefix: 2, nope: 1);"#, &[]);
    row("hole-on-variadic-first", r#"$f = vari(rest: ?, x: ?);"#, &[]);
    // A named hole on a variadic parameter is an `Error` too: no type finding either.
    row("variadic-hole-type", r#"$f = vari("x", rest: ?);"#, &[]);
    // On a variadic callee a `?` on an unknown name is raised after the named arguments bind:
    // an overwrite written later is thrown first, and the hole's error precedes the types.
    row("variadic-unknown-hole", r#"$f = vari(x: ?, a: "s");"#, &[UNKNOWN]);
    row("variadic-unknown-hole-overwrite", r#"$f = vari("s", x: ?, a: 1);"#, &[]);
    row("variadic-unknown-hole-twice", r#"$f = vari(x: ?, a: 1, a: 2);"#, &[]);
    row("variadic-hole-order", r#"$f = vari(1, rest: ?, x: ?);"#, &[]);
    row("variadic-hole-order-unknown", r#"$f = vari(1, x: ?, rest: ?);"#, &[UNKNOWN]);
    // The count verdicts precede the types, as before.
    row("too-many-over-type", r#"$f = two("a", ?, ?);"#, &[TOO_MANY]);
    row("too-few-over-type", r#"$f = formatPair(5, suffix: ?);"#, &[TOO_FEW]);
}

/// A value that cannot be written to, sent to a by-reference parameter, makes PHP throw
/// "could not be passed by reference" as it sends the argument: before the named arguments
/// after it bind, and before the count and the types.
#[test]
fn a_temporary_sent_by_reference_precedes_what_is_written_after_it() {
    row("rf01", r#"$f = br(1, ?, "s");"#, &[]);
    row("rf03", r#"$f = br(1, ?, nope: 1);"#, &[]);
    row("rf04", r#"$f = brv("s", ?, []);"#, &[]);
    row("rf05", r#"$f = br(n: "s", a: [], ...);"#, &[]);
    row("rf-null", r#"$f = br(null, ?, [], ?);"#, &[]);
    row("rf-const", r#"$f = br(PHP_EOL, ?, nope: 1);"#, &[]);
    row("rf-arith", r#"$f = br(1 + 1, ?, "s");"#, &[]);
    row("rf-ternary", r#"$f = br(true ? $v : [], ?, "s");"#, &[]);
    row("rf-variadic", r#"$f = brv(1, $v, [], ?, nope: 1);"#, &[]);
    row("rf-named-variadic", r#"$f = brv(1, x: [], nope: ?);"#, &[]);
    row("rf-optional", r#"$f = brm(?, [], nope: ?);"#, &[]);
    // Written order decides: the by-reference `Error` precedes an overwrite written after
    // it, and an overwrite written first precedes it.
    row("rf-before-overwrite", r#"$f = br(a: [], a: ?);"#, &[]);
    row("overwrite-before-rf", r#"$f = br(?, n: 1, a: []);"#, &[]);
    // An unknown name written before the by-reference send is the verdict.
    row("unknown-before-rf", r#"$f = br(?, nope: 1, a: []);"#, &[UNKNOWN]);
    // A plain variable is the one writable shape.
    row("rf-var", r#"$f = br($v, ?, "s");"#, &[TOO_MANY]);
    row("rf-var-unknown", r#"$f = br($v, ?, nope: 1);"#, &[UNKNOWN]);
    // A property fetch is declined: a readonly, hooked or abstract-hooked property, and a
    // property of a string or `null`, throw "Cannot indirectly modify" first (r01, r02, r03,
    // r05, r33); a plain one is not told apart.
    row("rf-prop", r#"$o = new stdClass; $f = br($o->p, ?, "s");"#, &[]);
    row("rf-prop-unknown", r#"$o = new stdClass; $f = br($o->p, ?, nope: 1);"#, &[]);
    row("r01", r#"$o = new Q; $f = br($o->ro, ?, "s");"#, &[]);
    row("r02", r#"$o = new Q; $f = br($o->hk, ?, "s");"#, &[]);
    row("r03", r#"$o = new Q; $f = br($o->hs, ?, "s");"#, &[]);
    row("r05", r#"$s = "str"; $f = br($s->p, ?, "s");"#, &[]);
    row("r06", r#"$n = null; $f = br($n->p, ?, nope: 1);"#, &[]);
    row("r33", r#"function h(AbsA $a) { return br($a->v, ?, "s"); }"#, &[]);
    // Every call result and every element access is declined: a builtin compiled to an
    // opcode gives a temporary, `$GLOBALS` and a string offset cannot be referenced, nor can
    // an offset of a nullsafe call; a user function or an array element would be fine, but
    // they are not told apart (a false negative).
    row("rf-builtin", r#"$f = br(strlen("x"), ?, "s");"#, &[]);
    row("rf-builtin-named", r#"$f = br(strlen("x"), ?, nope: 1);"#, &[]);
    row("rf-builtin-count", r#"$f = br(count([]), ?, "s");"#, &[]);
    row("rf-builtin-fqn", r#"$f = br(\strlen("x"), ?, "s");"#, &[]);
    row("rf-globals", r#"$f = br($GLOBALS, ?, "s");"#, &[]);
    row("rf-globals-named", r#"$f = br(a: $GLOBALS, n: ?, nope: 1);"#, &[]);
    row("rf-string-offset", r#"$s = "s"; $f = br($s[0], ?, "s");"#, &[]);
    row("rf-nullsafe-offset", r#"$o = null; $f = br($o?->m()["k"], ?, "s");"#, &[]);
    row("rf-element", r#"$a = [[]]; $f = br($a[0], ?, "s");"#, &[]);
    row("rf-call", r#"$f = br(mk(), ?, nope: 1);"#, &[]);
    row("rf-this", r#"$f = br($this, ?, "s");"#, &[]);
    row("rf-variadic-var", r#"$f = brv(1, $v, ?, x: $v);"#, &[]);
    row("rf-variadic-call", r#"$f = brv(1, $v, mk(), ?, nope: 1);"#, &[]);
    row("rf-variadic-var-hole", r#"$f = brv(1, $v, x: $v, nope: ?);"#, &[UNKNOWN]);
    // Defaults that are constant expressions are not evaluated at creation.
    row("dk", r#"$f = dk(?);"#, &[]);
    row("dk-rest", r#"$f = dk(1, ...);"#, &[]);
}

/// ns02: a builtin written fully qualified inside a namespace is still a temporary.
#[test]
fn a_builtin_in_a_namespace_is_a_temporary() {
    let run = |call: &str| -> Vec<String> {
        let src = format!(
            "<?php\nnamespace N;\nfunction br(array &$a, int $n): void {{}}\n$f = br({call}, ?, \"s\");\n",
        );
        let tree = SourceTree::parse(&src);
        check_with(&tree, &[], "test.php", &mut Boot::ready())
            .into_iter()
            .filter(|d| [TOO_FEW, TOO_MANY, UNKNOWN, UNDEFINED, MISMATCH].contains(&d.id))
            .map(|d| d.id.to_owned())
            .collect()
    };
    assert_eq!(run("\\strlen('x')"), Vec::<String>::new());
    assert_eq!(run("strlen('x')"), Vec::<String>::new());
    // The same creation with a variable does report: the verdict is the callee's.
    assert_eq!(run("$v"), [TOO_MANY]);
}

#[test]
fn the_too_few_message_is_php_s() {
    let message = |body: &str| {
        let src = format!("{PRELUDE}{body}\n");
        let found = check_with(&SourceTree::parse(&src), &[], "test.php", &mut Boot::ready());
        found.into_iter().find(|d| d.id == TOO_FEW).map(|d| d.message).unwrap_or_default()
    };
    // c02: no optional parameter, so PHP says "exactly"; a variadic is not counted.
    assert!(message("$f = two(?);").contains("takes exactly 2 arguments, 1 given"));
    assert!(message("function v2(int $a, int $b, int ...$r) {} $f = v2(?);").contains("exactly 2"));
    // An optional parameter makes it "at least".
    assert!(message("$f = formatPair(?);").contains("takes at least 2 arguments, 1 given"));
    // With a named argument PHP names the parameter and gives no count.
    let named = message("$f = formatPair(prefix: 5, suffix: ?);");
    assert!(named.contains("argument #2 ($value) not passed"), "{named}");
    assert!(!named.contains("given"), "{named}");
    // d02..d06: an optional parameter before a required one is required.
    let implicit = message("function dc3(?int $a = null, int $b) {} $f = dc3(?);");
    assert!(implicit.contains("exactly 2"), "{implicit}");
    let implicit_named = message("function dc3(?int $a = null, int $b) {} $f = dc3(b: ?);");
    assert!(implicit_named.contains("argument #1 ($a) not passed"), "{implicit_named}");
}

#[test]
fn what_is_declined_stays_silent() {
    // p16: a name overwriting a positional argument or an earlier name is a deferred id.
    row("p16", r#"$f = formatPair("a", ?, prefix: "b");"#, &[]);
    row("overwrite-hole", r#"$f = opt(?, a: ?);"#, &[]);
    row("overwrite-bound", r#"$f = opt(?, a: 1);"#, &[]);
    row("twice", r#"$f = two(a: ?, a: ?);"#, &[]);
    // A named hole on the variadic parameter itself is another `Error`: declined.
    row("variadic-hole", r#"$f = vari(a: ?, rest: ?);"#, &[]);
    // p40: a builtin is the internal slice's; p81: the syntax layer owns the compile fatal.
    row("p40", r#"$f = strlen(1, ?);"#, &[]);
    row("p81", r#"$f = formatPair(...["id:"], ?);"#, &[]);
    // p58: a by-reference bound argument is never typed from a name.
    row("p58", r#"$arr = []; $f = byref($arr, ?);"#, &[]);
    row("by-ref-literal", r#"$f = byref(5, ?);"#, &[]);
    // `new C(1, ?)` is no function (`syntax.unparsable` stays), a method is not lowered.
    row("method", r#"class K { public function m(int $a, string $b): string { return $b; } } $k = new K; $f = $k->m("x", ?);"#, &[]);
    row("static", r#"class S { public static function s(int $a, int $b): int { return $a; } } $f = S::s("x", ?);"#, &[]);
    row("closure-variable", r#"$g = fn(int $a, string $b): string => $b . $a; $f = $g(?, "x", ?);"#, &[]);
}

#[test]
fn a_well_formed_partial_application_and_its_calls_stay_silent() {
    for (id, body) in [
        ("p02", r#"$f = formatPair("id:", ?); $f(42);"#),
        ("p05", r#"$f = formatPair("id:", ...); $f(1, ".");"#),
        ("p06", r#"$f = formatPair("id:", ...); $f(1);"#),
        ("p08", r#"$f = formatPair(value: 7, prefix: ?); $f("x");"#),
        ("p20", r#"$f = formatPair(?, 5); $f("p");"#),
        ("p21", r#"$f = formatPair("id:", ?, ?);"#),
        ("p30", r#"$f = formatPair(value: ?, prefix: ?); $f(1, "a");"#),
        ("p34", r#"$f = loose(?); $f("anything");"#),
        ("p42", r#"$f = formatPair("id:", ?, "x", ...);"#),
        ("p50", r#"$f = formatPair(?, suffix: ?, value: 1);"#),
        ("p52", r#"$f = formatPair(suffix: ?, value: ?, prefix: ?);"#),
        ("p54", r#"$f = formatPair(value: ?, ...);"#),
        ("p60", r#"function apply(callable $c, array $xs) {} apply(formatPair("id:", ?), [1, 2]);"#),
        ("p61", r#"$p = "id:"; $f = formatPair($p, ?); $p = 5; $f(1);"#),
        ("p62", r#"$f = formatPair("id:", ?); $f = formatPair(?, 5);"#),
        ("p78", r#"$f = two(1, ?); $r = $f(2); takesInt($r);"#),
        ("p80", r#"$f = nully(null, ?);"#),
        ("fcc", r#"$f = formatPair(...);"#),
        ("backslash", r#"$f = \two(1, ?);"#),
    ] {
        row(id, body, &[]);
    }
}

#[test]
fn what_a_bound_argument_proves_decides_the_type_verdict() {
    // An env value is a proof, a branch-conditional one is not, a rebound name is stale.
    row("env", r#"$s = 5; $f = formatPair($s, ?);"#, &[MISMATCH]);
    row("reassigned", r#"$s = 5; $s = "x"; $f = formatPair($s, ?);"#, &[]);
    row("unknown", r#"$f = formatPair(rand(), ?);"#, &[]);
    row("hole-order", r#"$f = formatPair("a", ?, 3);"#, &[MISMATCH]);
    row("strict-float", r#"$f = formatPair("a", 1.0, ?);"#, &[MISMATCH]);
    row("rebound-in-statement", r#"$s = 5; $f = formatPair(($s = "x") . "", ?);"#, &[]);
}

#[test]
fn a_conditional_creation_judges_only_what_needs_no_env() {
    // `&&` makes the creation conditional: existence, arity and a literal still judge.
    row("existence", r#"$ok = rand() > 1 && nope(1, ?);"#, &[UNDEFINED]);
    row("arity", r#"$ok = rand() > 1 && formatPair(?);"#, &[TOO_FEW]);
    row("literal", r#"$ok = rand() > 1 && formatPair(123, ?);"#, &[MISMATCH]);
    row("env-value", r#"$n = null; $ok = rand() > 1 && formatPair($n, ?);"#, &[]);
}

#[test]
fn a_creation_is_judged_once_in_a_loop_and_a_callee() {
    let body = "function g() { $f = formatPair(123, ?); }\nfunction h() { for ($i = 0; $i < 2; $i++) { $f = formatPair(?); } }\ng(); h();";
    let got = judged(body);
    let ids: Vec<&str> = got.iter().map(|(_, id)| id.as_str()).collect();
    assert_eq!(ids, [MISMATCH, TOO_FEW], "{got:?}");
}
