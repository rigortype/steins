//! **Fact liveness** (ADR-0110): the one gate every check that reads a local's fact
//! passes. It is applied by forgetting: a fact the gate refuses is dropped from the env
//! and the store before the statement is judged, so a value read, a declared lane, a heap
//! binding, a stored condition and a suspect value are all refused by the same drop and no
//! check asks for a premise of its own.
//!
//! Some of what a forget drops silences other findings (a stored guard, a decided test), so
//! a scope where it dropped anything is walked again without the gate and a finding stands
//! only where both walks make it: **the gate never adds a finding**
//! ([`watched`], [`without_fact_liveness`], `file_walk::keep_ungated`).
//!
//! Two rules:
//!
//! * **A same-statement write** ([`enter`]): where statement S may write a local in the
//!   middle of its evaluation and mentions it more than once, some mention may read the new
//!   value and nothing here orders them, so no check in S reads what the local held at
//!   entry. A single mention keeps it (`sort($v)`): the only reader is the writer.
//! * **An exposed name** ([`Store::exposed`]): a reference to the local's cell may be held
//!   outside the frame's code, so any foreign run ([`foreign_run`]) may rewrite it. Its
//!   facts go after every foreign run ([`Run::leave`]), and inside S whenever a run can come
//!   before a read. The frame's own write of a place that may hold the reference
//!   (`$h->q = 'x'`) counts as one ([`Writes`]).
//!
//! A name becomes exposed where it is a by-reference parameter of the frame, or is handed
//! to a callee that may keep the reference ([`Passing::Kept`]). It stops being exposed at an
//! `unset($v)` of its own in a scope no `goto` lands in, and nowhere else: an assignment
//! writes through the reference, and any other `unset` may not have run. In-frame
//! references (`$r = &$v`, `use (&$v)`, `global`) poison the scope instead (ADR-0001).
//!
//! A structured construct applies the gate at each header it evaluates ([`enter_header`]),
//! and a construct whose parts run out of order (a loop, a `try`) first exposes what any of
//! its parts exposes ([`enter_construct`]).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use steins_contract::ContractTy;
use steins_domain::{Fact, Tail, Val};
use steins_syntax::{
    ArmLanding, Callee, CondExpr, Handed, HandedSlot, HandedTo, Header, LocalUse, NameRef, Param,
    Receiver, RefKind, Scope, SlotTo, SourceTree, Span, Stmt, StmtKind,
};

use crate::by_value::{is_assert_read_site, is_dump_read_site};
use crate::cx::Cx;
use crate::descent::scope_class;
use crate::dispatch::{declared_receiver_class, resolve_call_target, resolve_declaration_target};
use crate::dump::resolved_fn_fqn;
use crate::env::{ClosureTarget, Known, Store, Stratum, arms_stratum};
use crate::fold::Folder;
use crate::project::{FnResolution, Site};
use crate::rebind::{foreign_run, runs_foreign, suspension_reaches_every_local};
use crate::shapes::offset_base_may_be_object;
use crate::walk::{WalkCx, frame_is_top_level};

/// The env of a body the walk is not in.
static NO_LOCALS: std::sync::LazyLock<HashMap<String, Known>> =
    std::sync::LazyLock::new(HashMap::new);

/// What one evaluation does to the locals it leaves behind, read before any of it is
/// applied: [`enter`] answers it and the walk settles it once the statement's own reads
/// are judged.
#[derive(Default)]
pub(crate) struct Run {
    /// The names it hands to a callee that may keep a reference to them.
    exposes: Vec<String>,
    /// The names it `unset`s.
    unset: Vec<String>,
    /// Whether it runs code that can write through a held reference.
    foreign: bool,
    /// What its own writes may reach through one.
    writes: Vec<Reached>,
}

/// The exposed names one write of the frame's own may reach (ADR-0110 §2.2).
#[derive(Clone, PartialEq, Eq)]
enum Reached {
    /// All but one: an element write of the array that one holds leaves its own fact to the
    /// walk's array rules.
    AllBut(Option<String>),
    /// These: the other by-reference parameters, which the caller may have bound to the
    /// same variable as the written one.
    These(Vec<String>),
}

impl Reached {
    fn hits(&self, name: &str) -> bool {
        match self {
            Self::AllBut(but) => but.as_deref() != Some(name),
            Self::These(names) => names.iter().any(|n| n == name),
        }
    }
}

thread_local! {
    /// The state of the gate on this thread ([`Gate`]).
    static GATE: std::cell::Cell<Gate> = const { std::cell::Cell::new(Gate::On { forgot: false }) };
}

/// Whether the walk applies the gate, and whether an applied one has forgotten anything.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    On { forgot: bool },
    Off,
}

/// Whether the walk in progress runs without the gate.
pub(crate) fn gate_is_off() -> bool {
    GATE.with(std::cell::Cell::get) == Gate::Off
}

/// Record that the walk in progress lost a fact to the gate. A summary-only walk that is
/// recalled rather than run says it again ([`crate::descent::SummaryWalks`]).
pub(crate) fn note_forgot() {
    GATE.with(|g| {
        if g.get() != Gate::Off {
            g.set(Gate::On { forgot: true });
        }
    });
}

/// Restores the gate's previous state on drop, so an unwinding walk leaves none behind.
struct GateState(Gate);

