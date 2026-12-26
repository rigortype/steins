//! Structured loops (ADR-0027 amendment, issues #649 to #653): the env a `while`,
//! `for`, `foreach` or `do`-`while` hands its body and the one it leaves for its
//! fall-through, the `foreach` target binding, the header's negation at the exit,
//! and the body walks.

use std::collections::HashMap;

use steins_domain::Certainty;
use steins_syntax::{CondExpr, CondOperand, Header, Stmt, StmtKind};

use crate::fold::Folder;
use crate::annotate::LineFact;
use crate::branch::{apply_cond_side, forget_in_branch, unmodelled_tests};
use crate::cond::eval_cond;
use crate::condition_point::{self, Before, SideEntry, is_guarded, mark_guarded};
use crate::env::{Descent, EscapeRecorder, Known, Store};
use crate::foreach_bind::element_binding;
use crate::header_reads::check_header;
use crate::liveness;
use crate::project::Diagnostic;
use crate::undecided_exit::header_may_leave;
use crate::walk::{Flow, WalkCx, push_hidden_exit_floor, walk_trace};

/// Walk one structured loop statement, a `while`, `for`, `foreach` or `do`-`while`
/// ([`walk_trace`]'s step 2 hands over exactly those four), and answer whether the
/// code after it is reachable.
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_loop(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    guarded: bool,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    // Whether any iteration may rewrite an exposed name (ADR-0110): then none keeps its
    // entry fact, in the body or after the loop.
    let foreign = liveness::enter_construct(w, folder, stmt, env, store);
    if foreign {
        liveness::forget_exposed(None, env, store);
    }
    match &stmt.kind {
        // A structured `while` (ADR-0027 amendment, issues #649, #653 and #651).
        // Two envs from the same starting one, neither able to see the other,
        // and nothing the body computes reaches either. The body's ENTRY keeps
        // what the loop cannot change and is narrowed by the header. The
        // FALL-THROUGH keeps the same `reads` for the same reason (#651's
        // second half) and is narrowed by the header's NEGATION when no jump
        // can leave the body — the loop was then left by a failing test of the
        // value this env holds. Both narrowings are applied after the
        // forgetting; see `apply_loop_exit_negation` for why that order is what
        // makes the exit one sound.
        StmtKind::While { cond, head, body, break_free, writes, reads, poisons, may_return } => {
            let mut benv = env.clone();
            let mut bstore = store.clone();
            loop_entry_forget(writes, reads, &[], *poisons, &mut benv, &mut bstore);
            loop_fallthrough_forget(w, writes, reads, *poisons, *may_return, env, store);
            let left = apply_loop_exit_negation(w, folder, (cond, head), *break_free, env, store);
            let swept = BodyMark::start(w);
            let header = (cond, head);
            let (verdict, _) =
                walk_while_body(w, folder, header, body, benv, bstore, descent, facts, out);
            sweep_after_body(w, swept, store);
            left.enter(w, verdict, env, store);
            loop_flow(*break_free, verdict)
        }
        // A structured `for` (issue #650). The `while` arm above plus its two
        // extra clauses: `init` is WALKED — it runs once, here, in the env as it
        // stands, so its findings are a top-level statement's and its bindings
        // are what the header reads — and `carried` names the part of `writes`
        // that survives the entry forgetting because only `init` wrote it. The
        // increments are not walked: they run in the body's exit env, which this
        // construct discards.
        StmtKind::For {
            init,
            cond,
            head,
            step,
            body,
            carried,
            break_free,
            writes,
            reads,
            poisons,
            may_return,
        } => {
            let mut benv = env.clone();
            let mut bstore = store.clone();
            // Read before `init`: it runs on every path, into the body's env only.
            let swept = BodyMark::start(w);
            let _ =
                walk_trace(w, folder, init, &mut benv, &mut bstore, descent, facts, guarded, out);
            loop_entry_forget(writes, reads, carried, *poisons, &mut benv, &mut bstore);
            if foreign {
                // What `init` bound is an entry fact too.
                liveness::forget_exposed(None, &mut benv, &mut bstore);
            }
            loop_fallthrough_forget(w, writes, reads, *poisons, *may_return, env, store);
            let left = apply_loop_exit_negation(w, folder, (cond, head), *break_free, env, store);
            // The step runs after an iteration completes, in an env the walk does not
            // hold: its positions are `Conditional`, judged under the loop-head env.
            if header_may_leave(w, step, env, store) {
                w.path_exits.set(w.path_exits.get() + 1);
            }
            let step_env = step.eval.is_some().then(|| (benv.clone(), bstore.clone()));
            let (verdict, body_flow) =
                walk_while_body(w, folder, (cond, head), body, benv, bstore, descent, facts, out);
            if let (Some((senv, sstore)), Some(Flow::FellThrough)) = (step_env, body_flow) {
                check_header(w, folder, step, &senv, &sstore, descent, out.len(), out);
            }
            sweep_after_body(w, swept, store);
            left.enter(w, verdict, env, store);
            loop_flow(*break_free, verdict)
        }
        // A structured `foreach` (issues #650 and #652): the same entry env, with
        // no header to narrow it — a `foreach` header binds rather than tests —
        // and then the binding it DOES perform, applied to that env. The order is
        // the soundness: `$k`/`$v` are ordinary writes, so the entry forgetting
        // drops them first and the element fact is put back afterwards, from the
        // subject as the entry env holds it. A body that reassigns `$v` therefore
        // cannot reach the next entry through it.
        StmtKind::Foreach { .. } => {
            walk_foreach(w, folder, stmt, env, store, descent, facts, out);
            Flow::FellThrough
        }
        // A structured `do`-`while` (issues #650 and #651): the condition
        // applied to the EXIT and to nothing else. The first iteration runs
        // before the condition is ever evaluated, so narrowing the entry by it
        // would state a fact that has not been tested yet and reading it as
        // false would skip a body that always runs — which is why the entry
        // takes `walk_loop_body`, the half of the `while` rule that is not the
        // header. The fall-through is the opposite case and needs no exception:
        // the condition is evaluated immediately before it, exactly as a
        // `while`'s is. Reachability is `do_while_flow`'s (issue #679).
        StmtKind::DoWhile {
            cond,
            head,
            body,
            break_free,
            continue_free,
            writes,
            reads,
            poisons,
            may_return,
        } => {
            let mut benv = env.clone();
            let mut bstore = store.clone();
            loop_entry_forget(writes, reads, &[], *poisons, &mut benv, &mut bstore);
            loop_fallthrough_forget(w, writes, reads, *poisons, *may_return, env, store);
            let left = apply_loop_exit_negation(w, folder, (cond, head), *break_free, env, store);
            let swept = BodyMark::start(w);
            // The condition runs after an iteration completes: `Conditional`, judged under
            // the loop-head env, and only when an iteration can complete or `continue`.
            let head_env = head.eval.is_some().then(|| (benv.clone(), bstore.clone()));
            // The first iteration is unconditional and the ones after it are not; a header
            // PHP decides alone (`while (false)`) leaves only the first.
            let verdict = match cond {
                CondExpr::Truthy(CondOperand::Literal(_)) => {
                    eval_cond(w, folder, cond, &benv, &bstore, w.scope.poisoned)
                }
                _ => Certainty::Maybe,
            };
            if verdict == Certainty::Maybe {
                condition_point::mark_all(&mut benv, &mut bstore);
            }
            if header_may_leave(w, head, env, store) {
                w.path_exits.set(w.path_exits.get() + 1);
            }
            let body_flow = walk_loop_body(w, folder, body, benv, bstore, descent, facts, out);
            if let Some((henv, hstore)) = head_env
                && (body_flow == Flow::FellThrough || !*continue_free)
            {
                check_header(w, folder, head, &henv, &hstore, descent, out.len(), out);
            }
            sweep_after_body(w, swept, store);
            left.enter(w, verdict, env, store);
            do_while_flow(*break_free && *continue_free, body_flow)
        }
        _ => unreachable!("walk_trace hands walk_loop the four loop kinds only"),
    }
}

