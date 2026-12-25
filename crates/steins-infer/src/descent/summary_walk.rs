//! The **summary-only walk** (ADR-0057 §3 T2, ADR-0109 §6, issue #1174): the descent of a
//! call that hands its callee nothing.
//!
//! `makeUser()` passes no argument, so its body is walked under its defaults alone. What
//! that walk would report, the callee's own scope pass already reports; its findings are
//! discarded, and only its [`ReturnSummary`] comes back, to rebind the caller as a
//! one-argument call's does.
//!
//! # Which calls walk
//!
//! A call that reaches [`descend`] walks here when it hands the callee nothing: no
//! argument, no capture, no seeded `$this`. Resolution and the dispatch guards are the
//! callers' own, so every row below the first is what they say.
//!
//! | The call | Answer |
//! | --- | --- |
//! | a plain function, a static method, a method behind the `final`/`private` guard, a closure or a first-class callable, every parameter of it with a default the walk reads | walked once |
//! | a method on a receiver of proven class | not this walk: the receiver is seeded, so it descends as before |
//! | a method that may be overridden, abstract, or an interface's; `static::`; a name declared twice; a method PHP does not run from there ([`crate::dispatch`]) | resolves to no body |
//! | an argument that does not resolve | none, as before: its parameter would be read as its declared type, which names arms the argument may not have |
//! | a parameter without a default, wherever it stands in the list | none: PHP never enters the body |
//! | a default the lowering keeps no value of: a constant, an enum case, `new` | none: read as unknown, it would name both arms of a test PHP decides |
//! | a method that is not public, from a closure or a trait method, whose class the walk cannot name; and inside a walk, from there | none: a magic method may answer instead (`crate::dispatch`) |
//! | a callee declared `: void` or `: never` | none, and no walk: there is no result to read |
//! | named or unpacked arguments | none, as for any call that carries them |
//!
//! Each parameter holds its default, a variadic one the empty array, and the defaults are
//! part of the key: `get()` over `get($key = null)` takes the branch PHP takes. So a body
//! that asks for its argument count, which no parameter holds, is not walked.
//!
//! # What the callee returns
//!
//! The summary is [`join_summary`]'s, under every refusal it states. The rows that decide
//! whether a result is used:
//!
//! | The body returns | The caller gets |
//! | --- | --- |
//! | `new C`, a local holding one, another factory's result | that object, with its exactness |
//! | the same, handed to anything else as well | its class; a property only if `readonly` |
//! | a literal or a value the walk proved, on every path | the joined value |
//! | a static or global variable, a reference | nothing: such a body is poisoned |
//! | a static property, `static::make()`, `new static`, an unresolved call, time, randomness | nothing: the exit has no fact |
//! | an object on one path and `null` on another | nothing |
//! | `$this`, or a parameter's object | nothing: the caller holds it under another name |
//! | nothing (a generator) | nothing |
//! | anything, where a call in the body passes too few arguments | nothing (`short_call`) |
//! | a value the native return type converts or refuses | what `return_boundary` leaves of it |
//!
//! # One walk per callee
//!
//! [`SummaryWalks`] keeps the answers for one file's walk. A summary depends on more than
//! the callee: a chain that meets [`MAX_BINDING_DEPTH`] or a callee already on the stack is
//! cut there. Which answer a call gets must not depend on what the file asked before it, so
//! an answer is kept only for the calls that would reach the same one:
//!
//! | The walk met | Kept for |
//! | --- | --- |
//! | no cut | every depth its deepest descent still fits under |
//! | the depth bound | the depth it began at |
//! | a callee it was itself reached from | the rest of the call tree in progress |
//!
//! # A fresh tree inside a live one
//!
//! A fold's argument and a returned expression resolve their calls with no [`Descent`]
//! threaded to them, so such a call starts a descent tree of its own, with an empty memo,
//! while the tree it is written in is still open. Several roads read one such call (the
//! fold, the transfer rung, its fact reads), and each goes on to the next as long as none
//! answers: `return strtoupper(strtolower(a1($x)))` asks for `a1($x)` several times, and a
//! chain of `n` such links cost that to the `n`-th power once the bound cut its end.
//!
//! So a tree begun inside another is answered once ([`SummaryWalks::fresh`]) for a key, a
//! gate, a depth and a binding site, and asked again it replays its summary and its
//! findings, which a walk from an empty memo would have made again. The answers end with
//! the outermost tree, except those of a walk that binds nothing. A call tree therefore
//! makes at most one such tree per binding site, key and depth, however many folds a link
//! has; a tree makes one descent per key.
//!
//! [`descend`]: super::descend
//! [`Descent`]: crate::env::Descent

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use steins_syntax::{ArgValue, Param, RetHint, RetHintKind, Scope, Span};