impl GateState {
    fn set(gate: Gate) -> Self {
        Self(GATE.with(|g| g.replace(gate)))
    }
}

impl Drop for GateState {
    fn drop(&mut self) {
        GATE.with(|g| g.set(self.0));
    }
}

/// Run `walk` and answer whether the gate forgot anything in it.
pub(crate) fn watched<R>(walk: impl FnOnce() -> R) -> (R, bool) {
    let state = if gate_is_off() { Gate::Off } else { Gate::On { forgot: false } };
    let _restore = GateState::set(state);
    let answer = walk();
    (answer, GATE.with(std::cell::Cell::get) == Gate::On { forgot: true })
}

/// Run `walk` with the gate disabled. A tool for the gate's own invariant (ADR-0110 §2.3)
/// and for the test that states it, never a mode of the analyzer.
pub fn without_fact_liveness<R>(walk: impl FnOnce() -> R) -> R {
    let _restore = GateState::set(Gate::Off);
    walk()
}

/// Gate `stmt` at its start: forget every local whose entry fact is not what each of the
/// statement's checks would be reading. Everything the walk judges in the statement then
/// goes through the gate, whatever lane it reads.
pub(crate) fn enter(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Run {
    gate(w, folder, stmt, is_one_call(stmt), env, store)
}

/// [`enter`] for a header a construct's walker evaluates; `cond` is the header as a
/// condition, where it is one.
pub(crate) fn enter_header(
    w: &WalkCx,
    folder: &mut dyn Folder,
    head: Option<&Header>,
    cond: Option<&CondExpr>,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Run {
    let Some(stmt) = head.and_then(|h| h.eval.as_deref()) else { return Run::default() };
    let one = calls_of(stmt) == 1 && !stmt.suspends && cond.is_some_and(is_call_test);
    gate(w, folder, stmt, one, env, store)
}

fn gate(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    one_call: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) -> Run {
    if w.scope.poisoned || gate_is_off() {
        return Run::default();
    }
    let names = stmt.uses.as_deref().map_or(&[][..], |u| &u.names);
    let mut rebound: HashSet<String> =
        names.iter().filter(|u| u.written).map(|u| u.name.clone()).collect();
    let unwalked = if let StmtKind::Opaque { writes, .. } = &stmt.kind {
        rebound.extend(writes.iter().cloned());
        true
    } else {
        false
    };
    let reader = Reader::of_walk(w, env, store, Stale::Names(rebound));
    let mut run = Run {
        exposes: names.iter().filter(|u| reader.exposes(u)).map(|u| u.name.clone()).collect(),
        // Where a `goto` may jump over it, no `unset` is on every path to what follows.
        unset: names
            .iter()
            .filter(|u| u.unset && !w.labelled)
            .map(|u| u.name.clone())
            .collect(),
        ..Run::default()
    };
    let rewritten: Vec<&String> = names
        .iter()
        .filter(|u| u.mentions > 1 && u.name != "this" && reader.may_write(u))
        .map(|u| &u.name)
        .collect();
    let idle = store.exposed.is_empty() && run.exposes.is_empty();
    let writes = if idle { Writes::default() } else { reader.writes(stmt) };
    for name in rewritten {
        forget(name, env, store);
    }
    if suspension_reaches_every_local(w.scope, stmt) {
        note_forgot();
        env.clear();
        store.clear();
    }
    if idle {
        return run;
    }
    // An unwalked construct may iterate anything.
    run.foreign = unwalked || writes.callee || foreign_run(w.cx, folder, stmt);
    // A run before a read: only a statement that is one call reads everything first.
    if run.foreign && !one_call {
        forget_exposed(None, env, store);
    }
    // The statement's own last write lands after its reads; every other write may precede
    // one, and one a callee makes does wherever the call does.
    let by_call: &[Reached] = if one_call { &[] } else { &writes.by_call };
    for reached in writes.embedded.iter().chain(by_call) {
        forget_reached(reached, None, env, store);
    }
    run.writes = [writes.embedded, writes.by_call, writes.last].concat();
    run
}

impl Run {
    /// Settle the run once the statement's reads are judged: its hand-overs expose, and if
    /// it was foreign every exposed name is forgotten. An assignment's own target keeps
    /// what the assignment bound, which lands after the run.
    pub(crate) fn leave(
        &self,
        stmt: &Stmt,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        let target = match &stmt.kind {
            StmtKind::Assign { var, .. } => Some(var.as_str()),
            _ => None,
        };
        self.settle(target, env, store);
    }

    /// [`Self::leave`] for a header, which assigns nothing the walk binds.
    pub(crate) fn leave_header(&self, env: &mut HashMap<String, Known>, store: &mut Store) {
        self.settle(None, env, store);
    }

    fn settle(
        &self,
        target: Option<&str>,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        store.exposed.extend(self.exposes.iter().cloned());
        for name in &self.unset {
            store.exposed.remove(name);
        }
        self.forget_written(target, env, store);
    }

    fn forget_written(
        &self,
        except: Option<&str>,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        if self.foreign {
            forget_exposed(except, env, store);
        }
        for reached in &self.writes {
            forget_reached(reached, except, env, store);
        }
    }

    /// Forget what a condition's narrowing said about an exposed name, where a foreign run
    /// of the same condition may have come after the test.
    pub(crate) fn forget_narrowed(&self, env: &mut HashMap<String, Known>, store: &mut Store) {
        self.forget_written(None, env, store);
    }

    /// Whether the run may have rewritten `name`.
    pub(crate) fn may_rewrite(&self, name: &str, store: &Store) -> bool {
        (self.foreign || self.writes.iter().any(|r| r.hits(name))) && store.exposed.contains(name)
    }
}

/// Enter a construct whose parts run more than once or out of order (a loop, a `try`):
/// every name any part exposes is exposed from here, since a reference one iteration (or
/// the body a `catch` left) handed over is held at the next. Answers whether any part runs
/// foreign code, in which case no entry fact of an exposed name reaches a later iteration,
/// a handler or the successor.
pub(crate) fn enter_construct(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &HashMap<String, Known>,
    store: &mut Store,
) -> bool {
    if w.scope.poisoned || gate_is_off() {
        return false;
    }
    let rebound = construct_writes(&stmt.kind);
    let trace = std::slice::from_ref(stmt);
    expose_traces(w, &[trace], Stale::Names(rebound.clone()), env, store);
    if store.exposed.is_empty() {
        return false;
    }
    let mut foreign = trace_writes_held(w, trace, &rebound, env, store);
    visit(std::slice::from_ref(stmt), &mut |s| {
        foreign = foreign
            || match &s.kind {
                // An iterator's own code runs between the iterations.
                StmtKind::Foreach { subject, .. } => {
                    s.span != stmt.span
                        || !subject.as_deref().is_some_and(|v| holds_an_array(v, env, store))
                }
                // Nor is the base's entry value the one a later iteration unsets in.
                StmtKind::OffsetUnset { .. } => true,
                StmtKind::Opaque { .. } => true,
                _ => foreign_run(w.cx, folder, s),
            };
    });
    foreign
}

/// Expose every name the scope exposes anywhere, where a `goto` may land in the middle of
/// its trace (ADR-0103).
pub(crate) fn enter_scope(w: &WalkCx, store: &mut Store) {
    if w.scope.poisoned || gate_is_off() || !w.labelled {
        return;
    }
    expose_traces(w, &[&w.scope.stmts], Stale::All, &HashMap::new(), store);
}

/// Whether the scope holds a label a `goto` may land on ([`WalkCx::labelled`]).
pub(crate) fn holds_a_label(scope: &Scope) -> bool {
    let mut labelled = false;
    visit(&scope.stmts, &mut |s| labelled |= matches!(s.kind, StmtKind::Label { .. }));
    labelled
}

/// The edge a `break` in a `switch` arm carries to the successor: what the arm exposes and
/// runs, applied to the env the arm was entered with.
pub(crate) fn enter_landing(
    w: &WalkCx,
    folder: &mut dyn Folder,
    landing: &ArmLanding,
    arm: &[Stmt],
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if w.scope.poisoned || gate_is_off() {
        return;
    }
    expose_traces(w, &[arm], Stale::All, env, store);
    let written: HashSet<String> = landing.writes.iter().cloned().collect();
    if !store.exposed.is_empty()
        && (runs_foreign(w.cx, folder, &landing.runs)
            || trace_writes_held(w, arm, &written, env, store)
            || {
                let mut foreign = false;
                visit(arm, &mut |s| foreign = foreign || foreign_run(w.cx, folder, s));
                foreign
            })
    {
        forget_exposed(None, env, store);
    }
}

/// Forget `name` in every lane. The object or handle it holds escapes with it, since the
/// statement's own calls are still to be applied and can no longer find it by name.
fn forget(name: &str, env: &mut HashMap<String, Known>, store: &mut Store) {
    note_forgot();
    store.mark_escaped(name);
    store.sweep_object(name);
    env.remove(name);
    store.unbind(name);
}

/// Forget every exposed name but `except`.
pub(crate) fn forget_exposed(
    except: Option<&str>,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    forget_reached(&Reached::AllBut(None), except, env, store);
}

/// Forget every exposed name a write reached, but `except`.
fn forget_reached(
    reached: &Reached,
    except: Option<&str>,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    let names: Vec<String> = store
        .exposed
        .iter()
        .filter(|n| Some(n.as_str()) != except && reached.hits(n))
        .cloned()
        .collect();
    for name in &names {
        forget(name, env, store);
    }
}

fn calls_of(stmt: &Stmt) -> u32 {
    stmt.uses.as_deref().map_or(0, |u| u.calls)
}

/// Whether the statement is exactly one call with nothing read after it: its arguments are
/// evaluated before the callee runs. A `return` is not, since its value is read once more.
fn is_one_call(stmt: &Stmt) -> bool {
    calls_of(stmt) == 1
        && !stmt.suspends
        && match &stmt.kind {
            StmtKind::Call(_) | StmtKind::Assign { call: Some(_), .. } => true,
            StmtKind::Echo(calls) => calls.len() == 1 && stmt.string_contexts.len() <= 1,
            _ => false,
        }
}

/// `f(…)` or `!f(…)`.
fn is_call_test(cond: &CondExpr) -> bool {
    match cond {
        CondExpr::Not(inner) => is_call_test(inner),
        CondExpr::Call { .. } => true,
        _ => false,
    }
}

/// Whether `name` is proven an array, whose iteration and offset writes run nothing.
fn holds_an_array(name: &str, env: &HashMap<String, Known>, store: &Store) -> bool {
    let array = |ty: &ContractTy| {
        matches!(
            ty,
            ContractTy::ArrayAny { .. }
                | ContractTy::ListOf { .. }
                | ContractTy::MapOf { .. }
                | ContractTy::Shape { .. }
        )
    };
    array_shape(name, env).is_some() || store.contract_arms(name).is_some_and(|arms| {
        arms_stratum(arms) == Stratum::Verified && arms.iter().all(|a| array(&a.ty))
    })
}

/// The array `name` holds as the walk built it, whose elements are plain values: a
/// reference in one (`[&$x]`) would have poisoned the scope that made it. An array with
/// entries the walk cannot name is not one, since `(array) $o`, `get_object_vars($o)` and a
/// caller's array carry references along.
fn built_array<'e>(name: &str, env: &'e HashMap<String, Known>) -> Option<&'e Fact> {
    array_shape(name, env).filter(|f| match f {
        Fact::Shape { shape, .. } => shape.tail == Tail::Sealed,
        _ => true,
    })
}

