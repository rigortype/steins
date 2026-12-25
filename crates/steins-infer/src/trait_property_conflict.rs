//! `class.trait-property-conflict` (ADR-0078, issue #545): a class-like that composes one
//! property from two declarations PHP refuses to make one of.
//!
//! PHP copies each trait property into the class-like that `use`s the trait. Where the
//! class-like already holds a property of that name, its own or another trait's, the two
//! must be the same declaration in every respect the engine compares, and a class-like
//! where they are not is a fatal error at load ("A and B define the same property ($p) in
//! the composition of C. However, the definition differs and is considered incompatible").
//! This is not the inheritance rule: two defaults may differ between a parent and a child
//! and may not between a trait and its importer.
//!
//! # The rule
//!
//! Each row run with `php` 8.3.33 (where the syntax exists), 8.4.25, 8.5.10 and 8.6.1, for
//! two traits, for a trait and the importer's own declaration, for a trait reached through
//! another trait, and for an abstract importer.
//!
//! | the two declarations | PHP | here |
//! | --- | --- | --- |
//! | differ in visibility, `static` or `readonly` | fatal | report |
//! | one typed and one not, `mixed` included | fatal | report |
//! | types that are not each a subtype of the other | fatal | report |
//! | the same type spelled otherwise (`?int`, `int\|null`; another order; `iterable`, `Traversable\|array`; an imported alias; a `class_alias`) | loads | silent |
//! | `B` and `B\|S` where `S extends B` | loads | silent |
//! | `iterable\|object` and `array\|object`: `object` holds every class member beside it | loads | silent |
//! | a class name nothing declares, against another class name | fatal unless they turn out one class | silent |
//! | a class name nothing declares, against no class at all (`int`, `?Nope`) | fatal | report |
//! | `self` or `parent` in either, against a class name or another relative one | depends on the pair and on the PHP version | silent |
//! | defaults that are not identical (`===`), an `int` default of a `float` property read as the float it becomes | fatal | report |
//! | a default and none, on a typed property (`?int $p = null`, `?int $p`) | fatal | report |
//! | `= null` and none, on an untyped property | loads | silent |
//! | a default that is not a literal (`1 + 1`, `self::X`, `E::A`), against another default | by its value | silent |
//! | a promoted parameter's default | not the property's: a promoted property has none | read as none |
//! | either has a hook | fatal ("define the same hooked property") | report |
//! | differ in set-visibility (`private(set)`), `final`, attributes or docblock only | see ADR-0078 | silent |
//! | an `insteadof` or `as` adaptation on the `use` | changes nothing: it names methods | judged as without it |
//!
//! One declaration reached along two paths is one property and is silent. (PHP compares it
//! with itself, which fails for a hooked property and a default of `NAN`.)
//!
//! What a trait gives its importer is its own declaration, else what its own `use`s give
//! it. A pair that meets inside one of the used traits is that trait's fatal and is
//! reported there, not again at each importer. A property the importer inherits from a
//! parent is judged by PHP's inheritance rule, which is another check's.

use std::collections::{HashMap, HashSet};

use steins_syntax::{
    AnonClassEdge, ArgValue, ClassDecl, HintClass, HintShape, NameRef, PropertyDecl, Visibility,
    normalize_array_refs,
};

use crate::CLASS_TRAIT_PROPERTY_CONFLICT_ID;
use crate::contract::IsA;
use crate::cx::Cx;
use crate::early_binding::redammed;
use crate::overrides::decl_display;
use crate::project::Diagnostic;

