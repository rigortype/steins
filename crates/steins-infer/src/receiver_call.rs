//! `e->m(args)`, `e` a call, judged as `$r = e; $r->m(args);` is (ADR-0109 §5, issue #945).
//!
//! The lowering keeps `$r = e;` beside the call ([`ReceiverCall`]). [`Receivers`] runs that
//! statement through the walk on a copy of the env and store, with `$r` a reserved slot, and
//! the call is then judged on `Receiver::Var($r)` against the copy: by the checks of a
//! statement's own call where the written call is the statement's own ([`ReadSet::own`]), and
//! by those of its position otherwise. There is one binding and one set of receiver checks,
//! the assignment's and the variable's, so `e->m()` and the two statements
//! cannot disagree, but where the body tests `e` and the call is not judged at all.
//!
//! # What it changes
//!
//! Findings, and nothing else. The copy is dropped, so no binding, narrowing or forgotten
//! fact reaches the statement that follows; [`aside`] puts back what the walk counts and
//! records outside its env (dead extents, sweeps, exits, allocation numbers, guard seeds,
//! open escape logs). The callee stays `Callee::Dynamic` to every other reader: the effect,
//! purity and throw lanes, the call-edge sweeps, the reachability readers and the value of
//! the call (`$x = e->m()` binds what it bound, `return e->m()` is judged as it was).
//!
//! # The predicate
//!
//! | `e` | `$r` holds |
//! | --- | --- |
//! | a function, method or static call with a return summary | the summary's object, value or `null` |
//! | the same with declared arms only (native, docblock, a generic's bound carry) | the arms |
//! | a builtin call | what the builtin ladder binds |
//! | a chain `d->n()` | what `$r = d; $r = $r->n();` leaves, link by link |
//! | `d?->n()` | nothing: its value is `null` where `d` is (ADR-0075 §3.1) |
//! | any of these, where another use of `e` in the body is read | nothing: the lowering keeps no record (`steins-syntax`'s `lower_tested`) |
//! | a callee declared twice, a generator, a `void` or untyped one with no summary | nothing |
//!
//! | The call is | Judged by |
//! | --- | --- |
//! | the statement's own (`e->m();`, `$x = e->m();`, `return e->m();`, `echo e->m();`) | every family a statement's call has, argument checks and body descent included; in a binding descent too |
//! | at another position evaluated with the statement | the families of a nested call (ADR-0104) |
//! | behind a test, or past a `?->` below it | existence and arity |
//! | under `@` | nothing |
//! | in a dead extent | nothing |
//!
//! PHP evaluates nothing past a `?->` whose receiver is null, parentheses or not, so
//! `$n?->a()->b()` runs where `$r = $n?->a(); $r->b();` throws. The two are not one program:
//! the third row keeps the families that read a value away from it.
//!
//! # Evaluation order
//!
//! PHP evaluates `e`, then the arguments, then calls: the order of the two statements. The
//! copy is made from the env the statement is entered with, after the liveness gate
//! (ADR-0110), so a local the statement rewrites is unknown in `e` and in `args` alike. Code
//! that runs *before* `e` is entered, left of it in the same statement
//! (`g($o->set(), id($o)->m())`) or in its own arguments (`$o->b($o->set())->m()`), may have
//! rewritten what the heap says of any object; the copy forgets that much where there is any
//! ([`ReceiverCall::after_code`]). In the second the assignment itself claims more, and
//! `$r = $o->b($o->set()); $r->m();` may report where this is silent.
//!
//! [`ReadSet::own`]: steins_syntax::ReadSet::own

use std::collections::HashMap;
use std::rc::Rc;

use steins_syntax::{
    CallExpr, Callee, Carrier, RECEIVER_SLOT, ReadKind, Receiver, ReceiverCall, Span, Stmt,
    StmtKind,
};

use crate::env::{Descent, EscapeLogFrame, Known, Store};
use crate::fold::Folder;
use crate::project::Diagnostic;
use crate::stmt_calls::{call_at, check_stmt_calls};
use crate::walk::{WalkCx, in_dead, walk_trace};
use crate::{DEBUG_PHPDOC_TYPE_ID, DEBUG_TRACE_ID, DEBUG_TYPE_ID, DEBUG_VAR_DUMP_ID};

/// The env and store in which the slot holds a receiver.
pub(crate) type Held = Rc<(HashMap<String, Known>, Store)>;

/// The receivers of one statement's member calls, each bound once however many links of a
/// chain are judged on top of it.
pub(crate) struct Receivers<'s> {
    stmt: &'s Stmt,
    env: &'s HashMap<String, Known>,
    store: &'s Store,
    held: HashMap<Span, Option<Held>>,
}

