//! Structured branching: `if` / `elseif` / `else` and `match` walks, guard-chain
//! coverage (ADR-0088), per-arm refinement and the no-match path.

use std::collections::HashMap;

use steins_contract::normalize;
use steins_domain::{Base, Certainty, Fact, Val};
use steins_phpdoc::AssertKind;
use steins_syntax::{
    ArgValue, ArmLanding, CallExpr, CmpOp, CondExpr, CondOperand, Header, MatchArmT, Span,
    Stmt,
};

use crate::fold::Folder;
use crate::annotate::LineFact;
use crate::builtin_returns::{apply_resource_effects, resource_call_effects};
use crate::asserts::{
    apply_guard_asserts, cond_branch_scoped_invalidations, cond_invalidations,
    guard_assert_kept_lanes,
};
use crate::cond::{eval_cmp, eval_cond, operand_values};
use crate::condition_point::{self, Before, SideEntry, held, narrowed};
use crate::conjunct_writes::mask_stale_conjuncts;
use crate::contract::ProjectIsa;
use crate::descent::escape_and_sweep_calls;
use crate::enum_case_guard::{case_arm_verdict, unmodelled_match_cases};
use crate::env::{CaseProps, ContractArm, Descent, Known, Store, Stratum, join_envs, val_of};
use crate::existence::{existence_vouch, with_stored_conditions};
use crate::oneof_guard::{OneOfGuard, collect_reads, mark_thinned, narrow_side, oneof_guards};
use crate::out_params::{check_preg_pattern, seed_out_params, seed_produced_places};
use crate::predicates::{apply_type_narrowing, pred_holds_on_fact, type_predicate};
use crate::project::Diagnostic;
use crate::remembered;
use crate::refine::{
    Refine, apply_class_narrowing, apply_refinements, collect_guard_calls, collect_guard_vars, collect_guard_calls_any,
    collect_same_expr_call_guards, else_refinements, subtract_contract_lane, then_refinements,
};
use crate::shapes::{ShapeGuard, apply_shape_guard, apply_shape_narrowing, guard_key};
use crate::loops::loop_entry_forget;
use crate::narrow::narrow_paths;
use crate::rebind::top_level_rebind_risk;
use crate::side_writes::{SideWrites, cond_writes, trace_writes};
use crate::header_reads::{check_header, push_unseen};
use crate::liveness::{self, Run};
use crate::walk::{Flow, WalkCx, mark_dead, mark_dead_span, walk_trace};

/// Record the side a decided guard skips as dead, so the env-free direct pass never reports
/// inside it (live-path discipline, ADR-0002/0031).
fn mark_dead_sides(
    w: &WalkCx,
    verdict: Certainty,
    then_trace: &[Stmt],
    elseifs: &[(CondExpr, Vec<Stmt>)],
    heads: &[Header],
    else_trace: Option<&[Stmt]>,
) {
    match verdict {
        Certainty::Yes => {
            for (_, trace) in elseifs {
                mark_dead(w, &[trace.as_slice()]);
            }
            // A later condition is never evaluated either.
            for head in heads.iter().skip(1) {
                mark_dead_span(w, head.span);
            }
            if let Some(trace) = else_trace {
                mark_dead(w, &[trace]);
            }
        }
        Certainty::No => mark_dead(w, &[then_trace]),
        Certainty::Maybe => {}
    }
}