/// The class-like a `use` list belongs to.
pub(crate) enum Composer<'a> {
    Declared(&'a ClassDecl),
    Anonymous(&'a AnonClassEdge),
}

impl<'a> Composer<'a> {
    fn used_traits(&self) -> &'a [NameRef] {
        match self {
            // "Cannot use traits inside of interfaces" is another fatal.
            Self::Declared(cd) if cd.is_interface => &[],
            Self::Declared(cd) => &cd.used_traits,
            Self::Anonymous(edge) => &edge.used_traits,
        }
    }

    fn own(&self) -> (&'a [PropertyDecl], &'a [String]) {
        match self {
            Self::Declared(cd) => (&cd.properties, &cd.hooked_properties),
            Self::Anonymous(edge) => (&edge.properties, &edge.hooked_properties),
        }
    }

    fn is_readonly(&self) -> bool {
        match self {
            Self::Declared(cd) => cd.is_readonly,
            Self::Anonymous(edge) => edge.is_readonly,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Declared(cd) => {
                let kind = if cd.is_trait {
                    "trait"
                } else if cd.is_enum {
                    "enum"
                } else {
                    "class"
                };
                format!("{kind} {}", decl_display(cd))
            }
            Self::Anonymous(_) => "anonymous class".to_owned(),
        }
    }
}

/// How a declaration declares a property.
#[derive(Clone, Copy)]
enum Form<'a> {
    Plain(&'a PropertyDecl),
    /// With a hook, promoted or not.
    Hooked,
}

/// One declaration of the property a composer holds.
struct Declared<'a> {
    file: usize,
    /// The declaring trait; `None` for the composer's own declaration.
    of: Option<&'a ClassDecl>,
    form: Form<'a>,
    /// Which of the composer's traits bring it in, by position; empty for its own.
    via: Vec<usize>,
}

impl Declared<'_> {
    fn describe(&self) -> String {
        match self.of {
            Some(td) => format!("trait {}", decl_display(td)),
            None => "its own declaration".to_owned(),
        }
    }
}

/// How a body declares the property `name`, if it does.
fn declares<'a>(properties: &'a [PropertyDecl], hooked: &[String], name: &str) -> Option<Form<'a>> {
    match properties.iter().find(|p| p.name == name) {
        Some(p) if p.hooked => Some(Form::Hooked),
        Some(p) => Some(Form::Plain(p)),
        None => hooked.iter().any(|h| h == name).then_some(Form::Hooked),
    }
}

/// Emit `class.trait-property-conflict` for each property `composer`, declared in the
/// current file, holds from two declarations PHP refuses to compose.
pub(crate) fn check_trait_properties(cx: &Cx, composer: &Composer, out: &mut Vec<Diagnostic>) {
    let used = composer.used_traits();
    if used.is_empty() || cx.member_incomplete(cx.cur) {
        return;
    }
    let (conditional, at) = match composer {
        Composer::Declared(cd) => (cd.conditional, cd.span.start),
        Composer::Anonymous(edge) => (false, edge.span.start),
    };
    if redammed(cx, conditional) {
        return;
    }
    let mut uses: Vec<(usize, usize)> = Vec::new();
    for site in used.iter().filter_map(|r| cx.used_trait(cx.cur, r)) {
        if !uses.contains(&site) {
            uses.push(site);
        }
    }
    for name in contested_names(cx, composer, &uses) {
        let Some((left, right, why)) = conflict(cx, composer, &uses, name) else { continue };
        let pos = cx.tree().position(at);
        out.push(Diagnostic {
            id: CLASS_TRAIT_PROPERTY_CONFLICT_ID,
            path: cx.path().to_owned(),
            line: pos.line,
            column: pos.column,
            message: format!(
                "{} takes property ${name} from {left} and from {right}, {why} — fatal when the class is loaded",
                composer.describe(),
            ),
            facet: None,
            fix: None,
        });
    }
}

/// The property names more than one declaration under `composer` spells, in the order they
/// are met. Most `use` lists have none, which ends the check here. None for a trait that
/// reaches itself, which is no composition PHP builds.
fn contested_names<'a>(
    cx: &Cx<'a>,
    composer: &Composer<'a>,
    uses: &[(usize, usize)],
) -> Vec<&'a str> {
    let mut met: HashMap<&'a str, bool> = HashMap::new();
    let mut contested: Vec<&'a str> = Vec::new();
    let mut meet = |(properties, hooked): (&'a [PropertyDecl], &'a [String])| {
        let names = properties.iter().map(|p| &p.name).chain(hooked);
        for name in names {
            match met.get_mut(name.as_str()) {
                None => {
                    met.insert(name, false);
                }
                Some(listed) if !*listed => {
                    *listed = true;
                    contested.push(name);
                }
                Some(_) => {}
            }
        }
    };
    meet(composer.own());
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut stack: Vec<(usize, usize)> = uses.iter().rev().copied().collect();
    while let Some((file, decl)) = stack.pop() {
        if !seen.insert((file, decl)) {
            continue;
        }
        let td = &cx.units[file].tree.classes()[decl];
        if matches!(composer, Composer::Declared(cd) if std::ptr::eq(*cd, td)) {
            return Vec::new();
        }
        meet((&td.properties, &td.hooked_properties));
        stack.extend(td.used_traits.iter().rev().filter_map(|r| cx.used_trait(file, r)));
    }
    contested
}