/// The `foreach` arm of [`walk_loop`], whose successor is always reachable.
#[allow(clippy::too_many_arguments)]
fn walk_foreach(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) {
    let StmtKind::Foreach {
        subject,
        head,
        key_var,
        value_var,
        by_ref,
        body,
        writes,
        reads,
        poisons,
        may_return,
    } = &stmt.kind
    else {
        unreachable!("walk_loop hands walk_foreach the `foreach` kind only");
    };
    // The subject is evaluated once, in the env the loop is entered with.
    let run = liveness::enter_header(w, folder, Some(head), None, env, store);
    if header_may_leave(w, head, env, store) {
        condition_point::pass_exit(w, env, store);
    }
    check_header(w, folder, head, env, store, descent, out.len(), out);
    // An object iterated over may hand itself to the value variable (an
    // iterator yielding `$this`), a name the store does not bind (issue
    // #1048).
    if let Some(subject) = subject.as_deref()
        && store.is_object(subject)
    {
        store.mark_escaped(subject);
    }
    run.leave_header(env, store);
    let mut benv = env.clone();
    let mut bstore = store.clone();
    loop_entry_forget(writes, reads, &[], *poisons, &mut benv, &mut bstore);
    // Zero iterations are possible, so the body starts at a condition point; the
    // elements are the subject's, and carry its mark.
    let before = Before::read(w, &benv, &bstore);
    let guarded = subject.as_deref().is_some_and(|s| is_guarded(s, &benv, &bstore));
    condition_point::mark_all(&mut benv, &mut bstore);
    bind_foreach_targets(
        w,
        stmt,
        subject.as_deref(),
        key_var.as_deref(),
        value_var.as_deref(),
        *by_ref,
        guarded,
        &mut benv,
        &mut bstore,
    );
    for name in key_var.iter().chain(value_var) {
        mark_guarded(guarded, name, &mut benv, &mut bstore);
    }
    loop_fallthrough_forget(w, writes, reads, *poisons, *may_return, env, store);
    let swept = BodyMark::start(w);
    let _ = walk_loop_body(w, folder, body, benv, bstore, descent, facts, out);
    sweep_after_body(w, swept, store);
    if before.left(w) {
        condition_point::mark_all(env, store);
    }
}

