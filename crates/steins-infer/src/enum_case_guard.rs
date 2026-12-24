//! What a condition says about a variable holding a proven enum case (issue #631).
//!
//! An enum case is a proven value, so a test of the variable is either decided here,
//! which prunes the side PHP never enters, or one the walk does not model, which
//! forgets the case in that test's sides (ADR-0043's rule for a proven value behind an
//! undecided test). No test is allowed to do neither.
//!
//! ```text
//! test of $s, which holds Status::Active                        verdict
//! ------------------------------------------------------------- -------------------------
//! ===, !==, ==, != against a case written by name, or against   decided: same case or not
//! another variable holding a case (either side)
//! === / !== against a literal; == / != against null or a bool   decided: no case is one
//! $s as a condition, !$s, empty($s), isset($s)                  decided: a case is truthy
//! $s instanceof C                                               decided by the is-a oracle
//! is_object, is_string and the other scalar/array/null ones     decided: a case is an object
//! $s->value / $s->name against a literal                        decided (the property
//!                                                               comparison of `cond`)
//! a `match`/`switch` over $s with case or null labels           decided per arm
//! anything else that reads $s: any other call taking it (with   unmodelled: forgotten in
//! is_callable and is_iterable), a constant alias, ordering,     both sides, unless the
//! `xor`, `$s->value !== X`                                      verdict is decided anyway
//! ```
//!
//! An `assert` that leaves a test undecided forgets the case for what follows, and a
//! forgotten case comes back after an `if` whose every side falls through, as a
//! tested scalar does (`branch::unmodelled_tests`).

use std::collections::HashMap;

use steins_domain::Certainty;
use steins_syntax::{ArgValue, CmpOp, CondExpr, CondOperand, MatchArmT};

use crate::branch::{forget_in_branch, unmodelled_tests};
use crate::cond::eval_cond;
use crate::contract::IsA;
use crate::env::{CaseProps, Known, Store};
use crate::fold::Folder;
use crate::oneof_guard::collect_reads;
use crate::predicates::{TypePred, type_predicate};
use crate::walk::WalkCx;

/// The verdict of an atom that tests a variable holding a case, where the case
/// decides it.
pub(crate) fn case_verdict(w: &WalkCx, cond: &CondExpr, store: &Store) -> Option<Certainty> {
    let held = |op: &CondOperand| match op {
        CondOperand::Var(v) => store.cases.get(v),
        _ => None,
    };
    match cond {
        CondExpr::Cmp { op, lhs, rhs } => {
            let (case, other) = match (held(lhs), held(rhs)) {
                (Some(case), _) => (case, rhs),
                (None, Some(case)) => (case, lhs),
                (None, None) => return None,
            };
            compare(w, *op, case, other, store)
        }
        CondExpr::Truthy(op) => held(op).map(|_| Certainty::Yes),
        CondExpr::IssetVar { var } => store.cases.get(var).map(|_| Certainty::Yes),
        CondExpr::Instanceof { operand, class_ref } => {
            let case = held(operand)?;
            if ["self", "static", "parent"].iter().any(|k| class_ref.raw.eq_ignore_ascii_case(k)) {
                return None;
            }
            match w.cx.is_a(&case.enum_fqn, &w.cx.class_fqn(class_ref)) {
                IsA::Yes => Some(Certainty::Yes),
                IsA::No => Some(Certainty::No),
                IsA::Unknown => None,
            }
        }
        CondExpr::Call { call, .. } => {
            let [arg] = call.args.as_slice() else { return None };
            let ArgValue::Var(v) = &arg.value else { return None };
            store.cases.get(v)?;
            match type_predicate(w.cx, call)? {
                TypePred::Object => Some(Certainty::Yes),
                TypePred::Str
                | TypePred::Int
                | TypePred::Float
                | TypePred::Bool
                | TypePred::Array
                | TypePred::Null
                | TypePred::Scalar
                | TypePred::Numeric
                | TypePred::Resource => Some(Certainty::No),
                // An enum may declare `__invoke`.
                TypePred::Callable | TypePred::Iterable => None,
            }
        }
        _ => None,
    }
}

/// `case <op> other`, where `other` is a value whose relation to a case is fixed.
fn compare(
    w: &WalkCx,
    op: CmpOp,
    case: &CaseProps,
    other: &CondOperand,
    store: &Store,
) -> Option<Certainty> {
    let (loose, negated) = match op {
        CmpOp::Identical => (false, false),
        CmpOp::NotIdentical => (false, true),
        CmpOp::Loose => (true, false),
        CmpOp::NotLoose => (true, true),
        _ => return None,
    };
    let equal = match other {
        // A case written by name. An alias of one (`const DEFAULT = self::Active`)
        // resolves to no case here, so the test stays unmodelled.
        CondOperand::ClassConst(sc, name) => {
            let fqn = w.cx.resolve_enum_case(sc, name, w.enclosing_class)?;
            fqn == case.enum_fqn && *name == case.case
        }
        CondOperand::Var(v) => {
            let other = store.cases.get(v)?;
            other.enum_fqn == case.enum_fqn && other.case == case.case
        }
        CondOperand::Literal(_) if !loose => false,
        CondOperand::Literal(ArgValue::Null) => false,
        CondOperand::Literal(ArgValue::Bool(b)) => *b,
        _ => return None,
    };
    Some(if equal != negated { Certainty::Yes } else { Certainty::No })
}

/// Whether an arm of a `match`/`switch` over a variable holding a case is taken, where
/// every label is decided.
pub(crate) fn case_arm_verdict(
    w: &WalkCx,
    subject: &CondOperand,
    labels: &[CondOperand],
    loose: bool,
    store: &Store,
) -> Option<Certainty> {
    let CondOperand::Var(v) = subject else { return None };
    let case = store.cases.get(v)?;
    let op = if loose { CmpOp::Loose } else { CmpOp::Identical };
    labels
        .iter()
        .try_fold(Certainty::No, |acc, l| Some(acc.or(compare(w, op, case, l, store)?)))
}

/// Forget the cases an `assert` tests in a way the walk does not decide, and every case
/// an `assert` that cannot hold reads: nothing after it runs.
pub(crate) fn forget_asserted_cases(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if store.cases.is_empty() {
        return;
    }
    let mut vars = unmodelled_tests(w, folder, cond, env, store);
    if eval_cond(w, folder, cond, env, store, w.scope.poisoned) == Certainty::No {
        collect_reads(cond, &mut vars);
    }
    vars.retain(|v| store.cases.contains_key(v));
    forget_in_branch(&vars, env, store);
}

/// The variables holding a case that a `match`/`switch` tests in a way the walk does
/// not decide: every arm forgets them.
pub(crate) fn unmodelled_match_cases(
    w: &WalkCx,
    subject: &CondOperand,
    arms: &[MatchArmT],
    loose: bool,
    store: &Store,
) -> Vec<String> {
    let mut out = Vec::new();
    if store.cases.is_empty() {
        return out;
    }
    let decided = arms.iter().all(|a| {
        case_arm_verdict(w, subject, &a.conditions, loose, store).is_some()
    });
    if decided {
        return out;
    }
    let labels = arms.iter().flat_map(|a| a.conditions.iter());
    for op in std::iter::once(subject).chain(labels) {
        match op {
            CondOperand::Var(v) | CondOperand::Offset { var: v, .. } => out.push(v.clone()),
            CondOperand::Other { reads, .. } => out.extend(reads.iter().cloned()),
            CondOperand::Literal(_) | CondOperand::Const(_) | CondOperand::ClassConst(..) => {}
        }
    }
    out.retain(|v| store.cases.contains_key(v));
    out
}
