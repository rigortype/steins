//! `type.return-missing` / `type.return-maybe-missing` (ADR-0078 / issue #199): a
//! non-void declared return whose body provably falls through — or may, on some
//! path — without returning, discriminated by [`body_has_terminator`] and the
//! never-returning callee set.

use std::collections::HashSet;

use steins_syntax::{
    CallExpr, Callee, OpaqueConstruct, RefKind, RetHintKind, Scope, ScopeOwner, Stmt, body_end,
    body_has_terminator,
};

use crate::cx::Cx;
use crate::descent::checkable_calls;
use crate::project::Diagnostic;
use crate::{TYPE_RETURN_MAYBE_MISSING_ID, TYPE_RETURN_MISSING_ID};

// return missing (ADR-0078, issue #199)

/// Every function-like body in this file, judged for the return-missing pair —
/// [`TYPE_RETURN_MISSING_ID`] and its `maybe-` sibling
/// [`TYPE_RETURN_MAYBE_MISSING_ID`]. Both premises are shared; one predicate,
/// [`body_has_terminator`], routes the finding between them.
///
/// Env-free and dead-region-free by design: the premise is a declaration plus
/// the ADR-0078 reachability foundation's structural verdict, neither of which a
/// walked value can change — the same posture `check_declaration_fatals` and
/// `docblock_hygiene` take.
///
/// `never_returning` is the set of callees the run proved never return — a function by its
/// lowercase FQN, a method by its lowercase simple name; see [`never_returning_names`].
pub(crate) fn check_return_missing(cx: &Cx, never_returning: &HashSet<String>, out: &mut Vec<Diagnostic>) {
    for scope in cx.tree().scopes() {
        // Premise 1a: a written, non-void, non-never return hint. The RAW hint, not
        // the lowered `NativeType`: `: array` / `: mixed` / `: self` lower to `None`
        // and fatal exactly as `: int` does. `RetHintKind::Mixed` is spelled out with
        // `Other` on purpose — its summary exemption (issue #364) is about what the
        // envelope ADMITS, and admitting everything still admits nothing at all.
        let Some(hint) = scope.ret_hint else { continue };
        if matches!(hint.kind, RetHintKind::Void | RetHintKind::Never) {
            continue;
        }
        // Premise 1b: not a generator — a body with `yield` returns a `Generator`
        // object from the call, describing that object rather than a body exit
        // (ADR-0057 §5), so falling off the end is legal.
        if scope.is_generator {
            continue;
        }
        // Premise 2: the body PROVABLY falls through ([`BodyEnd`]'s asymmetry):
        // `Unknown` (a `try`/`catch`, a `goto`, an unstructurable `switch`) reads as
        // terminating, i.e. silence.
        if !body_end(&scope.stmts).provably_falls_through() {
            continue;
        }
        // Never-returning-callee refinement: `function g(): never { exit(1); }`
        // makes `function f(): int { g(); }` run clean (witnessed 8.5.9). Scope-wide
        // rather than path-precise — the safe, larger-silence direction.
        if scope_calls_never_returning(cx, scope, never_returning) {
            continue;
        }
        // `include`/`require`/`eval` bring in code that can `exit` the whole script,
        // invisibly to this judgment. Only these two are vetoed — the rest of the
        // ADR-0001 give-up list defeats *value* tracking, which this premise never
        // consults.
        if scope
            .opaque
            .iter()
            .any(|s| matches!(s.construct, OpaqueConstruct::Include | OpaqueConstruct::Eval))
        {
            continue;
        }

        // The definite/possibly discriminator (ADR-0078 §1.3): a body that exits
        // nowhere fatals on every execution (the definite id); one that exits
        // somewhere but not on every path fatals only along the uncovered edge (the
        // `maybe-` sibling). Disjoint by construction: one predicate decides.
        let conditional = body_has_terminator(&scope.stmts);

        let declared = cx.tree().text_at(hint.span).unwrap_or("the declared type").trim();
        let (subject, php_subject) = return_missing_subject(cx, scope);
        let pos = cx.tree().position(hint.span.start);
        let message = if conditional {
            format!(
                "{subject} declares a return type of {declared} and returns on some paths, but \
                 one path falls through to the end — PHP fatals there with \"{php_subject}(): \
                 Return value must be of type {declared}, none returned\""
            )
        } else {
            format!(
                "{subject} declares a return type of {declared} but its body falls through \
                 to the end — PHP fatals there with \"{php_subject}(): Return value must be of \
                 type {declared}, none returned\""
            )
        };
        out.push(Diagnostic {
            id: if conditional { TYPE_RETURN_MAYBE_MISSING_ID } else { TYPE_RETURN_MISSING_ID },
            path: cx.path().to_owned(),
            line: pos.line,
            column: pos.column,
            message,
            facet: None,
            fix: None,
        });
    }
}

