//! The element `$base[k]` of an assignment's right-hand side: what each lane of `$base`
//! says the element at a proven key is ([`element_read`]). A destructuring reads its
//! targets through the same assignment ([`super::destructure`]).
//!
//! | `$base` holds | The element at `k` |
//! | --- | --- |
//! | a proven constant array (issue #662) | that value, at the array's stratum |
//! | the same, passed by a caller against the parameter's own `@param` | nothing |
//! | an array shape whose slot has a fact (ADR-0062 §4) | the slot's fact |
//! | the same, the slot itself an array | and the array type its declaration gives the slot |
//! | a declared shape, list or map whose element is only classes | those classes, in the arm lane |
//! | either, the element an array of over 256 entries, nested ones counted | no value; its declared type stays |
//! | a nullable, optional or missing `k`, `null` among the element's types | nothing |
//! | an element type of classes beside scalars, or a scalar no fact spells | nothing |
//! | a declared array an offset write has landed in | the slot's fact alone, where the write may have put it there ([`crate::written_arms`]) |
//! | a declared array, past a condition the walk did not decide ([`crate::condition_point`]) | the slot's fact alone |
//! | a superglobal | nothing: any call may write it, and the walk keeps it over one |
//!
//! The classes come from the declaration, since an object has no value denotation
//! (ADR-0035) and a shape's slot is then empty. An empty slot is all a guard on the element
//! leaves too, so an element type a guard could cut (`User|null` under `$a['u'] !== null`)
//! is not read back: the declaration would restore what the guard removed. A class alone
//! can be cut too, to a subclass the project may not see (`$a['u'] instanceof MockObject`),
//! and no lane holds that guard for an element; so past any undecided condition the
//! declaration is not read for one (ADR-0027's 2026-12-26 amendment, D31). A variable bound
//! to the element before the condition keeps its type.
//!
//! An argument the parameter's declaration refuses is the caller's mistake, reported at the
//! call where the profile carries `phpdoc.param-mismatch`. Its elements are not read, or each
//! use of one would report that mistake again in a body right by its own declaration. A
//! scalar argument is not held to this: the walk reports its uses in the body too.

use std::collections::HashMap;

use steins_contract::{CKey, ContractTy, admits_fact};
use steins_domain::{Certainty, Fact, Key as VKey, Tail, Val};
use steins_syntax::{ArgValue, SUPERGLOBALS};

use crate::env::{ContractArm, Known, Store, Stratum};
use crate::fold_args::FOLD_ARRAY_MAX_ENTRIES;
use crate::offsets::{ShapeRead, offset_key_of, offset_operand_fact, shape_read_at};
use crate::refine::{flatten_arms, seed_contract_arms};
use crate::walk::WalkCx;

use super::AssignLhs;

/// What an element read binds, lane by lane; both absent where nothing is known.
#[derive(Default)]
pub(super) struct ElementRead {
    pub(super) fact: Option<(Fact, Stratum)>,
    pub(super) arms: Option<Vec<ContractArm>>,
}

impl ElementRead {
    /// Bind the target to this element, in place of all it held.
    pub(super) fn bind(
        self,
        lhs: &AssignLhs<'_>,
        env: &mut HashMap<String, Known>,
        store: &mut Store,
    ) {
        match self.fact {
            Some((fact, stratum)) => lhs.bind_quiet(env, store, fact, stratum),
            None => lhs.clear(env, store),
        }
        if let Some(arms) = self.arms {
            store.contract.insert(lhs.var.to_owned(), arms);
        }
    }
}

/// Read `base[key]` (the module's table). `base` is a variable; a deeper chain declines.
pub(super) fn element_read(
    w: &WalkCx,
    base: &ArgValue,
    key: &ArgValue,
    env: &HashMap<String, Known>,
    store: &Store,
) -> ElementRead {
    let poisoned = w.scope.poisoned;
    let ArgValue::Var(name) = base else { return ElementRead::default() };
    if poisoned || is_superglobal(name) {
        return ElementRead::default();
    }
    let Some(Fact::Singleton(key_val)) = offset_operand_fact(key, env, poisoned) else {
        return ElementRead::default();
    };
    let Some(canon) = offset_key_of(&key_val) else { return ElementRead::default() };
    let mut budget = FOLD_ARRAY_MAX_ENTRIES;
    if let Some(known) = env.get(name)
        && let Some(Fact::Singleton(Val::Array(entries))) = &known.fact
    {
        if refused_argument(w, name, known) {
            return ElementRead::default();
        }
        let element = entries.iter().find(|(k, _)| *k == canon);
        let fact = element
            .filter(|(_, v)| value_fits(v, &mut budget))
            .map(|(_, v)| (Fact::Singleton(v.clone()), known.stratum));
        return ElementRead { fact, arms: None };
    }
    let Some((read, stratum)) = shape_read_at(base, key, env, poisoned) else {
        return ElementRead::default();
    };
    let (ShapeRead::Present(slot) | ShapeRead::Tail(slot)) = read else {
        return ElementRead::default();
    };
    let arms = match &slot {
        None => declared_element(name, &canon, store)
            .filter(|arms| arms.iter().all(|a| is_class_arm(&a.ty))),
        Some(Fact::Shape { nullable: false, .. }) => declared_element(name, &canon, store)
            .filter(|arms| arms.iter().all(|a| is_array_arm(&a.ty))),
        Some(_) => None,
    };
    let slot = slot.filter(|f| fits_element_budget(f, &mut budget));
    ElementRead { fact: slot.map(|f| (f, stratum)), arms }
}