/// Walk a structured `if`/`elseif`/`else` (ADR-0031 stage 1). Evaluates the guard
/// to a [`Certainty`], walks each **live** branch on a cloned env (applying
/// positive refinement), then joins the envs of the branches that fall through.
/// When no live branch falls through, the code after the `if` is unreachable and
/// the whole construct terminates.
///
/// `chain` is `Some` only when this whole `if`/`elseif` construct IS a `match
/// (true)`/`match (false)` guard chain with no `default` (ADR-0088 §5, issue
/// #448) — computed once by [`walk_trace`] before the first call and threaded
/// unchanged through every recursive `walk_if`/`walk_else` pair for the SAME
/// chain, never recomputed. [`walk_else`]'s own terminal case is where it is
/// finally consulted.
///
/// `rebinds` is the top-level rebind rule's answer for the construct's
/// conditions (issue #762, [`top_level_rebind_risk`]): the frame is forgotten
/// once the condition has been judged and its own effects applied, before any
/// branch is walked. The verdict reads the entry facts, which is what the
/// condition saw up to its first userland call. An `elseif` link recurses with
/// `false`, the forgetting having happened here, ahead of every branch.
///
/// `heads` are the [`Header`]s of `cond` and of each `elseif` after it, in order: each is
/// judged where its condition is evaluated, under the env reaching it, and every one after
/// a condition decided true is dead (`crate::header_reads`).
///
/// [`top_level_rebind_risk`]: crate::rebind::top_level_rebind_risk
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_if(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    heads: &[Header],
    then_trace: &[Stmt],
    elseifs: &[(CondExpr, Vec<Stmt>)],
    else_trace: Option<&[Stmt]>,
    chain: Option<&GuardChainCoverage>,
    rebinds: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    let poisoned = w.scope.poisoned;
    // 0. The condition is a statement's evaluation, and passes the same gate (ADR-0110).
    let run = liveness::enter_header(w, folder, heads.first(), Some(cond), env, store);
    if heads.first().is_some_and(Header::may_exit) {
        condition_point::pass_exit(w, env, store);
    }
    // 1. Evaluate the guard in the pre-branch env (short-circuit env refinement is
    // stage 2 — each condition sees the same entry env), with the suspect values a
    // one-sided join left: a verdict only marks code dead ([`Store::suspect`]).
    let verdict = eval_with_suspects(w, folder, cond, env, store);
    // A `OneOf` the guard reads is judged member by member (`oneof_guard`): a side no
    // member reaches is pruned like a `Singleton`'s, a set is narrowed to the members
    // that reach a side, and a guard some member leaves undecided forgets the variable.
    let guards = oneof_guards(w, folder, cond, env, store);
    let verdict = guards
        .iter()
        .filter(|g| g.sides.is_some())
        .fold(verdict, |v, g| if v == Certainty::Maybe { g.verdict } else { v });

    mark_dead_sides(w, verdict, then_trace, elseifs, heads, else_trace);
    // The condition's read positions, in the env it is evaluated in, before its own
    // effects apply (ADR-0104's S4 amendment).
    let judged = out.len();
    if let Some(head) = heads.first() {
        check_header(w, folder, head, env, store, descent, judged, out);
    }

    // 2. The guard's own effects on *every* resulting path, sequenced at the calls'
    // positions (ADR-0052 §6): a retained guard call escapes its object
    // arguments/receiver and sweeps the escaped objects' mutable props (the method
    // receiver's binding survives, letting `$x !== null && $x->m()` keep a
    // proven-non-null receiver), then by-ref argument invalidation and opaque reads
    // are forgotten. Both apply before the branch clones.
    let guard_calls: Vec<&CallExpr> = collect_guard_calls_any(cond);
    // The heap resources a guard call is handed (ADR-0097 §2.4): read before the
    // sweep and the drop below, applied after them — the same ordering the
    // statement rung uses. The guard position keeps no binding on this account;
    // its lane survival stays with the guard machinery below.
    let guard_resources =
        resource_call_effects(w.cx, folder, poisoned, &guard_calls, None, store);
    escape_and_sweep_calls(w, &guard_calls, env, store, &[]);
    // The pattern-refusal check at guard position (ADR-0078 / issue #189):
    // `if (preg_match('/…/', $s))` is the idiom the id is about, and a guard
    // condition is not a `checkable_calls` position. An `elseif` chain recurses
    // into `walk_if` per link, so each condition is judged exactly once.
    if descent.is_none() {
        let mut pregs = Vec::new();
        for call in &guard_calls {
            check_preg_pattern(w, folder, call, env, &mut pregs);
        }
        push_unseen(out, judged, pregs);
    }
    // The declared-arm lanes a guard call's own `@phpstan-assert-*` tag names, taken
    // before the conservative read-set drop below and put back after it — same
    // rationale as the statement-position rule (walk_trace step 3 before step 4):
    // the tag is worthless if the call's blanket invalidation erases the lane it
    // narrows.
    //
    // The lift is minimal: arm lane only (value lane and `Member` sets still drop);
    // only for a variable the callee takes by value at the asserted position
    // (ADR-0070's gate); and only when no other call in the condition touches it.
    let kept_lanes = guard_assert_kept_lanes(w, cond, &guard_calls, env, store);
    let invalidated = cond_invalidations(w.cx, cond, env, store, poisoned);
    // The presence guard's key (issue #536): forgotten for the branches this
    // guard decides, and handed back to each of them at its exit, so the
    // forgetting never outlives the construct. The snapshot is taken BEFORE the
    // drop below, which is the only place the pre-branch lanes still exist.
    let branch_scoped = cond_branch_scoped_invalidations(w.cx, cond, &invalidated);
    let mut restore: Vec<BranchScopedLanes> = branch_scoped
        .iter()
        .map(|v| (v.clone(), env.get(v).cloned(), store.contract.get(v).cloned(), None))
        .collect();
    for v in invalidated {
        env.remove(&v);
        store.unbind(&v);
    }
    for v in &branch_scoped {
        env.remove(v);
        store.unbind(v);
    }
    for (var, arms) in kept_lanes {
        store.contract.insert(var, arms);
    }
    apply_resource_effects(&guard_resources, store);
    // A tested, undecided, proven binding is forgotten inside each guarded side and
    // handed back at its exit, with the presence guard's keys (`unmodelled_tests`).
    let mut untested = unmodelled_tests(w, folder, cond, env, store);
    untested.retain(|v| !guards.iter().any(|g| g.sides.is_some() && &g.var == v));
    let untested_lanes: Vec<BranchScopedLanes> = untested
        .iter()
        .map(|v| {
            let (arms, case) = (store.contract.get(v).cloned(), store.cases.get(v).cloned());
            (v.clone(), env.get(v).cloned(), arms, case)
        })
        .collect();
    // The top-level rebind rule (issue #762): the condition's userland call may
    // have rebound any name of the frame, the presence guard's key included, so
    // nothing is handed back at a branch exit either.
    if rebinds {
        env.clear();
        store.clear();
        restore.clear();
        w.note_heap_sweep();
    }
    run.leave_header(env, store);
    restore.retain(|(name, ..)| !run.may_rewrite(name, store));
    let mut untested_lanes = untested_lanes;
    untested_lanes.retain(|(name, ..)| !run.may_rewrite(name, store));
    // Under an undecided guard each side starts at a condition point (ADR-0109 §2.1), a
    // name the guard forgot and a side hands back included.
    let undecided = verdict == Certainty::Maybe;
    let mut before = Before::read(w, env, store);
    if undecided {
        restore.iter_mut().chain(&mut untested_lanes).for_each(|l| mark_held(l, &mut before));
    }

    // 3. Walk the live branches on cloned envs, collecting those that fall through.
    let mut fell: Vec<(HashMap<String, Known>, Store)> = Vec::new();

    // Guard calls carrying `-if-true`/`-if-false` envelopes, collected per branch
    // polarity through the `&&`/`||` structure (ADR-0052 §6, extending N2's
    // top-level-only consumption into nested positions). Each carries whether the
    // call returned `true` on that branch. Specs apply at `Asserted` stratum (§5).
    if verdict != Certainty::No {
        let (mut benv, mut bclasses) = (env.clone(), store.clone());
        forget_in_branch(&untested, &mut benv, &mut bclasses);
        keep_suspect(&untested_lanes, &benv, &mut bclasses);
        narrow_side(&guards, true, &mut benv);
        let known = undecided.then_some(&guards[..]);
        enter_side(w, folder, cond, true, known, &run, &mut benv, &mut bclasses);
        if walk_trace(w, folder, then_trace, &mut benv, &mut bclasses, descent, facts, true, out)
            == Flow::FellThrough
        {
            restore_branch_scoped(&restore, &mut benv, &mut bclasses);
            fell.push((benv, bclasses));
        }
    }

    if verdict != Certainty::Yes {
        let (mut benv, mut bclasses) = (env.clone(), store.clone());
        forget_in_branch(&untested, &mut benv, &mut bclasses);
        keep_suspect(&untested_lanes, &benv, &mut bclasses);
        narrow_side(&guards, false, &mut benv);
        let known = undecided.then_some(&guards[..]);
        enter_side(w, folder, cond, false, known, &run, &mut benv, &mut bclasses);
        let rest = heads.get(1..).unwrap_or(&[]);
        let (b, bc) = (&mut benv, &mut bclasses);
        if walk_else(w, folder, elseifs, rest, else_trace, chain, b, bc, descent, facts, out)
            == Flow::FellThrough
        {
            restore_branch_scoped(&restore, &mut benv, &mut bclasses);
            fell.push((benv, bclasses));
        }
    }

    // 4. Merge. No live fall-through → the successor is unreachable.
    if fell.is_empty() {
        return Flow::Terminated;
    }
    // A tested binding comes back only when every side the walk kept falls through:
    // then the code after the join runs whichever side PHP took. Reached through one
    // side alone (`if (!T) { return; }`), it is as suspect as that side was.
    let live = usize::from(verdict != Certainty::No) + usize::from(verdict != Certainty::Yes);
    // Reached through one side, the value stays out of the env, and a later verdict
    // may still read it (`if (T) { return; } if ($x === 'abc')`): the suspect each
    // side was seeded with survives only where nothing in the side dropped it, which
    // every write of the name does (and some statements that write no name do too).
    let unmark = undecided && !before.left(w) && before.worth_handing_back();
    if !rebinds && fell.len() == live && (unmark || !untested_lanes.is_empty()) {
        let writes = Sides { then_trace, elseifs, else_trace }.writes(w, verdict);
        hand_back_untested(&untested_lanes, &writes, &mut fell);
        if unmark {
            for (benv, bstore) in &mut fell {
                before.hand_back(&writes, benv, bstore);
            }
        }
    }
    // A live side that does not fall through is an exit the walk could not rule out:
    // every `OneOf` binding but the ones this guard decided member by member is
    // thinned (`oneof_guard`'s path rule).
    let exited = fell.len() < live;
    let (mut jenv, jclasses) = join_envs(fell);
    if exited {
        let decided: Vec<String> =
            guards.iter().filter(|g| g.sides.is_some()).map(|g| g.var.clone()).collect();
        mark_thinned(&mut jenv, &decided);
    }
    *env = jenv;
    *store = jclasses;
    Flow::FellThrough
}

