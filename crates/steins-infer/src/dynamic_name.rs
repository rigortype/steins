//! Computed member and variable names (issue #1190, ADR-0078's amendment on D26):
//! `call.non-string-method-name`, and `string.non-stringable` / `string.array-conversion`
//! at a property or variable name.
//!
//! PHP treats the two kinds of name differently, and each row was run on PHP 8.6.1:
//!
//! | Position | The name | PHP | Finding |
//! | --- | --- | --- | --- |
//! | `$o->{$n}()`, `$o?->{$n}()`, `$o->{$n}(...)`, `C::{$n}()` | anything but a string, a `Stringable` included | `Error: Method name must be a string`, before the arguments run | `call.non-string-method-name` |
//! | `$o->{$n}` in any access mode, `$$n` | an object with no `__toString`, an enum case, a closure | `Error: Object of class C could not be converted to string` | `string.non-stringable` |
//! | | an array | `Warning: Array to string conversion` | `string.array-conversion` |
//! | | any other value | converted | silent |
//!
//! **What must hold on the left** ([`NameNeeds`]). `null->{$n}()` and `null->{$n}` fail on
//! the name. `null?->{$n}()` evaluates none of it, `isset`, `empty`, `??`, `??=` and
//! `unset` look at the name only on an object, and `C::{$n}()` resolves `C` first; each is
//! reported only where the left side provably gets that far.
//!
//! **Evidence.** What the name may hold is an upper bound: a proven value, an object the
//! heap holds, the variable's declared arm lane where every arm is `Verified` (so narrowed,
//! and with what a docblock keeps off it), or the native type of a parameter that still
//! holds what the caller passed. A finding needs one bound every arm of which PHP refuses
//! ([`bounds`]); a docblock alone gives none. A non-final class is an object to a method
//! name and nothing to a property name, since a subclass may add `__toString`.
//!
//! The finding takes nothing from the walk's flow: what follows a refused name is walked as
//! before.

use std::collections::HashMap;

use steins_contract::ContractTy;
use steins_contract::normalize::FinalKeyword;
use steins_domain::{Fact, Val};
use steins_syntax::{
    ArgValue, Carrier, DynName, NameNeeds, NamePosition, OpaqueConstruct, ParamTopKind, ScopeOwner,
    Span, StaticClass, Stmt, StringContextKind, TypeMember,
};

use crate::CALL_NON_STRING_METHOD_NAME_ID;
use crate::absence::{ChainWalk, UndefKind, enumerate_method_chain};
use crate::cx::Cx;
use crate::declared_receiver::{non_object_word, off_lane_types};
use crate::early_binding::redammed;
use crate::env::{Known, Store, Stratum};
use crate::fold::Folder;
use crate::non_object::{base_type_name, val_type_name};
use crate::project::Diagnostic;
use crate::return_arms::native_arms;
use crate::string_context::{lacks_to_string, push_array_conversion, push_non_stringable};
use crate::value_tops::{CLOSURE_FQN, resolve_native_value};
use crate::walk::WalkCx;

