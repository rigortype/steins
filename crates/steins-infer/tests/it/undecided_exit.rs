//! What may leave the function ahead of a site, and what of it the walk reads (ADR-0109
//! §2.1, issue #554): an exit in an operand, and a callee declared `never`.
//!
//! Every row was run in PHP 8.6.1 over ints. A `!` says no call reached the site, or that
//! the site's own `TypeError` is not what ended the function. The rows of [`LIMITS`] carry
//! one behind a `D` on purpose. The every-arm verdict judges the calls a statement is, so a
//! call inside another operand is `-` wherever it stands; those rows keep it that way.

use steins_infer::{ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID, TYPE_MAYBE_RETURN_MISMATCH_ID};

use crate::every_arm_definite::strict;

const HELPERS: &str = "
function pair(mixed $a, string $b): void {}
function nbail(): never { throw new \\Exception(); }
/** @return never */
function dbail() { throw new \\Exception(); }
/** @phpstan-return no-return */
function pbail() { throw new \\Exception(); }
/** @return never-return */
function rbail() { throw new \\Exception(); }
/** Says never, returns nothing. @return void */
function talks() {}
function bail() { throw new \\Exception(); }
/** @return never */
function failWith(string $m) { throw new \\Exception(); }
class Fails {
    /** @return never */
    public function no() { throw new \\Exception(); }
    public function non(): never { throw new \\Exception(); }
    /** @return never */
    public static function sno() { throw new \\Exception(); }
    public function helper(int $v): void { BODY }
}
";

/// The letter of the one every-value finding `body` has: `D`, `P` or `-`. A body that calls
/// `$this` or `self` is a method of a class that is not final.
fn grade(params: &str, ret: &str, body: &str) -> char {
    let (helpers, f) = if body.contains("$this") || body.contains("self::") {
        (HELPERS.replace("BODY", body), String::new())
    } else {
        (HELPERS.replace("BODY", ""), format!("function f({params}): {ret} {{ {body} }}"))
    };
    let found = strict(&format!("{helpers}{f}"));
    match &found[..] {
        [] => '-',
        [d] if d.message.contains("every value of int") => 'D',
        [d] if [TYPE_MAYBE_ARGUMENT_MISMATCH_ID, TYPE_MAYBE_RETURN_MISMATCH_ID].contains(&d.id) => 'P',
        _ => panic!("{body}: {found:?}"),
    }
}

