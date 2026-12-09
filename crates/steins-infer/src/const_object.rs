//! Writes through an object held in a constant (issue #1216, #1154's C2): the judgement of
//! [`StmtKind::ConstPropAssign`], `CONST->p = v;` and `Class::CONST->p = v;`.
//!
//! PHP 8.6 accepts the spelling (8.5 refuses it at compile time), and the constant holds an
//! object from PHP 8.1 on: a global `const GO = new S;` is one, and a class constant is one only
//! by naming a global one (`class K { const D = GO; }`, however long the chain), since a class
//! constant cannot be `new S` itself. The write lands on the one object the `new` made, so the
//! property checks of a `$var->p = v;` apply to it as they do to `$s = new S; $s->p = v;`.
//!
//! # What is judged
//!
//! The constant is followed to a `new` the way `site/reach/consts.rs` follows one to a scalar,
//! and anything the walk cannot show stops it (the table of `ConstTarget`'s resolver):
//!
//! ```text
//! the receiver names                        a `new` is reached when
//! ----------------------------------------- ----------------------------------------------
//! a global constant                         the file declares it, and no other file does
//!                                           (PHP keeps the first), by a `const` statement
//!                                           outside any branch, with `new C(..)` for its
//!                                           value; `define()` declines
//! `K::C`, `self::C`, `parent::C`            the declaring class's constant is exactly
//!                                           another constant, readable from the scope
//! `static::C`                               the same, in a class no subclass can extend
//! an enum case, a trait constant            never: an enum case is no `new`, and a trait's
//!                                           `self` is its importer
//! any chain deeper than `DEPTH`, or a run   never: the dam (`eval`, an unproven include,
//! that holds a computed `define()`          a computed `define()`) may name the constant first
//! ```
//!
//! `static::` and a named subclass are the two ways a subclass redeclares a class constant
//! (witness rows c31 and c49): `K::C` reads `K`'s own, `self::C` the lexical class's, and
//! `static::C` the running one's, which only a class without subclasses pins.
//!
//! # How it is judged
//!
//! The object is **minted for the write and dropped after it**: the constructor's snapshot
//! (`heap::constructed_object`, the one `$s = new C();` takes), so a readonly property the
//! constructor wrote is a write `readonly.reassigned` counts, and the exact class gates the
//! property-type check as it does there. A scratch allocation, not a binding: no earlier write
//! through the constant is remembered, so a second write is judged like a first (a miss, never
//! a false report). The two judgements are the ones `$var->p = v;` makes
//! ([`crate::heap::judge_prop_write`]) and nothing else: a call in the rvalue is a read position
//! the walk judges elsewhere, so only the three property ids leave this module.
//!
//! The statement stays the barrier it was lowered as. Whatever the walk knew may be an alias of
//! the constant's object, and the write may reach it, so the caller clears the env and the
//! store after the judgement.
//!
//! [`StmtKind::ConstPropAssign`]: steins_syntax::StmtKind::ConstPropAssign

use std::collections::HashMap;

use steins_syntax::{ArgValue, ConstRef, NameRef, ScopeOwner, StaticClass, Visibility};

use crate::contract::IsA;
use crate::cx::Cx;
use crate::env::Store;
use crate::fold::Folder;
use crate::global_consts::{const_ref_candidates, engine_defines, engine_owns};
use crate::heap::{constructed_object, judge_prop_write};
use crate::ids::{PHPDOC_PROP_MISMATCH_ID, PROP_MISMATCH_ID, READONLY_REASSIGNED_ID};
use crate::project::Diagnostic;
use crate::walk::WalkCx;

/// How many constants a chain is followed through before it is unproven.
const DEPTH: u8 = 8;

/// The `new` a constant holds, and the file whose names its operands and class are in.
struct ConstNew<'a> {
    file: usize,
    new: &'a ArgValue,
}

/// Judge the write `recv->prop = value` at `span_start` and report what the property checks
/// find (see the module doc). Declines silently wherever the constant is not shown to hold one
/// object of one class.
#[allow(clippy::too_many_arguments)]
pub(crate) fn judge_const_write(
    w: &WalkCx,
    folder: &mut dyn Folder,
    recv: &ConstRef,
    prop: &str,
    value: &ArgValue,
    span_start: u32,
    guarded: bool,
    env: &HashMap<String, crate::env::Known>,
    store: &mut Store,
    out: &mut Vec<Diagnostic>,
) {
    let cx = w.cx;
    if w.scope.poisoned || !cx.dam.constants_are_clear() {
        return;
    }
    let top_level = runs_with_the_file(cx, &w.scope.owner, span_start).map(|at| (cx.cur, at));
    let Some(held) = resolve(cx, folder, (w.enclosing_class, top_level), recv, 0) else { return };
    let ArgValue::New(class_ref, args, named) = held.new else { return };
    let declared = cx.at(held.file);
    let class = declared.class_fqn(class_ref);
    // The constant's operands name no variable, so the object is minted off an empty caller
    // state, and what the constructor's walk reports is a finding about the `new`, not this
    // write: dropped.
    let (no_env, no_store) = (HashMap::new(), Store::default());
    let mut dropped = Vec::new();
    let obj = constructed_object(
        &declared, folder, &class, args, named, &no_env, &no_store, span_start, None, &mut dropped,
    );
    let id = w.fresh_id();
    store.heap.insert(id, obj);
    // A readonly slot answers with the readonly rule alone: an initialised one throws its
    // `Error` before PHP looks at the type (witnesses p08, p08b, k12b), and one the snapshot
    // does not show initialised may have been written through another path first, which
    // makes it that `Error` too. So the type ids are judged on a plain property only, and
    // `readonly.reassigned` only on a slot the constructor's snapshot proves written.
    let readonly = store.heap.get(&id).is_some_and(|o| o.readonly.contains(prop));
    let mut found = Vec::new();
    judge_prop_write(w, folder, id, prop, value, span_start, guarded, true, env, store, &mut found);
    store.heap.remove(&id);
    out.extend(found.into_iter().filter(|d| match d.id {
        READONLY_REASSIGNED_ID => true,
        PROP_MISMATCH_ID | PHPDOC_PROP_MISMATCH_ID => !readonly,
        _ => false,
    }));
}

