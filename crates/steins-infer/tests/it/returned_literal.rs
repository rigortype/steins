//! What a function whose body is one `return` of a literal hands its caller: the table of
//! `descent/return_boundary.rs` (`returned_literal`), run on PHP 8.6.1.

use steins_infer::{CALL_ON_NON_OBJECT_ID, DEBUG_TYPE_ID, Diagnostic, Folder, ID, check_with};
use steins_syntax::{ArgValue, SourceTree};

/// The absence family's boot surface, with `strlen` on it.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_function(&mut self, name: &str) -> Option<bool> {
        Some(name == "strlen")
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

/// No runtime to ask.
struct Nothing;

impl Folder for Nothing {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
}

fn findings(folder: &mut dyn Folder, src: &str) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(src), &[], "test.php", folder)
}

const COERCIVE: &str = "<?php ";
const STRICT: &str = "<?php declare(strict_types=1); ";

const LITERALS: [&str; 12] = [
    "null", "false", "true", "5", "1.5", "5.0", "'7'", "'1.5'", "'abc'", "''", "'strlen'", "'nope_x'",
];

/// `(return type, without strict_types, with it)`, a cell for each of [`LITERALS`]: `=` PHP
/// hands it back as it is, `!` it throws, and otherwise what it hands back.
type Row = (&'static str, [&'static str; 12], [&'static str; 12]);

const RETURNS: &[Row] = &[
    ("array|false", ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|true", ["!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|null", ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("?array", ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|bool", ["!", "=", "=", "true", "true", "true", "true", "true", "true", "false", "true", "true"],
     ["!", "=", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|int", ["!", "0", "1", "=", "1", "5", "7", "1", "!", "!", "!", "!"],
     ["!", "!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|float", ["!", "0.0", "1.0", "5.0", "=", "=", "7.0", "1.5", "!", "!", "!", "!"],
     ["!", "!", "!", "5.0", "=", "=", "!", "!", "!", "!", "!", "!"]),
    ("array|int|float", ["!", "0", "1", "=", "=", "=", "7", "1.5", "!", "!", "!", "!"],
     ["!", "!", "!", "=", "=", "=", "!", "!", "!", "!", "!", "!"]),
    ("array|string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("array|int|string", ["!", "0", "1", "=", "1", "5", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "=", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("array|float|string", ["!", "0.0", "1.0", "5.0", "=", "=", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "5.0", "=", "=", "=", "=", "=", "=", "=", "="]),
    ("array|false|string", ["!", "=", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "=", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("array|true|string", ["!", "''", "=", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "=", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("array|false|null", ["=", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["=", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("array|int|bool", ["!", "=", "=", "=", "1", "5", "7", "1", "true", "false", "true", "true"],
     ["!", "=", "=", "=", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("iterable|false", ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("iterable|string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("object|false", ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("object|int", ["!", "0", "1", "=", "1", "5", "7", "1", "!", "!", "!", "!"],
     ["!", "!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("callable", ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"],
     ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"]),
    ("?callable", ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"],
     ["=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"]),
    ("callable|false", ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"],
     ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "=", "!"]),
    ("callable|bool", ["!", "=", "=", "true", "true", "true", "true", "true", "true", "false", "=", "true"],
     ["!", "=", "=", "!", "!", "!", "!", "!", "!", "!", "=", "!"]),
    ("callable|int", ["!", "0", "1", "=", "1", "5", "7", "1", "!", "!", "=", "!"],
     ["!", "!", "!", "=", "!", "!", "!", "!", "!", "!", "=", "!"]),
    ("callable|string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("self|false", ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("static|string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("array", ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("iterable", ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("object", ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"],
     ["!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("int", ["!", "0", "1", "=", "1", "5", "7", "1", "!", "!", "!", "!"],
     ["!", "!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("float", ["!", "0.0", "1.0", "5.0", "=", "=", "7.0", "1.5", "!", "!", "!", "!"],
     ["!", "!", "!", "5.0", "=", "=", "!", "!", "!", "!", "!", "!"]),
    ("bool", ["!", "=", "=", "true", "true", "true", "true", "true", "true", "false", "true", "true"],
     ["!", "=", "=", "!", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("?string", ["=", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["=", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("int|string", ["!", "0", "1", "=", "1", "5", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "=", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("string|false", ["!", "=", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "=", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("Pl|string", ["!", "''", "'1'", "'5'", "'1.5'", "'5'", "=", "=", "=", "=", "=", "="],
     ["!", "!", "!", "!", "!", "!", "=", "=", "=", "=", "=", "="]),
    ("Pl|int", ["!", "0", "1", "=", "1", "5", "7", "1", "!", "!", "!", "!"],
     ["!", "!", "!", "=", "!", "!", "!", "!", "!", "!", "!", "!"]),
    ("mixed", ["=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "="],
     ["=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "="]),
    ("", ["=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "="],
     ["=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "=", "="]),
];

#[test]
fn a_constant_function_answers_with_what_its_return_type_leaves() {
    for (ty, coercive, strict) in RETURNS {
        // `self` and `static` name no class in a function, so PHP was asked of a method.
        if ty.contains("self") || ty.contains("static") {
            continue;
        }
        let hint = if ty.is_empty() { String::new() } else { format!(": {ty}") };
        for (mode, cells) in [(COERCIVE, coercive), (STRICT, strict)] {
            for (literal, cell) in LITERALS.iter().zip(cells) {
                let src = format!("{mode}final class Pl {{}} function f(){hint} {{ return {literal}; }}
                    function g(): void {{ \\PHPStan\\dumpType(f()); }}");
                let dump = findings(&mut Boot, &src)
                    .into_iter()
                    .find(|d| d.id == DEBUG_TYPE_ID)
                    .map(|d| d.message.replace("dumped type: ", ""))
                    .expect("a dump");
                let at = format!("{mode}{literal} under `{ty}`: {dump}, PHP {cell}");
                match *cell {
                    "=" => assert_eq!(dump, *literal, "{at}"),
                    // Whether the project declares the function is not asked: the name is
                    // read where nothing else would be, and neither where the rest converts.
                    _ if ty.contains("callable") && ["'abc'", "'nope_x'"].contains(literal) => {
                        assert_eq!(dump == *literal, *cell == "!", "{at}");
                        assert_ne!(dump, *cell, "{at}");
                    }
                    "!" => assert_ne!(dump, *literal, "{at}"),
                    // The digits are the `precision` setting's.
                    _ if literal.contains('.') && !literal.contains('\'') && cell.contains('\'') => {
                        assert!(!dump.contains(char::is_numeric), "{at}");
                    }
                    converted => assert_eq!(dump, converted, "{at}"),
                }
            }
        }
    }
}

/// `(mode, the function, the call, findings)`, the same with a runtime to ask and without. A
/// finding is what PHP raises at the call; where PHP throws in the function there is none,
/// but for a name `callable` refuses.
type Judged = (&'static str, &'static str, &'static str, &'static [&'static str]);

const ROWS: &[Judged] = &[
    (STRICT, "function f(): array|false { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): bool|array { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): iterable|false { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): array|false|null { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): array|true { return true; }", "str(f());", &[ID]),
    (STRICT, "function f(): object|false { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): array|false|string { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): callable|false { return false; }", "str(f());", &[ID]),
    (STRICT, "function f(): callable { return 'strlen'; }", "int(f());", &[ID]),
    (STRICT, "function f(): array|false { return false; }", "$v = f(); $v->m();",
     &[CALL_ON_NON_OBJECT_ID]),
    // PHP converts these, and the call is judged on what it makes of them.
    (COERCIVE, "function f(): array|string { return 1.5; }", "int(f());", &[]),
    (COERCIVE, "function f(): array|string { return false; }", "int(f());", &[ID]),
    (STRICT, "function f(): array|float { return 5; }", "int(f());", &[ID]),
    (STRICT, "function f(): array|float { return 5; }", "flo(f());", &[]),
    // PHP raises here where `mine()` or `C::m()` exists, and the caller is not told.
    (COERCIVE, "function f(): callable|bool { return 'C::m'; }", "int(f());", &[]),
    // It throws in the function.
    (STRICT, "function f(): array|string { return false; }", "int(f());", &[]),
    (STRICT, "function f(): array|true { return false; }", "str(f());", &[]),
    (STRICT, "function f(): callable { return 'not a name'; }", "int(f());", &[]),
    // It throws there too. Which functions the project declares is not asked.
    (STRICT, "function f(): callable { return 'nope_x'; }", "int(f());", &[ID]),
    (STRICT, "function f(): callable { return 'C::'; }", "int(f());", &[ID]),
    // A comment in the type is no part of it.
    (COERCIVE, "function f(): array/*int*/|string { return 'x'; }", "int(f());", &[ID]),
    (COERCIVE, "function f(): array/*int*/|string { return false; }", "int(f());", &[ID]),
    (COERCIVE, "function f(): array/*callable*/|bool { return 'strlen'; }", "int(f());", &[]),
    (STRICT, "function f(): array/*?*/|int { return null; }", "str(f());", &[]),
];

#[test]
fn what_a_constant_function_returns_is_judged_past_its_type() {
    let mut wrong = Vec::new();
    for (mode, decl, call, want) in ROWS {
        let src = format!("{mode}function str(string $x): void {{}} function int(int $x): void {{}}
            function flo(float $x): void {{}}
            {decl}
            final class C {{ static function m() {{}} }} function g(): void {{ {call} }}");
        for folder in [&mut Boot as &mut dyn Folder, &mut Nothing] {
            let got: Vec<&str> = findings(folder, &src)
                .iter()
                .filter(|d| d.line == 4 && !d.id.starts_with("untyped."))
                .map(|d| d.id)
                .collect();
            if got != **want {
                wrong.push(format!("{decl} {call}: {got:?}, not {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// PHP reads a numeric string under `float` as the int it is written as, where it is one.
#[test]
fn a_string_of_an_int_is_the_float_of_that_int() {
    for (literal, float) in [
        ("'-0'", "0.0"),
        ("' -0'", "0.0"),
        ("'-0.0'", "-0.0"),
        ("'+5'", "5.0"),
        ("'9007199254740993'", "9007199254740992.0"),
    ] {
        let src = format!("{COERCIVE}function f(): array|float {{ return {literal}; }}
            \\PHPStan\\dumpType(f());");
        let dumps: Vec<String> = findings(&mut Nothing, &src)
            .into_iter()
            .filter(|d| d.id == DEBUG_TYPE_ID)
            .map(|d| d.message)
            .collect();
        assert_eq!(dumps, [format!("dumped type: {float}")], "{literal}");
    }
}