/// `cond`'s verdict in `env`, with the suspect values a one-sided join left where `env`
/// holds nothing ([`Store::suspect`]): a verdict only marks code dead, which is sound
/// whichever side of the earlier test PHP took.
fn eval_with_suspects(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Certainty {
    let poisoned = w.scope.poisoned;
    if store.suspect.is_empty() || poisoned {
        return eval_cond(w, folder, cond, env, store, poisoned);
    }
    let mut venv = env.clone();
    for (name, k) in &store.suspect {
        venv.entry(name.clone()).or_insert_with(|| k.clone());
    }
    eval_cond(w, folder, cond, &venv, store, poisoned)
}

/// Seed a guarded side with the values `lanes` held before an undecided test, as
/// suspect ([`Store::suspect`]), before the side is walked: any write to the name
/// inside the side passes [`Store::release`] or [`Store::clear`] and drops it, so what
/// reaches the join is the pre-test value only where the side left the name alone.
fn keep_suspect(lanes: &[BranchScopedLanes], env: &HashMap<String, Known>, store: &mut Store) {
    for (name, known, _, _) in lanes {
        if let Some(k) = known
            && !env.contains_key(name)
        {
            store.suspect.insert(name.clone(), k.clone());
        }
    }
}

/// Apply one side of a decided-or-not condition to an env/store pair: everything
/// a branch taken under `then` polarity knows because that condition held.
///
/// Extracted from [`walk_if`]'s two branch blocks, which is where the ordering
/// constraints below were established; a `while` header's body entry (`walk_while_body`)
/// takes the same true-side application, for the same reason an `if`'s then-branch
/// does — the condition was evaluated true immediately before the code that follows.
///
/// The four vocabularies run in a fixed order. The DR2 type vocabulary is first
/// because it is the only one that can mint a fact over an unfacted binding, which
/// the scalar refinements must then see — `is_string($v) && $v !== ''` narrows to
/// `non-empty-string` only in this order.
///
/// What is applied is the condition with its stale conjuncts masked (issue
/// #654): `$x === null && ($x = fetch()) !== null` enters its branch with the
/// `$x` `fetch()` returned, which no refinement of the left conjunct describes.
///
/// The masked condition goes through the path driver (ADR-0106 §2.1): a `||` at
/// then or a `&&` at else runs the vocabularies once per path and joins them
/// ([`narrow_paths`]); any other condition reaches [`apply_branch_vocabularies`]
/// unchanged.
pub(crate) fn apply_cond_side(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    then: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    let masked = mask_stale_conjuncts(w.cx, cond);
    let poisoned = w.scope.poisoned;
    narrow_paths(w, folder, masked.as_ref(), then, env, store, poisoned, &mut |f, c, t, e, s| {
        apply_branch_vocabularies(w, f, c, t, e, s);
    });
}

/// The branch lane's vocabularies over one path of a condition, in the order
/// [`apply_cond_side`] documents.
pub(crate) fn apply_branch_vocabularies(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    then: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    apply_type_narrowing(w.cx, cond, then, env, store);
    let refs = if then {
        then_refinements(cond)
    } else {
        else_refinements(cond)
    };
    apply_refinements(&refs, env, store, Stratum::Verified);
    apply_class_narrowing(w, folder, cond, then, store);
    apply_shape_narrowing(w.cx, cond, then, env, store, true);
    // Same-expression call guards (issue #421): a call has no binding to narrow, so
    // this records the guard rather than a fact — only on the side where the "not
    // null"/"not false" reading actually holds, so a sibling branch that never
    // tested the expression does not inherit it through the join (`join_stores`
    // intersects, same as `vouched`). The `false` polarity is the twin reading,
    // `if ($e === null) {} else { <here> }`.
    let mut guards = Vec::new();
    collect_same_expr_call_guards(cond, then, &mut guards);
    for v in guards {
        store.guard_call(v);
    }
    let mut calls = Vec::new();
    collect_guard_calls(cond, then, &mut calls);
    for (call, returns_true) in calls {
        let kind = if returns_true { AssertKind::IfTrue } else { AssertKind::IfFalse };
        apply_guard_asserts(w, call, kind, env, store);
        // Guard-respect leg (ADR-0049 §4): an existence guard vouches its symbol on
        // the side where it holds true — including the negated-guard else-branch,
        // `if (!method_exists(...)) {} else <here>`.
        if returns_true {
            for v in existence_vouch(w.cx, store, call) {
                store.vouch(v);
            }
        }
    }
    // A variable that holds an existence guard vouches it on the side where it is truthy
    // (ADR-0104): `$has = function_exists('f'); if ($has) { f(); }`.
    if !store.guard_vars.is_empty() {
        let mut tested = Vec::new();
        collect_guard_vars(cond, then, &mut tested);
        for (var, truthy) in tested {
            let Some(g) = store.guard_vars.get(var).cloned() else { continue };
            let mut calls = Vec::new();
            collect_guard_calls(&g.cond, truthy, &mut calls);
            for (call, returns_true) in calls {
                if returns_true {
                    for v in existence_vouch(w.cx, store, call) {
                        store.vouch(v);
                    }
                }
            }
        }
    }
    // The out-parameter seed on both sides, for the same reason: `if
    // (!preg_match($re, $s, $m)) { return; }` reaches its else-branch with the call
    // proven truthy (ADR-0077 §3.1) — the polarity the witness survives under decides.
    seed_out_params(w, folder, cond, then, env, store);
    // The out-parameter **places** a guard call filled (ADR-0098 §2.2), on the
    // polarity that proves the call returned truthy — the strongest position
    // the `proc_open` row has, and the one `if (proc_open($c, $s, $pipes))`
    // lands in.
    seed_produced_places(w, folder, cond, then, env, store);
    // Last: what the condition proves about the calls it names, remembered on the
    // key so that the next identical call answers it (ADR-0102). After every
    // vocabulary above, which may have forgotten a name a key stands on.
    remembered::produce(w, folder, cond, then, env, store);
}

/// The variables a condition **tests without deciding**, though the walk holds their
/// exact value (ADR-0043's 2026-10-11 amendment, the #1060 review and re-review).
///
/// PHP decides every type predicate on a known value, so an atom that reads only
/// proven values and still evaluates `Maybe` is one the walk does not model: the branch
/// it guards may be one PHP never enters, and a verdict on the tested variable inside
/// it would be a finding on dead code. The walk narrows the rows below already — they
/// decide on a proven value and prune the dead side — and forgets the binding inside
/// both guarded sides of every other one, so no value finding is premised on it there.
/// A type test changes no value, so the binding is handed back at the construct's join
/// when every side falls through ([`walk_if`]), and the code after it, which PHP
/// reaches on whichever side it took, keeps its findings:
///
/// ```text
/// position                                     binding of a tested, proven $x
/// -------------------------------------------- ------------------------------------
/// then side of `if (T)` / `if (!T)`, elseif    forgotten (the side may be dead)
/// else side of the same                        forgotten (the other side may be dead)
/// either side of `T && U`, `T || U`, `!(T…)`   forgotten (per atom: T's reads only)
/// a `match (true)` arm (desugared to `if`)     forgotten
/// a `while (T)` body                           forgotten (the body's env is discarded)
/// after the join, every kept side falling      restored, unless a side rebound $x
/// through
/// after the join, reached through one side     forgotten (`if (!T) { return; } f($x)`:
/// only                                         that side may be the dead one), but
///                                              kept suspect: a later verdict reads it
///                                              (`Store::suspect`), so `if ($x === v)`
///                                              still prunes
/// after the loop                               untouched (the header's sides are not
///                                              the loop's exit)
/// T decided on the value (table below)         untouched: the dead side is pruned
/// ```
///
/// Measured on
/// PHP 8.5.11 over `null`, `'abc'`, `1`, `[]`, `false` and a class-name string
/// (`tests/it/value_relation_openings.rs` pins a row of each):
///
/// ```text
/// predicate                                  decided on a proven value?
/// ------------------------------------------ ---------------------------------------
/// is_null, is_int/string/float/bool/array,   yes (DR2 type vocabulary)
/// is_object/iterable/scalar/numeric/resource
/// is_callable, non-string value              yes; on a string: no -> forgotten
/// !empty($x), truthiness, === / !== / == / != yes (comparison and truthiness folds)
/// gettype($x) === '…', instanceof C          yes
/// isset($x)                                  yes (`cond::eval_cond`, the #1060 review)
/// is_countable; is_a/is_subclass_of over a    yes (`cond::eval_literal_type_test`)
/// non-class-name value
/// is_a/is_subclass_of over a string naming a  no  -> forgotten
/// class that may exist; ctype_*, method_exists
/// get_debug_type($x) === '…', ($x ?? d) …,   no  -> forgotten
/// $x?->p …, any user or unfolded call
/// ```
///
/// `isset($x)` itself is decided on a proven value (`cond::eval_cond`), so only an
/// offset `isset($x['k'])` reaches this. An atom that reads a variable without a proven
/// value is left alone: its undecided verdict is that variable's, and forgetting the
/// proven one would only lose facts. Only an atom that tests a type is suspect
/// ([`atom_tests_type`]): `count($a) === 2` left unfolded is a question about the value
/// and keeps `$a`. The test is per atom of a `&&`/`||`/`!` tree, so
/// `is_a($x, $c) && $y` forgets `$x`. A tested variable that holds a stored condition
/// tests that condition's atoms too (ADR-0106 §2.3): `$s = 'abc'; $ok = is_callable($s);
/// if ($ok)` forgets `$s` as `if (is_callable($s))` does.
pub(crate) fn unmodelled_tests(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Vec<String> {
    let masked = mask_stale_conjuncts(w.cx, cond);
    let stored = with_stored_conditions(masked.as_ref(), true, store);
    let mut out = Vec::new();
    let tested = stored.as_ref().unwrap_or(masked.as_ref());
    collect_unmodelled_tests(w, folder, tested, env, store, &mut out);
    // A `OneOf` is never "proven" above; a guard over one forgets it unless the caller
    // narrows it member by member (`walk_if` does, a loop header does not).
    out.extend(oneof_guards(w, folder, cond, env, store).into_iter().map(|g| g.var));
    out.sort();
    out.dedup();
    out
}

/// Drop the [`unmodelled_tests`] of a condition from one guarded side's pair.
pub(crate) fn forget_in_branch(
    vars: &[String],
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    for v in vars {
        env.remove(v);
        store.release(v);
    }
}

/// The variables of every atom of `cond` that reads only proven values and is still
/// undecided (see [`unmodelled_tests`]).
fn collect_unmodelled_tests(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<String>,
) {
    match cond {
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) => {
            collect_unmodelled_tests(w, folder, a, env, store, out);
            collect_unmodelled_tests(w, folder, b, env, store, out);
        }
        CondExpr::Not(c) => collect_unmodelled_tests(w, folder, c, env, store, out),
        atom => {
            // A variable holding an enum case that an undecided atom reads in any way
            // at all, a property of it or a call taking it included (issue #631).
            if !store.cases.is_empty() {
                let mut held = Vec::new();
                collect_reads(atom, &mut held);
                held.retain(|v| store.cases.contains_key(v));
                if !held.is_empty() && atom_verdict(w, folder, atom, env, store) == Certainty::Maybe
                {
                    out.extend(held);
                }
            }
            let mut reads = Vec::new();
            collect_cond_vars(atom, &mut reads);
            collect_other_operand_reads(atom, &mut reads);
            let proven = |v: &String| {
                env.get(v).is_some_and(|k| k.singleton().is_some() || k.closure.is_some())
            };
            if !reads.is_empty()
                && atom_tests_type(atom)
                && reads.iter().all(proven)
                && atom_verdict(w, folder, atom, env, store) == Certainty::Maybe
            {
                out.extend(reads);
            }
        }
    }
}

/// The verdict of one atom on proven values. A type predicate over a variable
/// (`is_string($x)`) is decided by the DR2 vocabulary on the variable's fact, which
/// is what narrows its branches, not by [`eval_cond`], which answers `Maybe` for
/// every call it does not fold.
pub(crate) fn atom_verdict(
    w: &WalkCx,
    folder: &mut dyn Folder,
    atom: &CondExpr,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Certainty {
    if let CondExpr::Call { call, .. } = atom
        && let Some(pred) = type_predicate(w.cx, call)
        && let [arg] = call.args.as_slice()
        && let ArgValue::Var(v) = &arg.value
        && let Some(fact) = env.get(v).and_then(|k| k.fact.as_ref())
    {
        return pred_holds_on_fact(pred, fact);
    }
    eval_cond(w, folder, atom, env, store, w.scope.poisoned)
}

/// Whether an atom asks a question about its operand's **type** — one whose answer
/// on a proven value PHP fixes, and whose `true` branch the value may never reach:
/// a predicate call (`is_*`, `ctype_*`, `method_exists`, `property_exists`), an
/// offset `isset`, a dynamic `instanceof`, an unlowered condition, or a comparison
/// or truthiness test of a type-inspecting call (`gettype`, `get_debug_type`,
/// `get_class`, `get_parent_class`) or of an operand that is no call at all (`$x ??
/// d`, `$x?->p`). A comparison of any other call (`count($a) === 2`,
/// `strlen($s) > 0`) is a question about the value, which an unfolded builtin leaves
/// open without making the branch suspect, and keeps its operands.
fn atom_tests_type(atom: &CondExpr) -> bool {
    let type_call = |name: &str| {
        let n = name.trim_start_matches('\\').to_ascii_lowercase();
        n.starts_with("is_")
            || n.starts_with("ctype_")
            || ["method_exists", "property_exists", "gettype", "get_debug_type", "get_class"]
                .contains(&n.as_str())
            || n == "get_parent_class"
    };
    let operand_tests_type = |op: &CondOperand| match op {
        CondOperand::Other { call: Some(call), .. } => call.callee.as_deref().is_none_or(type_call),
        CondOperand::Other { call: None, .. } => true,
        _ => false,
    };
    match atom {
        CondExpr::Call { call, .. } => call.callee.as_deref().is_none_or(type_call),
        CondExpr::Isset { .. }
        | CondExpr::IssetVar { .. }
        | CondExpr::InstanceofDyn { .. }
        | CondExpr::Opaque { .. } => true,
        CondExpr::Cmp { lhs, rhs, .. } => operand_tests_type(lhs) || operand_tests_type(rhs),
        CondExpr::Truthy(op) | CondExpr::Instanceof { operand: op, .. } => operand_tests_type(op),
        CondExpr::Not(_) | CondExpr::And(..) | CondExpr::Or(..) => false,
    }
}

/// The variables an atom's unrepresentable operands read (`get_debug_type($x) === …`,
/// `($x ?? 1) !== …`, `$x?->p !== …`), which [`collect_cond_vars`] leaves out.
fn collect_other_operand_reads(atom: &CondExpr, out: &mut Vec<String>) {
    let mut push = |op: &CondOperand| {
        if let CondOperand::Other { reads, .. } = op {
            out.extend(reads.iter().cloned());
        }
    };
    match atom {
        CondExpr::Cmp { lhs, rhs, .. } => {
            push(lhs);
            push(rhs);
        }
        CondExpr::Truthy(op) | CondExpr::Instanceof { operand: op, .. } => push(op),
        _ => {}
    }
}

/// One name's pre-branch value, declared-arm and enum-case lanes, held across the
/// branches a guard decides so [`restore_branch_scoped`] can hand them back.
type BranchScopedLanes = (String, Option<Known>, Option<Vec<ContractArm>>, Option<CaseProps>);

/// The sides of an `if` as the join sees them.
struct Sides<'a> {
    then_trace: &'a [Stmt],
    elseifs: &'a [(CondExpr, Vec<Stmt>)],
    else_trace: Option<&'a [Stmt]>,
}

impl Sides<'_> {
    /// What the sides live under `verdict` may write, the later conditions included.
    fn writes(&self, w: &WalkCx, verdict: Certainty) -> SideWrites {
        let mut writes = SideWrites::default();
        if verdict != Certainty::No {
            trace_writes(w.cx, self.then_trace, &mut writes);
        }
        if verdict != Certainty::Yes {
            for (c, t) in self.elseifs {
                cond_writes(w.cx, c, &mut writes);
                trace_writes(w.cx, t, &mut writes);
            }
            trace_writes(w.cx, self.else_trace.unwrap_or(&[]), &mut writes);
        }
        writes
    }
}