use super::short_call;
use super::summary_join::join_summary;
use crate::MAX_BINDING_DEPTH;
use crate::coerce::coerce_into_param;
use crate::cx::Cx;
use crate::env::{
    BindingKey, Descent, ExitContribution, Known, ReturnSummary, Store, Stratum, singleton_fact,
};
use crate::fold::Folder;
use crate::liveness;
use crate::project::Diagnostic;
use crate::walk::{analyze_scope, note_unproven, read_unproven};

thread_local! {
    /// Whether the walk in progress is inside one that binds nothing.
    static SUMMARY_ONLY: Cell<bool> = const { Cell::new(false) };
}

/// Whether the walk in progress is only for a summary ([`summary_walk`]), at any depth.
pub(crate) fn summary_only() -> bool {
    SUMMARY_ONLY.get()
}

/// Restores [`SUMMARY_ONLY`] on drop, a panic's unwind included.
struct SummaryOnly(bool);

impl SummaryOnly {
    fn enter() -> Self {
        Self(SUMMARY_ONLY.replace(true))
    }
}

impl Drop for SummaryOnly {
    fn drop(&mut self) {
        SUMMARY_ONLY.set(self.0);
    }
}

/// A callee a descent is inside of: its file (a closure's name is its offset, which two
/// files share) and its binding key.
pub(super) type Frame = (usize, BindingKey);

/// What a walk was asked.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Question {
    callee: Frame,
    /// Whether the fact-liveness gate was off (ADR-0110 §2.3), under which a body may
    /// answer more.
    gate_off: bool,
    /// What a fresh tree has beyond its key; `None` for a walk that binds nothing.
    entry: Option<Entry>,
    /// Whether a walk that binds nothing asks, and whether what asks had read a method PHP
    /// may not run: both change what the walk says (`crate::dispatch`).
    unproven: (bool, bool),
}

impl Question {
    fn new(callee: Frame, entry: Option<Entry>) -> Self {
        let unproven = match entry {
            Some(_) => (summary_only(), read_unproven()),
            None => (true, false),
        };
        Self { callee, gate_off: liveness::gate_is_off(), entry, unproven }
    }
}

/// What the findings and the store of a fresh tree say that its key does not.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Entry {
    /// The binding site its findings name.
    pub(super) provenance: String,
    /// Whether the seeded `$this` is reachable from elsewhere.
    pub(super) this_escaped: Option<bool>,
}

/// The answers of the summary-only walks one file's walk has made.
#[derive(Default)]
pub(crate) struct SummaryWalks(RefCell<Walks>);

#[derive(Default)]
struct Walks {
    /// Every descent in progress, outermost first.
    open: Vec<Frame>,
    /// The answers of the walks that bind nothing, good for the file.
    kept: HashMap<Question, Vec<Kept>>,
    /// Those of fresh trees, good until the outermost tree ends.
    fresh: HashMap<Question, Vec<Kept>>,
    /// The answers an outer open descent cut, good only until the tree ends.
    tree: HashMap<Question, Answer>,
    reach: Reach,
}

#[derive(Clone)]
struct Answer {
    summary: Option<ReturnSummary>,
    /// What a fresh tree reported. A walk that binds nothing reports nothing.
    findings: Vec<Diagnostic>,
    /// Whether the gate forgot a fact in the walk, which a replay has to say again.
    forgot: bool,
    /// Whether the walk had read a method PHP may not run.
    read_unproven: bool,
    /// Whether it made a call PHP throws at (`short_call`).
    short: bool,
}

struct Kept {
    /// The depths this answers for.
    from: usize,
    to: usize,
    /// How many descents below the callee the walk went.
    height: usize,
    /// Whether it answers for one depth because something cut it there.
    cut: bool,
    answer: Answer,
}

/// How far the walk in progress has gone, and what cut it.
#[derive(Clone, Copy)]
struct Reach {
    deepest: usize,
    /// Whether the walk answers for no depth but its own.
    cut: bool,
    /// The outermost open descent a refused recursion named.
    lowest: usize,
}

impl Default for Reach {
    fn default() -> Self {
        Self { deepest: 0, cut: false, lowest: usize::MAX }
    }
}

impl Reach {
    fn absorb(&mut self, inner: Self) {
        self.deepest = self.deepest.max(inner.deepest);
        self.cut |= inner.cut;
        self.lowest = self.lowest.min(inner.lowest);
    }
}

impl SummaryWalks {
    /// The depth a descent that no other is threaded to begins at. A fold's argument and a
    /// returned expression resolve their calls from no descent even inside one, so what is
    /// open here is what bounds them.
    pub(super) fn next_depth(&self) -> usize {
        self.0.borrow().open.len() + 1
    }

