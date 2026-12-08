//! A property default PHP's compiler refuses (issue #1154): `public int $limit = 'ten';`,
//! a PHP 8.6 `public readonly int $limit = 'ten';` alike. Reported as
//! `type.property-mismatch`, the id of the same relation at a write.

use steins_syntax::{ArgValue, ClassDecl, PropertyDecl};

use crate::coerce::member_accepts_strict;
use crate::cx::Cx;
use crate::project::Diagnostic;
use crate::PROP_MISMATCH_ID;

/// Every declared property default in this file, judged against its native type.
///
/// The compiler checks a default before any code runs and in either mode, so the
/// judgment reads no env, no folder and no dead region, and ignores the file's
/// `strict_types`: a default is accepted by the strict relation, `int` widening to
/// `float` its one conversion. One finding per offending property.
///
/// # The rule table
///
/// Every row was run on PHP 8.6.0, with and without `declare(strict_types=1)`, on
/// a plain, a `static` and a `readonly` property, in a class, an abstract class and a
/// trait:
///
/// | default as written | declared native type | verdict |
/// | --- | --- | --- |
/// | `null` | not nullable (`int`, `Foo`) | fire: "may not be null" |
/// | `null` | nullable (`?int`, `int\|null`) | silent |
/// | a scalar literal | no member accepts it strictly | fire: "Cannot use T as default value" |
/// | `int` literal | `float` member | silent: widened |
/// | array literal | any type this lowering spells (scalars, classes) | fire |
/// | any | `array`, `iterable`, `object`, `mixed`, `callable`, untyped | silent: not lowered |
/// | a constant expression (`self::X`, `PHP_INT_MAX`, `'a' . 'b'`) | any | silent: not judged |
/// | a promoted parameter's default | any | silent: PHP words it as a parameter's |
/// | a hooked property | any | silent: lowered without its default |
pub(crate) fn check_property_defaults(cx: &Cx, out: &mut Vec<Diagnostic>) {
    for class in cx.tree().classes() {
        for prop in &class.properties {
            if prop.promoted || prop.hooked {
                continue;
            }
            if let Some(default) = &prop.default
                && refused(prop, default)
            {
                out.push(finding(cx, class, prop, default));
            }
        }
    }
}

/// Whether the compiler refuses `default` for `prop`'s declared native type.
fn refused(prop: &PropertyDecl, default: &ArgValue) -> bool {
    let Some(ty) = &prop.ty else { return false };
    match default {
        ArgValue::Null => !ty.nullable,
        ArgValue::Int(_) | ArgValue::Float(_) | ArgValue::Str(_) | ArgValue::Bool(_) => {
            !ty.members.iter().any(|m| member_accepts_strict(m, default))
        }
        // No lowered member is an array type: a hint naming `array` or `iterable`
        // lowers to no `NativeType` at all.
        ArgValue::Array(_) => true,
        _ => false,
    }
}

fn finding(cx: &Cx, class: &ClassDecl, prop: &PropertyDecl, default: &ArgValue) -> Diagnostic {
    let declared = prop
        .hint_span
        .and_then(|span| cx.tree().text_at(span))
        .map_or_else(|| "the declared type".to_owned(), |t| t.trim().to_owned());
    let pos = cx.tree().position(prop.span.start);
    let readonly = if prop.readonly { "readonly " } else { "" };
    Diagnostic {
        id: PROP_MISMATCH_ID,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "default value {} of {readonly}property {}::${} cannot be {declared} — PHP refuses \
             the declaration at compile time, so the file cannot load",
            default.render(),
            class.display,
            prop.name,
        ),
        facet: None,
        fix: None,
    }
}
