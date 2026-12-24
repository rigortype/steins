//! The verdict on a **finite** fact with more than one member (`Fact::OneOf`), at an
//! argument and at a return (ADR-0043's 2026-10-11 amendment on #950).
//!
//! Before it, such a fact fell between the rungs: the exact rung
//! ([`is_type_error`]) judges one literal, and the abstract rungs
//! (`maybe_arg_premise`, `return_premise`) declined every finite fact "because the
//! exact rung judged it". `$b = $r ? null : 1; ti($b)` therefore went unreported
//! while the same call with a `?int` parameter reported, though PHP raises a
//! `TypeError` on the `null` path of both.
//!
//! # The rule table
//!
//! A member is **rejected** when [`is_type_error`] says so for that literal in the
//! file's own mode (strict or coercive), so the per-member judgment is the exact
//! rung's, never a second table. `null` is not rejected where the position admits it
//! on its own: an implicit-nullable default, or the internal-null coercive carve-out.
//!
//! ```text
//! fact                       members rejected   stratum        verdict
//! -------------------------- ------------------ -------------- -------------------------------
//! Singleton                  1 of 1             Verified       type.argument-mismatch /
//!                                                              type.return-mismatch (the exact
//!                                                              rung, unchanged)
//! OneOf                      all                Verified       the same definite id: every path
//!                                                              throws (decision D6)
//! OneOf                      all                Asserted       phpdoc.maybe-argument-mismatch /
//!                                                              phpdoc.maybe-return-mismatch,
//!                                                              naming every member (issue #1099:
//!                                                              the proof layer needs a Verified
//!                                                              premise, so the claim is the
//!                                                              possibly grade, not a definite No)
//! OneOf                      some               Verified       type.maybe-argument-mismatch /
//!                                                              type.maybe-return-mismatch
//!                                                              (Floor::Strict)
//! OneOf                      some               Asserted       phpdoc.maybe-argument-mismatch /
//!                                                              phpdoc.maybe-return-mismatch
//! OneOf                      none               any            silent
//! Union / Refined / General  all                Verified       the same definite id: every value
//!                                                              of the type throws (ADR-0109,
//!                                                              which supersedes issue #291's
//!                                                              silence). A `float` arm declines;
//!                                                              behind a condition point it is
//!                                                              the possibly grade
//! Union / Refined / General  all                Asserted       phpdoc.maybe-argument-mismatch /
//!                                                              phpdoc.maybe-return-mismatch
//!                                                              (issue #1099)
//! Union / Refined / General  some               any            the possibly grade, unchanged
//! ```
//!
//! **The path rule (the #1071 re-review).** "Every member refused" is a proof only when
//! every member reaches the site. A `OneOf` the walk has passed an undecided branch with
//! an exit since it was bound is *thinned* (`Known::thinned`, set at the join by
//! `oneof_guard::mark_thinned`): a guard on a copy (`$y = $x; if (ctype_alpha($y))
//! return 1;`), on a derived boolean or on an array holding it can end the paths of
//! some members without the walk seeing which. A thinned set demotes the every-refused
//! row to the possibly grade; the some-refused row is unchanged, and a narrowing the
//! walk decided (`oneof_guard`) keeps the flag it had. An abstract fact is demoted by its own
//! flag, `Known::guarded` (`condition_point`), and this judgment reads `thinned` alone.
//!
//! Which carriers reach this judgment: a variable whose value lane holds the
//! `OneOf`, and a call whose proven return summary is one (an argument `g($x)`, or
//! a returned `f($x)` through the same virtual binding `$v = f($x); return $v;`
//! takes). A `OneOf` read from a declared arm list, a builtin's return envelope or
//! an array shape stays declined: those lanes are `Asserted` declarations rather
//! than proven values, and they have their own tables. (Issue #1099 opens one row of that
//! table: a **declared literal list** (`@param 'a'|'b'`) whose every member is rejected
//! reaches the `OneOf all Asserted` row above, and nothing else about it changes.)
//!
//! [`is_type_error`]: crate::arg_check::is_type_error

use steins_domain::{Base, Val};
use steins_syntax::{ArgValue, NativeType, Param};

use crate::arg_check::{AbstractArm, implicit_null_accepted, is_type_error};
use crate::cx::Cx;
use crate::env::{ContractArm, Stratum, arg_of_val, render_val};
use crate::guard_scan;
use crate::project::Diagnostic;
use crate::{
    PHPDOC_MAYBE_ARGUMENT_MISMATCH_ID, PHPDOC_MAYBE_RETURN_MISMATCH_ID, RETURN_ID,
    TYPE_MAYBE_ARGUMENT_MISMATCH_ID, TYPE_MAYBE_RETURN_MISMATCH_ID,
};