/// Mark a held value as one behind a condition point, its own mark kept in `before`.
fn mark_held((name, known, arms, _): &mut BranchScopedLanes, before: &mut Before) {
    let mut was = false;
    if let Some(k) = known {
        was |= std::mem::replace(&mut k.guarded, true);
    }
    for a in arms.iter_mut().flatten() {
        was |= std::mem::replace(&mut a.guarded, true);
    }
    before.hold(name, was);
}

/// Enter one side of an `if` on its own pair: the guard's narrowing, then the condition
/// point of an undecided guard (`guards` is `None` under a decided one).
#[allow(clippy::too_many_arguments)]
fn enter_side(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    then: bool,
    guards: Option<&[OneOfGuard]>,
    run: &Run,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    let entry = guards.map(|g| SideEntry::read(w, cond, then, g, env, store));
    apply_cond_side(w, folder, cond, then, env, store);
    run.forget_narrowed(env, store);
    if let Some(entry) = entry {
        entry.enter(w, folder, env, store);
    }
}

/// Hand the tested values back at a join every live side reaches (issue #1110).
///
/// A name goes back only if no live side may have written it: the test is the
/// syntactic write set of the sides, not the survival of the suspect, because a
/// by-reference call forgets a name exactly as an untouched side leaves it
/// unbound. A withheld name keeps whatever suspect its sides left.
fn hand_back_untested(
    untested_lanes: &[BranchScopedLanes],
    writes: &SideWrites,
    fell: &mut [(HashMap<String, Known>, Store)],
) {
    let back: Vec<BranchScopedLanes> =
        untested_lanes.iter().filter(|(name, ..)| !writes.contains(name)).cloned().collect();
    for (benv, bstore) in fell {
        restore_branch_scoped(&back, benv, bstore);
        // Handed back as the base walk does, so no longer suspect.
        for (name, ..) in &back {
            bstore.suspect.remove(name);
        }
    }
}