/// What a `while` or `for` does to the code after it, given the header's verdict on
/// the entry env (issue #651). That env holds at every header evaluation, so a
/// `Yes` there is a `Yes` at all of them: no test ever fails, and with no jump able
/// to leave the body either, the successor is unreachable — `while (true) { …;
/// return; }` is the `if (true) { return; }` twin `walk_if` already terminates.
/// Anything less than that pair falls through: an undecided header may fail, and a
/// `break` leaves without failing it. A `do`-`while` is not this question: its
/// reachability is the body's ([`do_while_flow`]).
fn loop_flow(break_free: bool, verdict: Certainty) -> Flow {
    if break_free && verdict == Certainty::Yes { Flow::Terminated } else { Flow::FellThrough }
}

/// What a `do`-`while` does to the code after it (issue #679): its body runs at
/// least once, so a body that terminates on every path decides the successor.
///
/// The header's verdict is deliberately not consulted, unlike [`loop_flow`]'s: a
/// `do { … } while (true);` falls through here. The writes sets name a
/// `$GLOBALS['go']` write as a write of `go` (issue #902), but the entry env can
/// still miss a write that reaches a tested name through an alias they cannot name
/// (an include, a callee), so a `Yes` on it would silence a successor PHP does
/// reach. Reading the header once the sets are trusted is a precision follow-up.
///
/// The body needs a jump gate. `body_flow` counts a `break` or `continue` as
/// terminating its path — it leaves the block it is written in — but a `break` of
/// this loop lands on the successor and a `continue` of it lands on the condition,
/// which may fail. `jumps_stay_inside` is `break_free && continue_free`: no jump
/// targets this loop or leaves it, so every jump the body walk stopped at belongs to
/// a nested construct whose own walk already answered for it, however many levels
/// it climbs inside the body (ADR-0103). What is left is `return`, `throw`, `exit`
/// and a `never` call, none of which comes back.
fn do_while_flow(jumps_stay_inside: bool, body_flow: Flow) -> Flow {
    if jumps_stay_inside && body_flow == Flow::Terminated {
        Flow::Terminated
    } else {
        Flow::FellThrough
    }
}