/// What a native type says about the members of a `OneOf`.
pub(crate) enum FiniteVerdict {
    /// No member is rejected.
    Nothing,
    /// Some members are rejected, some accepted: the rejected ones, rendered.
    Some(Vec<String>),
    /// Every member is rejected.
    Every,
}

/// Judge each member of a `OneOf` by the exact rung, in the file's mode.
/// `null_ok` is the position's own reason to admit a `null` the type does not spell.
pub(crate) fn finite_verdict(
    cx: &Cx,
    ty: &NativeType,
    members: &[Val],
    null_ok: bool,
    thinned: bool,
) -> FiniteVerdict {
    let rejected: Vec<String> = members
        .iter()
        .filter(|m| {
            let arg = arg_of_val(m);
            is_type_error(cx, ty, &arg) && !(null_ok && matches!(arg, ArgValue::Null))
        })
        .map(render_val)
        .collect();
    if rejected.is_empty() {
        FiniteVerdict::Nothing
    } else if rejected.len() == members.len() {
        // Every member is refused, but a thinned set may not be reached by all of them
        // (the path rule): the claim drops to "a path may throw".
        if thinned { FiniteVerdict::Some(rejected) } else { FiniteVerdict::Every }
    } else {
        FiniteVerdict::Some(rejected)
    }
}

/// What an abstract fact whose **every** arm is rejected reports (ADR-0109 §2).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EveryGrade {
    /// Every value that can reach the site raises a `TypeError`: the seam's definite id.
    Definite,
    /// The site is behind a condition point: the possibly grade, naming every arm.
    Guarded,
    /// An `Asserted` premise is a claim: the possibly grade's `phpdoc.*` twin (#1099).
    Asserted,
}

/// Grade an abstract every-arm rejection by its premise, or `None` where it declines.
///
/// A `Verified` fact holds every value that reaches the point it was minted at, so a
/// rejection of each is a `TypeError` wherever the site is reached whenever that point is.
/// `guarded` says it may not be ([`crate::condition_point`]): the claim is then the possibly
/// grade. Two premises support neither. A `float` arm does not denote what PHP's `float`
/// does, since the value domain's admits integers. And `arms` whose record keeps a type off
/// the lane on a docblock's word (`ContractArm::has_record`) are not every value there is.
pub(crate) fn every_grade(
    stratum: Stratum,
    arms: &[ContractArm],
    rejected: &[AbstractArm],
    guarded: bool,
) -> Option<EveryGrade> {
    if stratum == Stratum::Asserted {
        return Some(EveryGrade::Asserted);
    }
    if rejected.iter().any(|arm| arm.0 == Base::Float) || arms.iter().any(ContractArm::has_record)
    {
        return None;
    }
    Some(if guarded { EveryGrade::Guarded } else { EveryGrade::Definite })
}

/// The definite tail for a type: there is no folded value to name, so the message names
/// the type every value of which is refused.
pub(crate) fn every_value_clause(cx: &Cx, subject: &str) -> String {
    format!("every value of {subject} raises a TypeError ({} mode)", mode_of(cx))
}

/// The members, spelled the way the message names the subject.
fn subject_of(members: &[Val]) -> String {
    if let [only] = members {
        return render_val(only);
    }
    let named: Vec<String> = members.iter().map(render_val).collect();
    format!("one of {}", named.join(", "))
}

/// "its a arm raises" / "its a, b and c arms raise" — the clause that names the rejected
/// arms.
pub(crate) fn arms_clause(rejected: &[String]) -> String {
    match rejected {
        [only] => format!("its {only} arm raises a TypeError"),
        [init @ .., last] => {
            format!("its {} and {last} arms raise a TypeError", init.join(", "))
        }
        [] => "its every arm raises a TypeError".to_owned(),
    }
}

fn mode_of(cx: &Cx) -> &'static str {
    if cx.strict() { "strict" } else { "coercive" }
}