/// The declarations of `name` the trait at `root` gives its importer: its own, else what
/// its own traits give it. A trait in a file the parser could not read whole gives nothing,
/// since a declaration may be missing from it.
fn given<'a>(cx: &Cx<'a>, root: (usize, usize), name: &str) -> Vec<(usize, &'a ClassDecl, Form<'a>)> {
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut stack = vec![root];
    while let Some((file, decl)) = stack.pop() {
        if !seen.insert((file, decl)) || cx.member_incomplete(file) {
            continue;
        }
        let td = &cx.units[file].tree.classes()[decl];
        match declares(&td.properties, &td.hooked_properties, name) {
            Some(form) => out.push((file, td, form)),
            None => {
                stack.extend(td.used_traits.iter().rev().filter_map(|r| cx.used_trait(file, r)));
            }
        }
    }
    out
}

/// The first two declarations of `name` that do not compose, described, and what differs.
fn conflict(
    cx: &Cx,
    composer: &Composer,
    uses: &[(usize, usize)],
    name: &str,
) -> Option<(String, String, String)> {
    let mut held: Vec<Declared> = Vec::new();
    let (properties, hooked) = composer.own();
    if let Some(form) = declares(properties, hooked, name) {
        held.push(Declared { file: cx.cur, of: None, form, via: Vec::new() });
    }
    for (via, &root) in uses.iter().enumerate() {
        for (file, td, form) in given(cx, root, name) {
            match held.iter_mut().find(|h| h.of.is_some_and(|of| std::ptr::eq(of, td))) {
                Some(again) => again.via.push(via),
                None => held.push(Declared { file, of: Some(td), form, via: vec![via] }),
            }
        }
    }
    let readonly = composer.is_readonly();
    // "Readonly class C cannot use trait with a non-readonly property" comes first.
    if readonly
        && let Some(Declared { of: Some(_), form: Form::Plain(p), .. }) = held.first()
        && !p.readonly
    {
        return None;
    }
    let mut first = None;
    for (j, right) in held.iter().enumerate() {
        for left in &held[..j] {
            let Some(why) = difference(cx, readonly, left, right) else { continue };
            if left.via.iter().any(|v| right.via.contains(v)) {
                return None; // the two meet in a trait of the composer's, which is refused itself.
            }
            if first.is_none() {
                first = Some((left.describe(), right.describe(), why));
            }
        }
    }
    first
}

/// What PHP certainly refuses about composing `left` with `right`; `None` where it accepts
/// them or the declarations do not decide.
fn difference(cx: &Cx, readonly_class: bool, left: &Declared, right: &Declared) -> Option<String> {
    let (Form::Plain(l), Form::Plain(r)) = (left.form, right.form) else {
        return Some("and PHP composes no hooked property with another declaration".to_owned());
    };
    if l.is_static != r.is_static {
        let word = |p: &PropertyDecl| if p.is_static { "static" } else { "not static" };
        return Some(format!("and only one of them is static ({}, {})", word(l), word(r)));
    }
    if l.visibility != r.visibility {
        let word = |p: &PropertyDecl| match p.visibility {
            Visibility::Public => "public",
            Visibility::Protected => "protected",
            Visibility::Private => "private",
        };
        return Some(format!("and their visibility differs ({}, {})", word(l), word(r)));
    }
    // A readonly class makes its own properties readonly; a trait's stay as written.
    let is_readonly = |d: &Declared, p: &PropertyDecl| p.readonly || (readonly_class && d.of.is_none());
    if is_readonly(left, l) != is_readonly(right, r) {
        let word = |d, p| if is_readonly(d, p) { "readonly" } else { "not readonly" };
        return Some(format!(
            "and only one of them is readonly ({}, {})",
            word(left, l),
            word(right, r)
        ));
    }
    if types_differ(cx, left.file, l.hint_shape.as_ref(), right.file, r.hint_shape.as_ref()) {
        let (mut lt, mut rt) = (type_text(cx, left.file, l), type_text(cx, right.file, r));
        if lt == rt {
            (lt, rt) = (class_text(cx, left.file, l), class_text(cx, right.file, r));
        }
        return Some(format!("and their types differ ({lt}, {rt})"));
    }
    if defaults_differ(l, r) {
        return Some(format!(
            "and their default values differ ({}, {})",
            default_text(l),
            default_text(r)
        ));
    }
    None
}

