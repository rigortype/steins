//! A template declared in a generic argument or an unsealed shape's key (issue
//! #1169): `array<K of key-of<Config>, Config[K]>`, `class-string-map<T of Foo, T>`,
//! `array{...<K of string, V>}`. The inputs and verdicts are phpstan/phpdoc-parser
//! 2.6.0's own `TypeParserTest` cases (the version PHPStan 2.4.0 ships), with the
//! canonical form its `__toString()` gives; the oracle corpus is still pinned
//! before the grammar, so these stand in for it until the pin moves.

use steins_phpdoc::{TypeKind, parse_type};

/// Parses whole, and canonicalizes as the reference parser does.
#[track_caller]
fn assert_canonical(input: &str, expected: &str) {
    let parsed = parse_type(input).unwrap_or_else(|e| panic!("`{input}` must parse: {e}"));
    assert!(parsed.at_end, "`{input}` must parse to the end");
    assert_eq!(parsed.ty.to_string(), expected, "canonical form of `{input}`");
}

#[test]
fn a_generic_argument_declares_a_template() {
    assert_canonical("class-string-map<T of Foo, T>", "class-string-map<T of Foo, T>");
    // `as` is read as `of`, and reprints as it.
    assert_canonical("class-string-map<T as Foo, list<T>>", "class-string-map<T of Foo, list<T>>");
    assert_canonical(
        "array<\n\tK of key-of<Config>|int,\n\tConfig[K],\n>",
        "array<K of (key-of<Config> | int), Config[K]>",
    );
    assert_canonical("non-empty-array<K of string, int>", "non-empty-array<K of string, int>");
    // The grammar reads it in any argument; only the lowering gives it a meaning.
    assert_canonical("Foo<int, T of Bar>", "Foo<int, T of Bar>");
    assert_canonical("array<K of int>", "array<K of int>");
}

#[test]
fn the_declaration_is_its_own_node() {
    let ty = parse_type("array<K of 'a'|'b', int>").unwrap().ty;
    let TypeKind::Generic { args, .. } = &ty.kind else { panic!("parsed as {ty}") };
    let TypeKind::TemplateDeclaration { name, bound } = &args[0].ty.kind else {
        panic!("key parsed as {}", args[0].ty)
    };
    assert_eq!(name, "K");
    assert_eq!(bound.to_string(), "('a' | 'b')");
    assert_eq!(args[1].ty.to_string(), "int");
}

#[test]
fn an_identifier_named_of_is_still_an_identifier() {
    assert_canonical("Foo<covariant of, of>", "Foo<covariant of, of>");
    assert_canonical("array{...<of, string>}", "array{...<of, string>}");
}

#[test]
fn a_variance_keyword_leaves_no_room_for_a_declaration() {
    // `covariant T` reads `T` as the type, so the `of` after it is trailing input.
    let parsed = parse_type("Foo<covariant T of Bar>");
    assert!(parsed.is_err(), "{parsed:?}");
}

#[test]
fn an_unsealed_shape_key_declares_a_template() {
    assert_canonical(
        "array{a: int, ...<K of key-of<Config>|int, Config[K]>}",
        "array{a: int, ...<K of (key-of<Config> | int), Config[K]>}",
    );
    let ty = parse_type("array{...<K of string, list<K>>}").unwrap().ty;
    let TypeKind::ArrayShape(shape) = &ty.kind else { panic!("parsed as {ty}") };
    let tail = shape.unsealed.as_ref().expect("the tail parsed");
    let key = tail.key.as_ref().expect("the key parsed");
    let declared = matches!(&key.kind, TypeKind::TemplateDeclaration { name, .. } if name == "K");
    assert!(declared, "{key}");
    assert_eq!(tail.value.to_string(), "list<K>");
}

#[test]
fn malformed_declarations_still_do_not_parse() {
    // A declaration with no bound.
    assert!(parse_type("Foo<T of>").is_err());
    // A declared key with no value type after it.
    assert!(parse_type("array{...<K of int>}").is_err());
    // A list shape's tail has no key, so it declares nothing.
    assert!(parse_type("list{...<K of int, string>}").is_err());
    // Upstream reads the keyed tail grammar for `array{…}` only; a
    // `non-empty-array{…}` tail declares nothing.
    assert!(parse_type("non-empty-array{a: int, ...<K of string, int>}").is_err());
}
