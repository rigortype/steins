//! What calling a callable **value** runs (ADR-0033's method-callable amendment, issues
//! #1178 and #633): `$f()` of a variable, and a callable written where it is called.
//!
//! ```text
//! value                            carried by                       the call runs
//! -------------------------------- -------------------------------- -----------------------
//! function () {…}, fn () => …      Known::closure, a scope and its  the scope
//!                                    captures
//! f(...)                           Known::closure, the name         f()
//! 'f'                              the string fact                  f()
//! C::m(...), self::m(...)          Known::closure, the callee       the written callee
//! $this->m(...)                    the same                         the written callee
//! $o->m(...)                       the same, $o held in a slot      $slot->m()
//! [$o, 'm']                        Known::member, $o held in a slot $slot->m()
//! [$this, 'm']                     Known::member                    $this->m()
//! [C::class, 'm']                  Known::member                    C::m(), a static m only
//! ['C', 'm'], 'C::m'               the array or string fact         the same
//! any of these, called in place    the call                         the same, $o read as $o,
//!                                                                     'C::m'() as C::m()
//! ```
//!
//! # The slot
//!
//! PHP evaluates `$o` where the callable is made and holds the object: a later `$o = …` does
//! not reach it, and a later write to the object does. That is what `$slot = $o;` does, so the
//! receiver is bound to a reserved variable by the very function an assignment runs, and every
//! rule of a local (the alias, the sweep, the join, the declared arms and their path marks)
//! holds of it unasked. The callee names the slot; a message names `$o`.
//!
//! The slot is named by the place that makes the callable. A callable is a value of one frame:
//! a descent binds no closure and no shape, and a summary returns none, so no slot is read in a
//! frame that did not bind it. In a loop the variable holding the callable is forgotten where
//! the body writes it, so a slot the body rebinds is read by nothing older.
//!
//! # What is judged at the call
//!
//! `$o->m(...)` resolves `m` and its visibility where it is written. That position reports an
//! absent `m` and says nothing of a hidden one; the call judges arity and arguments and walks
//! the body. An array or a string is resolved
//! by the call, so an absent or hidden method is reported there, unless the walk passed a
//! condition it did not decide since the value was made (`if (is_callable($f)) $f();`). A class
//! named by a value never forwards `$this`: `[C::class, 'm']()` throws for an instance `m` even
//! inside a `C`, where `C::m()` runs it, and nothing is bound.
//!
//! The call stays opaque to the sweeps and to the effect, purity and throw lanes, as `$f()` was.

use std::collections::HashMap;

use steins_syntax::{
    Arg, ArgValue, CallExpr, Callee, NameRef, NamedArg, NormKey, Receiver, Span, StaticClass,
    normalize_array_refs,
};

use crate::absence::check_undefined_method;
use crate::arity::{check_arity, string_callee_ref};
use crate::assign::apply_assign;
use crate::cx::Cx;
use crate::declared_receiver::check_phpdoc_undefined_method;
use crate::descent::{
    VarCallOutcome, closure_return_arms, descend, project_method_summary, synth_function_call,
    try_descend_function,
};
use crate::dispatch::resolve_call_target;
use crate::env::{
    ClosureTarget, ClosureVal, ContractArm, Descent, Known, ReturnSummary, Store, Stratum, Vouch,
};
use crate::fold::Folder;
use crate::heap::build_closure_val;
use crate::inaccessible::{StaticForm, check_inaccessible_method};
use crate::method_call::handle_method_call;
use crate::project::Diagnostic;
use crate::return_arms::{fn_return_arms, method_return_arms_by_callee};
use crate::walk::WalkCx;

/// What begins the name of every slot. A NUL never begins a PHP variable name.
const SLOT: &str = "\0callable@";

/// What calling a callable value runs.
pub(crate) enum Called {
    /// A closure's scope.
    Scope(u32, ClosureVal),
    /// A function. `proven` where the arity may be judged on the name.
    Function { name: NameRef, proven: bool },
    /// A method.
    Member(Member),
}

/// A method callable.
pub(crate) struct Member {
    callee: Callee,
    /// The class is named by a value, so only a static method runs.
    by_class: bool,
    /// The call is what resolves the method, and it is reached whenever the value is made.
    judged: bool,
    form: StaticForm,
}

