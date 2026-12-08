//! Issue #1191 — two PHPStan 2.4 vocabulary gaps: `callable-array` is
//! vocabulary, PHPStan's `array&callable`; and `value-of<E>` for an enum `E` is
//! the union of its cases' backing values (`ValueOfType::getResult`).

use steins_infer::{
    Diagnostic, PARAM_MISMATCH_ID, PHPDOC_UNKNOWN_VOCABULARY_ID, RETURN_MISMATCH_ID, check,
};
use steins_syntax::SourceTree;

fn findings(src: &str, id: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php").into_iter().filter(|d| d.id == id).collect()
}

fn count(src: &str, id: &str) -> usize {
    findings(src, id).len()
}

const SUIT: &str = "<?php\nenum Suit: string { case Hearts = 'h'; case Spades = 's'; }\n\
    /** @param value-of<Suit> $v */\nfunction f(string $v): void {}\n";

#[test]
fn value_of_a_backed_enum_is_its_backing_values() {
    assert_eq!(count(&format!("{SUIT}f('h');\nf('s');\n"), PARAM_MISMATCH_ID), 0);
    assert_eq!(count(&format!("{SUIT}f('clubs');\n"), PARAM_MISMATCH_ID), 1);
    // The type holds the scalars, not the case: an object is never one, but the
    // value domain cannot judge it, so it stays silent rather than guess.
    assert_eq!(count(&format!("{SUIT}f(Suit::Hearts);\n"), PARAM_MISMATCH_ID), 0);
    // An int-backed enum, and a return.
    let int = "<?php\nenum Level: int { case Low = 1; case High = 3; }\n\
        /** @return value-of<Level> */\nfunction l() { return 2; }\n\
        /** @return value-of<Level> */\nfunction m() { return 3; }\n";
    assert_eq!(count(int, RETURN_MISMATCH_ID), 1);
}

#[test]
fn value_of_a_pure_enum_is_never() {
    // `ValueOfType::getResult`: no backing value, so `NeverType`, which accepts
    // nothing.
    let src = "<?php\nenum Pure { case A; }\n/** @param value-of<Pure> $v */\n\
        function f($v): void {}\nf('A');\n";
    assert_eq!(count(src, PARAM_MISMATCH_ID), 1);
}

#[test]
fn value_of_what_is_not_read_off_a_declaration_is_silent() {
    for src in [
        // `key-of<Suit>` asks an enum object for its keys: an `ErrorType` upstream.
        "<?php\nenum Suit: string { case Hearts = 'h'; }\n\
         /** @param key-of<Suit> $v */\nfunction f($v): void {}\nf('x');\n",
        // A case whose backing value is no literal.
        "<?php\nenum Suit: string { const X = 'h'; case Hearts = self::X; }\n\
         /** @param value-of<Suit> $v */\nfunction f($v): void {}\nf('x');\n",
        // A class that is no enum, and one Steins cannot find.
        "<?php\nclass Suit {}\n/** @param value-of<Suit> $v */\nfunction f($v): void {}\nf('x');\n",
        "<?php\n/** @param value-of<Missing> $v */\nfunction f($v): void {}\nf('x');\n",
        // A template name, whatever its bound.
        "<?php\nenum Suit: string { case Hearts = 'h'; }\n\
         /**\n * @template T of Suit\n * @param value-of<T> $v\n */\nfunction f($v): void {}\nf('x');\n",
    ] {
        assert_eq!(count(src, PARAM_MISMATCH_ID), 0, "{src}");
    }
}

const PAIR: &str = "<?php\nfinal class Greeter { public function greet(): void {} }\n\
    /** @param callable-array $c */\nfunction f(array $c): void {}\n";

#[test]
fn callable_array_is_vocabulary() {
    // On master: `phpdoc.unknown-vocabulary` ("a class name cannot contain `-`").
    assert_eq!(count(PAIR, PHPDOC_UNKNOWN_VOCABULARY_ID), 0);
}

#[test]
fn callable_array_rejects_only_what_is_no_pair() {
    assert_eq!(count(&format!("{PAIR}f([1, 2]);\n"), PARAM_MISMATCH_ID), 1);
    assert_eq!(count(&format!("{PAIR}f(['Greeter', 1]);\n"), PARAM_MISMATCH_ID), 1);
    assert_eq!(count(&format!("{PAIR}f(['a', 'b', 'c']);\n"), PARAM_MISMATCH_ID), 1);
    // A pair is a `Maybe`: whether the method exists is not decided here — an
    // object in it included, which the value domain cannot represent.
    for ok in ["[new Greeter(), 'greet']", "[new Greeter(), 'missing']", "['Greeter', 'greet']"] {
        assert_eq!(count(&format!("{PAIR}f({ok});\n"), PARAM_MISMATCH_ID), 0, "{ok}");
    }
    let ret = "<?php\nfinal class Greeter { public function greet(): void {} }\n\
        /** @return callable-array */\nfunction r() { return [new Greeter(), 'greet']; }\n";
    assert_eq!(count(ret, RETURN_MISMATCH_ID), 0);
}
