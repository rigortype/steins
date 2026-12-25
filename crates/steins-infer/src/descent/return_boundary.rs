//! What PHP's return boundary leaves of the value a body returns (ADR-0057 §3 T2, issue
//! #1174). A native return type is checked in the mode of the file that declares it: under
//! `strict_types=1` a value of another type throws and the call returns nothing, and
//! without it a scalar or a `Stringable` object is converted. A summary carries the body's
//! value only where the boundary hands it on as it was, and the one conversion both modes
//! make. The caller keeps its declared arms for the rest.
//!
//! | The body returns | Under | PHP hands back | The summary |
//! | --- | --- | --- | --- |
//! | anything | no type, `mixed` | it | it |
//! | an object | a class it is, `object`, `self`, a union with one of them | it | it |
//! | an object not known to be of a union's classes | a type with a `string` arm | its `__toString()`, strict: throws, or it | nothing |
//! | an object | scalars, `array`, a class it is not, `callable` with no `__invoke` | throws | nothing |
//! | an object not known to be one or not, or may be a `static` or a `callable` | a type with no `string` arm | it, or throws | it |
//! | a scalar | its own type, or a union with it | it | it |
//! | an int | `float`, and no `int` arm | the float, strict too | the float |
//! | a scalar | another scalar type, a union without its own | converted or throws, strict: throws | the type's own range |
//! | `null` | a nullable type | `null` | `null` |
//! | `null` | any other | throws | nothing |
//! | an array | `array`, `iterable` | it | it |
//! | an array | any other type | throws | nothing |
//!
//! A path that throws adds nothing to what the others return; one that converts adds the
//! type's own range, so `if ($c) { return 5; } return 'a';` under `: string` is not `'a'`.
//! A generator and a body that returns by reference have no such value (`join_summary`).
//!
//! A hint that lowers to no [`NativeType`] (`?array`, `self|string`, `callable`) is read by
//! its words. A class named in one is not looked up, so beside `string` it lets no object
//! cross; `static` does where the object's class cannot be the called one, or is final, and
//! `callable` where it is known whether it has an `__invoke`. Its scalars never cross in a
//! summary; the literal of a constant function does ([`returned_literal`]).
//!
//! An object is passed to a parameter under the same rows ([`object_enters`]).

use steins_domain::{Certainty, Fact, PhpStr, Val, php_float_repr};
use steins_syntax::{
    ArgValue, NativeType, Param, RetHintKind, ScalarType, Scope, Span, TypeMember,
};

use crate::arg_check::is_type_error;
use crate::coerce::{coerce_fact_to_native, weak_float, weak_int};
use crate::contract::IsA;
use crate::cx::Cx;
use crate::descent::scope_class;
use crate::dispatch::{Resolution, resolve_in_chain};
use crate::env::{ExitContribution, HeapObj, arg_of_val, singleton_fact};
use crate::return_arms::enforced_top_arms;

/// What an exit that returns `fact` contributes where the native type admits no part of it
/// as it is: the type's own range where PHP converts it, and nothing where it throws.
pub(crate) fn refused_exit(cx: &Cx, scope: &Scope, fact: &Fact) -> Option<ExitContribution> {
    let (ty, _) = cx.scope_return(scope)?;
    let converts = match fact {
        Fact::Shape { .. } | Fact::Singleton(Val::Null | Val::Array(_)) => false,
        Fact::Singleton(v) => !is_type_error(cx, ty, &arg_of_val(v)),
        _ => !cx.strict() && ty.members.iter().any(|m| matches!(m, TypeMember::Scalar(_))),
    };
    converts.then_some(ExitContribution::Floor)
}

/// The fact an exit crosses the boundary of `scope` with; `None` where the type's own range
/// is all that is known.
pub(super) fn returned_fact(cx: &Cx, scope: &Scope, fact: &Fact) -> Option<Fact> {
    let Some((ty, _)) = cx.scope_return(scope) else {
        // Under an enforced top there is no conversion, only the check: a fact it admits
        // whole crosses, and one it admits in part would show the caller a member no call
        // can return.
        let whole = match scope.ret_hint.map(|h| h.kind) {
            Some(RetHintKind::Top(top)) => enforced_top_arms(top)
                .iter()
                .any(|arm| steins_contract::admits_fact(arm, fact) == Certainty::Yes),
            _ => true,
        };
        return whole.then(|| fact.clone());
    };
    let left = coerce_fact_to_native(&scalars_of(ty), fact.clone())?;
    // That drops an arm of a union the type refuses, which is one PHP may convert.
    let dropped = match (fact, &left) {
        (Fact::Union { arms, .. }, Fact::Union { arms: kept, .. }) => kept.len() < arms.len(),
        (Fact::Union { .. }, _) => true,
        _ => false,
    };
    (!dropped || cx.strict()).then_some(left)
}