/// The callable `$name` holds, a call at `at` asking.
fn held(known: &Known, at: u32) -> Option<Called> {
    let judged = !known.guarded && known.stratum == Stratum::Verified;
    if let Some(cv) = &known.closure {
        return Some(of_closure(cv.clone()));
    }
    if let Some(callee) = &known.member {
        return Some(of_array(Callee::clone(callee), judged));
    }
    let known = known.singleton()?;
    by_name(&known, at, judged)
}

fn of_array(callee: Callee, judged: bool) -> Called {
    let by_class = matches!(callee, Callee::Static { .. });
    Called::Member(Member { callee, by_class, judged, form: StaticForm::ByValue })
}

fn of_closure(cv: ClosureVal) -> Called {
    match cv.target {
        ClosureTarget::Scope(at) => Called::Scope(at, cv),
        ClosureTarget::Named(name) => Called::Function { name, proven: true },
        ClosureTarget::Method(callee) => {
            Called::Member(Member {
                callee: *callee,
                by_class: false,
                judged: false,
                form: StaticForm::Written,
            })
        }
    }
}

/// The callable a string or an array of two strings names.
fn by_name(value: &ArgValue, at: u32, judged: bool) -> Option<Called> {
    let (class, method) = match value {
        ArgValue::Str(s) => {
            // A name lane: a byte string names no PHP function, so it resolves to nothing
            // rather than to a lossy spelling (ADR-0080 §2.5).
            let s = s.as_str()?;
            let Some(pair) = s.split_once("::") else {
                return Some(Called::Function { name: string_callee_ref(s, at), proven: judged });
            };
            pair
        }
        ArgValue::Array(items) => {
            let (ArgValue::Str(class), method) = pair(items)? else { return None };
            (class.as_str()?, method)
        }
        _ => return None,
    };
    let keyword = ["self", "parent", "static"].iter().any(|k| class.eq_ignore_ascii_case(k));
    if keyword || class.is_empty() || method.contains("::") {
        return None;
    }
    let class = StaticClass::Named(string_callee_ref(class, at));
    let callee = Callee::Static { class, method: method.to_owned() };
    Some(Called::Member(Member { callee, by_class: true, judged, form: StaticForm::ByValue }))
}

/// The two elements of an array callable, by the keys `0` and `1`.
fn pair(items: &[(steins_syntax::ArrayKey, ArgValue)]) -> Option<(&ArgValue, &str)> {
    let items = normalize_array_refs(items)?;
    let [a, b] = items.as_slice() else { return None };
    let at = |k: i64| [a, b].into_iter().find(|(key, _)| *key == NormKey::Int(k)).map(|(_, v)| *v);
    let ArgValue::Str(method) = at(1)? else { return None };
    let method = method.as_str().filter(|m| !m.is_empty() && !m.contains("::"))?;
    Some((at(0)?, method))
}

/// The callee of `[$o, 'm']` or `[C::class, 'm']`, `$o` and `C` read as the source spells them.
fn array_callee(value: &ArgValue) -> Option<Callee> {
    let ArgValue::Array(items) = value else { return None };
    let (on, method) = pair(items)?;
    let method = method.to_owned();
    match on {
        ArgValue::Var(var) => {
            let receiver = if var == "this" { Receiver::This } else { Receiver::Var(var.clone()) };
            Some(Callee::Method { receiver, method, nullsafe: false })
        }
        ArgValue::ClassConst(class, name)
            if name.eq_ignore_ascii_case("class") && *class != StaticClass::Static =>
        {
            Some(Callee::Static { class: class.clone(), method })
        }
        _ => None,
    }
}

/// The callable `value` is, written where a call at `at` calls it.
fn in_place(
    cx: &Cx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    at: u32,
    env: &HashMap<String, Known>,
) -> Option<Called> {
    if let ArgValue::Closure(cref) = value {
        let line = cx.tree().position(at).line;
        return build_closure_val(cx, cref, line, env).map(of_closure);
    }
    if let Some(callee) = array_callee(value) {
        return Some(of_array(callee, true));
    }
    // PHP compiles a literal `'C::m'()`, or one a constant expression folds to, as `C::m()`:
    // `$this` is forwarded and a `__call` found.
    let literal = matches!(value, ArgValue::Str(_));
    let string = !matches!(value, ArgValue::Array(_));
    let (value, stratum) = cx.resolve_literal_strat_ex(value, env, false, folder, None, None)?;
    let called = by_name(&value, at, stratum == Stratum::Verified)?;
    Some(match called {
        Called::Member(m) if string => Called::Member(Member {
            by_class: !literal,
            form: StaticForm::Written,
            ..m
        }),
        called => called,
    })
}

