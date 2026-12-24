//! Which names an undecided guard narrowed **exactly** (ADR-0109 §2.1, issue #554), and so
//! leaves on the path they were on: `if (is_int($v)) { takesString($v); }` over `mixed $v`
//! throws for a value the parameter admits, while `if (ctype_upper($s))` past an
//! `is_numeric($s)` holds for no string at all.
//!
//! A narrowing is sound: what is held after it covers every value held before that passes
//! the guard. It is exact where it covers no other, and that is asked rather than listed:
//! the guard is put again to what the name holds after it. A guard that always comes out
//! that way on what is left leaves exactly the values that pass it, and what is left is
//! not empty, so one of them passes.
//!
//! That one passes is not yet that one arrives. The caller of a function may pass any value
//! of a parameter's type; a call's result, an engine envelope or a read is an upper bound,
//! and `strlen($s . 'a')` is never the `0` its `int<0, max>` admits (D18). So the name has
//! to be a parameter, and not written since.
//!
//! ```text
//! a name n is exempt on a side of a guard where
//! E1  n is a parameter holding what was passed, and the walk held it    [`basis`]
//! E2  every atom reads n alone, and narrows it unless it is decided     [`narrowed_by_each`]
//! E3  asked again of what n holds after it, each atom is decided        [`settled`]
//! E4  what n holds is not empty                                         [`holds_something`]
//! ```
//!
//! An atom the walk decides for the side asks for nothing: reaching the guard is reaching
//! the side. `&&` that holds and `||` that fails need every operand, asked of the state the
//! whole guard leaves. `||` that holds and `&&` that fails need one operand, asked of the
//! state the two leave together.
//!
//! A verdict the engine does not have answers `Maybe`, and the name is marked: a guard that
//! proves a predicate of a string without being one (`ctype_*`, `str_starts_with`,
//! `class_exists`), `instanceof`, a loose comparison, a user's predicate.

use std::collections::HashMap;

use steins_domain::{Certainty, Fact, Val};
use steins_syntax::{CondExpr, CondOperand, MatchArmT};

use crate::branch::{apply_branch_vocabularies, apply_cond_side, atom_verdict};
use crate::env::{Known, Root, Store, Stratum, val_of};
use crate::fold::Folder;
use crate::oneof_guard::collect_reads;
use crate::predicates::{TypePred, pred_holds_on_arm, type_predicate};
use crate::refine::{
    Refine, exact_refinement, refine_holds_on_arm, refine_holds_on_fact, states_float,
};
use crate::walk::WalkCx;

type Pair = (HashMap<String, Known>, Store);

/// The guard's one name, with a pair holding what the walk held of it before the guard.
#[derive(Clone)]
pub(crate) struct Subject {
    name: String,
    basis: Basis,
    pair: Pair,
}

/// What a name's narrowing is judged by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Basis {
    /// The value fact: the name held one, or is declared top.
    Fact,
    /// The declared arms. A fact a guard mints over them is one arm's reading and says
    /// nothing of an arm the guard could not judge (`callable` under `is_string`).
    Lane,
}

