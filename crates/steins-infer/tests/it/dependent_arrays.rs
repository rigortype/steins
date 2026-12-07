//! PHPStan 2.4's dependent arrays (issue #1169): an array whose key declares a
//! template its value is written with — `array<K of key-of<Config>, Config[K]>`,
//! the unsealed `array{a: int, ...<K of string, V>}`, `class-string-map<T of Foo, T>`.
//!
//! Every type-carrying tag parses them, so none reports `phpdoc.unparsable`; a
//! spelling PHPStan's parser rejects still does. The meaning is the widest
//! Steins can hold: the bound is the key, a mention of `K` in the value is
//! opaque, and what PHPStan resolves to an error type (a bound that is not an
//! array key, a declaration in any other position) is opaque whole, as is
//! `class-string-map`, which Steins does not enforce. So the key is still
//! checked against the bound, and nothing about the value is ever read
//! narrower than PHPStan reads it.

use steins_infer::{
    Diagnostic, PARAM_MISMATCH_ID, PHPDOC_PROP_MISMATCH_ID, PHPDOC_UNKNOWN_VOCABULARY_ID,
    PHPDOC_UNPARSABLE_ID, RETURN_MISMATCH_ID, check,
};
use steins_syntax::SourceTree;

fn findings(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php")
}

/// The messages `id` reports for `src`, in emission order.
fn reported(src: &str, id: &str) -> Vec<String> {
    findings(src).into_iter().filter(|d| d.id == id).map(|d| d.message).collect()
}

/// A free function `f` taking `$p` under `@param {ty}`, called once with `arg`.
fn param_call(ty: &str, arg: &str) -> String {
    format!("<?php\n/** @param {ty} $p */\nfunction f(array $p): void {{}}\nf({arg});\n")
}

#[test]
fn every_type_carrying_tag_parses_a_declared_key() {
    // Each docblock, and the declaration it heads.
    let sources = [
        ("@param array<K of 'a'|'b', int> $p", "function f(array $p): void {}"),
        ("@param array<K as 'a'|'b', int> $p", "function f(array $p): void {}"),
        ("@param non-empty-array<K of string, int> $p", "function f(array $p): void {}"),
        ("@return array<K of string, list<K>>", "function f(): array { return []; }"),
        ("@param class-string-map<T of \\stdClass, T> $m", "function f(array $m): void {}"),
        ("@param array{a: int, ...<K of string, int>} $s", "function f(array $s): void {}"),
        ("@phpstan-assert array<K of string, int> $p", "function f(mixed $p): void {}"),
        ("@phpstan-type Row array<K of string, K>", "class C {}"),
        ("@template T of array<K of string, int>", "class C {}"),
        (
            "@param array<\n *   K of key-of<Config>|int,\n *   Config[K],\n * > $p",
            "function f(array $p): void {}",
        ),
    ];
    let sources = sources
        .map(|(tag, decl)| format!("<?php\n/** {tag} */\n{decl}\n"))
        .into_iter()
        .chain([
            "<?php\nclass C {\n/** @var array<K of int, string> */\npublic array $p = [];\n}\n",
            "<?php\nfunction f(): void {\n/** @var array<K of int, string> $x */\n$x = [];\n}\n",
        ].map(str::to_owned));
    for src in sources {
        assert_eq!(reported(&src, PHPDOC_UNPARSABLE_ID), Vec::<String>::new(), "{src}");
    }
}

#[test]
fn a_spelling_phpstan_rejects_still_does_not_parse() {
    for ty in [
        "array<K of>",
        "array{...<K of int>}",
        "Foo<covariant T of Bar>",
        "list{...<K of int, string>}",
        "non-empty-array{a: int, ...<K of string, int>}",
    ] {
        let src = format!("<?php\n/** @param {ty} $p */\nfunction f($p): void {{}}\n");
        assert_eq!(reported(&src, PHPDOC_UNPARSABLE_ID).len(), 1, "{ty}");
    }
}

/// The key is the bound: a key outside it is rejected as PHPStan rejects it,
/// a key inside it is not, and the value type is still checked where it does
/// not mention the template.
#[test]
fn the_key_is_checked_against_the_bound() {
    let ty = "array<K of 'a'|'b', int>";
    let outside = reported(&param_call(ty, "['c' => 1]"), PARAM_MISMATCH_ID);
    assert_eq!(outside.len(), 1, "{outside:?}");
    assert!(outside[0].contains("array<('a' | 'b'), int>"), "{outside:?}");
    assert_eq!(reported(&param_call(ty, "['a' => 's']"), PARAM_MISMATCH_ID).len(), 1);
    assert!(reported(&param_call(ty, "['a' => 1, 'b' => 2]"), PARAM_MISMATCH_ID).is_empty());
    // `non-empty-array` keeps its emptiness.
    let non_empty = "non-empty-array<K of string, int>";
    assert_eq!(reported(&param_call(non_empty, "[]"), PARAM_MISMATCH_ID).len(), 1);
}

/// A mention of the template is opaque, never the bound and never a class:
/// `list<K>` at key `'a'` is `list<'a'>` upstream, which `[1]` is not — Steins
/// cannot say so and stays silent rather than guess.
#[test]
fn a_mention_of_the_template_is_opaque() {
    let ty = "array<K of string, list<K>>";
    assert!(reported(&param_call(ty, "['a' => [1]]"), PARAM_MISMATCH_ID).is_empty());
    // The rest of the value is still read: a list is still a list.
    assert_eq!(reported(&param_call(ty, "['a' => 1]"), PARAM_MISMATCH_ID).len(), 1);
    // And the key is still the bound.
    assert_eq!(reported(&param_call(ty, "[1 => ['x']]"), PARAM_MISMATCH_ID).len(), 1);
}