    /// Whether a descent into `callee` at `depth` may go on: it is within the bound, and
    /// the callee is not open already. The first of a call tree starts the tree.
    pub(super) fn may_open(&self, callee: &Frame, depth: usize) -> bool {
        let mut walks = self.0.borrow_mut();
        if walks.open.is_empty() {
            walks.tree.clear();
            walks.fresh.clear();
            walks.reach = Reach::default();
        }
        if depth > MAX_BINDING_DEPTH {
            walks.reach.cut = true;
            return false;
        }
        walks.reach.deepest = walks.reach.deepest.max(depth);
        if let Some(position) = walks.open.iter().position(|f| f == callee) {
            walks.reach.lowest = walks.reach.lowest.min(position);
            return false;
        }
        true
    }

    /// Hold `callee` open for the length of `walk`.
    pub(super) fn within<R>(&self, callee: Frame, walk: impl FnOnce() -> R) -> R {
        self.0.borrow_mut().open.push(callee);
        let answer = walk();
        self.0.borrow_mut().open.pop();
        answer
    }

    /// Whether a tree is in progress, so that one begun now is inside it.
    pub(super) fn in_a_tree(&self) -> bool {
        !self.0.borrow().open.is_empty()
    }

    /// The answer of a fresh tree inside a live one: `walk` made once, with a sink of its
    /// own, and replayed into `out` whenever it is asked again.
    pub(super) fn fresh(
        &self,
        callee: Frame,
        entry: Entry,
        depth: usize,
        out: &mut Vec<Diagnostic>,
        walk: impl FnOnce(&mut Vec<Diagnostic>) -> Option<ReturnSummary>,
    ) -> Option<ReturnSummary> {
        self.answer(Question::new(callee, Some(entry)), depth, out, walk)
    }

    /// Recall the answer to `question`, or make it with `walk` and keep it. The findings are
    /// `out`'s either way.
    fn answer(
        &self,
        question: Question,
        depth: usize,
        out: &mut Vec<Diagnostic>,
        walk: impl FnOnce(&mut Vec<Diagnostic>) -> Option<ReturnSummary>,
    ) -> Option<ReturnSummary> {
        let answer = self.recall(&question, depth).unwrap_or_else(|| {
            let (outer, position) = self.enter();
            let mut findings = Vec::new();
            let ((summary, forgot), short) = short_call::watched(|| {
                self.within(question.callee.clone(), || {
                    liveness::watched(|| walk(&mut findings))
                })
            });
            // Such a walk ends at the throw, and what it read past it no caller sees. One that
            // binds a value is read as before, and `short` says what it is worth.
            let summary = summary.filter(|_| !short || question.entry.is_some());
            // A walk that binds nothing reads none; what is noted there is the asker's.
            let read_unproven = question.entry.is_some() && read_unproven();
            let answer = Answer { summary, findings, forgot, read_unproven, short };
            self.leave(question, outer, depth, position, answer.clone());
            answer
        });
        if answer.forgot {
            liveness::note_forgot();
        }
        if answer.read_unproven {
            note_unproven();
        }
        if answer.short {
            short_call::note_short();
        }
        out.extend(answer.findings);
        answer.summary
    }

    fn recall(&self, question: &Question, depth: usize) -> Option<Answer> {
        let mut walks = self.0.borrow_mut();
        let Walks { kept, fresh, tree, reach, .. } = &mut *walks;
        let found = (if question.entry.is_none() { kept } else { fresh })
            .get(question)
            .and_then(|all| all.iter().find(|k| (k.from..=k.to).contains(&depth)));
        if let Some(k) = found {
            reach.deepest = reach.deepest.max(depth + k.height);
            reach.cut |= k.cut;
            return Some(k.answer.clone());
        }
        let answer = tree.get(question)?.clone();
        // What cut it may no longer be on the stack: nothing above it may outlive the
        // tree, and the walk that began the tree answers for its own depth.
        reach.lowest = 0;
        reach.cut = true;
        Some(answer)
    }

    fn enter(&self) -> (Reach, usize) {
        let mut walks = self.0.borrow_mut();
        (std::mem::take(&mut walks.reach), walks.open.len())
    }

    /// Keep `answer`, whose walk began at `depth` inside `position` open descents.
    fn leave(&self, question: Question, outer: Reach, depth: usize, position: usize, answer: Answer) {
        let mut walks = self.0.borrow_mut();
        let own = std::mem::replace(&mut walks.reach, outer);
        walks.reach.absorb(own);
        if own.lowest < position {
            walks.tree.insert(question, answer);
            return;
        }
        let height = own.deepest.max(depth) - depth;
        let (from, to) = if own.cut { (depth, depth) } else { (1, MAX_BINDING_DEPTH - height) };
        let Walks { kept, fresh, .. } = &mut *walks;
        let all = if question.entry.is_none() { kept } else { fresh };
        all.entry(question).or_default().push(Kept { from, to, height, cut: own.cut, answer });
    }
}