/// A property's native hint as written.
fn type_text(cx: &Cx, file: usize, p: &PropertyDecl) -> String {
    let Some(span) = p.hint_span else { return "no type".to_owned() };
    let text = cx.units[file].tree.text_at(span);
    text.map_or_else(|| "another type".to_owned(), |t| t.trim().to_owned())
}

/// The class members of a hint by full name, for two hints spelled alike in two namespaces.
fn class_text(cx: &Cx, file: usize, p: &PropertyDecl) -> String {
    let conjuncts = |names: Vec<Option<String>>| {
        let names = names.iter().flatten().map(|fqn| cx.class_display_fqn(fqn));
        names.collect::<Vec<_>>().join("&")
    };
    let members = p.hint_shape.iter().flat_map(|hint| names(cx, file, hint)).map(conjuncts);
    members.collect::<Vec<_>>().join("|")
}

/// Whether two native hints are certainly not one type to PHP, which asks each to be a
/// subtype of the other.
fn types_differ(
    cx: &Cx,
    lfile: usize,
    left: Option<&HintShape>,
    rfile: usize,
    right: Option<&HintShape>,
) -> bool {
    let (left, right) = match (left, right) {
        (None, None) => return false,
        (Some(l), Some(r)) => (l, r),
        _ => return true,
    };
    if left.refused || right.refused {
        return false; // the declaration is a compile error of its own.
    }
    // No class is a built-in type, whatever the names turn out to be, so the built-in
    // members decide alone where they differ, and so does a union with no class at all.
    if left.builtins != right.builtins {
        return true;
    }
    // `object` holds every class, so the class members beside it add nothing. PHP refuses to
    // write one there, and `iterable` still brings its `Traversable`.
    if left.builtins & HintShape::OBJECT != 0 {
        return false;
    }
    if left.classes.is_empty() || right.classes.is_empty() {
        return left.classes.len() != right.classes.len();
    }
    let ls = names(cx, lfile, left);
    let rs = names(cx, rfile, right);
    escapes(cx, &ls, &rs) || escapes(cx, &rs, &ls)
}

/// The class members of a hint by resolved name, `None` for `self` and `parent`.
fn names(cx: &Cx, file: usize, hint: &HintShape) -> Vec<Vec<Option<String>>> {
    let name = |class: &HintClass| match class {
        HintClass::Named(r) => Some(cx.units[file].tree.resolve_class_fqn(r)),
        HintClass::Relative => None,
    };
    hint.classes.iter().map(|conjuncts| conjuncts.iter().map(name).collect()).collect()
}

/// Whether some member of `subs` is certainly a subtype of no member of `sups`: for each of
/// them, it has a class that no conjunct of the member is.
fn escapes(cx: &Cx, subs: &[Vec<Option<String>>], sups: &[Vec<Option<String>>]) -> bool {
    subs.iter().any(|sub| {
        sups.iter().all(|sup| sup.iter().any(|class| sub.iter().all(|s| certainly_not(cx, s, class))))
    })
}

