//! **Fact liveness** (ADR-0110): the one gate every check that reads a local's fact
//! passes. It is applied by forgetting: a fact the gate refuses is dropped from the env
//! and the store before the statement is judged, so a value read, a declared lane, a heap
//! binding, a stored condition and a suspect value are all refused by the same drop and no
//! check asks a question of its own.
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
//!   before a read.
//!
//! A name becomes exposed where it is a by-reference parameter of the frame, or is handed
//! to a callee that may keep the reference ([`Passing::Kept`]). It stops being exposed at
//! `unset($v)` and nowhere else, since an assignment writes through the reference. In-frame
//! references (`$r = &$v`, `use (&$v)`, `global`) poison the scope instead (ADR-0001).
//!
//! A structured construct applies the gate at each header it evaluates ([`enter_header`]),
//! and a construct whose parts run out of order (a loop, a `try`) first exposes what any of
//! its parts exposes ([`enter_construct`]).

use std::collections::{HashMap, HashSet};

use steins_contract::ContractTy;
use steins_domain::{Fact, Val};
use steins_syntax::{
    ArmLanding, Callee, CondExpr, Handed, HandedSlot, HandedTo, Header, LocalUse, NameRef, Param,
    Receiver, Scope, Span, Stmt, StmtKind,
};

use crate::by_value::{is_assert_read_site, is_dump_read_site};
use crate::cx::Cx;
use crate::descent::scope_class;
use crate::dispatch::{declared_receiver_class, resolve_call_target, resolve_declaration_target};
use crate::env::{Known, Store, Stratum, arms_stratum};
use crate::fold::Folder;
use crate::project::FnResolution;
use crate::rebind::{foreign_run, may_run_userland, suspension_reaches_every_local};
use crate::shapes::offset_base_may_be_object;
use crate::walk::{WalkCx, frame_is_top_level};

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
    if w.scope.poisoned {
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
    let reader = Reader::of_walk(w, store, Stale::Names(rebound));
    let mut run = Run {
        exposes: names.iter().filter(|u| reader.exposes(u)).map(|u| u.name.clone()).collect(),
        unset: names.iter().filter(|u| u.unset).map(|u| u.name.clone()).collect(),
        foreign: false,
    };
    let rewritten: Vec<&String> = names
        .iter()
        .filter(|u| u.mentions > 1 && u.name != "this" && reader.may_write(u))
        .map(|u| &u.name)
        .collect();
    for name in rewritten {
        forget(name, env, store);
    }
    if suspension_reaches_every_local(w.scope, stmt) {
        env.clear();
        store.clear();
    }
    if store.exposed.is_empty() && run.exposes.is_empty() {
        return run;
    }
    // An unwalked construct may iterate anything.
    run.foreign = unwalked
        || offset_written(&stmt.kind).is_some_and(|base| {
            offset_base_may_be_object(base, env) && !holds_an_array(base, env, store)
        })
        || foreign_run(w.cx, folder, stmt);
    // A run before a read: only a statement that is one call reads everything first.
    if run.foreign && !one_call {
        forget_exposed(None, env, store);
    }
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
        if self.foreign {
            forget_exposed(target, env, store);
        }
    }

    /// Forget what a condition's narrowing said about an exposed name, where a foreign run
    /// of the same condition may have come after the test.
    pub(crate) fn forget_narrowed(&self, env: &mut HashMap<String, Known>, store: &mut Store) {
        if self.foreign {
            forget_exposed(None, env, store);
        }
    }

    /// Whether the run may have rewritten `name`.
    pub(crate) fn may_rewrite(&self, name: &str, store: &Store) -> bool {
        self.foreign && store.exposed.contains(name)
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
    if w.scope.poisoned {
        return false;
    }
    let rebound = construct_writes(&stmt.kind);
    expose_traces(w, &[std::slice::from_ref(stmt)], Stale::Names(rebound), store);
    if store.exposed.is_empty() {
        return false;
    }
    let mut foreign = false;
    visit(std::slice::from_ref(stmt), &mut |s| {
        foreign = foreign
            || match &s.kind {
                // An iterator's own code runs between the iterations.
                StmtKind::Foreach { subject, .. } => {
                    s.span != stmt.span
                        || !subject.as_deref().is_some_and(|v| holds_an_array(v, env, store))
                }
                // Nor is the base's entry value the one a later iteration writes to.
                kind if offset_written(kind).is_some() => true,
                StmtKind::Opaque { .. } => true,
                _ => foreign_run(w.cx, folder, s),
            };
    });
    foreign
}

/// Expose every name the scope exposes anywhere, where a `goto` may land in the middle of
/// its trace (ADR-0103).
pub(crate) fn enter_scope(w: &WalkCx, store: &mut Store) {
    if w.scope.poisoned {
        return;
    }
    let mut labelled = false;
    visit(&w.scope.stmts, &mut |s| labelled |= matches!(s.kind, StmtKind::Label { .. }));
    if labelled {
        expose_traces(w, &[&w.scope.stmts], Stale::All, store);
    }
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
    if w.scope.poisoned {
        return;
    }
    expose_traces(w, &[arm], Stale::All, store);
    if !store.exposed.is_empty() && may_run_userland(w.cx, folder, &landing.runs) {
        forget_exposed(None, env, store);
    }
}

