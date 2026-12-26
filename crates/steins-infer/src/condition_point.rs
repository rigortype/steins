//! The path rule of the every-arm verdict (ADR-0109 §2.1, issue #554): where control
//! reaches a site only if a condition the walk did not decide came out one way.
//!
//! An abstract premise (`int $v`) over-approximates the values that reach the point it was
//! minted at. "Every value is refused" is a definite finding only where the site is reached
//! whenever that point is, and it stops being so at a **condition point**: the condition may
//! be one no value of the premise satisfies (`$w = $v; if (is_string($w)) { f($v); }` over
//! `int $v`), and the side it guards is then dead.
//!
//! ```text
//! construct                                 condition point                handed back
//! ----------------------------------------- ------------------------------ ----------------
//! if / elseif / else side, match and        entry, under a Maybe verdict   at a join every
//!   switch arm, default                                                    live side reaches
//! a side that exits, an arm-less `match`,   what runs after it             no
//!   an unwalked `switch`
//! a statement or header with an exit in an  its own checks, and what       no
//!   operand (`f($w) or die();`), or a call  runs after it
//!   declared `never`
//!   ([`crate::undecided_exit`])
//! assert(T), a call with an Always          what runs after it             no
//!   `@phpstan-assert`
//! while / for / do-while                    the body's entry, and what     no
//!                                           runs after the loop, under an
//!                                           undecided header
//! foreach                                   the body's entry               for the names the
//!                                                                          body leaves alone,
//!                                                                          unless it can exit
//! try                                       a catch's entry, and what      no
//!                                           runs after the `try`
//! goto label                                the label                      no
//! ```
//!
//! At a condition point every fact and lane is marked ([`Known::guarded`],
//! `ContractArm::guarded`), and [`Store::past_condition`] with them for the names that hold
//! neither. The exception is a name the guard narrowed exactly ([`crate::exact_guard`]),
//! which keeps the mark it had before the guard.
//!
//! The mark travels with the value ([`inherits_guarded`]). It says nothing of which values
//! remain, so no other verdict reads it, and `Known::thinned` does not travel with it.

use std::collections::HashMap;

use steins_syntax::{ArgValue, CallExpr, CondExpr};

use crate::conjunct_writes::mask_stale_conjuncts;
use crate::env::{Known, Store};
use crate::exact_guard::Subject;
use crate::fold::Folder;
use crate::oneof_guard::{OneOfGuard, names_read};
use crate::side_writes::SideWrites;
use crate::walk::WalkCx;

/// Whether `name` is past a condition point its guard did not decide: the bit of its fact
/// or its lane, or of the path where it holds neither.
pub(crate) fn is_guarded(name: &str, env: &HashMap<String, Known>, store: &Store) -> bool {
    let lane = store.contract.get(name).is_some_and(|arms| arms.iter().any(|a| a.guarded));
    env.get(name).map_or_else(|| store.path_guarded(name), |k| k.guarded || lane)
}

/// Mark whatever `name` holds, where `guarded`.
pub(crate) fn mark_guarded(
    guarded: bool,
    name: &str,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if !guarded {
        return;
    }
    if let Some(k) = env.get_mut(name) {
        k.guarded = true;
    }
    if let Some(arms) = store.contract.get_mut(name) {
        arms.iter_mut().for_each(|a| a.guarded = true);
    }
}

/// Whether a value takes the mark from what it mentions: a copy, an element read back, a
/// concatenation, a fold, a call's arguments, a closure's captures and the closure called
/// (`call` is the statement's own, for an argument the value does not carry). The result of a call
/// takes it past any condition point, since the guard may have tested the same call:
/// `if (is_string(g())) { f(g()); }`.
pub(crate) fn inherits_guarded(
    value: &ArgValue,
    call: Option<&CallExpr>,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    ((call.is_some() || runs_a_call(value)) && store.past_condition)
        || names_read(value, call).iter().any(|n| is_guarded(n, env, store))
}

fn runs_a_call(value: &ArgValue) -> bool {
    match value {
        ArgValue::Call(..) | ArgValue::MethodCall { .. } | ArgValue::New(..) => true,
        ArgValue::Array(items) => items.iter().any(|(_, v)| runs_a_call(v)),
        ArgValue::Ternary { then_val: a, else_val: b, .. }
        | ArgValue::Coalesce(a, b, _)
        | ArgValue::Concat(a, b)
        | ArgValue::Binary { lhs: a, rhs: b, .. }
        | ArgValue::Logical { lhs: a, rhs: b, .. }
        | ArgValue::OffsetRead { base: a, key: b } => runs_a_call(a) || runs_a_call(b),
        ArgValue::Not(v) | ArgValue::Cast { operand: v, .. } => runs_a_call(v),
        _ => false,
    }
}

/// Mark every fact and lane of the pair but `except`.
fn mark_but(env: &mut HashMap<String, Known>, store: &mut Store, except: impl Fn(&str) -> bool) {
    for (name, k) in env.iter_mut() {
        k.guarded |= !except(name);
    }
    for (name, arms) in &mut store.contract {
        if !except(name) {
            arms.iter_mut().for_each(|a| a.guarded = true);
        }
    }
    store.past_condition = true;
}