fn is_object(m: &TypeMember) -> bool {
    matches!(m, TypeMember::Instance { .. } | TypeMember::InstanceInter(_))
}

/// A literal as the caller of the function that returns it holds it.
pub(crate) struct Returned {
    pub(crate) value: ArgValue,
    /// Whether it is a float's string, whose digits the `precision` setting chooses. No fold
    /// may read those; that it is a numeric string holds under any.
    pub(crate) ambient: bool,
}

/// The literal a body returns, as the caller holds it: past the native type, which hands it
/// on, converts it, or throws. `None` where it throws, and where which of these is not
/// known. The rows are of a hint's words, and the same for one that lowers; every one was
/// run on PHP 8.6.1 in both modes (`tests/it/returned_literal.rs`).
///
/// | The literal | Under | The caller |
/// | --- | --- | --- |
/// | any | no type, `mixed` | it |
/// | `null` | `?T`, `null` | it |
/// | an int, a float, a string | its own word | it |
/// | `false`, `true` | `bool`, or the same word | it |
/// | an int | `float`, no `int` | the float, strict too |
/// | any string | `callable`, and it names an engine function | it |
/// | the same | `callable`, and it is no name (`'a b'`) | as if `callable` were not there |
/// | any other name | `callable`, where the rest does not convert it (`callable\|false`) | it |
/// | the same | `callable`, where the rest would (`callable\|bool`) | nothing |
/// | a scalar, strict | anything else | throws |
/// | a scalar, coercive | `int` | the int: of a bool, a numeric string or a float in range, cut |
/// | the same | `float`, unless `int` took it | the float: of a bool or a numeric string |
/// | the same | `string`, unless those took it | its string |
/// | the same | `bool`, unless those took it | its truth |
/// | anything | `array`, `iterable`, `object`, `self`, `static`, a class, `false` or `true` it is not | throws |
///
/// `int` takes a numeric string beside `float` only where it is written as an int. No body
/// that returns an array comes here ([`ArgValue::is_literal`]).
///
/// The price of not asking which functions the project declares ([`names_a_function`]):
/// `return 'mine';` under `: callable|bool`, coercive, is the string where `mine()` exists
/// and `true` where it does not, and the caller is told neither.
pub(crate) fn returned_literal(
    cx: &Cx,
    scope: &Scope,
    value: &ArgValue,
) -> Option<Returned> {
    let as_it_is = || Some(Returned { value: value.clone(), ambient: false });
    let Some(hint) = scope.ret_hint else { return as_it_is() };
    let (scalars, callable) = match (cx.scope_return(scope), hint.kind) {
        (Some((ty, _)), _) => (scalars_of(ty), false),
        // A `: void` or `: never` body that returns a value does not compile.
        (None, RetHintKind::Mixed | RetHintKind::Void | RetHintKind::Never) => return as_it_is(),
        (None, RetHintKind::Top(_)) => return None,
        (None, RetHintKind::Other) => {
            let words = hint_words(cx, hint.span);
            if words.iter().any(|w| w == "mixed") {
                return as_it_is();
            }
            (scalars_in(&words), words.iter().any(|w| w == "callable"))
        }
    };
    let converted = converted(&scalars, cx.strict(), value);
    let ArgValue::Str(name) = value else { return converted };
    if !callable || converted.as_ref().is_some_and(|c| c.value == *value) {
        return converted;
    }
    match names_a_function(name) {
        Certainty::Yes => as_it_is(),
        Certainty::No => converted,
        Certainty::Maybe => if converted.is_none() { as_it_is() } else { None },
    }
}

/// The scalar members of a type that lowers. No scalar is an instance of a class, so they
/// alone say what becomes of one.
fn scalars_of(ty: &NativeType) -> NativeType {
    NativeType {
        members: ty.members.iter().filter(|m| !is_object(m)).cloned().collect(),
        nullable: ty.nullable,
    }
}

