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
//! a side that exits, `f($w) or die();`,     what runs after it             no
//!   an arm-less `match`, an unwalked
//!   `switch`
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
//! neither. The exception is a name the guard itself decided: every undecided atom of the
//! guard reads that name and nothing else, and narrows it to something non-empty
//! ([`SideEntry::enter`]). Such a name keeps the mark it had before the guard.
//!
//! The mark travels with the value ([`path_bits`]), as `thinned` does. It says nothing of
//! which values remain, so no other verdict reads it.

use std::collections::HashMap;

use steins_contract::ContractTy;
use steins_domain::{Certainty, Fact};
use steins_syntax::{ArgValue, CallExpr, Callee, CondExpr, Receiver};

use crate::branch::{apply_branch_vocabularies, atom_verdict};
use crate::conjunct_writes::mask_stale_conjuncts;
use crate::env::{Known, Store, join_envs};
use crate::fold::Folder;
use crate::oneof_guard::{OneOfGuard, collect_reads};
use crate::resource::mentioned_vars;
use crate::side_writes::SideWrites;
use crate::walk::WalkCx;

type Pair = (HashMap<String, Known>, Store);

/// The two properties of the path to a binding, rather than of its fact:
/// [`Known::thinned`] and [`Known::guarded`].
#[derive(Clone, Copy, Default)]
pub(crate) struct PathBits {
    pub(crate) thinned: bool,
    pub(crate) guarded: bool,
}

impl PathBits {
    /// Add these bits to whatever `name` holds.
    pub(crate) fn mark(self, name: &str, env: &mut HashMap<String, Known>, store: &mut Store) {
        if let Some(k) = env.get_mut(name) {
            k.thinned |= self.thinned;
            k.guarded |= self.guarded;
        }
        if self.guarded && let Some(arms) = store.contract.get_mut(name) {
            arms.iter_mut().for_each(|a| a.guarded = true);
        }
    }
}

/// The bits of one name.
pub(crate) fn name_bits(name: &str, env: &HashMap<String, Known>, store: &Store) -> PathBits {
    let known = env.get(name);
    let lane = store.contract.get(name).is_some_and(|arms| arms.iter().any(|a| a.guarded));
    PathBits {
        thinned: known.is_some_and(|k| k.thinned),
        guarded: known.map_or_else(|| store.path_guarded(name), |k| k.guarded || lane),
    }
}

/// The bits a value takes from what it mentions: a copy, an element read back, a
/// concatenation, a fold, a call's arguments, a closure's captures and the closure called
/// (`call` is the statement's own, since `$f()` lowers to no value). The result of a call
/// is `guarded` past any condition point, since the guard may have tested the same call:
/// `if (is_string(g())) { f(g()); }`.
pub(crate) fn path_bits(
    value: &ArgValue,
    call: Option<&CallExpr>,
    env: &HashMap<String, Known>,
    store: &Store,
) -> PathBits {
    let mut names: Vec<&str> = Vec::new();
    mentioned_vars(value, &mut names);
    if let Some(c) = call {
        match &c.receiver {
            Callee::DynamicVar(v) | Callee::Method { receiver: Receiver::Var(v), .. } => {
                names.push(v);
            }
            _ => {}
        }
        for a in &c.args {
            mentioned_vars(&a.value, &mut names);
        }
    }
    match value {
        ArgValue::MethodCall { callee: Callee::DynamicVar(v), .. } => names.push(v),
        ArgValue::PropFetch { var, .. } => names.push(var),
        _ => {}
    }
    let calls = call.is_some() || runs_a_call(value);
    let start = PathBits { thinned: false, guarded: calls && store.past_condition };
    names.iter().map(|n| name_bits(n, env, store)).fold(start, |acc, b| PathBits {
        thinned: acc.thinned || b.thinned,
        guarded: acc.guarded || b.guarded,
    })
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
            guarded: names.map(|n| (n.clone(), name_bits(n, env, store).guarded)).collect(),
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
    /// The one name every atom reads, with a pair holding what it holds.
    sole: Option<(String, Pair)>,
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
        let mut reads = Vec::new();
        collect_reads(&cond, &mut reads);
        reads.sort_unstable();
        reads.dedup();
        let sole = match reads.as_slice() {
            [only] => Some((only.clone(), only_of(only, env, store))),
            _ => None,
        };
        let decided = guards.iter().filter(|g| g.sides.is_some()).map(|g| g.var.clone()).collect();
        SideEntry { cond, then, before: Before::read(w, env, store), sole, decided }
    }

    /// Mark the side, once the guard's narrowing stands in `env` and `store`.
    pub(crate) fn enter(
        self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        let decided = self.decided_names(w, folder);
        self.before.mark_side(&decided, env, store);
    }

    pub(crate) fn into_before(self) -> Before {
        self.before
    }

    pub(crate) fn decided_names(&self, w: &WalkCx, folder: &mut dyn Folder) -> Vec<String> {
        let mut decided = self.decided.clone();
        if let Some((name, pair)) = &self.sole {
            let mut pair = pair.clone();
            if models(w, folder, &self.cond, self.then, name, &mut pair) == Some(true) {
                decided.push(name.clone());
            }
        }
        decided
    }
}