/// The array value the walk proved `name` holds.
fn array_shape<'e>(name: &str, env: &'e HashMap<String, Known>) -> Option<&'e Fact> {
    env.get(name)
        .filter(|k| k.stratum == Stratum::Verified)
        .and_then(|k| k.fact.as_ref())
        .filter(|f| {
            matches!(f, Fact::Shape { nullable: false, .. } | Fact::Singleton(Val::Array(_)))
        })
}

/// Whether some statement of `trace`, which runs where `env` may not describe it any more,
/// writes a place a held reference may reach. `written` are the locals it writes.
fn trace_writes_held(
    w: &WalkCx,
    trace: &[Stmt],
    written: &HashSet<String>,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    let reader = Reader::of_walk(w, env, store, Stale::Names(written.clone()));
    let aliases = reader.aliases();
    let mut held = aliases.len() > 1 && aliases.iter().any(|n| written.contains(*n));
    visit(trace, &mut |s| {
        let Some(uses) = s.uses.as_deref() else { return };
        held = held
            || uses.slots.iter().any(|s| match &s.to {
                SlotTo::Held | SlotTo::Element { .. } => true,
                SlotTo::Handed(h) => reader.passing(h) != Passing::ByValue,
                SlotTo::Local(_) => false,
            })
            || aliases.len() > 1
                && uses.names.iter().any(|u| {
                    aliases.contains(&u.name.as_str()) && reader.may_write(u)
                });
    });
    held
}

