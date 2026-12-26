//! The calls a statement writes anywhere but the position its kind spells (ADR-0104,
//! issue #935): an argument, an operand, an array element, a `new` argument, a `throw` or
//! `exit` operand, a `static` initializer, a first-class callable. The rule table is on
//! [`super`]; this is its implementation, one function per family class.

use std::collections::{HashMap, HashSet};

use steins_domain::Certainty;
use steins_syntax::{
    Arg, ArgValue, CallExpr, Callee, Carrier, ClosureRef, Param, PartialSlot, ReadKind, Receiver,
    Span, Stmt,
};

use crate::absence::{check_undefined_function, check_undefined_method};
use crate::arg_check::{implicit_null_accepted, is_type_error, object_world_guard_blind};
use crate::arity::{
    Creation, check_arity, check_callback_arity, check_partial_arity, check_printf_arity,
    creation_call,
};
use crate::by_value::by_value_survivors;
use crate::descent::checkable_calls;
use crate::descent::{check_dynamic_callee_arity, propagated_arg_value};
use crate::declared_receiver::check_phpdoc_undefined_method;
use crate::cond::eval_cond;
use crate::env::{GuardVar, Known, Store, Stratum};
use crate::existence::{is_member_guard_call, with_stored_guard_vouches};
use crate::fold::Folder;
use crate::inaccessible::{StaticForm, check_inaccessible_method};
use crate::non_object::{check_call_on_non_object, check_call_on_null};
use crate::out_params::check_preg_pattern;
use crate::project::Diagnostic;
use crate::receiver_call::Receivers;
use crate::value_tops::{check_top_argument, resolve_native_value};
use crate::walk::{WalkCx, in_dead};

use super::call_of;

/// How far a family reaches at a position, decided by its carrier alone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// Every family: the read is evaluated unconditionally, so the entry env is the env it
    /// is judged in (modulo [`Blocked`]).
    Value,
    /// The environment-free families only (existence, arity): the read may not run, and a
    /// test the statement spells may have established what an env-dependent family reads.
    Existence,
}

/// The reach a carrier gives a call position, `None` where the position is not judged.
fn reach_of(carrier: Carrier) -> Option<Reach> {
    match carrier {
        Carrier::Plain | Carrier::Argument { .. } => Some(Reach::Value),
        Carrier::Conditional => Some(Reach::Existence),
        // `@` is silent at the default floor (D2); the others are not carriers of a call.
        Carrier::Suppressed | Carrier::IssetLike | Carrier::CompoundRead => None,
    }
}

/// The names this statement may have rebound before the position runs: an embedded
/// assignment, or a name handed to a call that may take it by reference. The entry env holds
/// the pre-statement value of each, so an env-dependent judgement about one is stale.
struct Blocked<'s>(HashSet<&'s str>);