#[track_caller]
fn all(table: &[(&str, &str, &str, &str)]) {
    let mut wrong = String::new();
    for (expected, params, ret, body) in table {
        let got = grade(params, ret, body);
        if !expected.starts_with(got) {
            wrong.push_str(&format!("{got}, not {expected}: {body}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn an_exit_in_an_operand_marks_the_statement_and_what_follows() {
    all(&[
        ("P!", "int $v", "void", "$w = $v; pair(is_string($w) ? 1 : throw new \\Exception(), $v);"),
        ("P!", "int $v", "void", "pair(throw new \\Exception(), $v);"),
        ("P!", "int $v", "void", "$w = $v; pair(is_string($w) ?: exit, $v);"),
        ("-!", "int $v", "void", "$w = $v; $x = [is_string($w) || throw new \\Exception(), takesString($v)];"),
        ("-!", "int $v", "string", "$w = $v; return is_string($w) ? $v : throw new \\Exception();"),
        ("P!", "int $v", "void", "$w = $v; echo is_string($w) ?: throw new \\Exception(), takesString($v);"),
        ("-!", "int $v", "void", "$w = $v; is_string($w) or throw new \\Exception(); takesString($v);"),
        ("P!", "int $v", "void", "$w = $v; $x = is_string($w) ?: throw new \\Exception(); takesString($v);"),
        ("-!", "int $v", "void", "$w = $v; if (pair(is_string($w) ?: throw new \\Exception(), $v)) { c(); }"),
        ("-!", "int $v", "void", "$w = $v; while (pair(is_string($w) ?: throw new \\Exception(), $v)) { c(); }"),
        ("-!", "int $v", "void", "$w = $v; foreach ([is_string($w) ?: throw new \\Exception(), takesString($v)] as $_) { c(); }"),
        // The statement's own exit comes after its operands.
        ("-", "int $v", "string", "return $v ?? throw new \\Exception();"),
        ("-", "int $v", "void", "throw new \\Exception(takesString($v));"),
        ("-", "int $v", "void", "exit(takesString($v));"),
        ("D", "int $v", "string", "return $v;"),
        ("-", "int $v", "void", "takesString($v) or die();"),
        // A closure's exit is its own.
        ("D", "int $v", "void", "pair(fn () => throw new \\Exception(), $v);"),
    ]);
}

#[test]
fn a_callee_declared_never_is_an_exit() {
    all(&[
        ("P!", "int $v", "void", "dbail(); takesString($v);"),
        ("P!", "int $v", "void", "pbail(); takesString($v);"),
        ("P!", "int $v", "void", "rbail(); takesString($v);"),
        ("P!", "int $v", "void", "$x = dbail(); takesString($v);"),
        ("P!", "int $v", "void", "pair(dbail(), $v);"),
        ("P!", "int $v", "void", "pair(nbail(), $v);"),
        ("P!", "int $v", "void", "$w = $v; if (!is_string($w)) { dbail(); } takesString($v);"),
        ("P!", "int $v", "void", "$w = $v; if (!is_string($w)) { nbail(); } takesString($v);"),
        ("-!", "int $v", "void", "$w = $v; is_string($w) || dbail(); takesString($v);"),
        ("P!", "int $v", "void", "$w = $v; $x = is_string($w) ? 1 : nbail(); takesString($v);"),
        ("P!", "int $v", "void", "$w = $v; if (is_string($w) || dbail()) { c(); } takesString($v);"),
        ("P!", "int $v", "void", "$w = $v; switch (is_string($w)) { case false: dbail(); } takesString($v);"),
        ("P!", "int $v", "void", "foreach ([1] as $_) { dbail(); } takesString($v);"),
        ("P!", "int $v", "void", "(new Fails())->no(); takesString($v);"),
        ("P!", "int $v, Fails $o", "void", "$o->no(); takesString($v);"),
        ("P!", "int $v", "void", "Fails::sno(); takesString($v);"),
        ("P!", "int $v", "void", "$this->no(); takesString($v);"),
        ("P!", "int $v", "void", "self::sno(); takesString($v);"),
        ("-!", "int $v, Fails $o", "void", "$x = [$o->non(), takesString($v)];"),
        // The walk ends at a native `never`, as before.
        ("-!", "int $v", "void", "nbail(); takesString($v);"),
        // Its arguments are judged where they stand: before it runs.
        ("D", "int $v", "void", "failWith($v);"),
        ("-", "int $v", "void", "failWith(takesString($v));"),
        // The word in the text is not the declaration.
        ("D", "int $v", "void", "talks(); takesString($v);"),
    ]);
}

/// "A call returns unless its declaration says `never`" (ADR-0109 §2.1): the site is not
/// reached, and the finding is definite, as the exact rung's is over `$v = 5` in the same
/// place.
const LIMITS: &[(&str, &str, &str, &str)] = &[
    ("D!", "int $v", "void", "bail(); takesString($v);"),
    ("D!", "int $v", "void", "pair(bail(), $v);"),
    ("D!", "int $v", "void", "$w = $v; if (!is_string($w)) { bail(); } takesString($v);"),
    ("D!", "int $v", "void", "$x = intdiv(1, 0); takesString($v);"),
];

#[test]
fn an_undeclared_exit_is_not_read() {
    all(LIMITS);
    for (_, _, _, body) in LIMITS {
        // `$w` is still the parameter, so the guard decides nothing.
        let twin = match body.strip_prefix("$w = $v;") {
            Some(rest) => format!("$w = $v; $v = 5;{rest}"),
            None => format!("$v = 5; {body}"),
        };
        let found = strict(&format!("{}function f(int $v): void {{ {twin} }}", HELPERS.replace("BODY", "")));
        assert_eq!(found.iter().map(|d| d.id).collect::<Vec<_>>(), [ID], "{twin}");
    }
}
