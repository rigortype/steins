//! `override.no-parent-member` (issues #1184, #1154): a class member that carries PHP's
//! own `#[\Override]` while no parent class or interface declares a member of its
//! name — a fatal PHP raises when the class is linked, before any of it runs.
//!
//! The claim reads the declaration graph the declaration fatals read (ADR-0078,
//! `overrides::enumerate_ancestry`), under its total closure: an `#[\Override]` asks
//! whether ANY ancestor declares the member, so every ancestor must be seen. Each row
//! was run with `php -n` on PHP 8.2.33, 8.3.33, 8.4.25, 8.5.10 and 8.6.0.
//!
//! | subject                                             | verdict                      |
//! | --------------------------------------------------- | ---------------------------- |
//! | method, no class or interface above declares it     | fire, from 8.3               |
//! | method over a parent's PRIVATE method only          | fire: not inherited          |
//! | method over a public/protected/abstract/static one  | silent                       |
//! | method an interface (or an engine interface) declares | silent                     |
//! | method a parent holds through a trait               | silent                       |
//! | `__toString` with no `Stringable` written           | decline: PHP adds it         |
//! | `__construct` over a concrete parent constructor    | fire (engine parent too)     |
//! | `__construct` over a final parent constructor       | skip: `override.final`       |
//! | `__construct` over an abstract or interface one     | silent                       |
//! | property (plain or promoted), none above            | fire, from 8.5               |
//! | property over a private parent property only        | fire                         |
//! | property an interface requires (`{ get; }`)         | silent                       |
//! | class constant or enum case, none above             | fire, from 8.6               |
//! | constant over a private parent constant only        | fire                         |
//! | a subject that uses a trait                         | decline (below)              |
//! | an interface or trait subject; an anonymous class   | not judged (v1)              |
//! | a namespaced `#[Override]` with no import           | silent: it names `Ns\Override` |
//!
//! Below the version a kind needs, PHP 8.2 ignores the attribute and 8.3 to 8.5 refuse
//! a target they do not know with a different fatal ("Attribute "Override" cannot
//! target property"), so the version gate reads the run's analysis floor: every
//! version the analysis is about must have the check, and a floor that is unknown (no
//! target, no engine, or a declaration the parser cannot read) is silence.
//!
//! A subject that uses a trait declines: a trait's abstract method satisfies the
//! attribute (witnessed to load), and a trait method's own `#[\Override]` is judged
//! in each importer. Obstacles decline too: an ancestor that no project file declares
//! and the analysing PHP cannot answer (no live engine inside the target, or a class
//! it lacks), an ancestor two files declare, a misshapen edge, a trait composition
//! that declines, a property subject whose ancestry uses a trait (a trait's hooked
//! property is not lowered), and a duplicate declaration of the subject. A conditional
//! declaration re-dams the claim as it does every declaration fatal (ADR-0049 A2i).
//!
//! A project class named `Override` (a polyfill stub for older PHP) does not stand in
//! the way: every kind is judged from PHP 8.3, where the class is the engine's and a
//! project declaration of it is itself a fatal ("Cannot redeclare class Override"),
//! so the attribute is always the engine's wherever the check runs.

use steins_sidecar::{ReflectedClass, Visibility as EngineVisibility};
use steins_syntax::{ClassDecl, MethodDecl, Span, Visibility};

use crate::OVERRIDE_NO_PARENT_MEMBER_ID;
use crate::cx::Cx;
use crate::early_binding::redammed;
use crate::fold::Folder;
use crate::overrides::{Ancestry, Closure, decl_display, engine_method, enumerate_ancestry};
use crate::project::{Diagnostic, Res};

/// The member kinds `#[\Override]` targets, each with the PHP minor that checks it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// PHP 8.3.
    Method,
    /// PHP 8.5.
    Property,
    /// PHP 8.6: a class constant or an enum case (an enum case is a class constant).
    Constant { case: bool },
}

impl Kind {
    /// The first PHP minor that raises this kind's "no matching parent" fatal.
    fn since(self) -> (u16, u16) {
        match self {
            Kind::Method => (8, 3),
            Kind::Property => (8, 5),
            Kind::Constant { .. } => (8, 6),
        }
    }
}

/// One member marked `#[\Override]`.
struct Marked<'a> {
    kind: Kind,
    name: &'a str,
    span: Span,
}