impl Subject {
    /// The one name `cond` reads, where the walk holds it.
    pub(crate) fn of(
        cond: &CondExpr,
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Option<Subject> {
        let mut reads = Vec::new();
        collect_reads(cond, &mut reads);
        let name = reads.pop()?;
        if reads.iter().any(|r| *r != name) {
            return None;
        }
        let basis = basis(&name, env, store)?;
        let pair = only_of(&name, env, store);
        Some(Subject { name, basis, pair })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Whether `cond` holding at `then` narrowed the name exactly, `env` and `store` being
    /// what it left.
    pub(crate) fn narrowed_exactly(
        &self,
        w: &WalkCx,
        folder: &mut dyn Folder,
        (cond, then): (&CondExpr, bool),
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> bool {
        let mut pair = self.pair.clone();
        let mut asked = Vec::new();
        narrowed_by_each(w, folder, (cond, then), self, &mut pair, &mut asked)
            && holds_something(&self.name, self.basis, env, store)
            && asked.into_iter().all(|(c, t)| settled(w, folder, (c, t), self, env, store))
    }
}

/// E1: how the walk holds `name`, or `None` where it is not a parameter holding what the
/// caller passed ([`Store::roots`]), or holds nothing the walk can answer for. An `Asserted`
/// fact is a docblock's word, and so is a lane one arm of which is, or that a docblock left
/// a type out of.
fn basis(name: &str, env: &HashMap<String, Known>, store: &Store) -> Option<Basis> {
    let root = store.roots.get(name)?;
    if let Some(k) = env.get(name) {
        return (k.fact.is_some() && k.stratum == Stratum::Verified).then_some(Basis::Fact);
    }
    if *root == Root::Top {
        return Some(Basis::Fact);
    }
    let arms = store.contract_arms(name)?;
    let whole = arms.iter().all(|a| {
        a.stratum == Stratum::Verified && !a.open && a.off_lane.is_none() && !a.has_record()
    });
    whole.then_some(Basis::Lane)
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
    if let Some(root) = store.roots.get(name) {
        alone.roots.insert(name.to_owned(), *root);
    }
    (env.get(name).map(|k| (name.to_owned(), k.clone())).into_iter().collect(), alone)
}

/// E2, with `pair` left as the guard leaves it. `asked` collects the parts that were not
/// decided where they stand, for E3 to put again to the final state.
fn narrowed_by_each<'c>(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (cond, then): (&'c CondExpr, bool),
    of: &Subject,
    pair: &mut Pair,
    asked: &mut Vec<(&'c CondExpr, bool)>,
) -> bool {
    match cond {
        CondExpr::Not(c) => narrowed_by_each(w, folder, (c, !then), of, pair, asked),
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) if needs_both(cond, then) => {
            narrowed_by_each(w, folder, (a, then), of, pair, asked)
                && narrowed_by_each(w, folder, (b, then), of, pair, asked)
        }
        part => {
            if settled(w, folder, (part, then), of, &pair.0, &pair.1) {
                return true;
            }
            asked.push((part, then));
            // One operand is enough, so neither has to narrow: E3 asks for the one.
            if matches!(part, CondExpr::And(..) | CondExpr::Or(..)) {
                apply_cond_side(w, folder, part, then, &mut pair.0, &mut pair.1);
                return true;
            }
            let mut reads = Vec::new();
            collect_reads(part, &mut reads);
            let was = held(&of.name, pair);
            apply_branch_vocabularies(w, folder, part, then, &mut pair.0, &mut pair.1);
            !reads.is_empty() && held(&of.name, pair) != was
        }
    }
}

/// Whether a connective needs both operands to come out at `then`.
fn needs_both(cond: &CondExpr, then: bool) -> bool {
    then == matches!(cond, CondExpr::And(..))
}

/// The fact and the declared arms of a name.
fn held(name: &str, pair: &Pair) -> (Option<Fact>, Vec<steins_contract::ContractTy>) {
    let arms = pair.1.contract_arms(name).unwrap_or(&[]);
    let fact = pair.0.get(name).and_then(|k| k.fact.clone());
    (fact, arms.iter().map(|a| a.ty.clone()).collect())
}

/// E4, read off what the name is judged by. A lane subtracted to nothing says the same of a
/// fact the domain could not narrow.
fn holds_something(
    name: &str,
    basis: Basis,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    !store.contract_emptied(name)
        && match basis {
            Basis::Fact => env.get(name).is_some_and(|k| k.fact.is_some()),
            Basis::Lane => store.contract_arms(name).is_some(),
        }
}

/// Whether every value the name holds makes `cond` come out at `then`.
fn settled(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (cond, then): (&CondExpr, bool),
    of: &Subject,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    match cond {
        CondExpr::Not(c) => settled(w, folder, (c, !then), of, env, store),
        CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) => {
            let first = settled(w, folder, (a, then), of, env, store);
            if first == needs_both(cond, then) {
                settled(w, folder, (b, then), of, env, store)
            } else {
                first
            }
        }
        atom => {
            let verdict = match of.basis {
                Basis::Fact => on_fact(w, folder, (atom, then), &of.name, env, store),
                Basis::Lane => on_lane(w, (atom, then), &of.name, store),
            };
            verdict == Certainty::from_bool(then)
        }
    }
}