/// Put back the lanes a branch-scoped guard forgetting took (issue #536), at
/// the exit of a branch that falls through to the join.
///
/// Skipped for a name the branch **rebound itself**: whatever it holds now came
/// from an assignment, and the pre-branch lanes describe a value that is gone.
/// A branch that never falls through is never restored, which is the point —
/// `if (array_key_exists($k, $a)) { return; }` leaves nothing to join from that
/// side, and the surviving side carries the key it always had.
///
/// The two lanes are the two the forgetting cost: the value binding and the
/// declared arms. Deliberately not the heap/`Member` lanes — a key tested by
/// `array_key_exists` is a scalar, and [`guard_assert_kept_lanes`] scopes its
/// own put-back the same way.
fn restore_branch_scoped(
    restore: &[BranchScopedLanes],
    benv: &mut HashMap<String, Known>,
    bstore: &mut Store,
) {
    for (var, known, arms, case) in restore {
        if benv.contains_key(var)
            || bstore.contract.contains_key(var)
            || bstore.cases.contains_key(var)
        {
            continue;
        }
        if let Some(c) = case {
            bstore.cases.insert(var.clone(), c.clone());
        }
        if let Some(k) = known {
            benv.insert(var.clone(), k.clone());
        }
        if let Some(a) = arms {
            bstore.contract.insert(var.clone(), a.clone());
        }
    }
}

/// Walk the `else` side of an `if`: the `elseif` chain desugars to a nested
/// `if`/`else`; the terminal `else` (if any) is a plain sub-trace; an absent
/// `else` falls through unchanged (the negated-guard path) — UNLESS `chain`
/// names this construct as a desugared `match (true)`/`match (false)` guard
/// chain (ADR-0088 §5, issue #448), in which case the fall-through is exactly
/// the no-`default` `\UnhandledMatchError` path and asks the same coverage
/// question [`walk_match`] asks for a by-value `match`, off the SAME
/// accumulated `store` the ordinary `elseif` recursion already built.
#[allow(clippy::too_many_arguments)]
fn walk_else(
    w: &WalkCx,
    folder: &mut dyn Folder,
    elseifs: &[(CondExpr, Vec<Stmt>)],
    heads: &[Header],
    else_trace: Option<&[Stmt]>,
    chain: Option<&GuardChainCoverage>,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    match elseifs.split_first() {
        Some(((cond, trace), rest)) => {
            walk_if(
                w, folder, cond, heads, trace, rest, else_trace, chain, false, env, store, descent,
                facts, out,
            )
        }
        None => match else_trace {
            Some(stmts) => walk_trace(w, folder, stmts, env, store, descent, facts, true, out),
            None => {
                if let Some(gc) = chain
                    && store.contract_narrowed(&gc.subject)
                    && !store.contract_emptied(&gc.subject)
                {
                    w.uncovered_matches.borrow_mut().push(gc.span);
                }
                Flow::FellThrough
            }
        },
    }
}

/// The desugared `match (true)`/`match (false)` guard-chain coverage question
/// (ADR-0088 §5, issue #448), computed once by [`walk_trace`] and threaded
/// unchanged through one `if`/`elseif` chain's recursive walk: `span` is the
/// original `match`'s own span — the same one [`ThrowKind::New`]'s synthetic
/// `UnhandledMatchError` fact for the same construct already carries — and
/// `subject` is the one variable every arm condition in the chain addresses
/// ([`guard_chain_subject`]).
pub(crate) struct GuardChainCoverage {
    pub(crate) span: Span,
    pub(crate) subject: String,
}

/// The chain-wide subject of a desugared `match (true)`/`match (false)` guard
/// chain (issue #448): the single variable every arm condition — the leading
/// `cond` plus every `elseifs` link — mentions, when there is exactly one such
/// variable across the whole chain. `None` when the chain mentions zero
/// variables (nothing to check) or more than one distinct variable, declining
/// rather than guessing: whether a MULTI-variable chain is exhaustive is a
/// joint-domain question one variable's [`Store::contract`] lane cannot answer,
/// and reading a lane no guard in THIS chain actually narrowed as evidence is
/// exactly the false-positive shape this run's hazard note warns about.
pub(crate) fn guard_chain_subject(cond: &CondExpr, elseifs: &[(CondExpr, Vec<Stmt>)]) -> Option<String> {
    let mut vars = Vec::new();
    collect_cond_vars(cond, &mut vars);
    for (c, _) in elseifs {
        collect_cond_vars(c, &mut vars);
    }
    vars.sort();
    vars.dedup();
    match vars.split_first() {
        Some((only, [])) => Some(only.clone()),
        _ => None,
    }
}

/// Every bare variable name a condition mentions, anywhere — not narrowing
/// specifically, just *mentioned*, which is the conservative (over-inclusive)
/// reading [`guard_chain_subject`] needs: a condition that touches a second
/// variable in any way at all is reason enough to decline picking one.
fn collect_cond_vars(cond: &CondExpr, out: &mut Vec<String>) {
    match cond {
        CondExpr::Cmp { lhs, rhs, .. } => {
            push_cond_operand_var(lhs, out);
            push_cond_operand_var(rhs, out);
        }
        CondExpr::Truthy(op) => push_cond_operand_var(op, out),
        CondExpr::Instanceof { operand, .. } => push_cond_operand_var(operand, out),
        CondExpr::Not(c) => collect_cond_vars(c, out),
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) => {
            collect_cond_vars(a, out);
            collect_cond_vars(b, out);
        }
        // `InstanceofDyn`'s `reads` is carried for exactly this consumer (issue
        // #571): subject selection sees the same mention set the `Opaque`
        // lowering recorded, while the invalidation path no longer sees one.
        CondExpr::Call { reads, .. }
        | CondExpr::Opaque { reads, .. }
        | CondExpr::InstanceofDyn { reads, .. } => out.extend(reads.iter().cloned()),
        CondExpr::Isset { var, .. } | CondExpr::IssetVar { var } => out.push(var.clone()),
    }
}

fn push_cond_operand_var(op: &CondOperand, out: &mut Vec<String>) {
    if let CondOperand::Var(v) = op {
        out.push(v.clone());
    }
}