/// Whether an ancestry declares a member, as far as it can tell.
#[derive(PartialEq, Eq)]
enum Found {
    Yes,
    No,
    /// A source the claim cannot read (a trait composition that declines), or a
    /// final parent constructor, which `override.final` reports instead.
    Unknown,
    /// No abstract or interface constructor, but a concrete parent one, which
    /// `#[\Override]` cannot override: `owner` is the class that holds it.
    ConcreteCtor { owner: String },
}

/// The members of `cd` that carry `#[\Override]`, in declaration order.
fn marked_members(cd: &ClassDecl) -> Vec<Marked<'_>> {
    let mut out: Vec<Marked<'_>> = Vec::new();
    out.extend(cd.methods.iter().filter(|m| m.override_attr).map(|m| Marked {
        kind: Kind::Method,
        name: &m.name,
        span: m.span,
    }));
    out.extend(cd.properties.iter().filter(|p| p.override_attr).map(|p| Marked {
        kind: Kind::Property,
        name: &p.name,
        span: p.span,
    }));
    out.extend(cd.const_decls.iter().filter(|k| k.override_attr).map(|k| Marked {
        kind: Kind::Constant { case: false },
        name: &k.name,
        span: k.span,
    }));
    out.extend(cd.enum_cases.iter().filter(|c| c.override_attr).map(|c| Marked {
        kind: Kind::Constant { case: true },
        name: &c.name,
        span: c.span,
    }));
    out
}

/// Whether a reflected member visibility is inherited.
fn engine_inherited(v: EngineVisibility) -> bool {
    v != EngineVisibility::Private
}

/// The engine class-likes an ancestry reads, the parent first.
fn engine_sources<'a>(anc: &'a Ancestry) -> impl Iterator<Item = &'a ReflectedClass> {
    anc.engine.parent.iter().chain(anc.engine.interfaces.iter())
}

/// Whether some parent class or interface declares a method `name` that the subject
/// inherits: any non-private one on the chain above the subject (a private one is not
/// inherited, witnessed to fatal), or any interface method. A constructor overrides
/// only an abstract or interface constructor: over a concrete parent constructor,
/// a project or an engine one (`Exception::__construct`), the attribute is fatal.
fn method_found(anc: &Ancestry, name: &str) -> Found {
    let ctor = name.eq_ignore_ascii_case("__construct");
    let mut chain = anc.chain[1..].iter().filter_map(|node| node.held(name));
    let named = |m: &&MethodDecl| m.name.eq_ignore_ascii_case(name);
    if chain.any(|held| {
        held.decl.visibility != Visibility::Private && (!ctor || held.decl.is_abstract)
    }) || anc.interfaces.iter().any(|i| i.methods.iter().any(|m| named(&m)))
        || engine_sources(anc)
            .filter_map(|e| engine_method(e, name))
            .any(|m| engine_inherited(m.visibility) && (!ctor || m.is_abstract))
    {
        return Found::Yes;
    }
    if ctor {
        return concrete_ctor(anc);
    }
    Found::No
}

/// What stands above a constructor that overrides no abstract or interface one: a
/// final parent constructor (`override.final` reports that fatal; PHP raises it
/// first), the nearest concrete one, or none at all.
fn concrete_ctor(anc: &Ancestry) -> Found {
    let held: Vec<_> = anc.chain[1..]
        .iter()
        .filter_map(|node| node.held("__construct").map(|h| (node, h)))
        .collect();
    let engine = anc.engine.parent.as_ref().and_then(|e| {
        engine_method(e, "__construct").map(|m| (e.name.clone(), m))
    });
    if held.iter().any(|(_, h)| h.decl.is_final) || engine.as_ref().is_some_and(|(_, m)| m.is_final)
    {
        return Found::Unknown;
    }
    let nearest = held
        .iter()
        .find(|(_, h)| h.decl.visibility != Visibility::Private)
        .map(|(node, _)| decl_display(node.cd))
        .or_else(|| engine.filter(|(_, m)| engine_inherited(m.visibility)).map(|(n, _)| n));
    match nearest {
        Some(owner) => Found::ConcreteCtor { owner },
        None => Found::No,
    }
}