/// What of a returned object the caller may hold as its own copy, by whether the walk saw
/// it reached from anywhere but the `return`:
///
/// * it did not: the object is the caller's alone, and crosses whole;
/// * it did, and its class is proven: the body made it and stored it too. The class stands.
///   A property written there may be written again through the other holder, so only a
///   `readonly` one crosses, as in [`crate::heap::copy_for_descent`];
/// * it did, and its class is a lower bound: it is a parameter's object or `$this`, which
///   the caller holds under another name. A copy of it would go on answering for a property
///   the caller then writes through that name, so nothing crosses.
fn without_shared_object(mut summary: ReturnSummary) -> Option<ReturnSummary> {
    if let Some(h) = summary.heap.as_mut().filter(|h| h.obj.escaped) {
        if h.obj.class_exact {
            let readonly = &h.obj.readonly;
            h.obj.props.retain(|name, _| readonly.contains(name));
        } else {
            summary.heap = None;
        }
    }
    (summary.value.is_some() || summary.heap.is_some()).then_some(summary)
}

/// The parameters of `callee` as a call of `args` arguments that binds none of them leaves
/// them, or `None` where the walk would not be PHP's (the table's last rows). A call that
/// passes anything is refused: nothing here says what the argument holds, and its
/// parameter's declared type names arms the argument may not have.
pub(super) fn defaults(
    cx: &Cx,
    callee: &Scope,
    params: &[Param],
    args: usize,
) -> Option<Vec<(String, ArgValue, Stratum)>> {
    if matches!(callee.ret_hint, Some(RetHint { kind: RetHintKind::Void | RetHintKind::Never, .. })) {
        return None;
    }
    if args > 0 {
        return None;
    }
    // One parameter without a default makes every one before it required, so with no
    // argument at all any such parameter refuses the call.
    params.iter().map(|p| Some((p.name.clone(), default_of(cx, p)?, Stratum::Verified))).collect()
}

/// What an omitted `p` holds: its default as its type admits it, a variadic's empty array.
/// `None` where it has none, or one the walk cannot read.
fn default_of(cx: &Cx, p: &Param) -> Option<ArgValue> {
    if p.variadic {
        return Some(ArgValue::Array(Vec::new()));
    }
    let default = p.default.as_ref()?;
    let held = match &p.ty {
        // A `null` default is admitted whatever the hint says.
        Some(ty) if !matches!(default, ArgValue::Null) => coerce_into_param(cx, ty, default)?,
        _ => default.clone(),
    };
    singleton_fact(&held).is_some().then_some(held)
}

/// Whether the body says a name that reads how many arguments it was given. The walk holds
/// no such count, and an unknown one names both arms of a test PHP decides.
fn counts_its_arguments(cx: &Cx, scope: &Scope) -> bool {
    let (Some(first), Some(last)) = (scope.stmts.first(), scope.stmts.last()) else { return false };
    let body = Span { start: first.span.start, end: last.span.end };
    cx.tree().text_at(body).is_none_or(|text| {
        let text = text.to_ascii_lowercase();
        text.contains("func_num_args") || text.contains("func_get_arg")
    })
}

/// Walk the callee for its summary alone, or recall what a walk of it answered.
#[allow(clippy::too_many_arguments)]
pub(super) fn summary_walk(
    cx: &Cx,
    walks: &SummaryWalks,
    folder: &mut dyn Folder,
    callee_scope: &Scope,
    callee: Frame,
    env: HashMap<String, Known>,
    this_exact: Option<String>,
    provenance: &str,
    depth: usize,
    descent: Option<&mut Descent<'_>>,
) -> Option<ReturnSummary> {
    let question = Question::new(callee, None);
    let key = question.callee.1.clone();
    walks.answer(question, depth, &mut Vec::new(), |_| {
        if counts_its_arguments(cx, callee_scope) {
            return None;
        }
        let _only = SummaryOnly::enter();
        let mut own_stack = Vec::new();
        let stack = descent.map_or(&mut own_stack, |d| &mut *d.stack);
        stack.push(key);
        // A memo of its own: a descent made here reports nothing, so it must not stand for
        // one the caller's walk makes, whose findings a hit would not raise again.
        let mut memo = HashMap::new();
        let (mut exits, mut discarded): (Vec<ExitContribution>, _) = (Vec::new(), Vec::new());
        let child = Descent { provenance, depth, stack: &mut *stack, memo: &mut memo };
        analyze_scope(
            cx,
            folder,
            callee_scope,
            env,
            Store::default(),
            this_exact,
            Some(child),
            None,
            None,
            None,
            Some(&mut exits),
            None,
            &mut discarded,
        );
        stack.pop();
        join_summary(cx, callee_scope, &exits, &[]).and_then(without_shared_object)
    })
}