impl<'s> Blocked<'s> {
    fn of(
        w: &WalkCx,
        stmt: &'s Stmt,
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Self {
        if stmt.invalidated.is_empty() {
            return Blocked(HashSet::new());
        }
        let (kept, _) =
            by_value_survivors(w.cx, w.scope.poisoned, &stmt.invalidated, env, store);
        Blocked(
            stmt.invalidated
                .iter()
                .map(|e| e.name.as_str())
                .filter(|n| !kept.contains(n))
                .collect(),
        )
    }

    /// Whether `call` reads a name this statement may have rebound: its receiver variable.
    fn receiver_of(&self, call: &CallExpr) -> bool {
        let Callee::Method { receiver: Receiver::Var(v) | Receiver::Prop { var: v, .. }, .. } =
            &call.receiver
        else {
            return false;
        };
        self.0.contains(v.as_str())
    }

    /// Whether the first two arguments (where a format or a pattern sits) fold off the entry
    /// env: a literal does not, a bare name does unless it may be rebound, anything else
    /// does unless the statement rebinds nothing.
    fn args_fold(&self, call: &CallExpr) -> bool {
        call.args.iter().take(2).any(|a| match &a.value {
            ArgValue::Str(_) | ArgValue::Int(_) | ArgValue::Float(_) | ArgValue::Bool(_)
            | ArgValue::Null => false,
            ArgValue::Var(v) => self.0.contains(v.as_str()),
            _ => !self.0.is_empty(),
        })
    }
}

/// Judge every call position of `stmt` that its kind does not spell, against the entry env
/// and store, in the plain per-scope pass only.
pub(super) fn check_nested_calls(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<Diagnostic>,
) {
    let positions = stmt.read_positions();
    if !positions.iter().any(|p| {
        matches!(p.kind, ReadKind::Call | ReadKind::CallRef | ReadKind::CallPartial(_))
    }) {
        return;
    }
    let own: Vec<Span> = checkable_calls(&stmt.kind).iter().map(|c| c.span).collect();
    let blocked = Blocked::of(w, stmt, env, store);
    // A position that may run under the test of a variable holding a stored guard
    // (`$has ? f() : 0`) is judged with those guards' vouches (ADR-0104).
    let rebound = |n: &str| stmt.invalidated.iter().any(|e| e.name == n);
    let vouched = (!store.guard_vars.is_empty()).then(|| {
        let mut undecided = |g: &GuardVar| {
            eval_cond(w, folder, &g.cond, &HashMap::new(), store, w.scope.poisoned)
                == Certainty::Maybe
        };
        with_stored_guard_vouches(w.cx, store, &rebound, &mut undecided)
    });
    let guarded = positions
        .iter()
        .filter_map(|p| call_of(w, stmt, p))
        .any(|c| is_member_guard_call(w.cx, c));
    let mut receivers = Receivers::of(stmt, env, store);
    for pos in positions {
        let Some(reach) = reach_of(pos.carrier) else { continue };
        // The statement's own calls are judged by the kind's loop, so a call is judged once
        // however many positions name it.
        if own.contains(&pos.span) {
            continue;
        }
        if let ReadKind::CallPartial(cref) = &pos.kind {
            if !in_dead(&w.dead.borrow(), pos.span.start) {
                let store = match (&vouched, reach) {
                    (Some(v), Reach::Existence) => v,
                    _ => store,
                };
                judge_partial(w, folder, cref, pos.span, (env, store), &blocked, reach, out);
            }
            continue;
        }
        let Some(call) = call_of(w, stmt, pos) else { continue };
        if in_dead(&w.dead.borrow(), pos.span.start) {
            continue;
        }
        if let (Some(link), ReadKind::Call) = (&call.receiver_call, &pos.kind) {
            // Past a `?->` below the call, `Conditional` is the whole of what is known of it.
            if stmt.own_member_calls().contains(&pos.span)
                && (reach == Reach::Value || link.nullsafe)
            {
                receivers.judge_own(w, folder, call, &mut None, out);
                continue;
            }
            let Some((on_slot, held)) = receivers.on_slot(w, folder, call, &mut None, out) else {
                continue;
            };
            let mut held_store = held.1.clone();
            if let (Some(v), Reach::Existence) = (&vouched, reach) {
                held_store.vouched.extend(v.vouched.iter().cloned());
            }
            let (env, store) = (&held.0, &held_store);
            let mut found = Vec::new();
            Site { w, folder, call: &on_slot, env, store, blocked: &blocked, reach, guarded }
                .judge_call(&mut found);
            out.extend(receivers.in_words_of(w, call, found));
            continue;
        }
        let store = match (&vouched, reach) {
            (Some(v), Reach::Existence) => v,
            _ => store,
        };
        let site = Site { w, folder, call, env, store, blocked: &blocked, reach, guarded };
        match pos.kind {
            ReadKind::Call => site.judge_call(out),
            ReadKind::CallRef => site.judge_reference(out),
            _ => {}
        }
    }
}

/// The argument a partial-application slot binds; a hole binds none.
fn bound_arg(slot: &PartialSlot) -> Option<&Arg> {
    match slot {
        PartialSlot::Bound(arg) => Some(arg),
        PartialSlot::Hole => None,
    }
}

/// A partial application, `f(1, ?)` (issue #1154): PHP binds the written arguments when it
/// builds the closure, so existence, arity (with the at-most rule a call lacks), the names
/// and the types of the bound arguments are judged here, and no call runs. A hole is an
/// unknown value, so only the bound arguments are typed. Under [`Reach::Existence`] only the
/// environment-free families judge: a bound argument is typed when written as a literal.
#[expect(clippy::too_many_arguments, reason = "one position, what it reads, and its reach")]
fn judge_partial(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cref: &ClosureRef,
    span: Span,
    (env, store): (&HashMap<String, Known>, &Store),
    blocked: &Blocked,
    reach: Reach,
    out: &mut Vec<Diagnostic>,
) {
    let Some(call) = creation_call(cref, span) else { return };
    let cx = w.cx;
    check_undefined_function(cx, folder, &call, store, out);
    if check_partial_arity(cx, folder, cref, &call, out) == Creation::Unproven {
        return;
    }
    let ClosureRef::Partial { slots, named, .. } = cref else { return };
    let Some(site) = cx.resolve_user_fn_any(&call) else { return };
    let decl = cx.fn_decl(site);
    let positional = slots.iter().enumerate().map(|(i, s)| (decl.params.get(i), bound_arg(s)));
    let by_name = named
        .iter()
        .map(|(n, s)| (decl.params.iter().find(|p| p.name == *n), bound_arg(s)));
    for (param, arg) in positional.chain(by_name) {
        let (Some(param), Some(arg)) = (param, arg) else { continue };
        if param.variadic || param.by_ref {
            continue;
        }
        let name = &decl.name;
        let env_free =
            arg.value.is_literal() || resolve_native_value(cx, &arg.value, None).is_some();
        if reach == Reach::Existence && !env_free {
            continue;
        }
        if let ArgValue::Var(v) = &arg.value
            && blocked.0.contains(v.as_str())
        {
            continue;
        }
        bound_type_mismatch(w, folder, (param, name), arg, (env, store), out);
    }
}

/// One bound argument against its parameter's declared type, as a call at the same position
/// would judge it: a proven value that cannot become the type is `type.argument-mismatch`.
fn bound_type_mismatch(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (param, callee): (&Param, &str),
    arg: &Arg,
    (env, store): (&HashMap<String, Known>, &Store),
    out: &mut Vec<Diagnostic>,
) {
    let cx = w.cx;
    let poisoned = w.scope.poisoned;
    let Some(ty) = param.ty.as_ref() else {
        check_top_argument(
            cx, folder, param, callee, arg, Some(env), Some(store), poisoned, false, out,
        );
        return;
    };
    let resolved = if arg.value.is_literal() {
        Some((arg.value.clone(), None, Stratum::Verified))
    } else if let Some(v) = resolve_native_value(cx, &arg.value, None) {
        Some((v, None, Stratum::Verified))
    } else {
        propagated_arg_value(
            cx, folder, &arg.value, env, store, w.this_exact, w.enclosing_class, poisoned,
            false, arg.span.start, out,
        )
        .map(|(v, prov, strat)| (v, Some(prov), strat))
    };
    if let Some((value, provenance, Stratum::Verified)) = resolved
        && is_type_error(cx, ty, &value)
        && !implicit_null_accepted(param, &value)
        && !object_world_guard_blind(false, ty, &value)
    {
        let provenance = provenance.as_deref();
        out.push(cx.diagnostic(arg.span.start, &value, provenance, callee, &param.name, ty));
    }
}

/// One call position and what judging it reads.
struct Site<'a, 'b, 'c> {
    w: &'a WalkCx<'b, 'c>,
    folder: &'a mut dyn Folder,
    call: &'a CallExpr,
    env: &'a HashMap<String, Known>,
    store: &'a Store,
    blocked: &'a Blocked<'a>,
    reach: Reach,
    /// The statement carries a member-existence test (`method_exists` and kin).
    guarded: bool,
}