/// How a `type.return-missing` message names its function-like: the readable
/// subject for the sentence, and the subject PHP's own `TypeError` prints.
///
/// The two differ only for a closure, whose runtime name is a synthesized
/// `{closure:file:line}` no source text can be quoted for.
fn return_missing_subject(cx: &Cx, scope: &Scope) -> (String, String) {
    match &scope.owner {
        ScopeOwner::Function { name, .. } => (format!("function {name}"), name.clone()),
        ScopeOwner::Method { class, method } => {
            let qualified = format!("{class}::{method}");
            (format!("method {qualified}"), qualified)
        }
        // PHP names the importing class (`C::m(): Return value …`): the one importer
        // when there is one, else the trait (ADR-0105 §2.5).
        ScopeOwner::TraitMethod { class, method } => {
            let qualified = cx.trait_method_display(class, method);
            (format!("method {qualified}"), qualified)
        }
        // PHP names an anonymous class `class@anonymous` followed by its file and
        // position, which no source text spells: the readable prefix stands in.
        ScopeOwner::AnonMethod { method, .. } => {
            let qualified = format!("class@anonymous::{method}");
            (format!("method {qualified}"), qualified)
        }
        ScopeOwner::Closure { def_offset } => {
            let line = cx.tree().position(*def_offset).line;
            (format!("the closure on line {line}"), "{closure}".to_owned())
        }
        // Only a `get` hook carries a return hint at all, and PHP names it exactly
        // this way — witnessed 8.5.9: `public int $v { get { } }` read once raises
        // `C::$v::get(): Return value must be of type int, none returned`.
        ScopeOwner::PropertyHook { class, property, hook } => {
            let qualified = format!("{class}::${property}::{}", hook.as_str());
            (format!("the {} hook of {class}::${property}", hook.as_str()), qualified)
        }
        // The top-level scope carries no return hint, so it never reaches here.
        ScopeOwner::TopLevel => ("the script".to_owned(), "{main}".to_owned()),
    }
}

/// Whether `scope` calls anything in the never-returning veto set.
///
/// Two sources, together covering every call the lowering records: the trace's
/// statement-position calls (descending the structured `if`/`match` sub-traces,
/// which are where the fall-through path's own statements live) and
/// `Scope::method_calls`, the comprehensive method-call enumeration.
fn scope_calls_never_returning(cx: &Cx, scope: &Scope, never_returning: &HashSet<String>) -> bool {
    if never_returning.is_empty() {
        return false;
    }
    let named = |call: &CallExpr| calls_never_returning(cx, call, never_returning);
    scope.method_calls.iter().any(named) || trace_calls_any(&scope.stmts, &named)
}

/// Whether one call is a callee the veto set names.
///
/// A function call that resolves to a project function is judged on that function's FQN:
/// `namespace Two { function g(): int {} }` is not vetoed by a `: never` `One\g` elsewhere in
/// the file (issue #925). An unqualified, unimported call inside a namespace is also judged
/// on the global candidate, because PHP falls back to the global function at run time when the
/// namespaced one was never defined — a conditional declaration (`if (getenv(…)) { function
/// g() {} }`) that did not run, or a file that was not loaded.
///
/// A function call that does not resolve to one — ambiguous, builtin-shadowing, undefined —
/// falls back to its simple name against every entry's last segment, the larger-silence
/// direction. A method call is its simple name against the method entries, which are keyed
/// that way (and against a global function's key, the same string, which only adds silence).
fn calls_never_returning(cx: &Cx, call: &CallExpr, never_returning: &HashSet<String>) -> bool {
    let Some(simple) = callee_simple_name(call) else { return false };
    let simple = simple.to_ascii_lowercase();
    if !matches!(call.receiver, Callee::Function(_)) {
        return never_returning.contains(&simple);
    }
    if let Some(site) = cx.resolve_user_fn_any(call) {
        return never_returning.contains(&cx.fn_decl(site).fqn)
            || (falls_back_to_global(cx, call) && never_returning.contains(&simple));
    }
    never_returning.iter().any(|key| key.rsplit('\\').next() == Some(simple.as_str()))
}

/// Whether PHP would try the global function of the call's name after its namespaced
/// candidate: an unqualified name, in a namespace, that no `use function` imports.
fn falls_back_to_global(cx: &Cx, call: &CallExpr) -> bool {
    let Some(r) = &call.callee_ref else { return false };
    if r.kind != RefKind::Unqualified {
        return false;
    }
    let ctx = cx.tree().ctx_at(r.offset);
    !ctx.namespace.is_empty() && !ctx.fn_imports.contains_key(&r.raw.to_ascii_lowercase())
}

/// `true` when any statement-position call in `stmts` (or in any structured
/// sub-trace beneath it: an `if`, a `match`, a loop, a `try`'s block, catches and
/// `finally`) satisfies `pred`.
///
/// Every sub-trace is descended, because the veto is the larger-silence direction
/// and a `: never` call anywhere can be what keeps a body from falling through:
/// `try { fail(); } finally { … }` terminates although its `BodyEnd` says the
/// block falls through (issue #943's review).
fn trace_calls_any(stmts: &[Stmt], pred: &impl Fn(&CallExpr) -> bool) -> bool {
    stmts.iter().any(|stmt| {
        checkable_calls(&stmt.kind).into_iter().any(pred)
            || stmt.kind.sub_traces().into_iter().any(|t| trace_calls_any(t, pred))
    })
}

/// The simple callee name of a call, for name-keyed matching: the function name,
/// or the method name of an instance/static call. A constructor, a `$fn()` and an
/// unrepresentable callee have no name to match on.
fn callee_simple_name(call: &CallExpr) -> Option<&str> {
    match &call.receiver {
        Callee::Function(name) => Some(name),
        Callee::Method { method, .. } | Callee::Static { method, .. } => Some(method),
        Callee::Construct { .. } | Callee::DynamicVar(_) | Callee::Dynamic | Callee::InPlace(_) => {
            None
        }
    }
}

// end return missing (ADR-0078, issue #199)