/// Whether the global constant `global` may hold something other than this project's `new`:
/// the engine owns it, or the boot surface does not say it is free. The mined table leaves
/// the core constants out (`E_ALL`), so the boot surface answers for them, and a run without
/// an engine cannot say the name is free. A `twin` is the global fallback of a namespaced
/// name, which a project declaration of the global name takes over as well.
fn engine_may_hold(cx: &Cx, folder: &mut dyn Folder, global: &str, twin: bool) -> bool {
    (twin && cx.index.declares_constant(global))
        || engine_owns(global)
        || folder.boot_surface_constant(global) != Some(false)
}

/// Whether a file other than this one declares the constant `candidate` (a `const` or a
/// `define()`): PHP keeps the first declaration and only warns at the second, and which file
/// runs first is not known (witnesses i08, i09, i11). Read off the trees, which the index's
/// name set cannot answer, and only for a write that has passed every other test.
fn declared_elsewhere(cx: &Cx, candidate: &str) -> bool {
    cx.units.iter().enumerate().any(|(file, unit)| {
        file != cx.cur && unit.tree.global_const_decls().iter().any(|d| d.fqn == candidate)
    })
}

/// The offset a write must follow its `const` statement at, when the write runs as the file runs
/// ([`global_new`]'s rule): a top-level write, and one in a closure whose definition sits at top
/// level (the offset is the definition: PHP throws `Undefined constant` for a closure called
/// before the `const` runs, witnesses h02b and h02c, and a closure defined before it and called
/// after is declined with them). A named function or a method runs when called and has no such
/// offset. Known gaps, each a line PHP throws on either way (an `Undefined constant` Error in
/// place of the type error reported): a `goto` over the `const` statement (h04), a named
/// function or static method called before the `const` runs (f01, f02, k05, s05), a closure in
/// a conditionally declared function (n03) and one in a class constant (s03).
fn runs_with_the_file(cx: &Cx, owner: &ScopeOwner, write: u32) -> Option<u32> {
    match owner {
        ScopeOwner::TopLevel => Some(write),
        ScopeOwner::Closure { def_offset } => {
            let tree = cx.tree();
            let inside = |span: Option<steins_syntax::Span>| {
                span.is_some_and(|s| s.start <= *def_offset && *def_offset < s.end)
            };
            let in_body = tree.functions().iter().any(|f| inside(Some(f.body_span)))
                || tree.classes().iter().any(|c| c.methods.iter().any(|m| inside(m.body_span)));
            (!in_body).then_some(*def_offset)
        }
        _ => None,
    }
}

/// The `new` the constant `r`, written in `cx`'s file inside class `scope`, holds.
fn resolve<'a>(
    cx: &Cx<'a>,
    folder: &mut dyn Folder,
    (scope, at): (Option<&str>, Option<(usize, u32)>),
    r: &ConstRef,
    depth: u8,
) -> Option<ConstNew<'a>> {
    if depth > DEPTH {
        return None;
    }
    match r {
        ConstRef::Global(name) => global_new(cx, folder, name, at),
        ConstRef::Class { class, name } => {
            let start = start_class(cx, scope, class)?;
            let (file, declaring, decl) = class_const(cx, &start, name)?;
            if !readable(cx, scope, declaring, decl.1) {
                return None;
            }
            let init = &decl.0.init;
            let alias = init.alias.as_ref().filter(|_| !init.opaque)?;
            resolve(&cx.at(file), folder, (Some(&declaring.fqn), at), alias, depth + 1)
        }
    }
}