/// Forget `name` in every lane. The object or handle it holds escapes with it, since the
/// statement's own calls are still to be applied and can no longer find it by name.
fn forget(name: &str, env: &mut HashMap<String, Known>, store: &mut Store) {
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
    let names: Vec<String> =
        store.exposed.iter().filter(|n| Some(n.as_str()) != except).cloned().collect();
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

/// The base of an offset write, which runs `offsetSet` or `offsetUnset` on an object.
fn offset_written(kind: &StmtKind) -> Option<&str> {
    match kind {
        StmtKind::OffsetWrite { base, .. }
        | StmtKind::OffsetAppend { base, .. }
        | StmtKind::OffsetUnset { base, .. } => Some(base),
        _ => None,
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
    matches!(
        env.get(name).filter(|k| k.stratum == Stratum::Verified).and_then(|k| k.fact.as_ref()),
        Some(Fact::Shape { nullable: false, .. } | Fact::Singleton(Val::Array(_)))
    ) || store.contract_arms(name).is_some_and(|arms| {
        arms_stratum(arms) == Stratum::Verified && arms.iter().all(|a| array(&a.ty))
    })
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
fn visit<'s>(stmts: &'s [Stmt], f: &mut dyn FnMut(&'s Stmt)) {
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

fn expose_traces(w: &WalkCx, traces: &[&[Stmt]], stale: Stale, store: &mut Store) {
    let mut names = Vec::new();
    {
        let reader = Reader::of_walk(w, store, stale);
        for trace in traces {
            visit(trace, &mut |s| {
                let uses = s.uses.as_deref().map_or(&[][..], |u| &u.names);
                names.extend(uses.iter().filter(|u| reader.exposes(u)).map(|u| u.name.clone()));
            });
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
    store: &'r Store,
    stale: Stale,
}

impl<'r, 'a> Reader<'r, 'a> {
    fn of_walk(w: &'r WalkCx<'a, 'r>, store: &'r Store, stale: Stale) -> Self {
        Self {
            cx: w.cx,
            scope: w.scope,
            this_exact: w.this_exact,
            enclosing_class: w.enclosing_class,
            store,
            stale,
        }
    }

    fn may_write(&self, u: &LocalUse) -> bool {
        u.written || u.handed.iter().any(|h| self.passing(h) != Passing::ByValue)
    }

    fn exposes(&self, u: &LocalUse) -> bool {
        u.name != "this" && u.handed.iter().any(|h| self.passing(h) == Passing::Kept)
    }

    fn passing(&self, h: &Handed) -> Passing {
        match &h.to {
            HandedTo::Function(r) => self.function(r, &h.slot),
            HandedTo::New(class) => {
                self.method(&Callee::Construct { class: class.clone() }, &h.slot)
            }
            HandedTo::Method(span) => match self.method_at(*span) {
                Some(receiver) => self.method(receiver, &h.slot),
                None => Passing::Kept,
            },
            HandedTo::Unknown => Passing::Kept,
        }
    }

    /// The receiver of the call at `span`, unless the store no longer describes it.
    fn method_at(&self, span: Span) -> Option<&'r Callee> {
        let callee = &self.scope.method_call_at(span)?.receiver;
        if let Callee::Method { receiver: Receiver::Var(v), .. } = callee {
            let stale = match &self.stale {
                Stale::Names(names) => names.contains(v),
                Stale::All => true,
            };
            if stale {
                return None;
            }
        }
        Some(callee)
    }

    fn function(&self, r: &NameRef, slot: &HandedSlot) -> Passing {
        if is_dump_read_site(self.cx, r) || is_assert_read_site(self.cx, r) {
            return Passing::ByValue;
        }
        match self.cx.resolve_function(r) {
            FnResolution::Builtin(name) => builtin(&name, slot),
            FnResolution::User(site) => {
                let body = self.cx.fn_scope(site);
                let Some(p) = filled(&self.cx.fn_decl(site).params, slot) else {
                    // A body that reaches the globals reaches the top-level frame's locals.
                    let reaches = frame_is_top_level() && body.is_none_or(|(_, s)| s.poisoned);
                    return if reaches { Passing::RefOnce } else { Passing::ByValue };
                };
                by_ref(self.cx, body, p)
            }
            FnResolution::Unknown => Passing::Kept,
        }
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
    /// value ([`steins_catalog::engine_constructor_by_value`], or a mined argument row).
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
                    .is_some_and(|c| steins_catalog::method_arg_reach(&c, method).is_some())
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

/// Whether a body may leave a reference to its by-reference parameter `param` behind: it
/// holds a reference construct, it is a generator (whose frame outlives the call), it reads
/// its frame through `get_defined_vars()`, or it passes the parameter on to a callee that is
/// not known to take it by value or to let it go.
fn may_keep(cx: &Cx, scope: &Scope, param: &str) -> bool {
    if scope.poisoned || scope.is_generator {
        return true;
    }
    let store = Store::default();
    let reader = Reader {
        cx,
        scope,
        this_exact: None,
        enclosing_class: scope_class(scope),
        store: &store,
        stale: Stale::All,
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
            let t = resolve_declaration_target(self.cx, receiver, self.store, None, class, false);
            return t.is_none_or(|(t, _)| filled(&t.method.params, &h.slot).is_some());
        }
        matches!(&h.to, HandedTo::Function(r) if self.function(r, &h.slot) == Passing::Kept)
            || matches!(&h.to, HandedTo::New(_) | HandedTo::Unknown)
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