/// The callable the statement's own `call` calls: `$f()`, or one written in place.
pub(crate) fn called_by(
    cx: &Cx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    env: &HashMap<String, Known>,
) -> Option<Called> {
    match (&call.receiver, &call.dynamic_callee) {
        (Callee::DynamicVar(name), _) => held(env.get(name)?, call.span.start),
        (Callee::Dynamic, Some(value)) => in_place(cx, folder, value, call.span.start, env),
        _ => None,
    }
}

/// Bind the receiver of `callee` to the slot of the place `at`, and answer the callee on the
/// slot. `None` where the walk holds no object under the name.
fn capture(
    w: &WalkCx,
    folder: &mut dyn Folder,
    callee: &Callee,
    at: u32,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Option<Callee> {
    if w.scope.poisoned {
        return None;
    }
    let Callee::Method { receiver: Receiver::Var(var), method, nullsafe } = callee else {
        return Some(callee.clone());
    };
    let held = store.is_object(var) || store.cases.contains_key(var);
    if !held && store.contract_arms(var).is_none() {
        return None;
    }
    let slot = format!("{SLOT}{at}:{var}");
    let value = ArgValue::Var(var.clone());
    apply_assign(
        w, folder, &slot, &value, None, at, env, store, &mut None, None, None, None,
        &mut Vec::new(),
    );
    // What a guard vouched of `$o->m()` it vouched of the object.
    let vouched: Vec<Vouch> = store.vouched.iter().filter_map(|v| match v {
        Vouch::VarMethod { var: of, method } if of == var => {
            Some(Vouch::VarMethod { var: slot.clone(), method: method.clone() })
        }
        _ => None,
    })
    .collect();
    store.vouched.extend(vouched);
    store.mark_escaped(&slot);
    let (method, nullsafe) = (method.clone(), *nullsafe);
    Some(Callee::Method { receiver: Receiver::Var(slot), method, nullsafe })
}

/// The closure `$o->m(...)` or `C::m(...)` makes at `at`.
pub(crate) fn method_closure(
    w: &WalkCx,
    folder: &mut dyn Folder,
    callee: &Callee,
    line: u32,
    at: u32,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Option<ClosureVal> {
    let callee = capture(w, folder, callee, at, env, store)?;
    let target = ClosureTarget::Method(Box::new(callee));
    Some(ClosureVal { target, captures: Vec::new(), def_line: line })
}

/// The [`Known::member`] of the array callable made at `at`; `None` for any other
/// value.
pub(crate) fn array_member(
    w: &WalkCx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    at: u32,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Option<Box<Callee>> {
    capture(w, folder, &array_callee(value)?, at, env, store).map(Box::new)
}

impl Member {
    /// Whether the call throws because the class is named by a value and the method is an
    /// instance one.
    fn throws(&self, cx: &Cx, store: &Store, this: Option<&str>, class: Option<&str>) -> bool {
        self.by_class
            && resolve_call_target(cx, &self.callee, store, this, class, false)
                .is_some_and(|t| !t.method.is_static)
    }

    /// Judge `call`, which runs this method, and walk the body, as for the call written on the
    /// method.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call(
        &self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        call: &CallExpr,
        env: &HashMap<String, Known>,
        store: &Store,
        descent: Option<&mut Descent<'_>>,
        out: &mut Vec<Diagnostic>,
    ) -> VarCallOutcome {
        let cx = w.cx;
        if self.throws(cx, store, w.this_exact, w.enclosing_class) {
            return VarCallOutcome { summary: None, return_arms: None };
        }
        let call = CallExpr {
            callee: None,
            callee_ref: None,
            receiver: self.callee.clone(),
            dynamic_callee: None,
            receiver_call: None,
            ..call.clone()
        };
        let before = out.len();
        if descent.is_none() {
            if self.judged {
                check_inaccessible_method(w, &call, store, self.form, out);
                check_undefined_method(w, folder, &call, store, self.form, out);
                check_phpdoc_undefined_method(cx, folder, &call, store, false, out);
            }
            check_arity(cx, folder, &call, store, false, out);
        }
        let outcome = handle_method_call(w, folder, &call, env, store, descent, out);
        out[before..].iter_mut().for_each(|d| spell(&mut d.message));
        VarCallOutcome { summary: outcome.summary, return_arms: outcome.return_arms }
    }
}

/// Put the variable the source names where a message names a slot of it.
fn spell(message: &mut String) {
    while let Some(start) = message.find(SLOT)
        && let Some(len) = message[start..].find(':')
    {
        message.replace_range(start..=start + len, "");
    }
}

/// The callable a value-position call calls ([`ArgValue::MethodCall`]), and the call as the
/// function lanes read one. `None` for a call written on a function or a method.
fn called_in_value(
    cx: &Cx,
    folder: &mut dyn Folder,
    callee: &Callee,
    args: &[ArgValue],
    named: &[NamedArg],
    env: &HashMap<String, Known>,
    at: u32,
) -> Option<(Called, CallExpr)> {
    let (receiver, dynamic_callee) = match callee {
        Callee::DynamicVar(_) => (callee.clone(), None),
        Callee::InPlace(value) => (Callee::Dynamic, Some(ArgValue::clone(value))),
        _ => return None,
    };
    let span = Span { start: at, end: at };
    let call = CallExpr {
        callee: None,
        callee_ref: None,
        receiver,
        args: args.iter().map(|value| Arg { value: value.clone(), span }).collect(),
        named_args: named.to_vec(),
        has_spread: false,
        positional_only: named.is_empty(),
        span,
        arg_conds: Vec::new(),
        dynamic_callee,
        receiver_call: None,
    };
    Some((called_by(cx, folder, &call, env)?, call))
}

/// The summary of a call of a callable value in value position: what [`project_method_summary`]
/// answers for one written on a method.
#[allow(clippy::too_many_arguments)]
pub(crate) fn callable_summary(
    cx: &Cx,
    folder: &mut dyn Folder,
    callee: &Callee,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: &Store,
    this_exact: Option<&str>,
    enclosing_class: Option<&str>,
    at: u32,
    descent: Option<&mut Descent<'_>>,
    out: &mut Vec<Diagnostic>,
) -> Option<ReturnSummary> {
    let (called, call) = called_in_value(cx, folder, callee, args, &[], env, at)?;
    match called {
        Called::Scope(_, cv) => {
            let args: Vec<&ArgValue> = args.iter().collect();
            descend_closure(cx, folder, &cv, &args, at, env, store, descent, out)
        }
        Called::Function { name, .. } => {
            let call = synth_function_call(&call, &name);
            try_descend_function(cx, folder, &call, env, store, false, descent, out)
        }
        Called::Member(m) if m.throws(cx, store, this_exact, enclosing_class) => None,
        Called::Member(m) => project_method_summary(
            cx, folder, &m.callee, args, &[], env, store, this_exact, enclosing_class, false, at,
            descent, out,
        ),
    }
}

/// The declared return arms of the same call: what [`method_return_arms_by_callee`] answers
/// for one written on a method.
#[allow(clippy::too_many_arguments)]
pub(crate) fn callable_arms(
    cx: &Cx,
    folder: &mut dyn Folder,
    callee: &Callee,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: &Store,
    this_exact: Option<&str>,
    enclosing_class: Option<&str>,
) -> Option<Vec<ContractArm>> {
    let (called, call) = called_in_value(cx, folder, callee, args, &[], env, 0)?;
    match called {
        Called::Scope(at, _) => closure_return_arms(cx, cx.closure_scope(at)?),
        Called::Function { name, .. } => {
            fn_return_arms(cx, cx.resolve_user_fn_any(&synth_function_call(&call, &name))?)
        }
        Called::Member(m) if m.throws(cx, store, this_exact, enclosing_class) => None,
        Called::Member(m) => method_return_arms_by_callee(
            cx, folder, &m.callee, args, env, store, this_exact, enclosing_class, false,
        ),
    }
}

/// Walk the scope of the closure `cv` for a call at `at` ([`descend`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn descend_closure(
    cx: &Cx,
    folder: &mut dyn Folder,
    cv: &ClosureVal,
    args: &[&ArgValue],
    at: u32,
    env: &HashMap<String, Known>,
    store: &Store,
    descent: Option<&mut Descent<'_>>,
    out: &mut Vec<Diagnostic>,
) -> Option<ReturnSummary> {
    let ClosureTarget::Scope(def_offset) = cv.target else { return None };
    let scope = cx.closure_scope(def_offset)?;
    descend(
        cx,
        folder,
        &scope.params,
        cx.cur,
        scope,
        // Two files may hold a closure at one offset, and one tree of calls may run both.
        &format!("closure@{}:{def_offset}", cx.cur),
        &format!("closure (defined on line {})", cv.def_line),
        None,
        None,
        args,
        at,
        &cv.captures,
        env,
        store,
        false,
        descent,
        out,
    )
}
