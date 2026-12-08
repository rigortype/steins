//! The **clone window** of a readonly property (PHP 8.3, widened by 8.6's readonly
//! defaults): while a `__clone` runs, each readonly property of the object being
//! cloned may be written once more, however it was first initialized.
//!
//! `readonly.reassigned` counts a write from the first proven one, and a scope's
//! `$this` (or a declared parameter object) enters with every readonly property a
//! construction always writes already counted: a promoted one, and on 8.6 one with a
//! default. That entry is a proof only where no `__clone` can be on the stack. The
//! window is not lexical: a method `__clone` calls writes through it too, and a
//! subclass's `__clone` may call a method of its parent. Every cell below was run on
//! PHP 8.6.0:
//!
//! ```text
//! write to a readonly property that a default or promotion initialized    result
//! ----------------------------------------------------------------------- --------
//! first write in `__clone`                                                 accepted
//! second write in the same `__clone`                                       Error
//! first write in a private method `__clone` calls                          accepted
//! write in the constructor (`new`, no clone running)                       Error
//! write in any method of a class no `__clone` reaches                      Error
//! ```
//!
//! So the entry counts the construction's writes in a constructor (a `new` runs no
//! `__clone`; an explicit `__construct()` call from one is not modelled), counts
//! none in `__clone` itself, and elsewhere counts them only when
//! [`clone_window_may_open`] says no `__clone` reaches the object's class.

use std::collections::HashSet;

use steins_syntax::ClassDecl;

use crate::contract::IsA;
use crate::cx::Cx;
use crate::site::engine::declares_engine_class;

/// The magic method that opens the window.
const CLONE: &str = "__clone";

/// Whether a `__clone` may run on an object whose class is `class` (`exact`: that
/// class and no subclass of it). It may when the class or an ancestor declares one,
/// imports a trait that does or cannot be read, or leaves the project at a class no
/// file declares and the engine does not; and, for a class that is only a lower
/// bound, when some project class that may be one of its subclasses declares one,
/// or some anonymous class extends a class on or under it (an anonymous class's
/// body is not on record, so it counts).
pub(crate) fn clone_window_may_open(cx: &Cx<'_>, class: &str, exact: bool) -> bool {
    let id = cx.class_identity(class);
    chain_may_clone(cx, &id) || (!exact && subclass_may_clone(cx, &id))
}

/// Whether `class` or an ancestor on its `extends` line declares `__clone` (or may).
fn chain_may_clone(cx: &Cx<'_>, class: &str) -> bool {
    let mut visited: HashSet<String> = HashSet::new();
    let mut current = class.to_owned();
    loop {
        let Some((_, cd)) = cx.find_class(&current) else {
            // A name the project declares twice may be either declaration; a name no
            // file declares runs unknown code unless it is an engine class, whose
            // own `__clone` writes no user property.
            return !cx.class_absent(&current) || !declares_engine_class(&current);
        };
        if declares_clone(cx, cd) {
            return true;
        }
        let Some(parent) = cx.parent_fqn(&current) else { return false };
        current = cx.class_identity(&parent);
        if !visited.insert(current.clone()) {
            return false;
        }
    }
}

/// Whether some class that may be a subclass of `class` brings a `__clone` of its own.
fn subclass_may_clone(cx: &Cx<'_>, class: &str) -> bool {
    let declarers = cx.index.clone_declarers(|| clone_declarers(cx));
    declarers.iter().any(|d| d != class && cx.is_a(d, class) != IsA::No)
}

/// The identities of the class-likes whose own body may declare `__clone`, and the
/// parents of the anonymous classes: a fact of the universe, built once.
fn clone_declarers(cx: &Cx<'_>) -> Vec<String> {
    let mut out: Vec<String> = cx
        .index
        .class_names()
        .filter_map(|name| cx.find_class(name))
        .filter(|(_, cd)| !cd.is_trait && !cd.is_interface && declares_clone(cx, cd))
        .map(|(_, cd)| cd.fqn.clone())
        .collect();
    out.extend(
        cx.index
            .anonymous_classes()
            .iter()
            .filter_map(|anon| anon.parent.as_deref())
            .map(|parent| cx.class_identity(parent)),
    );
    out.sort();
    out.dedup();
    out
}

/// Whether `cd`'s own body declares `__clone`, or may through a trait: one that
/// declares it, imports one that may, or cannot be read, or an adaptation that may
/// alias any imported method to the name.
fn declares_clone(cx: &Cx<'_>, cd: &ClassDecl) -> bool {
    let mut seen: HashSet<String> = HashSet::new();
    declares_clone_in(cx, cd, &mut seen)
}

fn declares_clone_in(cx: &Cx<'_>, cd: &ClassDecl, seen: &mut HashSet<String>) -> bool {
    if cd.methods.iter().any(|m| m.name.eq_ignore_ascii_case(CLONE)) {
        return true;
    }
    if !cd.uses_traits {
        return false;
    }
    if cd.trait_adapted || cd.used_traits.is_empty() {
        return true;
    }
    let (file, _) = match cx.find_class(&cd.fqn) {
        Some(found) => found,
        None => return true,
    };
    cd.used_traits.iter().any(|r| {
        let name = cx.units[file].tree.resolve_class_fqn(r).to_ascii_lowercase();
        if !seen.insert(name.clone()) {
            return false;
        }
        match cx.find_class(&name) {
            Some((_, tr)) if tr.is_trait => declares_clone_in(cx, tr, seen),
            _ => true,
        }
    })
}