/// An atom's verdict on the fact `name` holds.
fn on_fact(
    w: &WalkCx,
    folder: &mut dyn Folder,
    (atom, then): (&CondExpr, bool),
    name: &str,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Certainty {
    let Some(fact) = env.get(name).and_then(|k| k.fact.as_ref()) else { return Certainty::Maybe };
    match atom_verdict(w, folder, atom, env, store) {
        Certainty::Maybe => {}
        decided => return decided,
    }
    refinement(w, atom, then).map_or(Certainty::Maybe, |r| {
        let holds = refine_holds_on_fact(&r, fact);
        if then { holds } else { holds.not() }
    })
}

/// An atom's verdict on the declared arms of `name`, where they agree.
fn on_lane(w: &WalkCx, (atom, then): (&CondExpr, bool), name: &str, store: &Store) -> Certainty {
    let arms = store.contract_arms(name).unwrap_or(&[]);
    if arms.is_empty() || arms.iter().any(|a| a.off_lane.is_some()) {
        return Certainty::Maybe;
    }
    let pred = match atom {
        CondExpr::Call { call, .. } => type_predicate(w.cx, call),
        _ => None,
    };
    if let Some(pred) = pred {
        return Certainty::all_of(arms.iter().map(|a| pred_holds_on_arm(pred, &a.ty)));
    }
    exact_refinement(atom, then).map_or(Certainty::Maybe, |r| {
        let holds = Certainty::all_of(arms.iter().map(|a| refine_holds_on_arm(&r, &a.ty)));
        if then { holds } else { holds.not() }
    })
}

/// The refinement an atom is at `then`, `is_null` included: a union's kinds are more than
/// one, so its predicate verdict does not tell a cleared `null`.
fn refinement(w: &WalkCx, atom: &CondExpr, then: bool) -> Option<Refine> {
    if let CondExpr::Call { call, .. } = atom {
        let of = String::new();
        return (type_predicate(w.cx, call) == Some(TypePred::Null)).then_some(if then {
            Refine::Exact(of, Val::Null)
        } else {
            Refine::NotNull(of)
        });
    }
    exact_refinement(atom, then)
}

/// The subject of a strict `match`, where arm `taken` (or the path past every arm, `None`)
/// is one it narrowed exactly from what `env` and `store` held. The question is the
/// guard's: the arm holds the values that are one of its labels and none of an earlier
/// arm's, and only literal labels are read.
pub(crate) fn matched_exactly(
    subject: &CondOperand,
    arms: &[MatchArmT],
    taken: Option<usize>,
    (env, store): (&HashMap<String, Known>, &Store),
    (after, after_store): (&HashMap<String, Known>, &Store),
) -> Option<String> {
    let CondOperand::Var(name) = subject else { return None };
    let basis = basis(name, env, store)?;
    let labels = |arms: &[MatchArmT]| -> Option<Vec<Val>> {
        let all = arms.iter().flat_map(|a| &a.conditions).map(|c| match c {
            CondOperand::Literal(v) => val_of(v).filter(|v| !states_float(v)),
            _ => None,
        });
        all.collect()
    };
    let exact = match taken {
        Some(at) => {
            let earlier = labels(&arms[..at])?;
            let own = labels(&arms[at..=at])?;
            let admitted = |v: &Val| match (basis, env.get(name).and_then(|k| k.fact.as_ref())) {
                (Basis::Fact, fact) => fact.is_none_or(|f| f.admits(v)),
                (Basis::Lane, _) => false,
            };
            own.iter().all(|v| admitted(v) && !earlier.contains(v))
        }
        None => {
            let of = Subject { name: name.clone(), basis, pair: Pair::default() };
            labels(arms)?.into_iter().all(|v| excludes(&of, v, after, after_store))
        }
    };
    (exact && holds_something(name, basis, after, after_store)).then(|| name.clone())
}

/// Whether nothing the name holds is `v`.
fn excludes(of: &Subject, v: Val, env: &HashMap<String, Known>, store: &Store) -> bool {
    let not_v = Refine::Exclude(of.name.clone(), v);
    match of.basis {
        Basis::Fact => env
            .get(&of.name)
            .and_then(|k| k.fact.as_ref())
            .is_some_and(|f| refine_holds_on_fact(&not_v, f).is_yes()),
        Basis::Lane => store
            .contract_arms(&of.name)
            .is_some_and(|arms| arms.iter().all(|a| refine_holds_on_arm(&not_v, &a.ty).is_yes())),
    }
}