/// A class named like the template does not capture its mentions.
#[test]
fn a_class_named_like_the_template_is_not_read() {
    let src = "<?php\nfinal class K {}\n\
               /** @return array<K of string, K> */\n\
               function f(): array { return ['x' => 1]; }\n";
    assert!(reported(src, RETURN_MISMATCH_ID).is_empty(), "{:?}", findings(src));
    // Nor a shape keyed by it, which upstream reads as the template.
    let shape = param_call("array<K of string, array{K: int}>", "['a' => ['b' => 1]]");
    assert!(reported(&shape, PARAM_MISMATCH_ID).is_empty(), "{:?}", findings(&shape));
}

/// What PHPStan resolves to an error type, in whole or in one argument, Steins
/// reads as opaque: a bound that is not an array key, a declaration anywhere
/// but an array's key. So is `class-string-map<T of Foo, T>`, which PHPStan
/// reads as `array<class-string<T>, T>` but Steins does not enforce, as it
/// does not enforce `class-string-map<T, T>`.
#[test]
fn an_error_type_upstream_is_opaque() {
    for ty in [
        "array<K of float, int>",
        "array<K of \\stdClass, int>",
        "array<K of int>",
        "array<int, K of int>",
        "array<K of int, J of int>",
        "class-string-map<T of \\stdClass, T>",
    ] {
        let src = param_call(ty, "['x' => 1.5]");
        assert!(reported(&src, PARAM_MISMATCH_ID).is_empty(), "{ty}: {:?}", findings(&src));
    }
}

#[test]
fn an_unsealed_shape_key_is_checked_against_the_bound() {
    let ty = "array{a: int, ...<K of 'x'|'y', int>}";
    assert!(reported(&param_call(ty, "['a' => 1, 'x' => 2]"), PARAM_MISMATCH_ID).is_empty());
    assert_eq!(reported(&param_call(ty, "['a' => 's', 'x' => 2]"), PARAM_MISMATCH_ID).len(), 1);
    let mention = "array{a: int, ...<K of string, list<K>>}";
    assert!(reported(&param_call(mention, "['a' => 1, 'x' => [3]]"), PARAM_MISMATCH_ID).is_empty());
}

#[test]
fn a_property_var_reads_the_same_way() {
    let src = "<?php\nclass C {\n/** @var array<K of int, list<K>> */\npublic $p = [];\n\
               public function set(): void { $this->p = 'x'; }\n}\n";
    let messages = reported(src, PHPDOC_PROP_MISMATCH_ID);
    assert_eq!(messages.len(), 1, "{:?}", findings(src));
    assert!(messages[0].contains("@var array<int, list<K>>"), "{messages:?}");
}

/// The vocabulary walk reads the type as written: a spelling inside an opaque
/// dependent array is still judged, and the template's own name is not one.
#[test]
fn unknown_vocabulary_reads_through_the_declaration() {
    let inside = "<?php\n/** @param class-string-map<T of \\stdClass, foo-bar> $m */\n\
                  function f(array $m): void {}\n";
    assert_eq!(reported(inside, PHPDOC_UNKNOWN_VOCABULARY_ID).len(), 1);
    let bound = "<?php\n/** @param array<K of foo-bar, int> $m */\nfunction f(array $m): void {}\n";
    assert_eq!(reported(bound, PHPDOC_UNKNOWN_VOCABULARY_ID).len(), 1);
    let named = "<?php\n/** @param array<k-ey of string, list<k-ey>> $m */\n\
                 function f(array $m): void {}\n";
    assert!(reported(named, PHPDOC_UNKNOWN_VOCABULARY_ID).is_empty());
}

/// A qualified declared name is the template wherever it is written the same
/// way, not the class of that name (review witness for #1169).
#[test]
fn a_qualified_template_name_is_not_its_class() {
    let src = "<?php\nnamespace App;\nfinal class K {}\n\
               /** @param array<\\App\\K of string, \\App\\K> $p */\n\
               function f(array $p): void {}\nf(['a' => 'a']);\n\
               /** @param array<App\\K of string, App\\K> $p */\n\
               function g(array $p): void {}\ng(['a' => 'a']);\n";
    assert!(reported(src, PARAM_MISMATCH_ID).is_empty(), "{:?}", findings(src));
}

/// A `@phpstan-type` body and a `@template` bound are read the same way as a
/// `@param`: the key is the bound, the mention opaque.
#[test]
fn an_alias_body_and_a_template_bound_read_the_same_way() {
    let alias = "<?php\n/** @phpstan-type Row array<K of string, list<K>> */\nfinal class A {\n\
                 /** @param Row $p */\npublic function f(array $p): void {}\n\
                 public function g(): void {\n\
                 $this->f([1 => ['x']]);\n$this->f(['a' => [1]]);\n}\n}\n";
    let messages = reported(alias, PARAM_MISMATCH_ID);
    assert_eq!(messages.len(), 1, "{:?}", findings(alias));
    assert!(messages[0].contains("[1 => ['x']]"), "{messages:?}");

    let bound = "<?php\n/**\n * @template T of array<K of 'a'|'b', int>\n * @param T $p\n */\n\
                 function f(array $p): void {}\nf(['c' => 1]);\nf(['a' => 1]);\n";
    let messages = reported(bound, PARAM_MISMATCH_ID);
    assert_eq!(messages.len(), 1, "{:?}", findings(bound));
    assert!(messages[0].contains("['c' => 1]"), "{messages:?}");
}