/// Whether `sub` is certainly no subtype of `sup`: both names are declared where Steins
/// reads them and `sub`'s ancestry is closed without `sup`.
fn certainly_not(cx: &Cx, sub: &Option<String>, sup: &Option<String>) -> bool {
    let (Some(sub), Some(sup)) = (sub, sup) else { return false };
    let known = |fqn: &str| match cx.find_class(fqn) {
        Some((_, cd)) => !cd.conditional,
        None => cx.class_absent(fqn) && steins_catalog::builtin_class_supers(fqn).is_some(),
    };
    known(sub) && known(sup) && cx.is_a(sub, sup) == IsA::No
}

/// The value a property starts with, as far as its declaration shows.
#[derive(Clone, Copy)]
enum Initial<'a> {
    /// A typed property with no default.
    Unset,
    Literal(&'a ArgValue),
    /// A constant expression.
    Undecided,
}

/// A promoted property has no default, whatever its parameter has.
fn initial(p: &PropertyDecl) -> Initial<'_> {
    if p.promoted || !p.has_default {
        return if p.hint_span.is_some() { Initial::Unset } else { Initial::Literal(&ArgValue::Null) };
    }
    p.default.as_ref().map_or(Initial::Undecided, Initial::Literal)
}

/// Whether the two properties certainly start with values that are not identical. Their
/// types were not told apart, so what one converts a default to, the other does.
fn defaults_differ(l: &PropertyDecl, r: &PropertyDecl) -> bool {
    match (initial(l), initial(r)) {
        (Initial::Unset, Initial::Unset) => false,
        (Initial::Unset, _) | (_, Initial::Unset) => true,
        (Initial::Literal(a), Initial::Literal(b)) => {
            let widens = l.hint_shape.as_ref().is_some_and(|h| {
                h.builtins & HintShape::FLOAT != 0 && h.builtins & HintShape::INT == 0
            });
            identical(a, b, widens) == Some(false)
        }
        _ => false,
    }
}

/// PHP's `===` over two literals; `None` where one is not a literal. `widens`: an `int` is
/// stored as a `float`.
#[expect(clippy::float_cmp, clippy::cast_precision_loss, reason = "this is PHP's own comparison")]
fn identical(a: &ArgValue, b: &ArgValue, widens: bool) -> Option<bool> {
    match (a, b) {
        (ArgValue::Int(i), ArgValue::Float(f)) | (ArgValue::Float(f), ArgValue::Int(i))
            if widens =>
        {
            Some(*i as f64 == *f)
        }
        (ArgValue::Int(x), ArgValue::Int(y)) if widens => Some(*x as f64 == *y as f64),
        (ArgValue::Int(x), ArgValue::Int(y)) => Some(x == y),
        (ArgValue::Float(x), ArgValue::Float(y)) => Some(x == y),
        (ArgValue::Str(x), ArgValue::Str(y)) => Some(x == y),
        (ArgValue::Bool(x), ArgValue::Bool(y)) => Some(x == y),
        (ArgValue::Null, ArgValue::Null) => Some(true),
        (ArgValue::Array(x), ArgValue::Array(y)) => {
            let (x, y) = (normalize_array_refs(x)?, normalize_array_refs(y)?);
            if x.len() != y.len() || x.iter().zip(&y).any(|((k, _), (l, _))| k != l) {
                return Some(false);
            }
            // One element that differs decides, whatever the others are.
            let mut all = Some(true);
            for ((_, v), (_, w)) in x.iter().zip(&y) {
                match identical(v, w, false) {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => all = None,
                }
            }
            all
        }
        _ if is_value(a) && is_value(b) => Some(false),
        _ => None,
    }
}

/// Whether `v` spells its own type: a scalar, `null` or an array.
fn is_value(v: &ArgValue) -> bool {
    v.is_literal() || matches!(v, ArgValue::Array(_))
}

/// A default as the message shows it, cut where it is long.
fn default_text(p: &PropertyDecl) -> String {
    const SHOWN: usize = 40;
    let text = match initial(p) {
        Initial::Unset => return "none".to_owned(),
        Initial::Undecided => return "a constant expression".to_owned(),
        Initial::Literal(v) => v.render(),
    };
    match text.char_indices().nth(SHOWN) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text,
    }
}