/// Whether some parent class or interface declares a property `name` (case-sensitive,
/// as PHP reads it). A class-body hooked property counts whatever its visibility (the
/// lowering keeps only its name), and an ancestor that uses a trait is unreadable.
fn property_found(anc: &Ancestry, name: &str) -> Found {
    use Visibility::Private;
    for node in &anc.chain[1..] {
        if node.cd.uses_traits {
            return Found::Unknown;
        }
        if node.cd.hooked_properties.iter().any(|h| h == name)
            || node.cd.properties.iter().any(|p| p.name == name && p.visibility != Private)
        {
            return Found::Yes;
        }
    }
    if anc.interfaces.iter().any(|i| i.interface_properties.iter().any(|p| p == name))
        || engine_sources(anc)
            .flat_map(|e| e.properties.iter())
            .any(|p| p.name == name && engine_inherited(p.visibility))
    {
        return Found::Yes;
    }
    Found::No
}

/// Whether some parent class or interface declares a constant `name` (case-sensitive).
fn constant_found(cx: &Cx, anc: &Ancestry, name: &str) -> Found {
    for node in &anc.chain[1..] {
        match cx.held_const(node.file, node.cd, name) {
            Err(_) => return Found::Unknown,
            Ok(Some(v)) if v != Visibility::Private => return Found::Yes,
            Ok(_) => {}
        }
    }
    if anc.interfaces.iter().any(|i| i.const_visibility.iter().any(|(n, _)| n == name))
        || engine_sources(anc)
            .flat_map(|e| e.constants.iter())
            .any(|k| k.name == name && engine_inherited(k.visibility))
    {
        return Found::Yes;
    }
    Found::No
}

/// The message for one marked member PHP refuses.
fn message(cd: &ClassDecl, m: &Marked, found: &Found) -> String {
    let class = decl_display(cd);
    if let Found::ConcreteCtor { owner } = found {
        return format!(
            "method {class}::{}() carries #[\\Override] but the only parent constructor is \
             the concrete {owner}::__construct(), which #[\\Override] cannot override (only \
             an abstract or interface constructor) — fatal when the class is loaded",
            m.name
        );
    }
    let (what, member, sought) = match m.kind {
        Kind::Method => {
            ("method", format!("{class}::{}()", m.name), format!("a method {}()", m.name))
        }
        Kind::Property => {
            ("property", format!("{class}::${}", m.name), format!("a property ${}", m.name))
        }
        Kind::Constant { case } => (
            if case { "enum case" } else { "constant" },
            format!("{class}::{}", m.name),
            format!("a constant {}", m.name),
        ),
    };
    format!(
        "{what} {member} carries #[\\Override] but no parent class or interface declares \
         {sought} — fatal when the class is loaded"
    )
}

/// Emit `override.no-parent-member` for every member of `cd` that carries
/// `#[\Override]` and overrides nothing (issues #1184, #1154).
pub(crate) fn check_override_attributes(
    cx: &Cx,
    folder: &mut dyn Folder,
    cd: &ClassDecl,
    out: &mut Vec<Diagnostic>,
) {
    let Some(floor) = cx.analysis_floor else { return };
    let mut marked = marked_members(cd);
    marked.retain(|m| floor >= m.kind.since());
    // `__toString` implements `Stringable` whether or not the class says so (witnessed:
    // `class C { #[\Override] public function __toString() … }` loads).
    marked.retain(|m| !(m.kind == Kind::Method && m.name.eq_ignore_ascii_case("__toString")));
    if marked.is_empty() {
        return;
    }
    // v1 judges classes and enums. A trait's members are judged where it is imported,
    // and an interface's ancestry is interfaces only (a later slice).
    if cd.is_interface || cd.is_trait || cd.uses_traits {
        return;
    }
    if !matches!(cx.index.resolve_class(&cd.fqn), Res::Unique(_)) {
        return;
    }
    let Some(anc) = enumerate_ancestry(cx, folder, cd, Closure::Total) else { return };
    if redammed(cx, anc.any_conditional) {
        return;
    }
    for m in &marked {
        let found = match m.kind {
            Kind::Method => method_found(&anc, m.name),
            Kind::Property => property_found(&anc, m.name),
            Kind::Constant { .. } => constant_found(cx, &anc, m.name),
        };
        if !matches!(found, Found::No | Found::ConcreteCtor { .. }) {
            continue;
        }
        let pos = cx.tree().position(m.span.start);
        out.push(Diagnostic {
            id: OVERRIDE_NO_PARENT_MEMBER_ID,
            path: cx.path().to_owned(),
            line: pos.line,
            column: pos.column,
            message: message(cd, m, &found),
            facet: None,
            fix: None,
        });
    }
}