/// What [`sweep_after_body`] compares a loop body's walk against: the sweep count
/// before it and the escapes recorded during it.
struct BodyMark {
    swept: u64,
    escapes: EscapeRecorder,
}

impl BodyMark {
    fn start(w: &WalkCx) -> Self {
        BodyMark { swept: w.heap_sweeps.get(), escapes: EscapeRecorder::start() }
    }
}

/// What a loop body's walk did to the escaped heap, applied to the fall-through
/// (issue #1048). The fall-through is built from the write sets before the body is
/// walked and nothing the body computes reaches it, so a sweep the body made — an
/// unknown call, a write through an unresolved name, a barrier, on any path
/// including one that `break`s — would otherwise leave the escaped objects' facts
/// standing after the loop. `mark.swept` is [`WalkCx::heap_sweeps`] read before the body
/// walk; a change means some statement of the body swept, and the fall-through
/// takes the same sweep, `$this` included where it is the unescaped one the call
/// sweep also clears.
///
/// The escapes travel the same way, first: an object the body handed to a closure
/// or an array on any path is escaped after the loop too, and so swept with the
/// rest when the body also swept.
fn sweep_after_body(w: &WalkCx, mark: BodyMark, store: &mut Store) {
    for id in mark.escapes.finish() {
        if let Some(o) = store.heap.get_mut(&id) {
            o.escaped = true;
        }
    }
    if w.heap_sweeps.get() == mark.swept {
        return;
    }
    store.sweep_escaped();
    if store.obj_of("this").is_some_and(|o| !o.escaped) {
        store.sweep_this();
    }
}

/// The env a **structured loop's fall-through** starts in (issue #651) — the same
/// two-set question `forget_construct_sets` answers for an `Opaque`, with the
/// `reads` half decided the other way.
///
/// Forgetting `writes` stays, and for the reason it always had: the by-ref
/// conservatism names everything the body may assign or hand to a call, and any of
/// it may hold something else once the loop is over. Forgetting `reads` was the
/// `Opaque` rule, and its justification is a construct whose control flow the trace
/// does not model — a subtree that reads and branches may have early-returned, so
/// the tail must exclude the value it branched on. A **loop** does not have that
/// shape: a name in `reads` is assigned by nothing in the body and handed to no call
/// in it, so it holds at the fall-through exactly what it held at the construct,
/// under any iteration count including zero. This is [`loop_entry_forget`]'s
/// argument verbatim, and it is as true after the loop as it is inside it.
///
/// Measured, it is what made a `foreach` subject unusable twice: `foreach ($xs as
/// $v) {}` left `$xs` unknown, so a second `foreach` over the same declared subject
/// bound nothing (issue #652's adversarial review). The subject is a read.
///
/// A kept name takes the same [`Store::sweep_object`] the entry gives it, for the
/// same reason: the loop can mutate the object a read name points at even though it
/// cannot rebind the name. `carried` has no counterpart here — a `for`'s `init` is
/// walked into the body's entry env and never into this one, so there is no
/// post-`init` binding at the fall-through to keep.
fn loop_fallthrough_forget(
    w: &WalkCx,
    writes: &[String],
    reads: &[String],
    poisons: bool,
    may_return: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if poisons {
        env.clear();
        store.clear();
    } else {
        for v in writes {
            // The handle a written name held may have been closed by the body
            // through THAT name, and its entry outlives the name for every alias
            // (ADR-0097 §2.4) — the resource half of the read names' sweep below.
            // An object it held escapes the same way: the name still holds it on
            // a zero-trip or last-write-elsewhere path, unresolved (issue #1048).
            store.mark_escaped(v);
            env.remove(v);
            store.unbind(v);
        }
        for v in reads {
            store.sweep_object(v);
        }
    }
    push_hidden_exit_floor(w, may_return);
}

