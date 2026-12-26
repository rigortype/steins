//! `statement.result-discarded` (issue #1185): a statement-position call whose target
//! carries PHP 8.5's `#[\NoDiscard]`. PHP warns when such a call's result is unused
//! ("The return value of function f() should either be used or intentionally ignored
//! by casting it as (void)"), and the warning reaches `set_error_handler`, so it takes
//! the E_WARNING posture the absence ids take (ADR-0049 §7): it reports under the
//! default `"abort"` handler posture and is silent under `"null"`.
//!
//! The judgment rides the statement walk beside `statement.no-effect` (ADR-0096): the
//! statement IS the call, so its result is unused by construction, and a `match` arm
//! body (`value_position`) is excluded because its result is the construct's value.
//! `(void) f();` and `@f();` lower to no call statement at all; `@` also silences the
//! warning (witnessed), and the cast is the documented opt-out.
//!
//! Each row was run with `php -n` on PHP 8.2.33, 8.3.33, 8.4.25, 8.5.10 and 8.6.0;
//! 8.2 to 8.4 ignore the attribute.
//!
//! | callee                                                         | verdict |
//! | -------------------------------------------------------------- | ------- |
//! | a project function with `#[\NoDiscard]`, called as a statement | warn    |
//! | the same, assigned, echoed, returned, an argument, `(void)`    | silent  |
//! | the same, an arm of `?:`, an operand of `&&`, a `match` arm    | silent  |
//! | a static call `C::m()` to a method with the attribute          | warn    |
//! | `$o->m()` on an exact receiver (`new C`, `$v = new C`)          | warn    |
//! | an override without the attribute (the attribute is not inherited) | silent |
//! | an interface method with it, implemented without it            | silent  |
//! | `DateTimeImmutable::modify()` and its eight siblings (engine)  | warn    |
//! | a `set => f($value)` hook body: PHP stores the value           | silent  |
//! | a `: void` or `: never` declaration: it does not compile       | decline |
//!
//! Judged: a call whose target resolves to one declaration — a unique, unconditional
//! project function; a project method under the arity family's exact-receiver chain
//! walk (public, non-abstract, the receiver's exact class or a final method or class);
//! an engine class's method off the analysing PHP's reflection on an exact receiver.
//! Declined: `$this->m()`, `static::m()`, `self::m()`, `parent::m()`, `?->`, a
//! property receiver, a declared (non-exact) receiver, a variable callee, a closure, a
//! conditional or ambiguous declaration, a class used above a declaration PHP does not
//! bind early, and the `for` header's initializations, non-last conditions and steps
//! (PHP warns there too; the lowering keeps none of them as a judged statement — the
//! audit of every lowering that mints a call statement is ADR-0096's amendment). No internal FUNCTION carries the
//! attribute on 8.5 or 8.6, so engine functions are not asked.
//!
//! The version gate reads the analysis floor: every PHP the analysis is about must be
//! 8.5 or newer. An engine method's attribute is read off the running PHP, which is
//! admitted only inside 8.5 to 8.6, the window where the engine's set was witnessed to
//! be the same nine `DateTimeImmutable` methods.

use steins_sidecar::{ReflectedClassKind, ReflectedMethod, Visibility as EngineVisibility};
use steins_syntax::{CallExpr, Callee};

use crate::STATEMENT_RESULT_DISCARDED_ID;
use crate::arity::{ArityReceiver, arity_method_receiver, walk_arity_chain};
use crate::cx::Cx;
use crate::early_binding::{Binding, class_use, function_use};
use crate::env::Store;
use crate::fold::Folder;
use crate::overrides::decl_display;
use crate::project::{Diagnostic, FnResolution};

/// The first PHP minor that warns on a discarded `#[\NoDiscard]` result.
const SINCE: (u16, u16) = (8, 5);

/// The newest PHP minor whose engine `#[\NoDiscard]` set was witnessed.
const ENGINE_WITNESSED: (u16, u16) = (8, 6);