fn construct_writes(kind: &StmtKind) -> HashSet<String> {
    match kind {
        StmtKind::While { writes, .. }
        | StmtKind::For { writes, .. }
        | StmtKind::Foreach { writes, .. }
        | StmtKind::DoWhile { writes, .. }
        | StmtKind::Try { writes, .. } => writes.iter().cloned().collect(),
        _ => HashSet::new(),
    }
}

/// Every statement of `stmts`, structured sub-traces and headers included.
pub(crate) fn visit<'s>(stmts: &'s [Stmt], f: &mut dyn FnMut(&'s Stmt)) {
    for stmt in stmts {
        f(stmt);
        for head in stmt.kind.headers() {
            if let Some(eval) = head.eval.as_deref() {
                f(eval);
            }
        }
        for sub in stmt.kind.sub_traces() {
            visit(sub, f);
        }
    }
}

fn expose_traces(
    w: &WalkCx,
    traces: &[&[Stmt]],
    stale: Stale,
    env: &HashMap<String, Known>,
    store: &mut Store,
) {
    let mut names = Vec::new();
    {
        let mut reader = Reader::of_walk(w, env, store, stale);
        for trace in traces {
            visit(trace, &mut |s| names.extend(reader.exposed_by(s)));
        }
        // A receiver the trace itself binds by `new C` is a `C`, unless a reference to the
        // receiver is held or a `goto` may skip the binding. Which are held is what is being
        // read, so the reading starts from those held at entry and is repeated until it
        // holds no other: the first reference the trace hands out is then always read right.
        if !w.labelled && names.iter().any(|n| !store.exposed.contains(n)) {
            let mut held = store.exposed.clone();
            loop {
                names.clear();
                for trace in traces {
                    reader.expose_run(trace, &held, &mut names);
                    reader.fresh.clear();
                }
                let before = held.len();
                held.extend(names.iter().cloned());
                if held.len() == before {
                    break;
                }
            }
        }
    }
    store.exposed.extend(names);
}

/// How a callee takes one argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Passing {
    /// By value: the caller's variable is out of reach.
    ByValue,
    /// By reference, or not known to be by value, by a callee that writes it before it
    /// returns and keeps nothing.
    RefOnce,
    /// The callee may hold the reference past its return.
    Kept,
}

/// Which receivers the store does not describe where the call runs.
enum Stale {
    /// Names rebound where the call runs, in the same statement or in the construct a call
    /// is read ahead of.
    Names(HashSet<String>),
    All,
}

/// Reads how a statement's calls take the locals they are handed, in one frame.
struct Reader<'r, 'a> {
    cx: &'r Cx<'a>,
    scope: &'r Scope,
    this_exact: Option<&'r str>,
    enclosing_class: Option<&'r str>,
    /// The env, where the walk holds one: what says which closure a variable is.
    env: Option<&'r HashMap<String, Known>>,
    store: &'r Store,
    stale: Stale,
    /// The variables a `new` in the trace being read bound ([`Reader::expose_run`]), which
    /// the store does not hold yet.
    fresh: Vec<(String, NameRef)>,
}