/// The scalar members among the words of a hint that does not lower.
fn scalars_in(words: &[String]) -> NativeType {
    let member = |w: &String| {
        Some(match w.as_str() {
            "int" => TypeMember::Scalar(ScalarType::Int),
            "float" => TypeMember::Scalar(ScalarType::Float),
            "string" => TypeMember::Scalar(ScalarType::String),
            "bool" => TypeMember::Scalar(ScalarType::Bool),
            "false" => TypeMember::BoolLiteral(false),
            "true" => TypeMember::BoolLiteral(true),
            _ => return None,
        })
    };
    NativeType {
        members: words.iter().filter_map(member).collect(),
        nullable: words.iter().any(|w| w == "null" || w == "?"),
    }
}

/// What a boundary of the scalar type `ty` makes of `value`: `None` where it throws.
fn converted(ty: &NativeType, strict: bool, value: &ArgValue) -> Option<Returned> {
    let returned = |value| Some(Returned { value, ambient: false });
    // It, or an int as the float: the conversion both modes make.
    if let Some(Fact::Singleton(v)) = coerce_fact_to_native(ty, singleton_fact(value)?) {
        return returned(arg_of_val(&v));
    }
    if strict {
        return None;
    }
    let has = |scalar| ty.members.contains(&TypeMember::Scalar(scalar));
    // The order PHP tries a union's members in.
    let float_beside = has(ScalarType::Float);
    if has(ScalarType::Int)
        && let Some(i) = weak_int(value, float_beside)
    {
        return returned(ArgValue::Int(i));
    }
    if float_beside
        && let Some(f) = weak_float(value)
    {
        return returned(ArgValue::Float(f));
    }
    if has(ScalarType::String) {
        let (text, ambient) = match value {
            ArgValue::Int(i) => (i.to_string(), false),
            ArgValue::Bool(b) => (if *b { "1" } else { "" }.to_owned(), false),
            ArgValue::Float(f) => {
                let text = php_float_repr(*f);
                (text.strip_suffix(".0").map_or(text.clone(), str::to_owned), true)
            }
            _ => return None,
        };
        return Some(Returned { value: ArgValue::Str(PhpStr::from(text)), ambient });
    }
    if !has(ScalarType::Bool) {
        return None;
    }
    returned(ArgValue::Bool(match value {
        ArgValue::Int(i) => *i != 0,
        ArgValue::Float(f) => *f != 0.0,
        ArgValue::Str(s) => !(s.is_empty() || s == "0"),
        _ => return None,
    }))
}

/// Whether a string names a function PHP can call, as a `callable` type asks, from the
/// string and the engine's catalogue alone. Whether the project declares it is another
/// file's to say, and a string is no reference: a warm run does not walk the caller again
/// when that file changes, so what the project holds is not asked.
///
/// An engine function is one whatever the project declares. PHP refuses a second function of
/// the name, and where the extension is missing a polyfill makes the string callable too.
fn names_a_function(name: &PhpStr) -> Certainty {
    let Some(name) = name.as_str() else { return Certainty::Maybe };
    let is_name = |n: &str| {
        let starts = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
        n.strip_prefix('\\').unwrap_or(n).split('\\').all(|part| {
            part.starts_with(starts) && part.chars().all(|c| starts(c) || c.is_ascii_digit())
        })
    };
    match name.split_once("::") {
        // A `__callStatic` answers for any method name, the empty one too.
        Some((class, _)) if is_name(class) => Certainty::Maybe,
        None if is_name(name) => {
            let lname = name.trim_start_matches('\\').to_ascii_lowercase();
            let engine = steins_catalog::effect_labels(&lname).is_some();
            if engine { Certainty::Yes } else { Certainty::Maybe }
        }
        _ => Certainty::No,
    }
}

/// Whether every object the exits of `scope`'s body return is the caller's after the return.
pub(super) fn objects_cross(cx: &Cx, scope: &Scope, exits: &[ExitContribution]) -> bool {
    let ty = cx.scope_return(scope).map(|(ty, _)| ty);
    exits.iter().all(|e| match e {
        ExitContribution::Heap(obj) => {
            object_crosses(cx, scope, ty, scope.ret_hint.map(|h| h.span), obj)
        }
        ExitContribution::Fact(..) | ExitContribution::Floor => true,
    })
}

