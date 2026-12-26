//! What an offset write leaves of the array type its base was declared with (issues #1182,
//! #1349): the type itself is edited, so every reader of the lane (an element read,
//! `foreach`, a guard over a tagged union, a join, a dump) sees what the write did.
//!
//! | Write | `array{…}` | `list<T>` | `array<K, T>` |
//! | --- | --- | --- | --- |
//! | `$a['k'] = v`, `$a['k'][…] = v` | the field is present and `mixed` | `array<array-key, mixed>` | `K` widened by the key, `mixed` |
//! | `$a[$k] = v` | every field the key may name and the tail `mixed` | as above | as above |
//! | `$a[] = v` | an absent integer field and the tail `mixed` | `list<mixed>` | as above |
//! | `unset($a['k'])` | without the field | `array<int, T>` | `K`, `T` |
//!
//! The written value's own type is in the shape fact beside the lane, where it has one.
//!
//! Who reads the element types of a declared array, and what an undecided condition behind
//! the reader ([`ContractArm::guarded`]) does, since it may have tested an element:
//!
//! | Reader | Past such a condition |
//! | --- | --- |
//! | `$v = $a[k];`, a destructuring ([`crate::assign`]) | reads no type |
//! | `foreach` ([`crate::foreach_bind`]) | reads it, but not from an array beside a walked shape |
//! | a dump, `annotate` ([`crate::dump`]) | spells the declaration, which still holds |
//! | a tagged-union guard ([`crate::shapes`]), an argument or a return against a declared array, a join, the `array_*` rows, `$a[k]` as an operand ([`crate::offsets`]) | go through the value domain, which has no class to narrow |
//! | a receiver, a class guard, a resource, a liveness question | ask what the value itself is, never its elements |

use steins_contract::{CField, CKey, ContractTy};
use steins_domain::{Base, Key, KeyClass};

use crate::env::{ContractArm, Store};

/// Where an offset write landed.
#[derive(Clone, Copy)]
pub(crate) enum Landed<'k> {
    At(&'k Key),
    /// At a key the walk cannot name, of this class.
    Unnamed(KeyClass),
    Appended,
    Unset(&'k Key),
}

/// Put back the declared lane of `base`, which the write's barrier dropped, as the write
/// leaves it.
pub(crate) fn restore_written_arms(
    base: &str,
    arms: Option<Vec<ContractArm>>,
    landed: Landed,
    store: &mut Store,
) {
    let Some(mut arms) = arms else { return };
    arms.iter_mut().for_each(|a| write(&mut a.ty, landed));
    store.contract.insert(base.to_owned(), arms);
}

fn write(ty: &mut ContractTy, landed: Landed) {
    match ty {
        ContractTy::ListOf { elem, .. } => {
            let elem = std::mem::replace(&mut **elem, ContractTy::Mixed);
            *ty = match landed {
                Landed::Appended => {
                    ContractTy::ListOf { elem: Box::new(ContractTy::Mixed), non_empty: true }
                }
                Landed::Unset(_) => map_of(ContractTy::Base(Base::Int), elem, false),
                Landed::At(_) | Landed::Unnamed(_) => {
                    let key = widened(ContractTy::Base(Base::Int), landed);
                    map_of(key, ContractTy::Mixed, true)
                }
            };
        }
        ContractTy::MapOf { key, val, non_empty, not_list } => {
            *not_list = false;
            *non_empty = !matches!(landed, Landed::Unset(_));
            if *non_empty {
                **val = ContractTy::Mixed;
                let old = std::mem::replace(&mut **key, ContractTy::Mixed);
                **key = widened(old, landed);
            }
        }
        ContractTy::IterableOf { key, val } if !matches!(landed, Landed::Unset(_)) => {
            **key = ContractTy::Mixed;
            **val = ContractTy::Mixed;
        }
        ContractTy::Shape { list, fields, sealed, non_empty, unsealed } => {
            if let Landed::Unset(key) = landed {
                fields.retain(|f| !names(&f.key, key));
                (*list, *non_empty) = (false, false);
                return;
            }
            *non_empty = true;
            if let Landed::At(key) = landed {
                match fields.iter_mut().find(|f| names(&f.key, key)) {
                    Some(field) => (field.optional, field.ty) = (false, ContractTy::Mixed),
                    None => {
                        *list = false;
                        let key = match key {
                            Key::Int(i) => CKey::Int(*i),
                            Key::Str(s) => CKey::Str(s.clone()),
                        };
                        fields.push(CField { key, optional: false, ty: ContractTy::Mixed });
                    }
                }
                return;
            }
            let ints_only = !matches!(landed, Landed::Unnamed(KeyClass::ArrayKey | KeyClass::Str));
            for f in fields.iter_mut() {
                let reached = !ints_only || matches!(f.key, CKey::Int(_));
                if reached && (f.optional || !matches!(landed, Landed::Appended)) {
                    f.ty = ContractTy::Mixed;
                }
            }
            *list &= matches!(landed, Landed::Appended);
            *sealed = false;
            *unsealed = Some((None, Box::new(ContractTy::Mixed)));
        }
        ContractTy::Union(arms) => arms.iter_mut().for_each(|t| write(t, landed)),
        _ => {}
    }
}

fn map_of(key: ContractTy, val: ContractTy, non_empty: bool) -> ContractTy {
    ContractTy::MapOf { key: Box::new(key), val: Box::new(val), non_empty, not_list: false }
}

fn names(field: &CKey, key: &Key) -> bool {
    match (field, key) {
        (CKey::Int(a), Key::Int(b)) => a == b,
        (CKey::Str(a), Key::Str(b)) => a == b,
        _ => false,
    }
}

/// The key type `old` with room for the written key.
fn widened(old: ContractTy, landed: Landed) -> ContractTy {
    let added = match landed {
        Landed::At(Key::Int(_)) | Landed::Appended | Landed::Unnamed(KeyClass::Int) => Base::Int,
        Landed::At(Key::Str(_)) | Landed::Unnamed(KeyClass::Str) => Base::String,
        Landed::Unnamed(KeyClass::ArrayKey) => {
            return ContractTy::Union(vec![
                ContractTy::Base(Base::Int),
                ContractTy::Base(Base::String),
            ]);
        }
        Landed::Unset(_) => return old,
    };
    let added = ContractTy::Base(added);
    if old == added || matches!(old, ContractTy::Mixed) {
        return old;
    }
    ContractTy::Union(vec![old, added])
}