/// The writes a statement makes that a held reference may see, by when they land.
#[derive(Default)]
struct Writes {
    /// By a callee, through a place other than a local (`settype($o->p, 'int')`).
    callee: bool,
    /// By a callee, into a by-reference parameter it was handed.
    by_call: Vec<Reached>,
    /// In the middle of the evaluation.
    embedded: Vec<Reached>,
    /// After everything the statement reads.
    last: Vec<Reached>,
}

impl<'r, 'a> Reader<'r, 'a> {
    fn of_walk(
        w: &'r WalkCx<'a, 'r>,
        env: &'r HashMap<String, Known>,
        store: &'r Store,
        stale: Stale,
    ) -> Self {
        Self {
            cx: w.cx,
            scope: w.scope,
            this_exact: w.this_exact,
            enclosing_class: w.enclosing_class,
            env: Some(env),
            store,
            stale,
            fresh: Vec::new(),
        }
    }

    /// The names `stmt` itself exposes.
    fn exposed_by(&self, stmt: &Stmt) -> Vec<String> {
        let uses = stmt.uses.as_deref().map_or(&[][..], |u| &u.names);
        uses.iter().filter(|u| self.exposes(u)).map(|u| u.name.clone()).collect()
    }

    /// The names `stmts`, run in order, expose, each `$v = new C;` read as the binding it is
    /// until something may write `$v` again. `held` are the names a reference may be held to.
    fn expose_run(&mut self, stmts: &[Stmt], held: &HashSet<String>, out: &mut Vec<String>) {
        for stmt in stmts {
            // Inside a construct a later iteration's write comes first too. A binding that
            // goes may be the receiver that proved another's argument by value.
            loop {
                let (rebound, before) = (self.rebound_by(stmt), self.fresh.len());
                self.fresh.retain(|(v, _)| !rebound.contains(v));
                if self.fresh.len() == before {
                    break;
                }
            }
            out.extend(self.exposed_by(stmt));
            for eval in stmt.kind.headers().into_iter().filter_map(|h| h.eval.as_deref()) {
                out.extend(self.exposed_by(eval));
            }
            for sub in stmt.kind.sub_traces() {
                let entry = self.fresh.clone();
                self.expose_run(sub, held, out);
                self.fresh = entry;
            }
            if let StmtKind::Assign { var, call: Some(call), .. } = &stmt.kind
                && let Callee::Construct { class } = &call.receiver
                && !held.contains(var)
            {
                self.fresh.push((var.clone(), class.clone()));
            }
        }
    }

    /// Every local `stmt` may write, the statements inside it included.
    fn rebound_by(&self, stmt: &Stmt) -> HashSet<String> {
        let mut out = HashSet::new();
        visit(std::slice::from_ref(stmt), &mut |s| {
            out.extend(construct_writes(&s.kind));
            match &s.kind {
                StmtKind::Assign { var, .. } => {
                    out.insert(var.clone());
                }
                StmtKind::Opaque { writes, .. } => out.extend(writes.iter().cloned()),
                _ => {}
            }
            let Some(uses) = s.uses.as_deref() else { return };
            out.extend(uses.slots.iter().filter_map(|w| match &w.to {
                SlotTo::Local(name) => Some(name.clone()),
                _ => None,
            }));
            let written = |u: &&LocalUse| u.unset || self.may_write(u);
            out.extend(uses.names.iter().filter(written).map(|u| u.name.clone()));
        });
        out
    }

    fn may_write(&self, u: &LocalUse) -> bool {
        u.written || u.handed.iter().any(|h| self.passing(h) != Passing::ByValue)
    }

    fn exposes(&self, u: &LocalUse) -> bool {
        u.name != "this" && u.handed.iter().any(|h| self.passing(h) == Passing::Kept)
    }