/// Spend `budget` on every entry `fact` spells, nested ones included; whether it lasted.
/// Without it a source could double with each read of itself (`[$a] = [[$a, $a]];`).
fn fits_element_budget(fact: &Fact, budget: &mut usize) -> bool {
    match fact {
        Fact::Singleton(value) => value_fits(value, budget),
        Fact::OneOf(values) => values.iter().all(|v| value_fits(v, budget)),
        Fact::Shape { shape, .. } => {
            let tail = match &shape.tail {
                Tail::Unsealed { value, .. } => value.as_deref(),
                Tail::Sealed => None,
            };
            spend(shape.fields.len(), budget)
                && shape.fields.iter().filter_map(|(_, _, f)| f.as_deref()).chain(tail)
                    .all(|f| fits_element_budget(f, budget))
        }
        _ => true,
    }
}

fn value_fits(value: &Val, budget: &mut usize) -> bool {
    let Val::Array(entries) = value else { return true };
    spend(entries.len(), budget) && entries.iter().all(|(_, v)| value_fits(v, budget))
}

fn spend(entries: usize, budget: &mut usize) -> bool {
    let left = budget.checked_sub(entries);
    *budget = left.unwrap_or(0);
    left.is_some()
}

/// Whether `name` is a superglobal. Any function writes one, and no walk forgets it over a
/// call, so an element of one is never read.
pub(super) fn is_superglobal(name: &str) -> bool {
    SUPERGLOBALS.contains(&name)
}

/// Whether `known` is an array a caller passed for the parameter `name` that no type of the
/// parameter's declaration admits. Only a value bound at a call says where it came from
/// ([`Known::bound`]), so an assignment's is not asked about.
pub(super) fn refused_argument(w: &WalkCx, name: &str, known: &Known) -> bool {
    let (Some(_), Some(fact @ Fact::Singleton(Val::Array(_)))) = (&known.bound, &known.fact) else {
        return false;
    };
    let cx = w.cx;
    let Some(param) = cx.scope_params(w.scope).and_then(|ps| ps.iter().find(|p| p.name == name))
    else {
        return false;
    };
    let Some(envelopes) = cx.scope_envelopes(w.scope) else { return false };
    if envelopes.is_assert_target(name) {
        return false;
    }
    let resolve = |n: &str| {
        cx.resolve_pclass(cx.cur, param.span.start, n).trim_start_matches('\\').to_ascii_lowercase()
    };
    seed_contract_arms(param, envelopes.param(name), &resolve)
        .is_some_and(|arms| arms.iter().all(|a| admits_fact(&a.ty, fact) == Certainty::No))
}

/// The arms the declaration of `name` gives its element at `key`: the element type of the
/// lane's one array arm (as `foreach` reads it), unless this path is past a condition that
/// may have tested the element.
fn declared_element(name: &str, key: &VKey, store: &Store) -> Option<Vec<ContractArm>> {
    let mut arrays = store.contract_arms(name)?.iter().filter(|a| a.ty != ContractTy::Null);
    let (arm, None) = (arrays.next()?, arrays.next()) else { return None };
    if arm.guarded {
        return None;
    }
    let element = match &arm.ty {
        ContractTy::ListOf { elem, .. } => elem,
        ContractTy::MapOf { val, .. } => val,
        ContractTy::Shape { fields, unsealed, .. } => {
            let field = fields.iter().find(|f| match (&f.key, key) {
                (CKey::Int(i), VKey::Int(k)) => i == k,
                (CKey::Str(s), VKey::Str(k)) => s == k,
                _ => false,
            });
            match (field, unsealed) {
                (Some(field), _) => &field.ty,
                (None, Some((_, tail))) => tail,
                (None, None) => return None,
            }
        }
        _ => return None,
    };
    let arms: Vec<ContractArm> = flatten_arms(element.clone())
        .into_iter()
        .map(|ty| ContractArm::new(ty, arm.stratum))
        .collect();
    (!arms.is_empty()).then_some(arms)
}

fn is_class_arm(ty: &ContractTy) -> bool {
    matches!(ty, ContractTy::Class(_) | ContractTy::EnumCase { .. })
}

pub(super) fn is_array_arm(ty: &ContractTy) -> bool {
    matches!(
        ty,
        ContractTy::ArrayAny { .. }
            | ContractTy::ListOf { .. }
            | ContractTy::MapOf { .. }
            | ContractTy::Shape { .. }
    )
}
