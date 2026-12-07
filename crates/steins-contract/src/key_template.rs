//! The template an array type declares for its own key (issue #1169).
//!
//! PHPStan 2.4 reads `array<K of key-of<Config>, Config[K]>`, the unsealed
//! `array{a: int, ...<K of string, list<K>>}` and `class-string-map<T of Foo, T>`
//! as **dependent arrays**: each entry is a key `k` of the bound with a value of
//! the value type in which `K` is `k`. Steins has no type for that correlation,
//! so it reads the widest type that contains it: the bound as the key, and the
//! value with every mention of `K` left opaque.
//!
//! [`erase_key_templates`] rewrites a parsed type into that reading. It is a
//! widening by construction, never a narrowing, which is the whole of its
//! contract:
//!
//! - **The key is the bound, only when the bound is an array key.** PHPStan
//!   resolves a dependent array whose bound is not provably `int|string` to an
//!   error type, which accepts anything; so a bound this crate cannot prove to
//!   be one makes the whole type opaque instead.
//! - **A mention of `K` is opaque.** The value at a key is the value type at
//!   that key's `K`; substituting the bound for `K` is only a widening where
//!   `K` occurs covariantly, and an in-scope `@phpstan-type K` takes precedence
//!   over the template upstream. [`TypeKind::Unsupported`] is the reading that
//!   is right in every position and under every name collision — the same node
//!   an undeclared-bound `@template` name becomes. A mention matches the
//!   declared name as written, case-blind — `\\App\\K` declared is `\\App\\K`
//!   mentioned — which can only over-match, the opaque side.
//! - **Every other declaration is opaque whole.** `class-string-map<T of Foo, T>`
//!   is a dependent array upstream too (`array<class-string<T>, T>`), but
//!   `class-string-map` is vocabulary Steins does not enforce, as it does not
//!   for `class-string-map<T, T>`. A declaration anywhere else is an error type
//!   upstream, either the whole type (`Foo<T of Bar, T>`, a declaration first in
//!   a generic that is not an array) or just that argument (`Foo<int, T of Bar>`
//!   is an ordinary generic with one error argument); the whole type opaque is
//!   wider than either.

use steins_phpdoc::ast::{
    ArrayShape, ConditionalSubject, ConstExpr, GenericArg, ShapeKey, Type, TypeKind, Variance,
};

use crate::normalize::subsumes;
use crate::{array_key, lower};

/// Rewrite every dependent array in `ty` into the plain array type that
/// contains it (issue #1169), a widening and never a narrowing:
/// `array<K of B, V>` becomes `array<B, V>` with every mention of `K` in `V`
/// an opaque [`TypeKind::Unsupported`] node, and the same for an unsealed
/// shape's `...<K of B, V>`. A bound not provably `int|string` (an error type
/// upstream), a declaration in any other position (an error type upstream, for
/// the whole type or for that argument), and `class-string-map<T of Foo, T>`
/// (a dependent array upstream, vocabulary Steins does not enforce) make the
/// whole generic or shape opaque. A type that declares no template is
/// untouched.
pub fn erase_key_templates(ty: &mut Type) {
    match &mut ty.kind {
        TypeKind::Generic { args, .. } if args.iter().any(|a| is_declaration(&a.ty)) => {
            erase_dependent_generic(ty);
        }
        TypeKind::ArrayShape(shape) if declares_key(shape) => erase_dependent_shape(ty),
        TypeKind::TemplateDeclaration { .. } => make_opaque(ty),
        _ => for_each_child_mut(ty, &mut erase_key_templates),
    }
}

/// Whether `ty` is a `K of B` declaration.
pub(crate) fn is_declaration(ty: &Type) -> bool {
    matches!(ty.kind, TypeKind::TemplateDeclaration { .. })
}

/// Whether the unsealed tail of `shape` declares its key: `...<K of B, V>`.
pub(crate) fn declares_key(shape: &ArrayShape) -> bool {
    shape.unsealed.as_ref().and_then(|u| u.key.as_deref()).is_some_and(is_declaration)
}

/// `array<K of B, V>` / `non-empty-array<K of B, V>` → `array<B, V′>`; any
/// other generic carrying a declaration → opaque.
fn erase_dependent_generic(ty: &mut Type) {
    let TypeKind::Generic { base, args } = &mut ty.kind else { return };
    // `TypeNodeResolver::resolveDependentArrayTypeNode`: the lowercased name,
    // exactly two invariant arguments, the declaration first and only there.
    let array = matches!(base.to_ascii_lowercase().as_str(), "array" | "non-empty-array");
    let dependent_array = array
        && args.len() == 2
        && args.iter().all(|a| a.variance == Variance::Invariant)
        && is_declaration(&args[0].ty)
        && !is_declaration(&args[1].ty);
    if !dependent_array {
        return make_opaque(ty);
    }
    let [key, value] = &mut args[..] else { return };
    let Some(bound) = key_bound(&mut key.ty, &mut value.ty) else { return make_opaque(ty) };
    *key = GenericArg { variance: Variance::Invariant, ty: bound };
}