/// Walk a structured statement-position `match`/`switch` (ADR-0031 Part B).
///
/// Per arm, the "taken" certainty is computed left to right with first-match
/// semantics: `taken(k) = Yes` iff arm `k` matches and every earlier arm provably
/// does not; `No` iff arm `k` provably does not match; `Maybe` otherwise — this
/// ordering rule stops a later `Yes` arm from being walked as sole-live while an
/// earlier arm is only `Maybe`. `No` arms are recorded dead; every other arm is
/// walked on a cloned env with the subject refined to the arm's literal set (a
/// `match` binds `Singleton`/`OneOf`; a `switch` binds nothing since its loose
/// `==` truth set is multi-valued).
///
/// The "no arm matched" outcome: with a `default` arm it runs that body (unless
/// dead); without one, a `switch` falls through unchanged while a `match` raises
/// `\UnhandledMatchError` (a terminator). Either way the no-match path carries the
/// arms' conditions **subtracted** from the subject ([`subtract_no_match_path`],
/// issue #439) — the negated-guard path an `elseif` chain has always modelled. The
/// successor env is the join of every branch that falls through; if none does, the
/// construct terminates.
///
/// A live arm (or `default`) whose case body holds a jump that lands on the
/// successor (ADR-0103, [`ArmLanding`]) adds one more fall-through edge, whatever
/// its own walk answered: [`landing_env`] over the env the arm was entered with.
///
/// A default-less `match` (not `switch`) additionally asks ADR-0088 §5's question
/// (issue #433): does the subtraction above prove the subject's Verified domain is
/// NOT exhausted? When it does — on the plain per-scope walk only, per
/// [`WalkCx::uncovered_matches`]'s own doc — `match_span` (this construct's own
/// span, the same one [`ThrowKind::New`]'s synthetic `UnhandledMatchError` origin
/// carries) is recorded there, for the throw system to read back and decide
/// whether the contribution is real.
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_match(
    w: &WalkCx,
    folder: &mut dyn Folder,
    subject: &CondOperand,
    arms: &[MatchArmT],
    default: Option<(&[Stmt], Option<&ArmLanding>)>,
    loose: bool,
    match_span: Span,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    let (takens, no_match_taken) =
        match_takens(w, folder, subject, arms, loose, env, store, descent, out);

    // 2. Walk each live arm on a cloned env; record `No` arms dead. `goto_lands`
    // records a live `goto` landing, which carries no env (see `landing_env`).
    let mut fell: Vec<(HashMap<String, Known>, Store)> = Vec::new();
    let mut goto_lands = false;
    // An arm reached under `Maybe` starts at a condition point (ADR-0109 §2.1); the subject
    // is decided where the arm narrowed it and every arm up to it is a list of literals.
    let before = Before::read(w, env, store);
    let live = takens.iter().filter(|t| **t != Certainty::No).count()
        + usize::from(no_match_taken != Certainty::No);
    let mut literal_so_far = true;
    let forgotten = unmodelled_match_cases(w, subject, arms, loose, store);
    let mut entry = store.clone();
    entry.cases.retain(|v, _| !forgotten.contains(v));
    for (arm, taken) in arms.iter().zip(&takens) {
        literal_so_far &= arm.conditions.iter().all(|c| matches!(c, CondOperand::Literal(_)));
        if *taken == Certainty::No {
            mark_dead(w, &[arm.trace.as_slice()]);
            continue;
        }
        let mut benv = env.clone();
        let mut bclasses = entry.clone();
        refine_match_arm(subject, &arm.conditions, loose, &mut benv);
        refine_match_arm_enum_case(w, subject, &arm.conditions, loose, &mut bclasses);
        // Tag-based discrimination (ADR-0062 A-G4): a `match`/`switch` on a
        // constant-key projection subtracts the base's array arms by the field's
        // `admits` verdict, minting the collapsed shape into the arm's env. The
        // `default` arm refines nothing (a residue A-G4 does not model in v1).
        if let CondOperand::Offset { var, key } = subject
            && let Some(k) = guard_key(key)
            && let Some(tags) = arm_tag_literals(&arm.conditions)
        {
            apply_shape_guard(
                &ShapeGuard::Tag { var: var.clone(), key: k, tags, loose },
                &mut benv,
                &mut bclasses,
                true,
            );
        }
        if *taken == Certainty::Maybe {
            let decided = decided_subject(subject, literal_so_far, (env, store), &benv, &bclasses);
            before.mark_side(&decided, &mut benv, &mut bclasses);
        }
        let landed = arm
            .lands
            .as_ref()
            .and_then(|l| landing_env(w, folder, l, &arm.trace, &benv, &bclasses));
        goto_lands |= arm.lands.as_ref().is_some_and(|l| !l.by_level);
        if walk_trace(w, folder, &arm.trace, &mut benv, &mut bclasses, descent, facts, true, out)
            == Flow::FellThrough
        {
            fell.push((benv, bclasses));
        }
        fell.extend(landed);
    }

    // 3. The "no arm matched" outcome.
    match default {
        Some((dtrace, dlands)) => {
            if no_match_taken == Certainty::No {
                mark_dead(w, &[dtrace]);
            } else {
                let mut benv = env.clone();
                let mut bclasses = entry.clone();
                let _ = subtract_no_match_path(w, subject, arms, loose, &mut benv, &mut bclasses);
                if no_match_taken == Certainty::Maybe {
                    let decided =
                        decided_subject(subject, literal_so_far, (env, store), &benv, &bclasses);
                    before.mark_side(&decided, &mut benv, &mut bclasses);
                }
                let landed = dlands.and_then(|l| landing_env(w, folder, l, dtrace, &benv, &bclasses));
                goto_lands |= dlands.is_some_and(|l| !l.by_level);
                if walk_trace(w, folder, dtrace, &mut benv, &mut bclasses, descent, facts, true, out)
                    == Flow::FellThrough
                {
                    fell.push((benv, bclasses));
                }
                fell.extend(landed);
            }
        }
        None => {
            // A default-less `switch` falls through to after itself on no match —
            // carrying the same subtraction the `default` body would have carried;
            // a default-less `match` throws `\UnhandledMatchError`, a terminator
            // that joins nothing (and so has no path to refine). Both outcomes need
            // the identical subtraction, so it runs once regardless of `loose`.
            if no_match_taken != Certainty::No {
                let mut benv = env.clone();
                let mut bclasses = entry.clone();
                let landed =
                    subtract_no_match_path(w, subject, arms, loose, &mut benv, &mut bclasses);
                if loose {
                    if no_match_taken == Certainty::Maybe {
                        let from = (&*env, &*store);
                        let decided =
                            decided_subject(subject, literal_so_far, from, &benv, &bclasses);
                        before.mark_side(&decided, &mut benv, &mut bclasses);
                    }
                    fell.push((benv, bclasses));
                } else {
                    w.path_exits.set(w.path_exits.get() + 1);
                    // ADR-0088 §5 (issue #433): does the subtraction just run prove
                    // the arms do NOT exhaust the subject's Verified domain? Read
                    // exactly the way #428's sentinel already reads the same
                    // question in the other direction (`check_never_sentinel`):
                    // [`Store::contract_narrowed`] is the chain-level evidence bit
                    // that separates a residue a real subtraction produced from a
                    // lane the arm conditions simply could not touch (a `switch`'s
                    // own over-approximate residue included — `loose` is handled
                    // above and never reaches here), and
                    // [`Store::contract_emptied`] is `true` only for a lane that
                    // was all-`Verified` AND emptied, never for one merely absent.
                    // A narrowed-but-non-empty residue is the missing-a-case
                    // shape; an un-narrowed or absent lane is ignorance, and stays
                    // silent (ADR-0002) exactly as the sentinel declines it. An arm
                    // condition the subtraction could not model (`landed` false)
                    // voids the verdict outright: the mark may be an earlier
                    // guard's, which says nothing about this construct's arms.
                    //
                    // Plain per-scope walk only: a descent's `bclasses` reflects
                    // one caller's hypothetical bindings, not a fact this
                    // construct's own declaration earns (mirrors `dead`'s same
                    // restriction, and `Store::contract` is never even seeded on a
                    // descent — see `analyze_scope`'s own seeding gate).
                    if descent.is_none()
                        && landed
                        && let CondOperand::Var(name) = subject
                        && bclasses.contract_narrowed(name)
                        && !bclasses.contract_emptied(name)
                    {
                        w.uncovered_matches.borrow_mut().push(match_span);
                    }
                    // No `fell.push`: the construct still terminates here exactly
                    // as it always has — the coverage verdict decides whether the
                    // throw is REPORTABLE, never whether it happens.
                }
            }
        }
    }

    // 4. Merge. No live fall-through → the successor is unreachable, unless a
    // `goto` lands there, past its label's barrier: a cleared env.
    if fell.is_empty() && goto_lands {
        fell.push((HashMap::new(), Store { past_condition: true, ..Store::default() }));
    }
    if fell.is_empty() {
        return Flow::Terminated;
    }
    let lands = goto_lands || arms.iter().any(|a| a.lands.is_some());
    if fell.len() == live && !lands && !before.left(w) && before.worth_handing_back() {
        let mut writes = SideWrites::default();
        for trace in arms.iter().map(|a| a.trace.as_slice()).chain(default.map(|d| d.0)) {
            trace_writes(w.cx, trace, &mut writes);
        }
        for (benv, bstore) in &mut fell {
            before.hand_back(&writes, benv, bstore);
        }
    }
    let (mut jenv, jclasses) = join_envs(fell);
    // The subject is narrowed by the arms exactly; any other `OneOf` may have lost
    // members to an arm that did not fall through.
    let subject_var: Vec<String> = match subject {
        CondOperand::Var(v) => vec![v.clone()],
        _ => Vec::new(),
    };
    mark_thinned(&mut jenv, &subject_var);
    *env = jenv;
    *store = jclasses;
    Flow::FellThrough
}

/// The subject of a `match` or `switch`, where its arm (or the path past every arm)
/// narrowed it by literals alone from what `from` held.
fn decided_subject(
    subject: &CondOperand,
    literal: bool,
    (env, store): (&HashMap<String, Known>, &Store),
    benv: &HashMap<String, Known>,
    bstore: &Store,
) -> Vec<String> {
    match subject {
        CondOperand::Var(v) if literal && narrowed(v, &held(v, env, store), benv, bstore) => {
            vec![v.clone()]
        }
        _ => Vec::new(),
    }
}

