//! PHP 8.5's `clone($object, $withProperties)` (issue #1183): the copy is the
//! source's heap object with the listed properties written, and a listed value the
//! property's type refuses is `type.property-mismatch`, as a `$copy->p = v` write is.
//!
//! Each row was run with `php -n` on PHP 8.5.10 and 8.6.0 (8.2 to 8.4 do not parse a
//! second argument):
//!
//! | `clone($o, [...])` writes                                  | PHP                    |
//! | ---------------------------------------------------------- | ---------------------- |
//! | a declared public property, a value its type refuses       | TypeError              |
//! | the same in a `declare(strict_types=1)` file, `'5'` to int  | accepted: coerced      |
//! | the same where a `__clone` runs first                      | TypeError, after it    |
//! | a private or protected property, from outside its class    | Error (visibility)     |
//! | a `private(set)`/`protected(set)` property, from outside   | Error (visibility)     |
//! | a `readonly` property from its own class, already set      | written: clone may     |
//! | a `readonly` property from outside its class               | Error                  |
//! | a hooked property                                          | its `set` hook runs    |
//! | a key no class declares, an integer key                    | Deprecated, dynamic    |
//! | a static property's name                                   | Notice, then dynamic   |
//! | two keys, both refused                                     | the first one throws   |
//!
//! The writes are made in **coercive** mode whatever the calling file declares (the
//! second row), so the judgment reads coercive acceptance: what coercive mode refuses,
//! strict mode refuses too, so the claim stands if a later PHP takes the caller's
//! mode. Visibility follows the calling scope, as for an assignment, and so does
//! everything [`write_misses_declared_slot`] declines.
//!
//! The judgment walks the keys in order and stops at the first it cannot clear: a
//! write it cannot read (an undeclared or static name, a hooked property, a slot the
//! write may miss, a narrowed write side, a value it cannot prove) may throw first or
//! run user code, so nothing after it is judged. A key no class declares is not
//! reported: PHP deprecates it rather than refusing it, and no id reports a dynamic
//! property's creation today.
//!
//! Declined: a receiver whose exact class is not proven (a subclass may hook or
//! redeclare the property), a class whose chain may hold a `__clone` (it may throw
//! before the writes, or unset a slot a `__set` then catches), a `readonly class`
//! from a scope unrelated to it, named or spread arguments, and an analysis floor
//! below 8.5 or unknown.

use std::collections::HashMap;

use steins_syntax::{ArgValue, CallExpr, NormKey, PropertyDecl, normalize_array};

use crate::PROP_MISMATCH_ID;
use crate::arg_check::is_type_error_in;
use crate::assign::clone_hook_may_run;
use crate::coerce::coerce_fact_to_native;
use crate::contract::IsA;
use crate::cx::Cx;
use crate::env::{HeapObj, Known, PropFact, Store, Stratum, singleton_fact};
use crate::fold::Folder;
use crate::heap::{lock_construction_set, simple_class, write_misses_declared_slot};
use crate::project::Diagnostic;
use crate::walk::WalkCx;

/// The first PHP minor that takes a second argument to `clone`.
const SINCE: (u16, u16) = (8, 5);

/// The source variable and the property list of a `clone($v, $props)` call, written
/// positionally with exactly two arguments.
pub(crate) fn clone_with_operands<'v>(
    name: &str,
    args: &[&'v ArgValue],
) -> Option<(&'v str, &'v ArgValue)> {
    if !name.trim_start_matches('\\').eq_ignore_ascii_case("clone") {
        return None;
    }
    match args {
        [ArgValue::Var(src), props] => Some((src.as_str(), *props)),
        _ => None,
    }
}

/// [`clone_with_operands`] of an assigned value whose source the walk binds.
pub(crate) fn clone_with_source<'v>(
    w: &WalkCx,
    name: &str,
    args: &'v [ArgValue],
    store: &Store,
) -> Option<(&'v str, &'v ArgValue)> {
    if w.scope.poisoned {
        return None;
    }
    let refs: Vec<&ArgValue> = args.iter().collect();
    clone_with_operands(name, &refs).filter(|(src, _)| store.is_bound(src))
}

