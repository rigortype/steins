//! Arity of a partial application at its creation (PHP 8.6, issue #1154 A1).
//!
//! `f(1, ?)`, `f(n: ?, ...)` builds a `Closure` and runs nothing, yet PHP binds the written
//! arguments to `f`'s parameters right there, so the call's own arity errors are thrown at the
//! creation site, and one more that a call does not have. Every row was run on PHP 8.6.0:
//!
//! ```text
//! creation                      throws                                           id
//! nope(1, ?)                    Error: Call to undefined function nope()         call.undefined-function
//! f(x: ?)   f(?, x: 1)          Error: Unknown named parameter $x                call.unknown-named-argument
//! v(?, x: ?)  (a variadic v)    Error: Cannot use named placeholder for ...      call.unknown-named-argument
//! v(?, x: 1)  (a variadic v)    nothing: the variadic collects it
//! f(?, ?, ?, ?)  (3 params)     ArgumentCountError: ... expects at most 3 ...    call.too-many-arguments
//! v(?, ?, ?, ?)  (a variadic v) nothing: the variadic takes the rest
//! f(?)  f(b: ?)  (no `...`)     ArgumentCountError: ... at least / not passed    call.too-few-arguments
//! f(1, ...)  f(b: ?, ...)       nothing: the `...` leaves the rest to the closure
//! ```
//!
//! The precedence is existence, then the named arguments in written order (an overwrite or an
//! unknown name, whichever is written first), at most, at least, and the type of a bound
//! argument (the last is the caller's, and only when everything before it holds:
//! [`crate::stmt_calls`]'s `judge_partial`). Too many is
//! an error here and never at a call, where extra arguments to a user function are ignored,
//! so the id is the one the internal-target arm emits, with the wording of its own rule.
//!
//! Declined, as the rows `p16`, `p40` and `p81` of the witness table pin: a named argument
//! that overwrites a positional one or an earlier name (a deferred id for calls too), a
//! named hole on the variadic parameter itself, a value that cannot be passed by reference
//! (`br(1, ?, "s")`: PHP throws when it sends the argument, before the count and the types;
//! only a plain variable counts as writable, see [`is_writable`]),
//! and a callee that is not a project function (a builtin is the internal slice's, and
//! `strlen(1, ?)` is not judged).

use std::collections::HashSet;

use steins_syntax::{ArgValue, CallExpr, Callee, ClosureRef, Param, PartialSlot, Span};

use super::{ArityTarget, required_param_count, resolve_arity_function};
use crate::cx::Cx;
use crate::fold::Folder;
use crate::project::Diagnostic;
use crate::{
    CALL_TOO_FEW_ARGUMENTS_ID, CALL_TOO_MANY_ARGUMENTS_ID, CALL_UNKNOWN_NAMED_ARGUMENT_ID,
};

/// The call-shaped reference a partial application's creation site is judged as: the callee and
/// the site, no arguments. `None` for any other [`ClosureRef`].
pub(crate) fn creation_call(cref: &ClosureRef, span: Span) -> Option<CallExpr> {
    let ClosureRef::Partial { callee, .. } = cref else { return None };
    let simple = callee.raw.rsplit('\\').next().unwrap_or(&callee.raw).to_owned();
    Some(CallExpr {
        callee: Some(simple.clone()),
        callee_ref: Some(callee.clone()),
        receiver: Callee::Function(simple),
        args: Vec::new(),
        named_args: Vec::new(),
        has_spread: false,
        positional_only: true,
        span,
        arg_conds: Vec::new(),
        dynamic_callee: None,
        receiver_call: None,
    })
}

/// What the creation of a partial application throws before any argument is typed.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Unknown { name: String },
    TooMany { given: usize, accepted: usize },
    TooFew { given: usize, required: usize, exact: bool, missing: Option<(usize, String)> },
}