/// The env a jump that lands on a `switch`'s successor (ADR-0103) carries there:
/// the env its arm was entered with, with the case body's sets forgotten by
/// [`loop_entry_forget`]'s rule — the jump may leave from any point of the body, so
/// a name it writes may hold anything and the object a name it reads may have been
/// mutated through it. In the frame whose locals are the globals, a body that runs
/// userland may have rebound any of them (issue #762), and nothing is carried; nor
/// is anything out of a poisoned body ([`ArmLanding::clears`]).
///
/// `None` for a landing of `goto`s alone: every path from a `goto` to the successor
/// passes its label, which lowers as a barrier, so the edge adds no env to the join
/// — [`walk_match`] keeps the successor reachable with a cleared one only when no
/// other edge does.
fn landing_env(
    w: &WalkCx,
    folder: &mut dyn Folder,
    landing: &ArmLanding,
    arm: &[Stmt],
    env: &HashMap<String, Known>,
    store: &Store,
) -> Option<(HashMap<String, Known>, Store)> {
    if !landing.by_level {
        return None;
    }
    let mut lenv = env.clone();
    let mut lstore = store.clone();
    if top_level_rebind_risk(w.cx, folder, &landing.runs) {
        lenv.clear();
        lstore.clear();
    }
    let ArmLanding { writes, reads, clears, .. } = landing;
    loop_entry_forget(writes, reads, &[], *clears, &mut lenv, &mut lstore);
    liveness::enter_landing(w, folder, landing, arm, &mut lenv, &mut lstore);
    Some((lenv, lstore))
}

/// Each arm's first-match "taken" certainty, and the default / no-match path's.
#[allow(clippy::too_many_arguments)]
fn match_takens(
    w: &WalkCx,
    folder: &mut dyn Folder,
    subject: &CondOperand,
    arms: &[MatchArmT],
    loose: bool,
    env: &HashMap<String, Known>,
    store: &Store,
    descent: &Option<Descent<'_>>,
    out: &mut Vec<Diagnostic>,
) -> (Vec<Certainty>, Certainty) {
    let poisoned = w.scope.poisoned;
    let op = if loose { CmpOp::Loose } else { CmpOp::Identical };
    let subj_vals = operand_values(subject, env, poisoned);

    // 1. Per-arm first-match "taken" certainty (left to right). `earlier_all_no`
    // tracks whether every earlier arm provably does NOT match; `decided_done`
    // records a decided match — every later arm and the default become unreachable.
    let mut takens: Vec<Certainty> = Vec::with_capacity(arms.len());
    let mut earlier_all_no = true;
    let mut decided_done = false;
    for arm in arms {
        if decided_done {
            takens.push(Certainty::No); // a prior sure match makes this unreachable
            // Its conditions are never evaluated either.
            mark_dead_span(w, arm.head.span);
            continue;
        }
        let cond_k = case_arm_verdict(w, subject, &arm.conditions, loose, store)
            .filter(|_| !poisoned)
            .unwrap_or_else(|| {
                eval_arm_cond(op, subj_vals.as_deref(), &arm.conditions, env, poisoned)
            });
        // The arm's conditions are evaluated, in the env the construct is entered with,
        // unless one decided taken stops the ones after it (ADR-0104's S4 amendment).
        if cond_k != Certainty::Yes || arm.conditions.len() == 1 {
            check_header(w, folder, &arm.head, env, store, descent, out.len(), out);
        }
        let taken = match cond_k {
            Certainty::No => Certainty::No,
            Certainty::Yes if earlier_all_no => {
                decided_done = true;
                Certainty::Yes
            }
            _ => Certainty::Maybe,
        };
        if cond_k != Certainty::No {
            earlier_all_no = false;
        }
        takens.push(taken);
    }
    // The default / no-match path: `No` once a decided arm consumed the value;
    // `Yes` when every arm provably fails to match; else `Maybe`.
    let no_match_taken = if decided_done {
        Certainty::No
    } else if earlier_all_no {
        Certainty::Yes
    } else {
        Certainty::Maybe
    };
    (takens, no_match_taken)
}

/// The certainty that a `match`/`switch` arm is the one taken *by value* — i.e.
/// the subject equals ANY of the arm's conditions (`===` for match, loose `==`
/// for switch). An unknown subject or condition contributes `Maybe`; the OR folds
/// the per-condition verdicts (any `Yes` → `Yes`, all `No` → `No`, else `Maybe`).
fn eval_arm_cond(
    op: CmpOp,
    subj_vals: Option<&[ArgValue]>,
    conditions: &[CondOperand],
    env: &HashMap<String, Known>,
    poisoned: bool,
) -> Certainty {
    let Some(subj) = subj_vals else { return Certainty::Maybe };
    let mut acc = Certainty::No;
    for c in conditions {
        let cert = match operand_values(c, env, poisoned) {
            Some(cv) => eval_cmp(op, subj, &cv),
            None => Certainty::Maybe,
        };
        acc = acc.or(cert);
        if acc == Certainty::Yes {
            return Certainty::Yes;
        }
    }
    acc
}