/// Bind `var` to `copy` under a fresh allocation id; `None` binds nothing.
pub(crate) fn bind_copy(w: &WalkCx, var: &str, copy: Option<HeapObj>, store: &mut Store) {
    if let Some(copy) = copy {
        let id = w.fresh_id();
        store.heap.insert(id, copy);
        store.refs.insert(var.to_owned(), id);
    }
}

/// [`clone_with_operands`] of a call the statement walk carries.
fn call_operands(call: &CallExpr) -> Option<(&str, &ArgValue)> {
    if !call.positional_only || call.has_spread {
        return None;
    }
    let args: Vec<&ArgValue> = call.args.iter().map(|a| &a.value).collect();
    clone_with_operands(call.callee.as_deref()?, &args)
}

/// Whether some class on `class`'s chain is a `readonly class` that a write from
/// `scope` cannot reach: its properties are readonly, so outside a related scope
/// the write is an Error, not a type check.
fn readonly_class_blocks(cx: &Cx, class: &str, scope: Option<&str>) -> bool {
    let mut cur = class.to_owned();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(cur.to_ascii_lowercase()) {
        let Some((file, cd)) = cx.find_class(&cur) else { return true };
        if cd.is_readonly {
            let related = scope.is_some_and(|s| {
                s.eq_ignore_ascii_case(&cd.fqn)
                    || cx.is_a(s, &cd.fqn) == IsA::Yes
                    || cx.is_a(&cd.fqn, s) == IsA::Yes
            });
            if !related {
                return true;
            }
        }
        match &cd.parent {
            Some(pref) => cur = cx.units[file].tree.resolve_class_fqn(pref),
            None => return false,
        }
    }
    true
}

/// The declared property a clone-with write to `name` lands in, when the write
/// provably reaches that typed slot from `scope` and runs no user code.
fn reached_slot<'a>(
    cx: &Cx<'a>,
    class: &str,
    name: &str,
    scope: Option<&str>,
) -> Option<&'a PropertyDecl> {
    let pd = cx.class_props(class).into_iter().find(|p| p.name == name && !p.is_static)?;
    if pd.hooked
        || pd.set_restricted
        || cx.class_body_hooked(class, name)
        || write_misses_declared_slot(cx, class, name, scope)
        || readonly_class_blocks(cx, class, scope)
    {
        return None;
    }
    Some(pd)
}

/// One listed write, read: the slot it lands in and its proven value.
enum Write<'a> {
    /// A write that lands in `pd` and stores a value its type accepts.
    Clean(&'a PropertyDecl, ArgValue),
    /// A write PHP refuses with a TypeError.
    Refused(&'a PropertyDecl, ArgValue),
}

/// The listed writes of a proven property list, in order, up to the first the
/// judgment cannot clear (exclusive) or the first refused one (inclusive).
fn read_writes<'a>(
    cx: &Cx<'a>,
    class: &str,
    items: &[(NormKey, ArgValue)],
    scope: Option<&str>,
) -> Vec<Write<'a>> {
    let mut out = Vec::new();
    for (key, value) in items {
        let NormKey::Str(key) = key else { break };
        let Some(name) = key.as_str() else { break };
        let Some(pd) = reached_slot(cx, class, name, scope) else { break };
        let judged = value.is_literal()
            || matches!(value, ArgValue::Array(_) | ArgValue::Null);
        if !judged {
            break;
        }
        match pd.ty.as_ref() {
            Some(ty) if is_type_error_in(cx, ty, value, false) => {
                out.push(Write::Refused(pd, value.clone()));
                break;
            }
            // An untyped property takes any value; an array property's hint lowers to
            // no native type, and so does `mixed`.
            _ => out.push(Write::Clean(pd, value.clone())),
        }
    }
    out
}

/// The exact class of the object `src` names, when the walk proves it.
fn exact_class(store: &Store, src: &str) -> Option<String> {
    let id = store.id_of(src)?;
    let obj = store.heap.get(&id)?;
    obj.class_exact.then(|| obj.class.clone())
}