/// `array{…, ...<K of B, V>}` → `array{…, ...<B, V′>}`.
fn erase_dependent_shape(ty: &mut Type) {
    let TypeKind::ArrayShape(shape) = &mut ty.kind else { return };
    for item in &mut shape.items {
        erase_key_templates(&mut item.value);
    }
    let Some(tail) = shape.unsealed.as_mut() else { return };
    let Some(key) = tail.key.as_deref_mut() else { return };
    let Some(bound) = key_bound(key, &mut tail.value) else { return make_opaque(ty) };
    tail.key = Some(Box::new(bound));
}

/// The bound a declared key stands for, with every mention of the declared
/// name in `value` made opaque — or `None` when the bound is not provably an
/// array key, which PHPStan resolves to an error type.
fn key_bound(declaration: &mut Type, value: &mut Type) -> Option<Type> {
    let TypeKind::TemplateDeclaration { name, bound } = &mut declaration.kind else {
        return None;
    };
    erase_key_templates(bound);
    if !subsumes(&array_key(), &lower(bound)).is_yes() {
        return None;
    }
    blank_template(value, name);
    erase_key_templates(value);
    Some((**bound).clone())
}

/// Make every mention of the template `name` in `ty` opaque: a bare
/// identifier, and a node that would read it as something narrower — a shape
/// keyed by it, a constant fetched from it.
fn blank_template(ty: &mut Type, name: &str) {
    // The declared name as written, case-blind: `array<\\App\\K of string, \\App\\K>`
    // declares the template `\\App\\K`, and only a spelling that differs from it
    // (`\\K` beside a declared `K`) names a class.
    let names = |written: &str| written.eq_ignore_ascii_case(name);
    let mentioned = match &ty.kind {
        TypeKind::Identifier(written) => names(written),
        TypeKind::Const(ConstExpr::Fetch { class, .. }) => names(class),
        TypeKind::ArrayShape(shape) => {
            shape.items.iter().any(|it| key_names(it.key.as_ref(), &names))
        }
        TypeKind::ObjectShape(items) => items.iter().any(|it| key_names(it.key.as_ref(), &names)),
        _ => false,
    };
    if mentioned {
        return make_opaque(ty);
    }
    for_each_child_mut(ty, &mut |child| blank_template(child, name));
}

fn key_names(key: Option<&ShapeKey>, names: &dyn Fn(&str) -> bool) -> bool {
    match key {
        Some(ShapeKey::Ident(written)) => names(written),
        Some(ShapeKey::ConstFetch { class, .. }) => names(class),
        _ => false,
    }
}

/// Replace `ty` by an opaque node spelled as it was written.
fn make_opaque(ty: &mut Type) {
    ty.kind = TypeKind::Unsupported(ty.to_string());
}