/// What the arity half of a creation proves about it.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Every argument binds: PHP goes on to type the bound arguments.
    Holds,
    /// PHP throws an `Error` this slice names no id for (an overwrite, a `?` on a variadic):
    /// it precedes whatever is written after it, so nothing past it is proven.
    Skipped,
    /// PHP throws what [`Verdict`] says, before it types any argument.
    Throws(Verdict),
}

/// What [`check_partial_arity`] concluded, for the type check that follows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Creation {
    /// Every argument binds, so a bound argument of the wrong type is the next throw.
    Holds,
    /// The creation throws, or is not proven to bind, before any argument is typed: type
    /// nothing.
    Unproven,
}

/// Judge the arity of the creation of `cref` (`call` is its [`creation_call`]), pushing the
/// finding it proves. A creation that does not provably bind throws or is not proven to
/// bind, and PHP types no bound argument then, so the caller types them only on
/// [`Creation::Holds`].
pub(crate) fn check_partial_arity(
    cx: &Cx,
    folder: &mut dyn Folder,
    cref: &ClosureRef,
    call: &CallExpr,
    out: &mut Vec<Diagnostic>,
) -> Creation {
    let ClosureRef::Partial { slots, named, rest, .. } = cref else {
        return Creation::Unproven;
    };
    let Some(site) = cx.resolve_user_fn_any(call) else { return Creation::Unproven };
    let params = &cx.fn_decl(site).params;
    let verdict = match partial_outcome(params, slots, named, *rest) {
        Outcome::Holds => return Creation::Holds,
        Outcome::Skipped => return Creation::Unproven,
        Outcome::Throws(verdict) => verdict,
    };
    // The callee's identity is a separate proof (the sidecar legs, early binding): without
    // it the creation still throws something, and only the id is withheld.
    let Some(target) = resolve_arity_function(cx, folder, call) else {
        return Creation::Unproven;
    };
    let (id, message) = describe(&target, &verdict);
    let at = cx.tree().position(call.span.start);
    out.push(Diagnostic {
        id,
        facet: None,
        fix: None,
        path: cx.path().to_owned(),
        line: at.line,
        column: at.column,
        message: format!("{message}{}", target.suffix),
    });
    Creation::Unproven
}

/// The creation's outcome against `params`. PHP binds the named arguments in written order
/// and raises the first `Error` it meets (an overwrite, an unknown name), then checks the
/// count (at most, then at least), and only then types the bound arguments.
fn partial_outcome(
    params: &[Param],
    slots: &[PartialSlot],
    named: &[(String, PartialSlot)],
    rest: bool,
) -> Outcome {
    let positional = slots.len();
    let variadic = params.iter().any(|p| p.variadic);
    // A bound argument is sent to its parameter as it is bound, in written order, and a
    // value that cannot be written to (a literal, a constant, `new`, arithmetic) raises an
    // `Error` at a by-reference parameter, a by-reference variadic included.
    let sent_by_ref = |param: Option<&Param>, slot: &PartialSlot| match (param, slot) {
        (Some(p), PartialSlot::Bound(arg)) => p.by_ref && !is_writable(&arg.value),
        _ => false,
    };
    for (i, slot) in slots.iter().enumerate() {
        let param = params.get(i).or_else(|| params.last().filter(|p| p.variadic));
        if sent_by_ref(param, slot) {
            return Outcome::Skipped;
        }
    }
    let variadic_param = params.iter().find(|p| p.variadic);
    let mut seen = HashSet::new();
    // On a variadic callee a `?` on an unknown or variadic name is raised once every named
    // argument is bound, so a later overwrite is thrown first; the first one written wins.
    let mut deferred: Option<Outcome> = None;
    for (name, slot) in named {
        let hole = matches!(slot, PartialSlot::Hole);
        // A name twice, or one a positional argument already filled (a bound argument or a
        // placeholder), is the overwrite `Error`: a deferred id.
        if !seen.insert(name.as_str()) {
            return Outcome::Skipped;
        }
        let found = params.iter().position(|p| p.name == *name);
        match found {
            // A hole on the variadic parameter is a distinct `Error`; a bound argument of
            // that name is collected like any other.
            Some(i) if params[i].variadic => {
                if hole {
                    deferred.get_or_insert(Outcome::Skipped);
                }
            }
            Some(i) if i < positional => return Outcome::Skipped,
            Some(_) => {}
            None if !variadic => {
                return Outcome::Throws(Verdict::Unknown { name: name.clone() });
            }
            None if hole => {
                let unknown = Outcome::Throws(Verdict::Unknown { name: name.clone() });
                deferred.get_or_insert(unknown);
            }
            // A bound name no parameter has is collected by a variadic.
            None => {}
        }
        if sent_by_ref(found.map(|i| &params[i]).or(variadic_param), slot) {
            return Outcome::Skipped;
        }
    }
    if let Some(outcome) = deferred {
        return outcome;
    }
    if !variadic && positional > params.len() {
        return Outcome::Throws(Verdict::TooMany { given: positional, accepted: params.len() });
    }
    if rest {
        return Outcome::Holds;
    }
    let required = required_param_count(params);
    let covered = |i: usize| named.iter().any(|(n, _)| *n == params[i].name);
    let Some(missing) = (positional..required).find(|&i| !covered(i)) else {
        return Outcome::Holds;
    };
    let fixed = params.iter().filter(|p| !p.variadic).count();
    let by_name = (!named.is_empty()).then(|| (missing + 1, params[missing].name.clone()));
    Outcome::Throws(Verdict::TooFew {
        given: positional + named.len(),
        required,
        exact: required == fixed,
        missing: by_name,
    })
}