    /// The by-reference parameters still exposed. The caller may have bound two of them to
    /// one variable (`f($x, $x)`), so writing one may write every other.
    fn aliases(&self) -> Vec<&'r str> {
        let params = self.cx.scope_params(self.scope).unwrap_or_default();
        let exposed = &self.store.exposed;
        params
            .iter()
            .filter(|p| p.by_ref && exposed.contains(&p.name))
            .map(|p| p.name.as_str())
            .collect()
    }

    /// The writes of `stmt` a held reference may see.
    fn writes(&self, stmt: &Stmt) -> Writes {
        let mut out = Writes::default();
        let aliases = self.aliases();
        let beside = |name: &str| {
            let others = aliases.iter().filter(|n| **n != name).map(|n| (*n).to_owned());
            (aliases.len() > 1 && aliases.contains(&name))
                .then(|| Reached::These(others.collect()))
        };
        if let StmtKind::OffsetUnset { base, .. } = &stmt.kind {
            let env = self.env.unwrap_or(&*NO_LOCALS);
            if offset_base_may_be_object(base, env) && !holds_an_array(base, env, self.store) {
                out.last.push(Reached::AllBut(None));
            }
            out.last.extend(beside(base));
        }
        let Some(uses) = stmt.uses.as_deref() else { return out };
        for u in &uses.names {
            if u.written {
                out.embedded.extend(beside(&u.name));
            } else if self.may_write(u) {
                out.by_call.extend(beside(&u.name));
            }
        }
        for s in &uses.slots {
            let to = if s.last { &mut out.last } else { &mut out.embedded };
            match &s.to {
                SlotTo::Held => to.push(Reached::AllBut(None)),
                SlotTo::Local(name) => to.extend(beside(name)),
                SlotTo::Element { base, append, nested } => {
                    to.extend(self.element_write(base, *append, *nested));
                    to.extend(beside(base));
                }
                SlotTo::Handed(h) => out.callee |= self.passing(h) != Passing::ByValue,
            }
        }
        out
    }

    /// What an offset write under `base` may reach: everything where it may run an
    /// `offsetSet`, the cells a declared array may share, nothing in an array the walk built.
    fn element_write(&self, base: &str, append: bool, nested: bool) -> Option<Reached> {
        let env = self.env.unwrap_or(&*NO_LOCALS);
        match built_array(base, env) {
            Some(Fact::Singleton(_)) => return None,
            Some(_) if !nested => return None,
            _ => {}
        }
        if !nested && holds_an_array(base, env, self.store) {
            return (!append).then(|| Reached::AllBut(Some(base.to_owned())));
        }
        (nested || offset_base_may_be_object(base, env)).then_some(Reached::AllBut(None))
    }

    /// The callee a proven closure value names, unless the name was rebound.
    fn closure(&self, var: &str, slot: &HandedSlot) -> Passing {
        let stale = match &self.stale {
            Stale::Names(names) => names.contains(var),
            Stale::All => true,
        };
        let held = self.env.and_then(|e| e.get(var)).and_then(|k| k.closure.as_ref());
        match held.filter(|_| !stale).map(|c| &c.target) {
            Some(ClosureTarget::Named(r)) => self.function(r, slot),
            Some(ClosureTarget::Scope(at)) => {
                self.cx.closure_scope(*at).map_or(Passing::Kept, |scope| {
                    match filled(&scope.params, slot) {
                        Some(p) => by_ref(self.cx, Some((self.cx.cur, scope)), p),
                        None => Passing::ByValue,
                    }
                })
            }
            Some(ClosureTarget::Method(_)) | None => Passing::Kept,
        }
    }

    fn passing(&self, h: &Handed) -> Passing {
        match &h.to {
            HandedTo::Function(r) => self.function(r, &h.slot),
            HandedTo::New(class) => {
                self.method(&Callee::Construct { class: class.clone() }, &h.slot)
            }
            HandedTo::Method(span) => match self.method_at(*span) {
                Some(receiver) => self.method(&receiver, &h.slot),
                None => Passing::Kept,
            },
            HandedTo::Anonymous(span) => self.inherited_constructor(*span, &h.slot),
            HandedTo::Value(var) => self.closure(var, &h.slot),
            HandedTo::Yield if self.scope.yields_by_ref => Passing::Kept,
            HandedTo::Yield => Passing::ByValue,
            HandedTo::Unknown => Passing::Kept,
        }
    }

    /// The receiver of the call at `span`, unless the store no longer describes it.
    fn method_at(&self, span: Span) -> Option<Cow<'r, Callee>> {
        let callee = &self.scope.method_call_at(span)?.receiver;
        let Callee::Method { receiver: Receiver::Var(v), method, nullsafe } = callee else {
            return Some(Cow::Borrowed(callee));
        };
        if let Some((_, class)) = self.fresh.iter().rfind(|(name, _)| name == v) {
            let class = class.clone();
            let receiver = Receiver::New { class, args: Vec::new(), named: Vec::new() };
            let (method, nullsafe) = (method.clone(), *nullsafe);
            return Some(Cow::Owned(Callee::Method { receiver, method, nullsafe }));
        }
        let stale = match &self.stale {
            Stale::Names(names) => names.contains(v),
            Stale::All => true,
        };
        (!stale).then_some(Cow::Borrowed(callee))
    }

    /// How the constructor the anonymous class at `span` does not write takes an argument:
    /// a trait's, else the nearest one up the `extends` chain, an engine class's by the
    /// catalog. One that takes it by reference is assumed to keep it.
    fn inherited_constructor(&self, span: Span, slot: &HandedSlot) -> Passing {
        let (cx, tree) = (self.cx, self.cx.tree());
        let Some(edge) = tree.anonymous_class_edges().iter().find(|e| e.span == span) else {
            return Passing::Kept;
        };
        if let Some(passing) = self.trait_constructor(tree, &edge.used_traits, slot) {
            return passing;
        }
        let mut next = edge.parent.as_ref().map(|r| tree.resolve_class_fqn(r));
        let mut seen = HashSet::new();
        while let Some(fqn) = next {
            if !seen.insert(fqn.to_ascii_lowercase()) {
                return Passing::Kept;
            }
            let Some((file, cd)) = cx.find_class(&fqn) else {
                let engine = cx.class_absent(&fqn)
                    && steins_catalog::engine_constructor_by_value(&fqn);
                return if engine { Passing::ByValue } else { Passing::Kept };
            };
            match cx.held_method(file, cd, "__construct") {
                Err(_) => return Passing::Kept,
                Ok(Some(m)) => return kept_or_by_value(&m.decl.params, slot),
                Ok(None) => {}
            }
            next = cd.parent.as_ref().map(|r| cx.units[file].tree.resolve_class_fqn(r));
        }
        Passing::ByValue
    }

    /// How the constructor the traits `used` in `tree` bring takes the argument, `None` where
    /// they bring none. [`Cx::held_method`] answers for a trait's own methods only, since a
    /// trait is composed in its importers, so the traits a trait uses are read here.
    fn trait_constructor(
        &self,
        tree: &'a SourceTree,
        used: &'a [NameRef],
        slot: &HandedSlot,
    ) -> Option<Passing> {
        let cx = self.cx;
        let mut seen = HashSet::new();
        let mut open: Vec<(&SourceTree, &NameRef)> = used.iter().map(|r| (tree, r)).collect();
        while let Some((tree, r)) = open.pop() {
            let fqn = tree.resolve_class_fqn(r);
            if !seen.insert(fqn.to_ascii_lowercase()) {
                continue;
            }
            let Some((file, cd)) = cx.find_class(&fqn) else { return Some(Passing::Kept) };
            let own = cd.methods.iter().find(|m| m.name.eq_ignore_ascii_case("__construct"));
            match own {
                // An abstract one asks for a constructor and brings none.
                Some(m) if !m.is_abstract => return Some(kept_or_by_value(&m.params, slot)),
                _ if cd.trait_adapted || cx.member_incomplete(file) => return Some(Passing::Kept),
                _ => {
                    let tree: &SourceTree = cx.units[file].tree;
                    open.extend(cd.used_traits.iter().map(|r| (tree, r)));
                }
            }
        }
        None
    }

    fn function(&self, r: &NameRef, slot: &HandedSlot) -> Passing {
        if is_dump_read_site(self.cx, r) || is_assert_read_site(self.cx, r) {
            return Passing::ByValue;
        }
        match self.cx.resolve_function(r) {
            FnResolution::Builtin(name) => builtin(&name, slot),
            FnResolution::User(site) => self.declared(site, slot),
            FnResolution::Unknown => self.one_of_several(r, slot),
        }
    }

    fn declared(&self, site: Site, slot: &HandedSlot) -> Passing {
        let body = self.cx.fn_scope(site);
        let Some(p) = filled(&self.cx.fn_decl(site).params, slot) else {
            // A body that reaches the globals reaches the top-level frame's locals.
            let reaches = frame_is_top_level() && body.is_none_or(|(_, s)| s.poisoned);
            return if reaches { Passing::RefOnce } else { Passing::ByValue };
        };
        by_ref(self.cx, body, p)
    }

    /// How a function with several declarations takes the argument: a polyfill's branches,
    /// stub packages that declare the engine's own functions. Whichever PHP runs is one of
    /// them, or the builtin of that name, so the answer is the furthest any goes; a name
    /// nothing declares may keep it.
    fn one_of_several(&self, r: &NameRef, slot: &HandedSlot) -> Passing {
        let cx = self.cx;
        let fqn = resolved_fn_fqn(cx, r);
        let simple = fqn.rsplit('\\').next().unwrap_or(&fqn);
        // An unqualified name no import binds falls back to the global function.
        let imports = &cx.tree().ctx_at(r.offset).fn_imports;
        let falls_back = r.kind == RefKind::Unqualified
            && !imports.contains_key(&r.raw.to_ascii_lowercase());
        let global = (falls_back || !fqn.contains('\\')).then_some(simple);
        let declared = cx.index.functions_by_simple(simple).iter().copied().filter(|site| {
            let name = &cx.fn_decl(*site).fqn;
            name.eq_ignore_ascii_case(&fqn) || global.is_some_and(|g| name.eq_ignore_ascii_case(g))
        });
        let engine = global.filter(|g| steins_catalog::knows(g)).map(|g| builtin(g, slot));
        declared
            .map(|site| self.declared(site, slot))
            .chain(engine)
            .max_by_key(|p| match p {
                Passing::ByValue => 0,
                Passing::RefOnce => 1,
                Passing::Kept => 2,
            })
            .unwrap_or(Passing::Kept)
    }

    fn method(&self, receiver: &Callee, slot: &HandedSlot) -> Passing {
        let (cx, store, this) = (self.cx, self.store, self.this_exact);
        let (class, poisoned) = (self.enclosing_class, self.scope.poisoned);
        if let Some(t) = resolve_call_target(cx, receiver, store, this, class, poisoned) {
            let Some(p) = filled(&t.method.params, slot) else { return Passing::ByValue };
            let owner = &t.declaring_class.fqn;
            let body = cx.method_scope(t.class_file, owner, &t.method.name);
            return by_ref(cx, body.map(|s| (t.class_file, s)), p);
        }
        // PHP refuses an override that changes whether a parameter is by reference, a
        // constructor's aside, so a declaration answers for every class below it.
        if !matches!(receiver, Callee::Construct { .. })
            && let Some((t, _)) =
                resolve_declaration_target(cx, receiver, store, this, class, poisoned)
        {
            return match filled(&t.method.params, slot) {
                Some(_) => Passing::Kept,
                None => Passing::ByValue,
            };
        }
        if self.engine_by_value(receiver) { Passing::ByValue } else { Passing::Kept }
    }

    /// Whether the call runs an engine constructor or method that takes every argument by
    /// value ([`steins_catalog::engine_constructor_by_value`],
    /// [`steins_catalog::engine_method_by_value`]).
    fn engine_by_value(&self, receiver: &Callee) -> bool {
        let engine = |fqn: String| -> Option<String> { self.cx.class_absent(&fqn).then_some(fqn) };
        match receiver {
            Callee::Construct { class } => engine(self.cx.class_fqn(class))
                .is_some_and(|c| steins_catalog::engine_constructor_by_value(&c)),
            Callee::Method { receiver, method, .. } => {
                let class = match receiver {
                    Receiver::New { class, .. } => Some(self.cx.class_fqn(class)),
                    Receiver::Var(v) => {
                        declared_receiver_class(self.cx, self.store, v).map(|c| c.0)
                    }
                    _ => None,
                };
                class
                    .and_then(engine)
                    .is_some_and(|c| steins_catalog::engine_method_by_value(&c, method))
            }
            _ => false,
        }
    }
}

