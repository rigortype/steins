//! What a call hands back of the value its body returns, past the native return type: the
//! table of `descent/return_boundary.rs`, run on PHP 8.6.1.

use steins_infer::{
    CALL_ON_NON_OBJECT_ID, CALL_UNDEFINED_METHOD_ID, DEBUG_TYPE_ID, Diagnostic, Folder, ID, check_with,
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
        Some(name == "random_int")
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

fn findings(src: &str) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(src), &[], "test.php", &mut Boot)
}

const COERCIVE: &str = "<?php ";
const STRICT: &str = "<?php declare(strict_types=1); ";

/// `Id`'s methods are the bodies.
fn program(mode: &str, bodies: &str, rest: &str) -> String {
    format!("{mode}interface Ifc {{}} final class Pl {{}} enum En {{ case A; }}
        final class Id implements Ifc {{ public function __toString(): string {{ return 'x'; }} {bodies} }}
        {rest}")
}

/// What the body returns, and how a dump of it reads. The last two are known to no summary.
const VALUES: [(&str, &str); 11] = [
    ("new Id()", "Id"), ("new Pl()", "Pl"), ("5", "5"), ("1.5", "1.5"), ("'7'", "'7'"),
    ("'abc'", "'abc'"), ("true", "true"), ("null", "null"), ("[1, 2]", "list{1, 2}"),
    ("En::A", ""), ("function () { return 1; }", ""),
];

/// `(return type, without strict_types, with it)`, a letter for each of [`VALUES`]: `=` PHP
/// hands the value back as it is, `~` it hands back another, `!` it throws.
const RETURNS: &[(&str, &str, &str)] = &[
    ("", "===========", "==========="),
    ("mixed", "===========", "==========="),
    ("string", "~!~~==~!!!!", "!!!!==!!!!!"),
    ("int", "!!=~~!~!!!!", "!!=!!!!!!!!"),
    ("float", "!!~=~!~!!!!", "!!~=!!!!!!!"),
    ("bool", "!!~~~~=!!!!", "!!!!!!=!!!!"),
    ("?string", "~!~~==~=!!!", "!!!!==!=!!!"),
    ("string|int", "~!=~==~!!!!", "!!=!==!!!!!"),
    ("int|float", "!!==~!~!!!!", "!!==!!!!!!!"),
    ("Pl", "!=!!!!!!!!!", "!=!!!!!!!!!"),
    ("?Pl", "!=!!!!!=!!!", "!=!!!!!=!!!"),
    ("Pl|string", "~=~~==~!!!!", "!=!!==!!!!!"),
    ("Ifc", "=!!!!!!!!!!", "=!!!!!!!!!!"),
    ("Ifc|string", "=!~~==~!!!!", "=!!!==!!!!!"),
    ("Pl|int", "!==~~!~!!!!", "!==!!!!!!!!"),
    ("object", "==!!!!!!!==", "==!!!!!!!=="),
    ("self", "=!!!!!!!!!!", "=!!!!!!!!!!"),
    ("static", "=!!!!!!!!!!", "=!!!!!!!!!!"),
    ("self|string", "=!~~==~!!!!", "=!!!==!!!!!"),
    ("static|string", "=!~~==~!!!!", "=!!!==!!!!!"),
    ("iterable", "!!!!!!!!=!!", "!!!!!!!!=!!"),
    ("callable", "!!!!!!!!!!=", "!!!!!!!!!!="),
    ("array", "!!!!!!!!=!!", "!!!!!!!!=!!"),
    ("?array", "!!!!!!!==!!", "!!!!!!!==!!"),
    ("array|string", "~!~~==~!=!!", "!!!!==!!=!!"),
];

/// The hints the walk hands no value of but an object past: they lower to no native type.
const UNLOWERED: [&str; 7] =
    ["self", "static", "self|string", "static|string", "callable", "?array", "array|string"];

#[test]
fn a_call_answers_with_what_the_return_type_leaves() {
    for (ty, coercive, strict) in RETURNS {
        let hint = if ty.is_empty() { String::new() } else { format!(": {ty}") };
        for (mode, cells) in [(COERCIVE, coercive), (STRICT, strict)] {
            // A call that passes nothing, and one that binds an argument.
            for (param, arg) in [("", ""), ("$q", "1")] {
                for ((value, reads), cell) in VALUES.iter().zip(cells.chars()) {
                    let body = format!("static function m({param}){hint} {{ $r = {value}; return $r; }}");
                    let call = format!("$v = Id::m({arg}); \\PHPStan\\dumpType($v);");
                    let src = program(mode, &body, &format!("function g(): void {{ {call} }}"));
                    let dump = findings(&src)
                        .into_iter()
                        .find(|d| d.id == DEBUG_TYPE_ID)
                        .map(|d| d.message.replace("dumped type: ", ""))
                        .expect("a dump");
                    let at = format!("{mode}{value} under `{ty}`, passed `{arg}`: {dump}");
                    let object = value.starts_with("new ");
                    match cell {
                        _ if reads.is_empty() => {}
                        '=' if !UNLOWERED.contains(ty) || object => {
                            assert_eq!(dump, *reads, "{at}");
                        }
                        '=' => {}
                        '~' if (*value, *ty) == ("5", "float") => assert_eq!(dump, "5.0", "{at}"),
                                        // A declared arm may be a class of the same name.
                        _ => assert_ne!(dump, *reads, "{at}"),
                    }
                }
            }
        }
    }
}

/// `(id, mode, the bodies in `Id`, the rest, findings)`. Each was run on PHP: a row with a
/// finding raises what it names, and the others run clean.
const ROWS: &[(&str, &str, &str, &str, &[&str])] = &[
    ("a_docblock_beside_the_native_type", COERCIVE,
     "/** @return string */ static function m(): string { return new Id(); }",
     "/** @param string $s */ function take($s): void {} function g(): void { $v = Id::m(); take($v); }", &[]),
    ("the_same_with_an_argument", COERCIVE,
     "/** @return string */ static function m(int $n): string { $id = new Id(); return $id; }",
     "/** @param string $s */ function take($s): void {} function g(): void { $v = Id::m(1); take($v); }", &[]),
    ("the_string_is_no_object", COERCIVE,
     "static function m(): string { $id = new Id(); return $id; }",
     "function g(): void { $v = Id::m(); $v->missing(); }", &[CALL_ON_NON_OBJECT_ID]),
    ("the_string_is_no_object_as_a_receiver", COERCIVE,
     "static function m(): string { return new Id(); }",
     "function g(): void { Id::m()->__toString(); }", &[CALL_ON_NON_OBJECT_ID]),
    ("an_object_the_type_admits", COERCIVE,
     "static function m(): Id|string { $id = new Id(); return $id; }",
     "function g(): void { $v = Id::m(); $v->missing(); }", &[CALL_UNDEFINED_METHOD_ID]),
    // A path that converts is not a path that throws.
    ("one_path_converts", COERCIVE,
     "static function m(): string { if (random_int(0, 1) === 1) { return 5; } return 'a'; }",
     "function five(int $n): void {} function g(): void { $v = Id::m(); if ($v === '5') { five($v); } }", &[]),
    ("one_path_throws", STRICT,
     "static function m(): string { if (random_int(0, 1) === 1) { return 5; } return 'a'; }",
     "function five(int $n): void {} function g(): void { $v = Id::m(); five($v); }", &[ID]),
    // A constant function, read without a walk.
    ("a_constant_function", STRICT, "",
     "function f(): float { return 5; } function takes(float $x): void {} function g(): void { takes(f()); }", &[]),
    ("a_constant_function_inside", COERCIVE, "",
     "function f(): string { return 5; } function mk() { return f(); }
      /** @param string $s */ function take($s): void {} function g(): void { $v = mk(); take($v); }", &[]),
    // A parameter converts as a return does.
    ("an_object_passed_as_a_string", COERCIVE, "",
     "function same(string $s) { return $s; } /** @param string $s */ function take($s): void {}
      function g(): void { $v = same(new Id()); take($v); }", &[]),
    ("an_object_passed_inside", COERCIVE, "",
     "function same(string $s) { return $s; } function mk() { return same(new Id()); }
      /** @param string $s */ function take($s): void {} function g(): void { $v = mk(); take($v); }", &[]),
    ("an_object_passed_as_itself", COERCIVE, "",
     "function same(Id|string $s) { return $s; }
      function g(): void { $v = same(new Id()); $v->missing(); }", &[CALL_UNDEFINED_METHOD_ID]),
    // `callable` and `static` are read off the object where they can be.
    ("not_callable", COERCIVE, "static function m(int $n): callable { $r = new Pl(); return $r; }",
     "function int(int $n): void {} function g(): void { int(Id::m(1)); }", &[]),
    ("callable_by_invoke", COERCIVE, "static function m(int $n): callable|string { $r = new In(); return $r; }",
     "final class In { public function __invoke(): int { return 1; } }
      function int(int $n): void {} function g(): void { int(Id::m(1)); }", &[ID]),
    ("not_callable_beside_string", COERCIVE,
     "static function m(int $n): callable|string { $r = new Id(); return $r; }",
     "/** @param string $s */ function take($s): void {} function g(): void { $v = Id::m(1); take($v); }", &[]),
    ("not_static", COERCIVE, "static function m(int $n): static { $r = new Pl(); return $r; }",
     "function int(int $n): void {} function g(): void { int(Id::m(1)); }", &[]),
    ("static_of_a_final_class", COERCIVE,
     "static function m(int $n): static|string { $r = new Id(); return $r; }",
     "function int(int $n): void {} function g(): void { int(Id::m(1)); }", &[ID]),
    // What is no returned value at all.
    ("a_generator", COERCIVE, "static function m(): iterable { yield 1; return new Pl(); }",
     "function g(): void { $v = Id::m(); foreach ($v as $x) {} }", &[]),
    ("a_reference", COERCIVE, "static function &m(): string { static $x = 5; return $x; }",
     "/** @param string $s */ function take($s): void {} function g(): void { $v = Id::m(); take($v); }", &[]),
];

#[test]
fn the_rows_beside_the_table_answer_as_php_does() {
    let mut wrong = Vec::new();
    for (id, mode, bodies, rest, want) in ROWS {
        let got: Vec<&str> = findings(&program(mode, bodies, rest))
            .iter()
            .map(|d| d.id)
            .filter(|id| !id.starts_with("untyped.") && !id.ends_with("return-mismatch"))
            .collect();
        if got != *want {
            wrong.push(format!("{id}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An argument the parameter's type converts stays in the text that names the call.
#[test]
fn a_converted_argument_is_still_written_in_the_binding_site() {
    let src = program(COERCIVE, "", "function int(int $n): void {}
        function f(string $a, $b) { int($b); } function g(): void { f(new Id(), 's'); }");
    let messages: Vec<String> = findings(&src).into_iter().map(|d| d.message).collect();
    assert!(messages.iter().any(|m| m.contains("bound at f(new Id(), \"s\") call")), "{messages:?}");
}