/// The class a `K::C` / `self::C` / `parent::C` / `static::C` starts its constant lookup at.
fn start_class(cx: &Cx, scope: Option<&str>, class: &StaticClass) -> Option<String> {
    let in_class = |own: Option<&str>| {
        let own = own?;
        // A trait's `self` is whichever class imports it.
        let (_, cd) = cx.find_class(own)?;
        (!cd.is_trait).then(|| own.to_owned())
    };
    match class {
        StaticClass::Named(r) => Some(cx.class_fqn(r)),
        StaticClass::SelfKw => in_class(scope),
        StaticClass::Parent => cx.parent_fqn(&in_class(scope)?),
        // The running class: a subclass may redeclare the constant (witness rows c31, c49).
        StaticClass::Static => in_class(scope).filter(|own| cx.class_has_no_subclass(own)),
    }
}

/// The declaration of the class constant `name` of `start`'s hierarchy — its own, a parent's
/// or an interface's — with its file, its declaring class and its visibility. Declines on an
/// enum case, a constant a trait may supply, and a class the project does not declare once.
fn class_const<'a>(
    cx: &Cx<'a>,
    start: &str,
    name: &str,
) -> Option<(usize, &'a steins_syntax::ClassDecl, (&'a steins_syntax::ClassConstDecl, Visibility))>
{
    let mut pending = vec![start.to_owned()];
    let mut seen: Vec<String> = Vec::new();
    while let Some(cur) = pending.pop() {
        if seen.contains(&cur.to_ascii_lowercase()) {
            continue;
        }
        seen.push(cur.to_ascii_lowercase());
        let (file, cd) = cx.find_class(&cur)?;
        if cd.is_enum && cd.enum_cases.iter().any(|c| c.name == name) {
            return None;
        }
        if let Some(decl) = cd.const_decls.iter().find(|d| d.name == name) {
            let vis = cd.const_visibility.iter().find(|(n, _)| n == name)?.1;
            return Some((file, cd, (decl, vis)));
        }
        // A trait may supply the constant (PHP 8.2), whose initializer reads `self` as the
        // importer: declined, as is a composition that declines (ADR-0105).
        if !matches!(cx.held_const(file, cd, name), Ok(None)) {
            return None;
        }
        let tree = cx.units[file].tree;
        // The parent is read first, the interfaces after it (the stack pops the last pushed).
        pending.extend(cd.implements.iter().map(|i| tree.resolve_class_fqn(i)));
        pending.extend(cd.parent.iter().map(|p| tree.resolve_class_fqn(p)));
    }
    None
}

/// Whether code in class `scope` may read a constant of visibility `vis` declared by `declaring`.
fn readable(
    cx: &Cx,
    scope: Option<&str>,
    declaring: &steins_syntax::ClassDecl,
    vis: Visibility,
) -> bool {
    let owner = declaring.fqn.as_str();
    match vis {
        Visibility::Public => true,
        Visibility::Private => scope.is_some_and(|s| s.eq_ignore_ascii_case(owner)),
        Visibility::Protected => scope.is_some_and(|s| {
            s.eq_ignore_ascii_case(owner)
                || cx.is_a(s, owner) == IsA::Yes
                || cx.is_a(owner, s) == IsA::Yes
        }),
    }
}

/// The `new` of the global constant `name`, written in `cx`'s file: declared once in the
/// universe, in this file, by a `const` statement outside any branch (a `define()` declines),
/// and not one the engine owns. `at` is the file and offset of a write at the top level, which
/// the `const` must precede. A name the file does not declare but another file does stops the
/// walk, since PHP would read that file's constant (ADR-0094 §4's reading).
fn global_new<'a>(
    cx: &Cx<'a>,
    folder: &mut dyn Folder,
    name: &NameRef,
    at: Option<(usize, u32)>,
) -> Option<ConstNew<'a>> {
    if engine_defines(cx, name) {
        return None;
    }
    let tree = cx.tree();
    let candidates = const_ref_candidates(cx, name);
    for candidate in &candidates {
        let candidate = candidate.clone();
        let mut decls = tree.global_const_decls().iter().filter(|d| d.fqn == candidate);
        let Some(decl) = decls.next() else {
            if cx.index.declares_constant(&candidate) {
                return None;
            }
            continue;
        };
        if decls.next().is_some() || decl.conditional || declared_elsewhere(cx, &candidate) {
            return None;
        }
        // A global name the engine may define keeps the engine's value (PHP warns at the
        // `const` and goes on), and an unqualified name in a namespace reads the global one
        // until its own is defined (witnesses h03e, e03, g_E_ALL).
        let namespaced = candidate.contains('\\');
        let global = if namespaced { candidates.get(1) } else { Some(&candidate) };
        if let Some(global) = global
            && engine_may_hold(cx, folder, global, namespaced)
        {
            return None;
        }
        // The name span of a `const` item is the bare name; a `define()` call's holds the call.
        if tree.source_slice(decl.span).is_none_or(|text| text.contains('(')) {
            return None;
        }
        // A top-level write runs as the file runs: before the `const` statement, the
        // constant is undefined (an Error, witness k05b). A body runs when called.
        if at.is_some_and(|(file, at)| cx.cur == file && decl.span.start >= at) {
            return None;
        }
        return decl.init_new.as_ref().map(|new| ConstNew { file: cx.cur, new });
    }
    None
}