/// A condition point whose guard decided nothing.
pub(crate) fn mark_all(env: &mut HashMap<String, Known>, store: &mut Store) {
    mark_but(env, store, |_| false);
}

/// Control may have left the walked list here on a condition the walk did not decide, by a
/// `return`, a `throw`, a jump or the engine's own error: mark what runs after it, and
/// record the exit for the construct around it ([`WalkCx::path_exits`]).
pub(crate) fn pass_exit(w: &WalkCx, env: &mut HashMap<String, Known>, store: &mut Store) {
    w.path_exits.set(w.path_exits.get() + 1);
    mark_all(env, store);
}

/// The marks a pair held before a construct's condition point, to hand back after it.
pub(crate) struct Before {
    guarded: HashMap<String, bool>,
    past_condition: bool,
    exits: u64,
}

impl Before {
    pub(crate) fn read(w: &WalkCx, env: &HashMap<String, Known>, store: &Store) -> Before {
        let names = env.keys().chain(store.contract.keys());
        Before {
            guarded: names.map(|n| (n.clone(), is_guarded(n, env, store))).collect(),
            past_condition: store.past_condition,
            exits: w.path_exits.get(),
        }
    }

    /// The mark `name` had, or that of the path where it held nothing.
    fn of(&self, name: &str) -> bool {
        self.guarded.get(name).copied().unwrap_or(self.past_condition)
    }

    /// Record the mark of a name the guard forgot before the read.
    pub(crate) fn hold(&mut self, name: &str, guarded: bool) {
        self.guarded.insert(name.to_owned(), guarded);
    }

    /// Whether any walked part of the construct may have been left on the way
    /// ([`WalkCx::path_exits`]).
    pub(crate) fn left(&self, w: &WalkCx) -> bool {
        w.path_exits.get() != self.exits
    }

    /// Whether handing back can change anything: a path already marked has nothing to
    /// return to.
    pub(crate) fn worth_handing_back(&self) -> bool {
        !self.past_condition || self.guarded.values().any(|g| !g)
    }

    /// Mark one side, but for the names its guard `decided`: each goes back to the mark it
    /// had, whatever minted its fact.
    pub(crate) fn mark_side(
        &self,
        decided: &[String],
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        for name in decided {
            let was = self.of(name);
            if let Some(k) = env.get_mut(name) {
                k.guarded = was;
            }
            if let Some(arms) = store.contract.get_mut(name) {
                arms.iter_mut().for_each(|a| a.guarded = was);
            }
        }
        mark_but(env, store, |name| decided.iter().any(|d| d == name));
    }

    /// The construct is behind and every way through it arrives here: a name nothing in it
    /// wrote is back on the path it was on.
    pub(crate) fn hand_back(
        &self,
        writes: &SideWrites,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        for (name, k) in env.iter_mut() {
            if !writes.contains(name) {
                k.guarded = self.of(name);
            }
        }
        for (name, arms) in &mut store.contract {
            if !writes.contains(name) {
                let was = self.of(name);
                arms.iter_mut().for_each(|a| a.guarded = was);
            }
        }
        store.past_condition = self.past_condition;
    }
}

/// One side of an undecided guard, read before the guard's narrowing is applied to it.
pub(crate) struct SideEntry<'c> {
    cond: std::borrow::Cow<'c, CondExpr>,
    then: bool,
    before: Before,
    /// The one name every atom reads, where the walk holds it.
    subject: Option<Subject>,
    /// The names the guard decided member by member (`oneof_guard`).
    decided: Vec<String>,
}

impl<'c> SideEntry<'c> {
    pub(crate) fn read(
        w: &WalkCx,
        cond: &'c CondExpr,
        then: bool,
        guards: &[OneOfGuard],
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Self {
        let cond = mask_stale_conjuncts(w.cx, cond);
        let subject = Subject::of(&cond, env, store);
        let decided = guards.iter().filter(|g| g.sides.is_some()).map(|g| g.var.clone()).collect();
        SideEntry { cond, then, before: Before::read(w, env, store), subject, decided }
    }

    /// Mark the side, once the guard's narrowing stands in `env` and `store`.
    pub(crate) fn enter(
        self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        let decided = self.decided_names(w, folder, env, store);
        self.before.mark_side(&decided, env, store);
    }

    pub(crate) fn into_before(self) -> Before {
        self.before
    }

    /// The names the side leaves on the path they were on, `env` and `store` being what the
    /// guard's narrowing left ([`crate::exact_guard`]).
    pub(crate) fn decided_names(
        &self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Vec<String> {
        let mut decided = self.decided.clone();
        let exact = self.subject.as_ref().filter(|s| {
            s.narrowed_exactly(w, folder, (&self.cond, self.then), env, store)
        });
        decided.extend(exact.map(|s| s.name().to_owned()));
        decided
    }
}