/// Judge a `OneOf` argument. Returns whether the **definite** finding was emitted,
/// so the caller can keep its weaker siblings quiet about the same argument.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_oneof_argument(
    cx: &Cx,
    param: &Param,
    ty: &NativeType,
    callee: &str,
    offset: u32,
    value: &ArgValue,
    members: &[Val],
    stratum: Stratum,
    null_tolerated: bool,
    thinned: bool,
    out: &mut Vec<Diagnostic>,
) -> bool {
    let null_ok = null_tolerated || implicit_null_accepted(param, &ArgValue::Null);
    match finite_verdict(cx, ty, members, null_ok, thinned) {
        FiniteVerdict::Nothing => false,
        FiniteVerdict::Every if stratum == Stratum::Verified => {
            let provenance = subject_of(members);
            out.push(cx.diagnostic(offset, value, Some(&provenance), callee, &param.name, ty));
            true
        }
        // An Asserted fact rejected in every member (issue #1099): the premise is a
        // claim, so the verdict is the possibly grade with every member named.
        FiniteVerdict::Every => {
            if guard_scan::declines(cx, value, offset) {
                return false;
            }
            let rejected: Vec<String> = members.iter().map(render_val).collect();
            push_maybe_argument(
                cx, param, ty, callee, offset, value, members, &rejected, stratum, out,
            );
            false
        }
        FiniteVerdict::Some(rejected) => {
            push_maybe_argument(
                cx, param, ty, callee, offset, value, members, &rejected, stratum, out,
            );
            false
        }
    }
}

/// Push the possibly-grade argument finding for a finite fact, its id routed by the
/// premise's stratum (ADR-0052 §5).
#[allow(clippy::too_many_arguments)]
fn push_maybe_argument(
    cx: &Cx,
    param: &Param,
    ty: &NativeType,
    callee: &str,
    offset: u32,
    value: &ArgValue,
    members: &[Val],
    rejected: &[String],
    stratum: Stratum,
    out: &mut Vec<Diagnostic>,
) {
    let id = if stratum == Stratum::Verified {
        TYPE_MAYBE_ARGUMENT_MISMATCH_ID
    } else {
        PHPDOC_MAYBE_ARGUMENT_MISMATCH_ID
    };
    let subject_name = value.render();
    let pos = cx.tree().position(offset);
    out.push(Diagnostic {
        id,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "argument {subject_name} to {callee}() may not become {} ${} — {subject_name} is {}, and {} ({} mode)",
            ty.render(),
            param.name,
            subject_of(members),
            arms_clause(rejected),
            mode_of(cx),
        ),
        facet: None,
        fix: None,
    });
}

/// Judge a `OneOf` return. `shown` is the returned expression as written (`$b`, or
/// `f(1)` for a call judged through its virtual binding). Returns whether the
/// **definite** finding was emitted, as [`check_oneof_argument`] does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_oneof_return(
    cx: &Cx,
    ret: &NativeType,
    display: &str,
    shown: &ArgValue,
    members: &[Val],
    stratum: Stratum,
    thinned: bool,
    in_exiting_try: bool,
    span_start: u32,
    out: &mut Vec<Diagnostic>,
) -> bool {
    let verdict = match finite_verdict(cx, ret, members, false, thinned) {
        // An Asserted fact rejected in every member is the possibly grade with every
        // member named (issue #1099), as at an argument; it declines in a `try` whose
        // `finally` can exit (that exit replaces the value) and after a guard the
        // syntactic rule of `guard_scan` reads.
        FiniteVerdict::Every if stratum != Stratum::Verified => {
            if in_exiting_try || guard_scan::declines(cx, shown, span_start) {
                return false;
            }
            FiniteVerdict::Some(members.iter().map(render_val).collect())
        }
        v => v,
    };
    let definite = matches!(verdict, FiniteVerdict::Every);
    let (id, message) = match verdict {
        FiniteVerdict::Nothing => return false,
        FiniteVerdict::Every => (
            RETURN_ID,
            format!(
                "return {} cannot become {} (return type of {display}()) — proven TypeError on every path: {} ({} mode)",
                shown.render(),
                ret.render(),
                subject_of(members),
                mode_of(cx),
            ),
        ),
        FiniteVerdict::Some(rejected) => {
            let id = if stratum == Stratum::Verified {
                TYPE_MAYBE_RETURN_MISMATCH_ID
            } else {
                PHPDOC_MAYBE_RETURN_MISMATCH_ID
            };
            let name = shown.render();
            (
                id,
                format!(
                    "return value {name} may not become {} (return type of {display}()) — {name} is {}, and {} ({} mode)",
                    ret.render(),
                    subject_of(members),
                    arms_clause(&rejected),
                    mode_of(cx),
                ),
            )
        }
    };
    let pos = cx.tree().position(span_start);
    out.push(Diagnostic {
        id,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message,
        facet: None,
        fix: None,
    });
    definite
}