/// The env a structured loop's **body** starts each iteration in (issue #653) —
/// what the loop provably cannot change, which is not what its fall-through keeps.
///
/// The construct's fall-through forgets both ADR-0027 sets, and only the `writes`
/// half of that is right for an entry. `writes` is the by-ref conservatism — every
/// name assigned in the subtree and every name handed to any call in it — so a name
/// in it may hold something else on iteration 2 and has to go. `reads` is everything
/// the subtree merely mentions: nothing in the loop assigns such a name and no call
/// in the loop can rebind it, so its binding is the same on iteration 40 as on
/// iteration 1. Forgetting it is right for the fall-through, where a construct that
/// reads and branches may have early-returned, and wrong here — it is what made a
/// method receiver, which is not an argument, arrive unknown, and what cost the
/// subtractive guards (`!== null`, truthiness) the base they subtract from.
///
/// What a kept name may **not** keep is the mutable state of the object it points
/// at: a method call the body makes writes through a receiver that never enters
/// `writes`, so iteration 2 would otherwise read iteration 1's properties. Every
/// object a kept name refers to therefore takes the sweep an escaping call already
/// performs ([`Store::sweep_object`]) — the class and the readonly props survive it,
/// the rest does not. This is why the rule is not simply "forget less".
///
/// `carried` is the `for` header's one exception (issue #650): a name its `init`
/// writes and its condition, increments and body never write again is written once,
/// before the first iteration, so it holds the same binding at every entry to the
/// body. It is in `writes` — `init` is part of the construct — and is kept anyway,
/// under exactly the argument `reads` is kept under, sweep included. Empty for every
/// other loop form, which has no clause that runs once.
///
/// `poisons` clears everything, exactly as it does for the fall-through: a scope
/// that aliases, `extract`s or `eval`s has no binding worth carrying anywhere.
pub(crate) fn loop_entry_forget(
    writes: &[String],
    reads: &[String],
    carried: &[String],
    poisons: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if poisons {
        env.clear();
        store.clear();
        return;
    }
    for v in writes {
        if carried.contains(v) {
            store.sweep_object(v);
            continue;
        }
        // Iteration 2 may see a handle iteration 1 closed through this name, and
        // an alias outside `writes` still refers to the entry (ADR-0097 §2.4). An
        // object it held escapes: iteration 1 reaches the body still holding it
        // through a name the entry no longer resolves (issue #1048).
        store.mark_escaped(v);
        env.remove(v);
        store.unbind(v);
    }
    for v in reads {
        store.sweep_object(v);
    }
}

/// Bind a `foreach`'s `$k`/`$v` at the body entry from the subject's own element
/// type (issue #652), into the env [`loop_entry_forget`] has just built.
///
/// Applied **after** the forgetting, never instead of it. Both targets are in
/// `writes` — the `foreach`-binding row the write collector has always had — so the
/// forgetting drops them first and this puts back only what the subject supports.
/// That is the whole of the iteration-count-agnosticism: the fact comes from the
/// subject as the entry env holds it, so a body that reassigns `$v` writes into an
/// env this construct discards, and the next entry re-derives from the subject.
///
/// The subject is read from that same entry env, which is why a subject the body
/// rebinds contributes nothing: it is in `writes` too, and is gone by the time this
/// looks for it. A `poisons` scope has an empty env here for the same reason, so
/// the lookup fails and nothing binds.
///
/// **Refusals**, both silent — the target keeps the defined-but-untyped binding the
/// forgetting left it with:
///
/// * `by_ref` (`as &$v`) — the loop writes *through* the subject, and the trace
///   models neither that write nor the alias it installs (issue #677). Typing `$v`
///   from the subject would let iteration 2 read an element iteration 1 overwrote.
/// * a target that is not a plain variable — a destructuring (`as [$a, $b]`) or a
///   property/offset target (`as $this->x`) binds names this statement does not
///   name, so there is nothing to bind and it stays a write alone.
#[allow(clippy::too_many_arguments)]
fn bind_foreach_targets(
    w: &WalkCx,
    stmt: &Stmt,
    subject: Option<&str>,
    key_var: Option<&str>,
    value_var: Option<&str>,
    by_ref: bool,
    guarded: bool,
    benv: &mut HashMap<String, Known>,
    bstore: &mut Store,
) {
    if by_ref {
        return;
    }
    let Some(subject) = subject else { return };
    let binding = element_binding(benv.get(subject), bstore.contract_arms(subject), guarded);
    let line = w.cx.tree().position(stmt.span.start).line;
    // `foreach ($xs as $x => $x)` assigns the key first and the value last, so the
    // name holds the value; binding the key too would leave the env and the arm
    // lane disagreeing about one variable.
    if let Some(name) = key_var
        && key_var != value_var
        && let Some(known) = binding.key_known(line)
    {
        benv.insert(name.to_owned(), known);
    }
    let Some(name) = value_var else { return };
    if let Some(known) = binding.value_known(line) {
        benv.insert(name.to_owned(), known);
    }
    // The declared lane too, and for the one thing the value lane cannot hold: a
    // class element (`array<string, Foo>`) has no `Fact` to be (ADR-0035/0043), so
    // `$v: Foo` exists only as an arm.
    if let Some(arms) = binding.value_arms {
        bstore.contract.insert(name.to_owned(), arms);
    }
}