/// The by-reference parameter an argument in `slot` may fill, if any.
fn filled<'p>(params: &'p [Param], slot: &HandedSlot) -> Option<&'p Param> {
    let tail = params.last().filter(|p| p.variadic);
    let p = match slot {
        HandedSlot::Position(at) => params.get(*at as usize).or(tail),
        HandedSlot::Named(name) => params.iter().find(|p| &p.name == name).or(tail),
        HandedSlot::Unknown => params.iter().find(|p| p.by_ref),
    };
    p.filter(|p| p.by_ref)
}

/// How a constructor whose body is not read takes the argument in `slot`.
fn kept_or_by_value(params: &[Param], slot: &HandedSlot) -> Passing {
    match filled(params, slot) {
        Some(_) => Passing::Kept,
        None => Passing::ByValue,
    }
}

/// What a project callee does with the reference its parameter `p` binds. A variadic one
/// gathers the references in an array the body may store without naming any of them.
fn by_ref(cx: &Cx, body: Option<(usize, &Scope)>, p: &Param) -> Passing {
    match body {
        Some((file, scope)) if !p.variadic && !may_keep(&cx.at(file), scope, &p.name) => {
            Passing::RefOnce
        }
        _ => Passing::Kept,
    }
}

/// Whether a body may leave a reference to its by-reference parameter `param` behind: its
/// signature does (it returns by reference, or promotes one: [`Scope::keeps_ref_params`]),
/// it holds a reference construct, it is a generator (whose frame outlives the call), it reads
/// its frame through `get_defined_vars()`, or it passes the parameter on to a callee that is
/// not known to take it by value or to let it go.
fn may_keep(cx: &Cx, scope: &Scope, param: &str) -> bool {
    if scope.poisoned || scope.is_generator || scope.keeps_ref_params {
        return true;
    }
    let store = Store::default();
    let reader = Reader {
        cx,
        scope,
        this_exact: None,
        enclosing_class: scope_class(scope),
        env: None,
        store: &store,
        stale: Stale::All,
        fresh: Vec::new(),
    };
    let mut keeps = false;
    visit(&scope.stmts, &mut |s| {
        let Some(uses) = s.uses.as_deref() else { return };
        keeps = keeps
            || uses.takes_frame
            || uses.names.iter().any(|u| {
                u.name == param && u.handed.iter().any(|h| reader.passes_on(h))
            });
    });
    keeps
}