/// The property list of a clone-with call, resolved to a literal array the walk
/// proves (Verified stratum), normalized as PHP keys it.
fn proven_items(
    cx: &Cx,
    folder: &mut dyn Folder,
    props: &ArgValue,
    env: &HashMap<String, Known>,
    poisoned: bool,
) -> Option<Vec<(NormKey, ArgValue)>> {
    let (lit, strat) = cx.resolve_literal_strat_ex(props, env, poisoned, folder, None, None)?;
    if strat != Stratum::Verified {
        return None;
    }
    let ArgValue::Array(items) = lit else { return None };
    normalize_array(&items)
}

/// Emit `type.property-mismatch` for a `clone($o, [...])` call whose list writes a
/// value the property's type refuses.
pub(crate) fn check_clone_with(
    w: &WalkCx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<Diagnostic>,
) {
    let cx = w.cx;
    if w.scope.poisoned || cx.analysis_floor.is_none_or(|f| f < SINCE) {
        return;
    }
    let Some((src, props)) = call_operands(call) else { return };
    let Some(class) = exact_class(store, src) else { return };
    let Some(obj) = store.id_of(src).and_then(|id| store.heap.get(&id)) else { return };
    if clone_hook_may_run(cx, obj) {
        return;
    }
    let Some(items) = proven_items(cx, folder, props, env, false) else { return };
    let Some(Write::Refused(pd, value)) = read_writes(cx, &class, &items, w.enclosing_class).pop()
    else {
        return;
    };
    let ty = pd.ty.as_ref().expect("a refused write has a type");
    let pos = cx.tree().position(call.span.start);
    out.push(Diagnostic {
        id: PROP_MISMATCH_ID,
        facet: None,
        fix: None,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "Cannot assign {} to property {}::${} of type {} — proven TypeError (clone() \
             writes its property list in coercive mode)",
            value.render(),
            simple_class(&class),
            pd.name,
            ty.render(),
        ),
    });
}

/// The copy `$v = clone($src, $props)` binds: the source object with the listed
/// writes recorded where the judgment reads them, and every fact the list may have
/// changed dropped. `None` when the walk does not track the source.
pub(crate) fn clone_with_copy(
    w: &WalkCx,
    folder: &mut dyn Folder,
    src: &str,
    props: &ArgValue,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Option<HeapObj> {
    let cx = w.cx;
    let src_obj = store.heap.get(&store.id_of(src)?)?;
    let mut copy = src_obj.clone();
    copy.escaped = false;
    // The window closes when the clone returns, so the copy's construction set is
    // written whatever the source's entry counted.
    lock_construction_set(cx, &mut copy);
    // A written property may change what a class-level template carries.
    copy.targs.clear();
    if clone_hook_may_run(cx, &copy) {
        copy.props.clear();
        return Some(copy);
    }
    let Some(items) = proven_items(cx, folder, props, env, w.scope.poisoned) else {
        copy.props.clear();
        return Some(copy);
    };
    let writes = if copy.class_exact {
        read_writes(cx, &copy.class, &items, w.enclosing_class)
    } else {
        Vec::new()
    };
    // A key past what the judgment read may land anywhere (a dynamic property, a
    // `__set`, a hook), and a refused one throws before the copy is bound: the
    // recorded facts hold only when every key was read clean.
    if writes.len() < items.len() || writes.iter().any(|w| matches!(w, Write::Refused(..))) {
        copy.props.clear();
        return Some(copy);
    }
    for write in &writes {
        let Write::Clean(pd, value) = write else { continue };
        let stored = singleton_fact(value).and_then(|fact| match pd.ty.as_ref() {
            Some(ty) => coerce_fact_to_native(ty, fact),
            None => Some(fact),
        });
        match stored {
            Some(fact) => {
                copy.props.insert(pd.name.clone(), PropFact { fact, stratum: Stratum::Verified });
            }
            None => {
                copy.props.remove(&pd.name);
            }
        }
        if copy.readonly.contains(&pd.name) {
            copy.ro_written.insert(pd.name.clone());
        }
    }
    Some(copy)
}