impl<'s> Receivers<'s> {
    /// The receivers `stmt` evaluates, entered with `env` and `store`.
    pub(crate) fn of(
        stmt: &'s Stmt,
        env: &'s HashMap<String, Known>,
        store: &'s Store,
    ) -> Self {
        Receivers { stmt, env, store, held: HashMap::new() }
    }

    /// `call` as a call on the slot, and the env and store that hold its receiver. `None`
    /// where its receiver is no call, or is one that binds nothing. What binding each
    /// receiver finds goes to `out`.
    pub(crate) fn on_slot(
        &mut self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        call: &CallExpr,
        descent: &mut Option<Descent<'_>>,
        out: &mut Vec<Diagnostic>,
    ) -> Option<(CallExpr, Held)> {
        // Outermost first: the links whose receivers are not bound yet, down to one that is
        // or to a receiver that is no chain.
        let mut links = vec![(call, call.receiver_call.as_deref()?)];
        while let Some((_, link)) = links.last()
            && !self.held.contains_key(&link.span)
            && link.under.is_some()
        {
            let below = call_at(w, self.stmt, link.span)?;
            links.push((below, below.receiver_call.as_deref()?));
        }
        let mut under: Option<Held> = None;
        for (_, link) in links.into_iter().rev() {
            under = match self.held.get(&link.span) {
                Some(held) => held.clone(),
                None => {
                    let held = self.bind(w, folder, link, under, descent, out);
                    self.held.insert(link.span, held.clone());
                    held
                }
            };
        }
        Some((on_slot(call)?, under?))
    }

    /// Run `$slot = e;` over what holds the receiver of `e` (`under`), or over the
    /// statement's own env and store where `e` is no chain.
    fn bind(
        &self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        link: &ReceiverCall,
        under: Option<Held>,
        descent: &mut Option<Descent<'_>>,
        out: &mut Vec<Diagnostic>,
    ) -> Option<Held> {
        let call = call_at(w, self.stmt, link.span)?;
        let (call, (mut env, mut store)) = match link.under {
            Some(_) => (on_slot(call)?, Rc::unwrap_or_clone(under?)),
            None => (call.clone(), (self.env.clone(), self.store.clone())),
        };
        if link.after_code {
            store.sweep_every_object();
        }
        let mut found = Vec::new();
        aside(w, || {
            let bind = [link.bind(call)];
            walk_trace(
                w, folder, &bind, &mut env, &mut store, descent, &mut None, false, &mut found,
            )
        });
        if self.evaluated(w, link.span, descent.is_some()) {
            // What a dump or a trace annotation asks is answered by the statement as written.
            found.retain(|d| !is_dump(d.id));
            out.extend(self.spelled(w, link, found));
        }
        holds_slot(&env, &store).then(|| Rc::new((env, store)))
    }

    /// Whether the statement evaluates the call at `span` whenever it runs, so what running
    /// it finds holds.
    fn evaluated(&self, w: &WalkCx, span: Span, descent: bool) -> bool {
        descent
            || self.stmt.read_positions().iter().any(|p| {
                p.span == span
                    && p.kind == ReadKind::Call
                    && matches!(p.carrier, Carrier::Plain | Carrier::Argument { .. })
            }) && !in_dead(&w.dead.borrow(), span.start)
    }

    /// `found` on the link's slot, which holds the receiver of the call the link binds.
    fn spelled(
        &self,
        w: &WalkCx,
        link: &ReceiverCall,
        found: Vec<Diagnostic>,
    ) -> Vec<Diagnostic> {
        match link.under {
            Some(under) => spell(found, || self.render(w, under)),
            None => found,
        }
    }

    /// The call at `span` as a message names it: its callee as written, without arguments.
    fn render(&self, w: &WalkCx, span: Span) -> String {
        let mut links = String::new();
        let mut span = span;
        loop {
            let Some(call) = call_at(w, self.stmt, span) else { return format!("(…){links}") };
            match (&call.receiver, call.receiver_call.as_deref()) {
                (Callee::Dynamic, Some(link)) => {
                    let arrow = if link.nullsafe { "?->" } else { "->" };
                    links = format!("{arrow}{}(){links}", link.method);
                    span = link.span;
                }
                (callee, _) => return format!("{}(){links}", render_callee(call, callee)),
            }
        }
    }

    /// `found` about `call`, judged on the slot, in the words of the source.
    pub(crate) fn in_words_of(
        &self,
        w: &WalkCx,
        call: &CallExpr,
        found: Vec<Diagnostic>,
    ) -> Vec<Diagnostic> {
        match call.receiver_call.as_deref() {
            Some(link) => spell(found, || self.render(w, link.span)),
            None => found,
        }
    }