/// What PHP calls the target in its warning: `function f()` or `method C::m()`.
fn display_function(cx: &Cx, call: &CallExpr) -> Option<String> {
    let r = call.callee_ref.as_ref()?;
    let FnResolution::User(site) = cx.resolve_function(r) else { return None };
    let decl = cx.fn_decl(site);
    if !decl.no_discard || function_use(cx, site, call.span.start) != Binding::Judge {
        return None;
    }
    // PHP names it with its namespace, source-cased: `function N\f()`.
    let ns = &cx.units[site.file].tree.ctx_at(decl.span.start).namespace;
    let name = if ns.is_empty() { decl.name.clone() } else { format!("{ns}\\{}", decl.name) };
    Some(format!("function {name}()"))
}

/// The engine method an exact receiver of the engine class `class` reaches, when the
/// analysing PHP reflects one with the attribute.
fn engine_method(
    cx: &Cx,
    folder: &mut dyn Folder,
    recv: &ArityReceiver,
) -> Option<(String, ReflectedMethod)> {
    if !cx.class_absent(&recv.class) || !folder.absence_family_available() {
        return None;
    }
    let runtime = folder.php_minor()?;
    if !(SINCE..=ENGINE_WITNESSED).contains(&runtime) {
        return None;
    }
    let decl = folder.reflected_class(recv.class.trim_start_matches('\\'))?.declaration?;
    if !decl.internal || decl.kind != ReflectedClassKind::Class {
        return None;
    }
    let m = decl.methods.iter().find(|m| m.name.eq_ignore_ascii_case(&recv.method))?;
    Some((decl.name.clone(), m.clone()))
}

fn display_method(
    cx: &Cx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    store: &Store,
    poisoned: bool,
) -> Option<String> {
    let recv = arity_method_receiver(cx, call, store, poisoned)?;
    if let Some((mdecl, _, traversed, any_conditional)) =
        walk_arity_chain(cx, &recv.class, &recv.method)
    {
        // An override without the attribute does not warn, so a lower-bound receiver
        // must not be able to hold a subclass that overrides the method.
        let sealed =
            mdecl.is_final || cx.find_class(&recv.class).is_some_and(|(_, cd)| cd.is_final);
        if !mdecl.no_discard
            || !(recv.exact || sealed)
            || (recv.is_static_call && !mdecl.is_static)
            || class_use(cx, folder, &recv.class, any_conditional, call.span.start)
                != Binding::Judge
        {
            return None;
        }
        // The class the method was found on, namespace-qualified as PHP names it.
        let declaring = traversed.last().and_then(|c| cx.find_class(c))?.1;
        return Some(format!("method {}::{}()", decl_display(declaring), mdecl.name));
    }
    if !recv.exact {
        return None;
    }
    let (class, m) = engine_method(cx, folder, &recv)?;
    if !m.no_discard
        || m.is_abstract
        || m.visibility != EngineVisibility::Public
        || (recv.is_static_call && !m.is_static)
    {
        return None;
    }
    Some(format!("method {class}::{}()", m.name))
}

/// Emit `statement.result-discarded` for a statement-position `call` whose target
/// carries `#[\NoDiscard]`. The caller has established that the statement is the call
/// and that its value is not the value of an enclosing construct.
pub(crate) fn check_result_discarded(
    cx: &Cx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    store: &Store,
    poisoned: bool,
    out: &mut Vec<Diagnostic>,
) {
    if !cx.postures.warning_handler_abort || cx.analysis_floor.is_none_or(|f| f < SINCE) {
        return;
    }
    let display = match &call.receiver {
        Callee::Function(_) => display_function(cx, call),
        Callee::Method { .. } | Callee::Static { .. } => {
            display_method(cx, folder, call, store, poisoned)
        }
        Callee::Construct { .. } | Callee::DynamicVar(_) | Callee::Dynamic | Callee::InPlace(_) => {
            None
        }
    };
    let Some(display) = display else { return };
    let pos = cx.tree().position(call.span.start);
    out.push(Diagnostic {
        id: STATEMENT_RESULT_DISCARDED_ID,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "the return value of {display} is discarded, and it carries #[\\NoDiscard] — \
             PHP warns unless the value is used or the call is cast to (void)"
        ),
        facet: None,
        fix: None,
    });
}