/// Whether `value` is certain to be accepted by a by-reference parameter: a plain variable,
/// and only that (`$GLOBALS` is not one, and neither is a bare `$this`). Everything else
/// counts as not writable and the creation declines at it: a call result (a builtin PHP
/// compiles to an opcode gives a temporary, a user function only a notice, and the two are not
/// told apart here), an element access (`$v[0]` on a string cannot be referenced, nor can an
/// offset of a nullsafe call), a property fetch (a readonly, hooked or abstract-hooked
/// property, and a property of a string or `null`, throw "Cannot indirectly modify" first; a
/// plain one would be fine, but they are not told apart), a static property (the lowering has
/// no value for one), a temporary and any shape the lowering does not name. A false negative:
/// `br($o->p, ?, "s")` and `br(g(), ?, "s")` go unjudged.
///
/// Known gap, shared with the call path: `$this->p` outside an object context throws "Using
/// $this when not in object context" before anything is bound, by-reference parameter or not,
/// and so does any other argument that throws when evaluated; none of them is modelled.
fn is_writable(value: &ArgValue) -> bool {
    matches!(value, ArgValue::Var(name) if name != "GLOBALS" && name != "this")
}

fn describe(target: &ArityTarget, verdict: &Verdict) -> (&'static str, String) {
    let display = &target.display;
    match verdict {
        Verdict::Unknown { name } => (
            CALL_UNKNOWN_NAMED_ARGUMENT_ID,
            format!(
                "unknown named argument ${name} in the partial application of {display}() — no parameter ${name}, provable Error",
            ),
        ),
        Verdict::TooMany { given, accepted } => (
            CALL_TOO_MANY_ARGUMENTS_ID,
            format!(
                "partial application of {display}() takes at most {accepted} arguments, {given} given — provable ArgumentCountError",
            ),
        ),
        // With a named argument PHP names the parameter and no count.
        Verdict::TooFew { missing: Some((n, name)), .. } => (
            CALL_TOO_FEW_ARGUMENTS_ID,
            format!(
                "partial application of {display}(): argument #{n} (${name}) not passed — provable ArgumentCountError",
            ),
        ),
        Verdict::TooFew { given, required, exact, missing: None } => {
            let bound = if *exact { "exactly" } else { "at least" };
            (
                CALL_TOO_FEW_ARGUMENTS_ID,
                format!(
                    "partial application of {display}() takes {bound} {required} arguments, {given} given — provable ArgumentCountError",
                ),
            )
        }
    }
}