impl Site<'_, '_, '_> {
    /// A real call: existence, arity, and under [`Reach::Value`] the env-dependent families.
    fn judge_call(mut self, out: &mut Vec<Diagnostic>) {
        let (cx, call, store) = (self.w.cx, self.call, self.store);
        let poisoned = self.w.scope.poisoned;
        match &call.receiver {
            Callee::Function(_) => {
                check_undefined_function(cx, self.folder, call, store, out);
                check_arity(cx, self.folder, call, store, poisoned, out);
                if self.reach == Reach::Value && !self.blocked.args_fold(call) {
                    check_printf_arity(cx, self.folder, call, self.env, poisoned, out);
                    check_callback_arity(cx, self.folder, call, self.env, poisoned, out);
                    check_preg_pattern(self.w, self.folder, call, self.env, out);
                }
            }
            Callee::Method { .. } | Callee::Static { .. } | Callee::Construct { .. } => {
                if self.blocked.receiver_of(call) {
                    return;
                }
                if self.reach == Reach::Value {
                    let on_null = check_call_on_null(self.w, call, self.env, store, out);
                    let on_non_object =
                        check_call_on_non_object(self.w, call, self.env, store, out);
                    check_inaccessible_method(self.w, call, store, StaticForm::Written, out);
                    // The value lane's verdict on this call goes first, as in [`super`].
                    if !on_null && !on_non_object {
                        check_phpdoc_undefined_method(
                            cx, self.folder, call, store, poisoned, out,
                        );
                    }
                }
                self.member_exists(out);
                check_arity(cx, self.folder, call, store, poisoned, out);
            }
            // A callee written in place (`(function () {})(1)`, `'add'(1)`): arity only.
            Callee::Dynamic => {
                check_dynamic_callee_arity(cx, self.folder, call, store, poisoned, out);
            }
            Callee::DynamicVar(_) | Callee::InPlace(_) => {}
        }
    }

    /// A first-class callable: PHP throws at creation when the callee is missing, and runs
    /// no call, so only existence applies. Arity, type, descent and no-effect never see it.
    fn judge_reference(mut self, out: &mut Vec<Diagnostic>) {
        let (cx, call, store) = (self.w.cx, self.call, self.store);
        match &call.receiver {
            Callee::Function(_) => check_undefined_function(cx, self.folder, call, store, out),
            Callee::Method { .. } | Callee::Static { .. } if !self.blocked.receiver_of(call) => {
                self.member_exists(out);
            }
            _ => {}
        }
    }

    /// `call.undefined-method`, declined where a member test of the same statement may have
    /// vouched the member for the one binding it names (`method_exists($o, 'm') && $o->m()`):
    /// the vouch lives in a branch store, and an expression builds none.
    fn member_exists(&mut self, out: &mut Vec<Diagnostic>) {
        if self.reach == Reach::Existence && self.guarded {
            return;
        }
        check_undefined_method(
            self.w, self.folder, self.call, self.store, StaticForm::Written, out,
        );
    }
}