/// Whether `param` of `callee` holds `obj` itself when it is passed: a parameter's type is
/// the same boundary, in the mode of the calling file.
pub(super) fn object_enters(cx: &Cx, callee: &Scope, param: &Param, obj: &HeapObj) -> bool {
    object_crosses(cx, callee, param.ty.as_ref(), param.hint_span, obj)
}

/// Whether `obj` is itself past a native type of `scope`'s signature: `ty` where the hint at
/// `hint` lowers to one.
fn object_crosses(
    cx: &Cx,
    scope: &Scope,
    ty: Option<&NativeType>,
    hint: Option<Span>,
    obj: &HeapObj,
) -> bool {
    let is = |class: &str| match cx.is_a(&obj.class, class) {
        // A subclass of a class that is only a lower bound may be what the class is not.
        IsA::No if !obj.class_exact => IsA::Unknown,
        verdict => verdict,
    };
    let to_string;
    let arms: Vec<IsA> = if let Some(ty) = ty {
        to_string = ty.members.contains(&TypeMember::Scalar(ScalarType::String));
        ty.members.iter().map(|m| match m {
            TypeMember::Instance { fqn, .. } => is(fqn),
            TypeMember::InstanceInter(all) => all.iter().fold(IsA::Yes, |acc, c| {
                match (acc, is(&c.fqn)) {
                    (IsA::No, _) | (_, IsA::No) => IsA::No,
                    (IsA::Yes, IsA::Yes) => IsA::Yes,
                    _ => IsA::Unknown,
                }
            }),
            TypeMember::Scalar(_) | TypeMember::BoolLiteral(_) => IsA::No,
        }).collect()
    } else {
        let Some(hint) = hint else { return true };
        let words = hint_words(cx, hint);
        to_string = words.iter().any(|w| w == "string");
        words.iter().map(|w| match w.as_str() {
            "mixed" | "object" => IsA::Yes,
            "iterable" => is("Traversable"),
            "self" => scope_class(scope).map_or(IsA::Unknown, is),
            // The class the method was called on, which is that one or below it.
            "static" => scope_class(scope).map_or(IsA::Unknown, |class| match is(class) {
                IsA::Yes if !cx.find_class(class).is_some_and(|(_, c)| c.is_final) => IsA::Unknown,
                verdict => verdict,
            }),
            "callable" => is_invocable(cx, obj, is("Closure")),
            w if HOLDS_NO_OBJECT.contains(&w) => IsA::No,
            _ => IsA::Unknown,
        }).collect()
    };
    arms.contains(&IsA::Yes) || !to_string && arms.contains(&IsA::Unknown)
}

/// Whether PHP takes `obj` for a `callable`: a closure, or an object with an `__invoke`.
fn is_invocable(cx: &Cx, obj: &HeapObj, closure: IsA) -> IsA {
    match resolve_in_chain(cx, &obj.class, "__invoke") {
        _ if closure == IsA::Yes => IsA::Yes,
        Resolution::Found(_) => IsA::Yes,
        Resolution::NotFoundChainComplete if obj.class_exact && closure == IsA::No => IsA::No,
        Resolution::NotFoundChainComplete | Resolution::Unknown => IsA::Unknown,
    }
}

/// The names a hint is written with, in lower case, and `?` where it is written with one.
/// A comment may stand anywhere in it.
fn hint_words(cx: &Cx, hint: Span) -> Vec<String> {
    let text = cx.tree().text_at(hint).unwrap_or_default().to_ascii_lowercase();
    let mut words = vec![String::new()];
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        let end = match rest {
            _ if rest.starts_with("/*") => rest.find("*/").map(|i| i + 2),
            _ if rest.starts_with('#') || rest.starts_with("//") => rest.find(['\n', '\r']),
            _ => {
                match c {
                    '?' => words.extend(["?".to_owned(), String::new()]),
                    '_' | '\\' => words.last_mut().expect("never empty").push(c),
                    _ if !c.is_ascii() || c.is_ascii_alphanumeric() => {
                        words.last_mut().expect("never empty").push(c);
                    }
                    _ => words.push(String::new()),
                }
                rest = &rest[c.len_utf8()..];
                continue;
            }
        };
        words.push(String::new());
        rest = end.map_or("", |end| &rest[end..]);
    }
    words.retain(|w| !w.is_empty());
    words
}

/// The words of a hint that no object is an instance of.
const HOLDS_NO_OBJECT: [&str; 11] =
    ["?", "array", "bool", "false", "float", "int", "never", "null", "string", "true", "void"];