impl Reader<'_, '_> {
    /// Whether the argument reaches a callee that may keep it, without reading another
    /// project body: one that takes it by reference may.
    fn passes_on(&self, h: &Handed) -> bool {
        if let HandedTo::Function(r) = &h.to
            && let FnResolution::User(site) = self.cx.resolve_function(r)
        {
            return filled(&self.cx.fn_decl(site).params, &h.slot).is_some();
        }
        if let HandedTo::Method(span) = &h.to
            && let Some(receiver) = self.method_at(*span)
        {
            let class = self.enclosing_class;
            let t = resolve_declaration_target(self.cx, &receiver, self.store, None, class, false);
            return t.is_none_or(|(t, _)| filled(&t.method.params, &h.slot).is_some());
        }
        matches!(&h.to, HandedTo::Function(_) | HandedTo::Anonymous(_))
            && self.passing(h) == Passing::Kept
            || matches!(&h.to, HandedTo::New(_) | HandedTo::Value(_) | HandedTo::Unknown)
    }
}

/// How the engine function `name` takes the argument in `slot`. Arginfo answers which
/// positions are references, and [`steins_catalog::retains_reference`] which are held.
fn builtin(name: &str, slot: &HandedSlot) -> Passing {
    if steins_catalog::retains_reference(name) {
        return Passing::Kept;
    }
    let Some(facts) = steins_catalog::param_facts(name) else {
        let by_value = matches!(slot, HandedSlot::Position(at)
            if steins_catalog::by_value_arg(name, *at as usize) == Some(true));
        return if by_value { Passing::ByValue } else { Passing::RefOnce };
    };
    let at = match slot {
        HandedSlot::Position(at) => Some(*at as usize),
        HandedSlot::Named(n) => facts.param_names.iter().position(|p| p == n),
        HandedSlot::Unknown => None,
    };
    let by_ref = match at {
        Some(at) => {
            facts.by_ref.contains(&at)
                || facts.variadic.iter().any(|v| *v <= at && facts.by_ref.contains(v))
        }
        None => !facts.by_ref.is_empty(),
    };
    if by_ref { Passing::RefOnce } else { Passing::ByValue }
}