/// One alternative of what a name may hold.
#[derive(Clone, PartialEq, Eq)]
enum Arm {
    /// An object, of this class where one is named; `exact` when no subclass of it can be
    /// what is there.
    Object { class: Option<String>, exact: bool },
    /// A value of this PHP type, which is not an object.
    Of(&'static str),
}

impl Arm {
    fn exactly(class: String) -> Self {
        Arm::Object { class: Some(class), exact: true }
    }
}

/// Judge the computed name `read` at `span`, whose carrier is `carrier`, against the
/// statement's entry `env` and `store`. The caller has established that nothing the
/// statement does rebinds a name `read` mentions before PHP evaluates it.
pub(crate) fn check_dynamic_name(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    (read, span, carrier): (&DynName, Span, Carrier),
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<Diagnostic>,
) {
    // A conditional name runs only where something else holds, perhaps a test of the name.
    let suppressed = match carrier {
        Carrier::Plain => false,
        Carrier::Suppressed => true,
        _ => return,
    };
    let cx = w.cx;
    let poisoned = w.scope.poisoned
        && !(read.position == NamePosition::Variable && first_opaque_site(w, stmt, span));
    let mut of = |value: &ArgValue| bounds(w, folder, value, env, store, poisoned);
    let name = of(&read.name);
    if name.is_empty() || !needs_met(w, &read.needs, &mut of) {
        return;
    }
    let kind = match read.position {
        NamePosition::Method => {
            if let Some(arms) = name.iter().find(|arms| arms.iter().all(|a| *a != Arm::Of("string")))
            {
                push_non_string(w, span, arms, out);
            }
            return;
        }
        NamePosition::Property => StringContextKind::PropertyName,
        NamePosition::Variable => StringContextKind::VariableName,
    };
    // Warning-grade, so the ADR-0049 §7 posture gates it, and `@` silences it.
    if name.iter().any(|arms| arms.iter().all(|a| *a == Arm::Of("array"))) {
        if cx.postures.warning_handler_abort && !suppressed {
            push_array_conversion(cx, span, kind, out);
        }
        return;
    }
    for arms in &name {
        let why: Option<Vec<String>> =
            arms.iter().map(|a| refuses_string(cx, folder, a)).collect();
        if let Some(why) = why
            && let Some(Arm::Object { class: Some(class), .. }) = arms.first()
        {
            push_non_stringable(cx, span, kind, class, &why[0], out);
            return;
        }
    }
}

/// Why converting `arm` to string is an `Error`, or `None`. An enum cannot declare, import
/// or inherit a `__toString` (a compile error), and PHP's `Closure` is final without one;
/// any other class goes through [`lacks_to_string`], where no subclass can answer for it.
fn refuses_string(cx: &Cx, folder: &mut dyn Folder, arm: &Arm) -> Option<String> {
    let Arm::Object { class: Some(class), exact: true } = arm else { return None };
    if class.eq_ignore_ascii_case(CLOSURE_FQN) && cx.class_absent(class) {
        return Some("a closure has no __toString".to_owned());
    }
    if let Some((_, cd)) = cx.find_class(class)
        && cd.is_enum
    {
        let homonym = folder.boot_surface_class_like(class) != Some(false);
        return (!homonym && !redammed(cx, cd.conditional))
            .then(|| "an enum cannot have a __toString".to_owned());
    }
    lacks_to_string(cx, folder, class)
}

/// Whether PHP provably gets as far as the name ([`NameNeeds`]).
fn needs_met(
    w: &WalkCx,
    needs: &NameNeeds,
    of: &mut dyn FnMut(&ArgValue) -> Vec<Vec<Arm>>,
) -> bool {
    match needs {
        NameNeeds::Nothing => true,
        NameNeeds::NonNull(v) => {
            of(v).iter().any(|arms| arms.iter().all(|a| *a != Arm::Of("null")))
        }
        NameNeeds::Object(v) => {
            of(v).iter().any(|arms| arms.iter().all(|a| matches!(a, Arm::Object { .. })))
        }
        NameNeeds::Class(None) => false,
        // A class declared under a condition may not be there.
        NameNeeds::Class(Some(StaticClass::Named(r))) => {
            let class = w.cx.class_fqn(r);
            w.cx.is_known_class(&class)
                && w.cx.find_class(&class).is_none_or(|(_, cd)| !cd.conditional)
        }
        // A trait's `parent` is the importing class's, which may have none.
        NameNeeds::Class(Some(StaticClass::Parent)) => w
            .enclosing_class
            .and_then(|c| w.cx.find_class(c))
            .is_some_and(|(_, cd)| cd.parent.is_some()),
        // `self` and `static` of a closure may be no class at all.
        NameNeeds::Class(Some(StaticClass::SelfKw | StaticClass::Static)) => {
            w.enclosing_class.is_some()
                || matches!(
                    w.scope.owner,
                    ScopeOwner::TraitMethod { .. } | ScopeOwner::AnonMethod { .. }
                )
        }
    }
}

/// Whether the body runs with a `$this`: a non-static method or a hook. A static method
/// has none, and what a closure or an anonymous class's method has is not on its scope.
fn this_is_bound(w: &WalkCx) -> bool {
    match &w.scope.owner {
        ScopeOwner::Method { class, method } | ScopeOwner::TraitMethod { class, method } => w
            .cx
            .tree()
            .classes()
            .iter()
            .find(|c| c.fqn.eq_ignore_ascii_case(class))
            .and_then(|c| c.methods.iter().find(|m| m.name.eq_ignore_ascii_case(method)))
            .is_some_and(|m| !m.is_static),
        ScopeOwner::PropertyHook { .. } => true,
        _ => false,
    }
}

/// The upper bounds on what `value` may hold, each a list of alternatives. Every one holds
/// on its own, so a claim about all values needs only one whose every arm fits.
fn bounds(
    w: &WalkCx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    env: &HashMap<String, Known>,
    store: &Store,
    poisoned: bool,
) -> Vec<Vec<Arm>> {
    let cx = w.cx;
    let name = match value {
        ArgValue::Var(name) if name == "this" => {
            let arm = match w.enclosing_class {
                Some(class) => object_of(cx, class.to_owned()),
                None => Arm::Object { class: None, exact: false },
            };
            return if this_is_bound(w) { vec![vec![arm]] } else { Vec::new() };
        }
        ArgValue::Var(name) if poisoned || store.contract_emptied(name) => return Vec::new(),
        ArgValue::Var(name) => name,
        _ => return written_bound(w, folder, value, env, poisoned).into_iter().collect(),
    };
    let mut out = Vec::new();
    if let Some(known) = env.get(name)
        && known.stratum == Stratum::Verified
    {
        if known.closure.is_some() {
            out.push(vec![Arm::exactly(CLOSURE_FQN.to_owned())]);
        } else if let Some(fact) = &known.fact {
            out.push(fact_arms(fact));
        }
    }
    if let Some(case) = store.cases.get(name) {
        out.push(vec![Arm::exactly(case.enum_fqn.clone())]);
    }
    if let Some(obj) = store.obj_of(name) {
        let class = obj.class.clone();
        out.push(vec![if obj.class_exact { Arm::exactly(class) } else { object_of(cx, class) }]);
    }
    if let Some(lane) = store.contract_arms(name)
        && lane.iter().all(|a| a.stratum == Stratum::Verified)
    {
        let types = lane.iter().map(|a| &a.ty).chain(off_lane_types(lane));
        out.extend(types.map(|ty| declared_arm(cx, ty)).collect::<Option<Vec<_>>>());
    }
    out.extend(passed_bound(w, name, store));
    out.retain(|arms| !arms.is_empty());
    out
}

/// The bound of a parameter that still holds what the caller passed ([`Store::roots`]): its
/// native type, whatever a docblock says of it.
fn passed_bound(w: &WalkCx, name: &str, store: &Store) -> Option<Vec<Arm>> {
    store.roots.get(name)?;
    let param = w.cx.scope_params(w.scope)?.iter().find(|p| p.name == name)?;
    let (mut arms, nullable) = match (&param.ty, param.top) {
        (Some(ty), _) => {
            let arms = native_arms(ty);
            (arms.iter().map(|ty| declared_arm(w.cx, ty)).collect::<Option<Vec<_>>>()?, false)
        }
        (None, Some(top)) => match top.kind {
            ParamTopKind::Array => (vec![Arm::Of("array")], top.nullable),
            ParamTopKind::Object => (vec![Arm::Object { class: None, exact: false }], top.nullable),
            ParamTopKind::Iterable | ParamTopKind::Callable => return None,
        },
        (None, None) => return None,
    };
    if (nullable || param.has_null_default) && !arms.contains(&Arm::Of("null")) {
        arms.push(Arm::Of("null"));
    }
    Some(arms)
}

/// The bound of a value written in place, resolved where it is a constant or folds.
fn written_bound(
    w: &WalkCx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    env: &HashMap<String, Known>,
    poisoned: bool,
) -> Option<Vec<Arm>> {
    let cx = w.cx;
    let resolved = match resolve_native_value(cx, value, w.enclosing_class) {
        Some(v) => v,
        None => {
            let (v, stratum) = cx.resolve_literal_strat(value, env, poisoned, folder)?;
            (stratum == Stratum::Verified).then_some(v)?
        }
    };
    Some(vec![match &resolved {
        ArgValue::New(r, ..) => {
            let class = cx.class_fqn(r);
            certainly_made(cx, &class).then(|| Arm::exactly(class))?
        }
        ArgValue::EnumCase(fqn, _) => Arm::exactly(fqn.clone()),
        ArgValue::Closure(_) => Arm::exactly(CLOSURE_FQN.to_owned()),
        ArgValue::Array(_) => Arm::Of("array"),
        ArgValue::Int(_) => Arm::Of("int"),
        ArgValue::Float(_) => Arm::Of("float"),
        ArgValue::Bool(_) => Arm::Of("bool"),
        ArgValue::Null => Arm::Of("null"),
        _ => return None,
    }])
}

/// An object declared as `class`: exact where the class has no subclass and the project does
/// not strip `final` before running.
fn object_of(cx: &Cx, class: String) -> Arm {
    let decl = cx.find_class(&class);
    let exact = decl.is_some_and(|(_, cd)| {
        cd.is_enum || (cd.is_final && cx.postures.final_keyword == FinalKeyword::Enforced)
    }) || (class.eq_ignore_ascii_case(CLOSURE_FQN) && cx.class_absent(&class));
    Arm::Object { class: Some(class), exact }
}

/// A declared type as one alternative, or `None` for one that may hold values of more than
/// one kind (`mixed`, `iterable`, `callable`, a resource).
fn declared_arm(cx: &Cx, ty: &ContractTy) -> Option<Arm> {
    match ty {
        ContractTy::Class(fqn) => Some(object_of(cx, fqn.clone())),
        ContractTy::EnumCase { enum_fqn, .. } => Some(Arm::exactly(enum_fqn.clone())),
        ContractTy::ObjectAny | ContractTy::Inter(_) => {
            Some(Arm::Object { class: None, exact: false })
        }
        ty => non_object_word(ty).map(Arm::Of),
    }
}

/// What a value-domain fact admits, by PHP type. The domain holds no object.
fn fact_arms(fact: &Fact) -> Vec<Arm> {
    let (mut words, nullable): (Vec<&'static str>, bool) = match fact {
        Fact::Singleton(v) => (vec![val_type_name(v)], false),
        Fact::OneOf(vals) => (vals.iter().map(val_type_name).collect(), false),
        Fact::Refined { base, nullable, .. } | Fact::General { base, nullable } => {
            (vec![base_type_name(*base)], *nullable)
        }
        Fact::Union { arms, nullable } => {
            (arms.iter().map(|(base, _)| base_type_name(*base)).collect(), *nullable)
        }
        Fact::Shape { nullable, .. } => (vec!["array"], *nullable),
    };
    if nullable {
        words.push(val_type_name(&Val::Null));
    }
    let mut arms: Vec<Arm> = Vec::new();
    for word in words {
        if !arms.contains(&Arm::Of(word)) {
            arms.push(Arm::Of(word));
        }
    }
    arms
}

/// Whether the variable-variable at `span` is reached with every binding the walk tracked by
/// name still true, though a scope that holds one is poisoned: it is the scope's first
/// opaque construct and the statement's only one, and no label brings control back to it. A
/// loop whose body poisons the scope is entered with nothing known, so none does either.
fn first_opaque_site(w: &WalkCx, stmt: &Stmt, span: Span) -> bool {
    let holds = |outer: Span, inner: Span| outer.start <= inner.start && inner.end <= outer.end;
    let mut sites = w.scope.opaque.iter();
    let first = sites.next().is_some_and(|s| {
        s.construct == OpaqueConstruct::VariableVariable && holds(s.span, span)
    });
    first && !w.labelled && !sites.any(|s| holds(stmt.span, s.span))
}

/// The `call.non-string-method-name` finding for a name whose every alternative is one of
/// `arms`.
fn push_non_string(w: &WalkCx, span: Span, arms: &[Arm], out: &mut Vec<Diagnostic>) {
    let cx = w.cx;
    let mut words: Vec<String> = Vec::new();
    for arm in arms {
        let word = match arm {
            Arm::Object { class: Some(c), .. } => class_as_written(w, c),
            Arm::Object { class: None, .. } => "object".to_owned(),
            Arm::Of(word) => (*word).to_owned(),
        };
        if !words.contains(&word) {
            words.push(word);
        }
    }
    let pos = cx.tree().position(span.start);
    out.push(Diagnostic {
        id: CALL_NON_STRING_METHOD_NAME_ID,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "dynamic method name is proven {}, not a string — proven Error (Method name must \
             be a string; a Stringable is not converted)",
            words.join("|"),
        ),
        facet: None,
        fix: None,
    });
}

/// `class` as its declaration spells it, or, where nothing declares it, as a parameter's
/// hint does.
fn class_as_written(w: &WalkCx, class: &str) -> String {
    let shown = w.cx.class_display_fqn(class);
    let hints = w.cx.scope_params(w.scope).unwrap_or_default().iter().filter_map(|p| p.ty.as_ref());
    hints
        .flat_map(|ty| &ty.members)
        .find_map(|m| match m {
            TypeMember::Instance { fqn, display } if *fqn == shown => {
                Some(display.trim_start_matches('\\').to_owned())
            }
            _ => None,
        })
        .unwrap_or(shown)
}

/// Whether `new class` as a name certainly makes the object: a class that can be
/// instantiated, declared outright, and with no constructor to throw or to refuse the call.
fn certainly_made(cx: &Cx, class: &str) -> bool {
    let instantiable = cx.find_class(class).is_some_and(|(_, cd)| {
        !(cd.is_abstract || cd.is_interface || cd.is_enum || cd.is_trait)
    });
    instantiable
        && matches!(
            enumerate_method_chain(cx, class, "__construct", UndefKind::Instance),
            ChainWalk::Absent { any_conditional: false, .. }
                | ChainWalk::Magic { any_conditional: false, .. }
        )
}