/// Refine the subject variable inside a matched arm's cloned env. A `match`
/// (strict `===`) whose subject is a bare variable and whose conditions are all
/// literals binds the subject to that exact finite set (`Singleton`/`OneOf`). A
/// `switch` (loose `==`) binds only where `==` coincides with `===`: see
/// [`loose_arm_fact`] (issue #1041). A `case 0` on a string matches `"0"`, `false`,
/// `0.0`, …, so no single `Fact` is sound there.
fn arm_tag_literals(conditions: &[CondOperand]) -> Option<Vec<ArgValue>> {
    if conditions.is_empty() {
        return None;
    }
    conditions
        .iter()
        .map(|c| match c {
            CondOperand::Literal(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

fn refine_match_arm(
    subject: &CondOperand,
    conditions: &[CondOperand],
    loose: bool,
    env: &mut HashMap<String, Known>,
) {
    let CondOperand::Var(name) = subject else { return };
    let mut vals = Vec::with_capacity(conditions.len());
    for c in conditions {
        match c {
            CondOperand::Literal(v) => match val_of(v) {
                Some(val) => vals.push(val),
                None => return,
            },
            _ => return,
        }
    }
    let line = env.get(name).map_or(0, |k| k.line);
    if loose {
        let Some(known) = env.get(name) else { return };
        let Some(fact) = loose_arm_fact(known.fact.as_ref(), vals) else { return };
        // Narrow the subject's own binding: only the fact and its provenance label
        // change. `stratum` (trust), `thinned` (a OneOf walked past an undecided exit,
        // #1071), `line` and `closure` describe the binding, not the case, so they
        // are inherited rather than rebuilt at their defaults.
        let mut arm = known.clone();
        arm.fact = Some(fact);
        arm.bound = Some("matched arm".to_owned());
        env.insert(name.clone(), arm);
    } else if let Some(fact) = Fact::from_vals(vals) {
        // The arm's fact is exactly the labels (runtime `===`), so it is `Verified`
        // whatever the subject's stratum; `thinned` and `line` describe the binding and are
        // inherited, so a guard's exit is not forgotten (#1090). `closure` is dropped: a
        // closure is never `===` a literal, so the arm's value is the label.
        let mut arm = env
            .get(name)
            .cloned()
            .unwrap_or_else(|| Known::value(fact.clone(), line, None));
        arm.fact = Some(fact);
        arm.bound = Some("matched arm".to_owned());
        arm.stratum = Stratum::Verified;
        arm.closure = None;
        env.insert(name.clone(), arm);
    }
}

/// The fact a loose `switch` arm binds its subject to, or `None` when `==` and `===`
/// can disagree on the shape (issue #1041).
///
/// Sound only where `==` coincides with `===` for every value the subject can hold:
/// an int-based subject (`General`/`Refined` Int, or a finite set of ints and `null`)
/// against int labels, or a bool subject against bool labels. Then the arm's fact is
/// the labels the subject admits, plus `null` when the subject admits it and a label
/// equals it (`null == 0` for ints, `null == false` for bools; `null == 1` and
/// `null == true` are false). A string subject (`"1" == "01"`), a float (`1.0 == 1`),
/// mixed-kind labels and a string label on an int (`1 == " 1"`) all decline, as does a
/// subject with a `Union` fact, an array, or no fact at all.
fn loose_arm_fact(subject: Option<&Fact>, labels: Vec<Val>) -> Option<Fact> {
    let subject = subject?;
    let base = match subject {
        Fact::Singleton(v) => v.base()?,
        Fact::OneOf(vs) => {
            let mut bases = vs.iter().filter_map(Val::base);
            let first = bases.next()?;
            if bases.any(|b| b != first)
                || vs.iter().any(|v| v.base().is_none() && *v != Val::Null)
            {
                return None;
            }
            first
        }
        Fact::Refined { base, .. } | Fact::General { base, .. } => *base,
        Fact::Union { .. } | Fact::Shape { .. } => return None,
    };
    // The one label `null` is loosely equal to, for the subject's kind.
    let null_label = match base {
        Base::Int => Val::Int(0),
        Base::Bool => Val::Bool(false),
        Base::Float | Base::String => return None,
    };
    if labels.iter().any(|l| l.base() != Some(base)) {
        return None;
    }
    let keeps_null = subject.admits(&Val::Null) && labels.contains(&null_label);
    let mut arm: Vec<Val> = labels.into_iter().filter(|l| subject.admits(l)).collect();
    if arm.is_empty() {
        return None;
    }
    if keeps_null {
        arm.push(Val::Null);
    }
    Fact::from_vals(arm)
}

/// Refine the subject's enum-case identity inside a matched arm (issue #433):
/// the arm-lane twin of [`refine_match_arm`], for the one identity
/// [`refine_match_arm`] cannot carry — an enum case is an object and has no
/// [`Val`], exactly the reason [`subtract_no_match_path`] gives for reading the
/// arm lane there too. Reuses [`apply_class_narrowing`]'s own positive-polarity
/// `Subtrahend::EnumCase` subtraction (the `$s === Suit::Hearts` guard's own
/// mechanism), so a matched arm and a taken guard branch narrow the same way
/// through the same call.
///
/// Only a **single-condition** arm narrows: `case Hearts, Spades => …` is a
/// disjunction ("is Hearts OR Spades") no single subtraction call spells, so a
/// multi-condition arm is left unrefined — the conservative direction every
/// unrepresentable shape takes (ADR-0002), matching [`refine_match_arm`]'s own
/// per-operand `return` on the first condition it cannot carry.
fn refine_match_arm_enum_case(
    w: &WalkCx,
    subject: &CondOperand,
    conditions: &[CondOperand],
    loose: bool,
    store: &mut Store,
) {
    if loose {
        return;
    }
    let CondOperand::Var(name) = subject else { return };
    let [CondOperand::ClassConst(sc, case)] = conditions else { return };
    let Some(enum_fqn) = w.cx.resolve_enum_case(sc, case, w.enclosing_class) else { return };
    let oracle = ProjectIsa { cx: w.cx };
    subtract_contract_lane(
        store,
        name,
        &normalize::Subtrahend::EnumCase { enum_fqn, case: case.clone(), polarity: true },
        &oracle,
    );
}

/// Subtract every arm's conditions from the subject on the **no-match path**
/// (issue #439): the `default` body, and the fall-through of a `default`-less
/// `switch`. Reaching it means each arm was tried and each failed, so the path
/// carries the conjunction of the negated conditions — exactly the negated-guard
/// path an `elseif` chain has modelled since ADR-0031, and the one path
/// `walk_match` refined with nothing.
///
/// Because it is a **conjunction** of negations, each condition is subtracted on
/// its own: an arm mixing a subtractable literal with an unrepresentable operand
/// still contributes the literal. That is the mirror image of [`refine_match_arm`],
/// where the arm's conditions are a *disjunction* and one unrepresentable operand
/// therefore voids the whole arm's positive refinement.
///
/// Both ADR-0052 carriers are subtracted, through the machinery the guard path
/// already uses — no parallel mechanism:
///
/// * the **value lane**, via [`Refine::NotNull`] / [`Refine::Exclude`] at the
///   `Verified` stratum (a runtime comparison decided this path);
/// * the **arm lane**, via [`normalize::Subtrahend::Null`] /
///   [`normalize::Subtrahend::Value`], plus [`normalize::Subtrahend::EnumCase`] for
///   a `Enum::Case` arm condition — the one subtrahend the value lane cannot carry,
///   since an enum case is an object and has no [`Val`] (ADR-0052's 2026-08-18
///   note).
///
/// A condition whose subtraction is inexpressible subtracts nothing and leaves the
/// lane as wide as it arrived — the conservative direction every other guard takes
/// (ADR-0002).
///
/// # The residue is evidence only when EVERY condition landed
///
/// ADR-0088 §4's proven-narrowing rule reads [`Store::narrowed`] before it treats a
/// non-empty residue as reachability, because an untouched lane and a narrowed one
/// look alike. A `match` is a whole chain of subtractions at once, and the mark is
/// one bit per variable, so a chain where *some* conditions landed and others did
/// not would set it and hand a consumer a residue that is ignorance about the arms
/// it could not model. `match ($b) { null => …, true => …, false => … }` over a
/// `?bool` is the measured shape: the `null` arm dies, neither bool literal covers
/// the general `bool` arm, and the residue reads `bool` on a chain that is in fact
/// exhaustive. So the mark survives this construct only when every condition's
/// subtraction demonstrably landed — one that did not voids the evidence for the
/// whole no-match path, exactly as one unrepresentable arm condition voids the
/// construct's structuring. The narrowing itself is kept either way; it is only the
/// *claim* that is withheld.
///
/// Clearing the mark is not enough on its own, because a guard *before* the
/// construct may have set it, and that mark has to survive here for the code after
/// a `switch`. So the function also returns whether every condition landed, and a
/// default-less `match` asks that before it reports a missing case. Without it,
/// `if ($s instanceof Suit) { match ($s) { …, $clubs => 3 } }` reported the case a
/// variable arm covers as an uncovered `\UnhandledMatchError`, because the earlier
/// guard's mark stood in for this construct's evidence (the same with a class
/// constant arm, or after `$s === null`).
///
/// # `switch` subtracts the same set, and its residue is never evidence
///
/// A `switch` compares loosely, so its no-match path proves `$s != c`, which
/// **implies** `$s !== c` (identity implies loose equality, so the failure of the
/// loose test carries the failure of the strict one). Subtracting the exact literal
/// is therefore sound for `switch` too — the same one-directional reading
/// [`collect_cmp_refine`] already applies to the failing branch of `$x == null`
/// (issue #391).
///
/// What does not carry over is the *converse*: `case 0` also consumes `"0"`,
/// `false` and `0.0`, and the loose-equal set of a literal is infinite, so it has
/// no finite subtrahend spelling. A `switch`'s modelled residue is therefore only
/// an **over-approximation** of what actually reaches the no-match path, where a
/// `match`'s is exact. That asymmetry decides what may be read off it: an *empty*
/// residue still proves emptiness (an over-approximation that is empty leaves
/// nothing underneath), but a *non-empty* one proves nothing, because the values it
/// still holds may be precisely the ones a loose comparison already consumed. So a
/// `switch` subtraction leaves the mark unset unconditionally. Silence is bought; a
/// finding is not.
///
/// [`collect_cmp_refine`]: crate::refine::collect_cmp_refine
fn subtract_no_match_path(
    w: &WalkCx,
    subject: &CondOperand,
    arms: &[MatchArmT],
    loose: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> bool {
    let CondOperand::Var(name) = subject else { return false };
    let oracle = ProjectIsa { cx: w.cx };
    // The mark an earlier guard on this path already set is this construct's to
    // keep, never to earn: only what happens below is judged.
    let was_narrowed = store.contract_narrowed(name);
    let mut every_condition_landed = true;
    for cond in arms.iter().flat_map(|a| a.conditions.iter()) {
        let landed = match cond {
            CondOperand::Literal(lit) => match val_of(lit) {
                Some(val) => {
                    let (refine, sub) = if matches!(val, Val::Null) {
                        (Refine::NotNull(name.clone()), normalize::Subtrahend::Null)
                    } else {
                        (
                            Refine::Exclude(name.clone(), val.clone()),
                            normalize::Subtrahend::Value(val),
                        )
                    };
                    apply_refinements(&[refine], env, store, Stratum::Verified);
                    subtract_contract_lane(store, name, &sub, &oracle)
                }
                None => false,
            },
            // An enum-case arm. The absence discipline decides whether the case
            // resolves at all; one that does not subtracts nothing, so no chain can
            // claim an exhaustion over a case set the declaration never proved.
            CondOperand::ClassConst(sc, case) => {
                match w.cx.resolve_enum_case(sc, case, w.enclosing_class) {
                    Some(enum_fqn) => subtract_contract_lane(
                        store,
                        name,
                        &normalize::Subtrahend::EnumCase {
                            enum_fqn,
                            case: case.clone(),
                            polarity: false,
                        },
                        &oracle,
                    ),
                    None => false,
                }
            }
            _ => false,
        };
        every_condition_landed &= landed;
    }
    if (loose || !every_condition_landed) && !was_narrowed {
        store.narrowed.remove(name);
    }
    every_condition_landed
}