/// What the walk holds of `name`, alone: the guard's atoms read nothing else.
fn only_of(name: &str, env: &HashMap<String, Known>, store: &Store) -> Pair {
    let mut alone = Store::default();
    if let Some(arms) = store.contract.get(name) {
        alone.contract.insert(name.to_owned(), arms.clone());
    }
    if let Some(m) = store.members.get(name) {
        alone.members.insert(name.to_owned(), m.clone());
    }
    if let Some(c) = store.cases.get(name) {
        alone.cases.insert(name.to_owned(), c.clone());
    }
    (env.get(name).map(|k| (name.to_owned(), k.clone())).into_iter().collect(), alone)
}

/// Whether the guard holding at `then` is decided by what it says of `name`: every atom it
/// needs is one the walk decides, or narrows `name` to something non-empty. `Some(true)`
/// where an atom narrowed it, `None` where one is not modelled or leaves nothing. `pair` is
/// left as the guard leaves it.
fn models(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    then: bool,
    name: &str,
    pair: &mut Pair,
) -> Option<bool> {
    match cond {
        CondExpr::Not(c) => models(w, folder, c, !then, name, pair),
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _)
            if then == matches!(cond, CondExpr::And(..)) =>
        {
            let first = models(w, folder, a, then, name, pair)?;
            Some(models(w, folder, b, then, name, pair)? || first)
        }
        // One operand is enough, so each stands alone.
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) => {
            let mut other = pair.clone();
            let first = models(w, folder, a, then, name, pair)?;
            let second = models(w, folder, b, then, name, &mut other)?;
            *pair = join_envs(vec![std::mem::take(pair), other]);
            Some(first || second)
        }
        atom => {
            let verdict = atom_verdict(w, folder, atom, &pair.0, &pair.1);
            if verdict != Certainty::Maybe {
                return ((verdict == Certainty::Yes) == then).then_some(false);
            }
            let mut reads = Vec::new();
            collect_reads(atom, &mut reads);
            if reads.is_empty() {
                return None;
            }
            let was = held(name, &pair.0, &pair.1);
            apply_branch_vocabularies(w, folder, atom, then, &mut pair.0, &mut pair.1);
            narrowed(name, &was, &pair.0, &pair.1).then_some(true)
        }
    }
}

/// The fact and the declared arms of a name.
pub(crate) type Held = (Option<Fact>, Vec<ContractTy>);

/// Whether what `name` holds is no longer `was`, and is not nothing.
pub(crate) fn narrowed(
    name: &str,
    was: &Held,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    let now = held(name, env, store);
    let lost = was.0.is_some() && now.0.is_none();
    let nothing = now.0.is_none() && now.1.is_empty();
    *was != now && !lost && !nothing && !store.contract_emptied(name)
}

pub(crate) fn held(name: &str, env: &HashMap<String, Known>, store: &Store) -> Held {
    let arms = store.contract_arms(name).unwrap_or(&[]);
    (env.get(name).and_then(|k| k.fact.clone()), arms.iter().map(|a| a.ty.clone()).collect())
}