/// Apply a break-free loop's **negated header** to its fall-through env
/// (issue #651) — the mirror of the entry narrowing, and the same carrier.
///
/// A loop is left in exactly two ways: its condition went false, or a jump left the
/// body. `break_free` is the lowering's answer to whether the second is possible
/// (`StmtKind::While`'s docs carry the rule), and when it is not, the condition was
/// evaluated **false immediately before** the statement that follows — with nothing
/// running in between. That is a stronger position than an `if`'s else-branch, which
/// takes the identical application for the identical reason, so [`apply_cond_side`]
/// is used verbatim at the same strata (ADR-0052 §5: a `Verified` test refines at
/// `Verified`, an `Asserted` envelope at `Asserted`, and nothing launders).
///
/// **It is applied to the post-forget env**, after [`loop_fallthrough_forget`], and
/// that order is the soundness. The loop may have rewritten the very name the header
/// tests, so the negation may not be read as refining what the name held *before*
/// the loop; it refines what it holds *now*, which is precisely the value whose
/// failing test ended the loop. Both halves of that fall out of the order: a name
/// the loop wrote arrives here with its lanes gone, so only a refinement that mints
/// its own fact (`while ($x !== null)` proving `$x === null`) can say anything about
/// it, and a name the loop did not write arrives with its lanes intact, so a
/// subtractive negation (`while ($x instanceof Node)`) has the base it subtracts
/// from. Neither reading can state iteration 1's value as the exit's.
///
/// A `CondExpr::Opaque` — a `for (;;)`, or any header the lowering could not read —
/// refines nothing and needs no gate of its own: it is the same inert value at the
/// exit that it is at the entry.
fn apply_loop_exit_negation(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (cond, head): (&CondExpr, &Header),
    break_free: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> LoopExit {
    if !break_free {
        return LoopExit { before: Before::read(w, env, store), decided: Vec::new() };
    }
    let run = liveness::enter_header(w, folder, Some(head), Some(cond), env, store);
    run.leave_header(env, store);
    let entry = SideEntry::read(w, cond, false, &[], env, store);
    apply_cond_side(w, folder, cond, false, env, store);
    run.forget_narrowed(env, store);
    let decided = entry.decided_names(w, folder, env, store);
    LoopExit { before: entry.into_before(), decided }
}

/// The fall-through of a loop as a condition point (ADR-0109 §2.1), read before the body is
/// walked and marked after it.
struct LoopExit {
    before: Before,
    /// The names the failing header decides, where nothing but its failing ends the loop.
    decided: Vec<String>,
}

impl LoopExit {
    /// Mark the fall-through, given the header's verdict at the loop's entry. A header
    /// decided false never loops, so nothing but an exit in the body stands in the way.
    fn enter(
        &self,
        w: &WalkCx,
        verdict: Certainty,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        match (self.before.left(w), verdict) {
            (true, _) => condition_point::mark_all(env, store),
            (false, Certainty::No) => {}
            (false, _) => self.before.mark_side(&self.decided, env, store),
        }
    }
}

/// Walk a structured `while` body (ADR-0027 amendment, issue #649).
///
/// `benv`/`bstore` are the body's **entry** pair, built by the caller from what the
/// loop provably cannot change (`loop_entry_forget`), and this consumes them: a
/// loop body contributes **findings**, never facts. The body's exit env is
/// discarded, so the code after the loop sees what the construct's own sets left
/// standing, plus the one thing the body did not compute: the negated header, when
/// no jump can leave the body ([`apply_loop_exit_negation`], issue #651).
///
/// The entry env needs no fixpoint. Nothing in it is specific to one iteration —
/// every name the loop can rebind is forgotten in it and the mutable state of every
/// object it still names has been swept — and PHP evaluates the header before
/// **every** entry to the body, the first included, so the true-side application is
/// exactly as sound here as it is on an `if`'s then-branch. A body whose last
/// statement reassigns the subject the header narrowed — the parent-pointer
/// traversal that motivated the slice — is therefore no obstacle: the next
/// iteration's entry re-derives the fact from the header.
///
/// A header the walk decides is false runs its body zero times, so the body is not
/// walked. That reading is taken in the entry env for the same reason the narrowing
/// is: the env holds at every evaluation of the header, so a `No` there is a `No`
/// at all of them. The region is not marked dead: the env-free direct pass reports
/// there today, and withdrawing those findings is a separate judgment from adding
/// these.
#[allow(clippy::too_many_arguments)]
fn walk_while_body(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (cond, head): (&CondExpr, &Header),
    body: &[Stmt],
    mut benv: HashMap<String, Known>,
    mut bstore: Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) -> (Certainty, Option<Flow>) {
    // The verdict is on the ENTRY env, which holds at every header evaluation, so
    // it is the verdict of every test the loop ever makes: `No` skips the body,
    // and `Yes` is what the caller reads as "no failing test can ever leave this
    // loop" (issue #651's reachability half).
    let run =
        liveness::enter_header(w, folder, Some(head), Some(cond), &mut benv, &mut bstore);
    let verdict = eval_cond(w, folder, cond, &benv, &bstore, w.scope.poisoned);
    if header_may_leave(w, head, &benv, &bstore) {
        condition_point::pass_exit(w, &mut benv, &mut bstore);
    }
    // The header's reads, in the same env: it holds at the first evaluation, which runs
    // whatever the verdict (ADR-0104's S4 amendment).
    check_header(w, folder, head, &benv, &bstore, descent, out.len(), out);
    if verdict == Certainty::No {
        return (verdict, None);
    }
    run.leave_header(&mut benv, &mut bstore);
    let untested = unmodelled_tests(w, folder, cond, &benv, &bstore);
    forget_in_branch(&untested, &mut benv, &mut bstore);
    let entry = SideEntry::read(w, cond, true, &[], &benv, &bstore);
    apply_cond_side(w, folder, cond, true, &mut benv, &mut bstore);
    run.forget_narrowed(&mut benv, &mut bstore);
    if verdict == Certainty::Maybe {
        entry.enter(w, folder, &mut benv, &mut bstore);
    }
    let flow = walk_loop_body(w, folder, body, benv, bstore, descent, facts, out);
    (verdict, Some(flow))
}

/// Walk a structured loop body from an entry pair the header has already had its
/// say over — the half of [`walk_while_body`] that is not the header.
///
/// It is also the WHOLE of what a `foreach` and a `do`-`while` get (issue #650),
/// and for opposite reasons. A `foreach` header binds rather than tests, so there is
/// no condition to narrow by. A `do`-`while` has one and may not use it: the body's
/// first iteration runs before it is ever evaluated, so narrowing the entry by it
/// would state an untested fact, and reading it as false would skip a body that runs
/// exactly once. Neither may take the `while` treatment, and neither loses anything
/// else by it.
///
/// It answers the body's own [`Flow`], and only a `do`-`while` reads it (issue
/// #679). A body that terminates on every path terminates an ITERATION, and a
/// `while`, `for` or `foreach` whose condition is not decided may run none at all,
/// so their successor stays reachable either way. A `do`-`while` body runs at least
/// once, so there it decides the successor — under the jump gates
/// [`do_while_flow`] spells out.
#[allow(clippy::too_many_arguments)]
fn walk_loop_body(
    w: &WalkCx,
    folder: &mut dyn Folder,
    body: &[Stmt],
    mut benv: HashMap<String, Known>,
    mut bstore: Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    walk_trace(w, folder, body, &mut benv, &mut bstore, descent, facts, true, out)
}