/// Hand every child type of one node to `f`, once: the positions a type walk
/// descends into.
fn for_each_child_mut(ty: &mut Type, f: &mut dyn FnMut(&mut Type)) {
    match &mut ty.kind {
        TypeKind::Nullable(inner) | TypeKind::Array(inner) => f(inner),
        TypeKind::Union { types, .. } | TypeKind::Intersection(types) => {
            types.iter_mut().for_each(f);
        }
        TypeKind::Generic { args, .. } => args.iter_mut().for_each(|a| f(&mut a.ty)),
        TypeKind::OffsetAccess { base, offset } => {
            f(base);
            f(offset);
        }
        TypeKind::ArrayShape(s) => {
            s.items.iter_mut().for_each(|it| f(&mut it.value));
            if let Some(tail) = &mut s.unsealed {
                f(&mut tail.value);
                if let Some(k) = &mut tail.key {
                    f(k);
                }
            }
        }
        TypeKind::ObjectShape(items) => items.iter_mut().for_each(|it| f(&mut it.value)),
        TypeKind::Callable(c) => {
            c.params.iter_mut().for_each(|p| f(&mut p.ty));
            f(&mut c.return_type);
        }
        TypeKind::Conditional(c) => {
            if let ConditionalSubject::Type(t) = &mut c.subject {
                f(t);
            }
            f(&mut c.target);
            f(&mut c.if_type);
            f(&mut c.else_type);
        }
        TypeKind::TemplateDeclaration { bound, .. } => f(bound),
        TypeKind::Identifier(_)
        | TypeKind::This
        | TypeKind::Const(_)
        | TypeKind::Unsupported(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContractTy, lower_str};

    /// The canonical form of `input` read as the plain type containing it.
    fn erased(input: &str) -> String {
        let parsed = steins_phpdoc::parse_type(input).expect("the spelling parses");
        assert!(parsed.at_end, "`{input}` parses to the end");
        let mut ty = parsed.ty;
        erase_key_templates(&mut ty);
        ty.to_string()
    }

    #[test]
    fn a_dependent_array_is_the_array_keyed_by_its_bound() {
        assert_eq!(erased("array<K of 'a'|'b', int>"), "array<('a' | 'b'), int>");
        assert_eq!(erased("array<K as string, int>"), "array<string, int>");
        // The spelling PHPStan's release notes give `class-string-map<T of Foo, T>`.
        assert_eq!(
            erased("array<T of class-string<Foo>, new<T>>"),
            "array<class-string<Foo>, new<T>>",
        );
        assert_eq!(erased("non-empty-array<K of int, string>"), "non-empty-array<int, string>");
        assert_eq!(
            erased("array{a: int, ...<K of string, int>}"),
            "array{a: int, ...<string, int>}",
        );
    }

    /// A mention of the template stays spelled as written, as an opaque node —
    /// in every position, and under the declaring array's own nesting.
    #[test]
    fn a_mention_of_the_template_is_opaque() {
        let check = |input: &str, expected: &str| {
            let parsed = steins_phpdoc::parse_type(input).unwrap();
            let mut ty = parsed.ty;
            erase_key_templates(&mut ty);
            assert_eq!(ty.to_string(), expected, "{input}");
            ty
        };
        let ty = check("array<K of string, list<K>>", "array<string, list<K>>");
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        let TypeKind::Generic { args: inner, .. } = &args[1].ty.kind else { panic!("{ty}") };
        assert!(matches!(&inner[0].ty.kind, TypeKind::Unsupported(n) if n == "K"), "{ty}");
        // Case-blind: over-matching is the opaque side.
        check("array<K of string, k|int>", "array<string, (k | int)>");
        // A spelling other than the declared one is a class, never the template.
        let ty = check("array<K of string, \\K>", "array<string, \\K>");
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        assert!(matches!(&args[1].ty.kind, TypeKind::Identifier(_)), "{ty}");
        // A qualified declared name is matched as written.
        let ty = check("array<\\App\\K of string, \\App\\K>", "array<string, \\App\\K>");
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        assert!(matches!(&args[1].ty.kind, TypeKind::Unsupported(_)), "{ty}");
        // A shape keyed by the template, a constant fetched from it: opaque whole.
        let ty = check("array<K of string, array{K: int}>", "array<string, array{K: int}>");
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        assert!(matches!(&args[1].ty.kind, TypeKind::Unsupported(_)), "{ty}");
        let ty = check("array<K of string, K::FOO>", "array<string, K::FOO>");
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        assert!(matches!(&args[1].ty.kind, TypeKind::Unsupported(_)), "{ty}");
    }

    #[test]
    fn nested_and_inner_declarations_erase_too() {
        assert_eq!(erased("list<array<K of int, string>>"), "list<array<int, string>>");
        assert_eq!(
            erased("array<K of string, array<J of int, K>>"),
            "array<string, array<int, K>>",
        );
        // An inner bound naming the outer template is no array key Steins can
        // prove: the inner array is opaque whole.
        let parsed = steins_phpdoc::parse_type("array<K of string, array<J of K, int>>").unwrap();
        let mut ty = parsed.ty;
        erase_key_templates(&mut ty);
        let TypeKind::Generic { args, .. } = &ty.kind else { panic!("{ty}") };
        assert!(matches!(&args[1].ty.kind, TypeKind::Unsupported(_)), "{ty}");
    }

    /// What upstream resolves to an error type, in whole or in one argument, and
    /// `class-string-map` (a dependent array upstream, unenforced here), is
    /// opaque whole.
    #[test]
    fn everything_but_an_array_keyed_by_an_array_key_bound_is_opaque() {
        for input in [
            "array<K of float, int>",
            "array<K of \\stdClass, int>",
            "array<K of int|null, int>",
            "array<K of int>",
            "array<int, K of int>",
            "array<K of int, J of int>",
            "\\array<K of int, int>",
            "iterable<K of int, int>",
            "list<K of int>",
            "Foo<T of Bar, T>",
            "class-string-map<T of Foo, T>",
            "array{...<K of float, int>}",
        ] {
            let parsed = steins_phpdoc::parse_type(input).unwrap();
            let mut ty = parsed.ty;
            erase_key_templates(&mut ty);
            assert!(matches!(ty.kind, TypeKind::Unsupported(_)), "{input}: {ty}");
            assert_eq!(lower_str(input), Some(ContractTy::Opaque), "{input}");
        }
    }

    /// `lower` reads a declaration itself, so `lower_str` callers get the same
    /// widening as the envelope readers that erase first.
    #[test]
    fn lowering_reads_the_dependent_array_as_the_plain_one() {
        assert_eq!(lower_str("array<K of 'a'|'b', int>"), lower_str("array<'a'|'b', int>"));
        assert_eq!(
            lower_str("array{...<K of int, string>}"),
            lower_str("array{...<int, string>}"),
        );
        assert_eq!(lower_str("?array<K of int, string>"), lower_str("?array<int, string>"));
    }

    #[test]
    fn a_type_without_a_declaration_is_untouched() {
        for input in ["array<int, string>", "array{a: int, ...<string, K>}", "Foo<of, of>"] {
            assert_eq!(erased(input), steins_phpdoc::parse_type(input).unwrap().ty.to_string());
        }
    }
}