    /// Judge `call`, the statement's own, as the walk judges a statement's call.
    pub(crate) fn judge_own(
        &mut self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        call: &CallExpr,
        descent: &mut Option<Descent<'_>>,
        out: &mut Vec<Diagnostic>,
    ) {
        let Some((call_on, held)) = self.on_slot(w, folder, call, descent, out) else { return };
        // An expression statement that is the call lowers to a barrier; its result is unused.
        let discarded = matches!(self.stmt.kind, StmtKind::Barrier);
        let stmt = Stmt {
            kind: if discarded { StmtKind::Call(call_on) } else { StmtKind::Echo(vec![call_on]) },
            value_position: self.stmt.value_position,
            ..Stmt::of_kind(StmtKind::Echo(Vec::new()), self.stmt.span)
        };
        let mut found = Vec::new();
        aside(w, || {
            check_stmt_calls(w, folder, &stmt, &held.0, &held.1, descent, &mut found);
        });
        out.extend(self.in_words_of(w, call, found));
    }
}

/// Judge the statement's own member calls on a call in a binding descent, which judges no
/// other position.
pub(crate) fn judge_in_descent(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &HashMap<String, Known>,
    store: &Store,
    descent: &mut Option<Descent<'_>>,
    out: &mut Vec<Diagnostic>,
) {
    let mut receivers = Receivers::of(stmt, env, store);
    for span in stmt.own_member_calls() {
        if let Some(call) = call_at(w, stmt, *span) {
            receivers.judge_own(w, folder, call, descent, out);
        }
    }
}

/// `call`, whose receiver is a call, as a call on the slot.
fn on_slot(call: &CallExpr) -> Option<CallExpr> {
    let link = call.receiver_call.as_deref()?;
    Some(CallExpr {
        receiver: Callee::Method {
            receiver: Receiver::Var(RECEIVER_SLOT.to_owned()),
            method: link.method.clone(),
            nullsafe: link.nullsafe,
        },
        receiver_call: None,
        ..call.clone()
    })
}

/// Whether the walk knows anything of the slot.
fn holds_slot(env: &HashMap<String, Known>, store: &Store) -> bool {
    env.contains_key(RECEIVER_SLOT)
        || store.is_bound(RECEIVER_SLOT)
        || store.contract.contains_key(RECEIVER_SLOT)
        || store.members.contains_key(RECEIVER_SLOT)
        || store.cases.contains_key(RECEIVER_SLOT)
}

fn render_callee(call: &CallExpr, callee: &Callee) -> String {
    match callee {
        Callee::Function(name) => call.callee_ref.as_ref().map_or(name, |r| &r.raw).clone(),
        Callee::Method { receiver, method, nullsafe } => {
            let arrow = if *nullsafe { "?->" } else { "->" };
            format!("{}{arrow}{method}", receiver.render())
        }
        Callee::Static { class, method } => format!("{}::{method}", class.render()),
        Callee::DynamicVar(name) => format!("${name}"),
        Callee::Construct { .. } | Callee::Dynamic | Callee::InPlace(_) => "(…)".to_owned(),
    }
}

/// Put `words` where a message names the slot.
fn spell(mut found: Vec<Diagnostic>, words: impl Fn() -> String) -> Vec<Diagnostic> {
    let slot = format!("${RECEIVER_SLOT}");
    for d in found.iter_mut().filter(|d| d.message.contains(&slot)) {
        d.message = d.message.replace(&slot, &words());
    }
    found
}

fn is_dump(id: &str) -> bool {
    [DEBUG_TYPE_ID, DEBUG_PHPDOC_TYPE_ID, DEBUG_VAR_DUMP_ID, DEBUG_TRACE_ID].contains(&id)
}

/// Run `walk` and put back everything it records outside the env and store it is handed: a
/// dead extent feeds the effect and throw lanes, a sweep or an exit widens the loop around
/// it, and a guard seed reaches the closures the statement creates.
fn aside<R>(w: &WalkCx, walk: impl FnOnce() -> R) -> R {
    let _escapes = EscapeLogFrame::enter();
    let (sweeps, exits, alloc) = (w.heap_sweeps.get(), w.path_exits.get(), w.alloc.get());
    let (dead, uncovered) = (w.dead.borrow().len(), w.uncovered_matches.borrow().len());
    let seeds = w.cx.guard_seeds.map(|s| s.borrow().len());
    let answer = walk();
    w.heap_sweeps.set(sweeps);
    w.path_exits.set(exits);
    w.alloc.set(alloc);
    w.dead.borrow_mut().truncate(dead);
    w.uncovered_matches.borrow_mut().truncate(uncovered);
    if let (Some(seeds), Some(len)) = (w.cx.guard_seeds, seeds) {
        seeds.borrow_mut().truncate(len);
    }
    answer
}
