//! `property.uninitialized` (ADR-0078 D29, issue #1290): a read of a typed property that
//! nothing has written since the object's `new`, an `Error` in PHP.
//!
//! The claim needs every way a slot gets its first value ruled out, and there are many: a
//! constructor or a helper it calls, a method, an alias, a reference, a closure, reflection,
//! a hook or a `__get` of another property. The rule reads none of them. It asks for two
//! things instead, and declines on anything else:
//!
//! * **At the `new`** ([`fresh_object`]): the slots the class leaves without a value. Its
//!   constructor must hold nothing but what an allowlist knows to run no code ([`ctor`]).
//! * **From there on** ([`keep_fresh`]): the statements mention the variable only to read or
//!   to assign a plain declared property. The check is on the source text, so a mention the
//!   trace does not spell ends the claim as surely as one it does. Everything that hands the
//!   object on, asks whether the slot holds a value (`isset`, `empty`, `??`) or writes it in
//!   place mentions the variable in another way.
//!
//! A statement that holds others (a branch, a loop, a `try`) is read whole before the walk
//! enters it, so a write on any of its paths ends the claim for all of them, whatever the
//! order they run in. In a script, whose locals are the globals, any call of project code
//! ends every claim (issue #762).
//!
//! What reaches a local without naming it, each run on PHP 8.6.1:
//!
//! | Construct | |
//! | --- | --- |
//! | `compact`, `extract`, `$$n`, `eval`, `include`, `global`, `static`, a reference | the scope is poisoned and binds nothing |
//! | `COMPACT`, `Extract`, `get_defined_vars`, in any case, namespace or pipe | the statement ends every claim ([`FRAME_READERS`]) |
//! | one of those under an alias | no claim in the scope |
//! | `func_get_args()`, `func_get_arg()`, the `args` of `debug_backtrace()` or of a trace | a parameter is never claimed |
//! | `$GLOBALS` in a script | poisoned, or project code that ends every claim |
//! | `array_map('compact', …)`, `$f = 'extract'; $f(…)` | PHP throws, "Cannot call compact() dynamically" |
//! | `parse_str`, `mb_parse_str`, `sscanf`, `array_multisort`, `settype` | write only an argument, which is a mention; `parse_str` with one argument throws |
//! | `assert` with a string, an error handler's context | gone since PHP 8.0 |

mod ctor;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use steins_syntax::{
    ArgValue, Carrier, ClassDecl, NamedArg, PropertyDecl, ReadKind, ReadPosition, ScopeOwner,
    Span, Stmt, StmtKind, Visibility,
};

use crate::contract::IsA;
use crate::cx::Cx;
use crate::early_binding::redammed;
use crate::env::{AllocId, Store};
use crate::ids::PROPERTY_UNINITIALIZED_ID;
use crate::inaccessible::class_scope_known;
use crate::liveness::visit;
use crate::project::Diagnostic;
use crate::stmt_checks::reads_the_value;
use crate::walk::WalkCx;

/// What a variable bound by `new` and only read since holds ([`Store::fresh`]).
#[derive(Clone)]
pub(crate) struct Fresh {
    /// The declared properties an access from this scope reaches without running any code:
    /// no hook, no `__get` or `__set`.
    plain: Rc<HashSet<String>>,
    /// Those that hold no value yet, by the name of the class that declares them.
    unset: HashMap<String, String>,
}

impl Fresh {
    /// What both paths into a join leave unwritten, or `None` where nothing is.
    fn join(&self, other: &Self) -> Option<Self> {
        let mut joined = self.clone();
        joined.unset.retain(|p, owner| other.unset.get(p) == Some(owner));
        (joined.plain == other.plain && !joined.unset.is_empty()).then_some(joined)
    }
}

/// [`Store::fresh`] after a join: what every path in still leaves unwritten.
pub(crate) fn join_fresh<'s>(
    first: &HashMap<String, Fresh>,
    rest: impl Iterator<Item = &'s HashMap<String, Fresh>>,
) -> HashMap<String, Fresh> {
    let mut joined = first.clone();
    for other in rest {
        joined.retain(|var, fresh| {
            let kept = other.get(var).and_then(|o| fresh.join(o));
            kept.map(|kept| *fresh = kept).is_some()
        });
    }
    joined
}

/// Bind `var` to `id`, the object of `new class(…)`, with what the class leaves unwritten.
pub(crate) fn bind_new(
    w: &WalkCx,
    store: &mut Store,
    var: &str,
    id: AllocId,
    (class, args, named): (&str, &[ArgValue], &[NamedArg]),
) {
    store.refs.insert(var.to_owned(), id);
    if !store.exposed.contains(var)
        && let Some(fresh) = fresh_object(w, var, class, args, named)
    {
        store.fresh.insert(var.to_owned(), fresh);
    }
}

/// One declaration on the chain of the class a `new` names.
struct Slot<'a> {
    decl: &'a PropertyDecl,
    owner: &'a str,
    /// A private declaration of an ancestor: another slot, read from the ancestor's scope.
    hidden: bool,
}

/// The typed properties `$var = new class(…)` leaves without a value, or `None` where there is
/// none or the class cannot be read whole.
///
/// | the property | after `new` | |
/// | --- | --- | --- |
/// | typed (`mixed` and `readonly` included), no default | no value | claimed |
/// | untyped, or with a default | a value | not claimed |
/// | promoted | the constructor's argument | not claimed |
/// | hooked | what the hook does | not claimed |
/// | a private one of an ancestor, or one this scope cannot access | another slot, or another `Error` | not claimed |
/// | one the constructor may write ([`ctor::written`]), promoted parameters included | unknown | not claimed |
///
/// Every class on the chain must be one declaration of the project's: an engine ancestor may
/// answer a property read itself (`ArrayObject`), and an unread one may hold a constructor.
fn fresh_object(
    w: &WalkCx,
    var: &str,
    class: &str,
    args: &[ArgValue],
    named: &[NamedArg],
) -> Option<Fresh> {
    let cx = w.cx;
    // A descent judges no read. Where the function returns by reference, `return $o->p`
    // initializes a nullable slot, and these scopes do not say whether theirs does.
    if w.summary.is_some()
        || w.scope.keeps_ref_params
        || matches!(w.scope.owner, ScopeOwner::AnonMethod { .. } | ScopeOwner::PropertyHook { .. })
    {
        return None;
    }
    let (_, own) = cx.find_class(class)?;
    if own.is_abstract || own.is_interface || own.is_enum || own.is_trait {
        return None;
    }
    let mut slots: HashMap<&str, Slot> = HashMap::new();
    let mut seen = HashSet::new();
    let mut cur = class.to_owned();
    loop {
        if !seen.insert(cur.to_ascii_lowercase()) {
            return None;
        }
        let (file, cd) = cx.find_class(&cur)?;
        if redammed(cx, cd.conditional)
            || cx.held_method(file, cd, "__construct").is_err()
            || !is_whole(cx, file, cd)
        {
            return None;
        }
        for decl in cx.held_properties(file, cd).ok()? {
            let private = seen.len() > 1 && decl.visibility == Visibility::Private;
            slots
                .entry(&decl.name)
                .and_modify(|s| s.hidden |= private)
                .or_insert(Slot { decl, owner: &cd.fqn, hidden: private });
        }
        match &cd.parent {
            Some(parent) => cur = cx.units[file].tree.resolve_class_fqn(parent),
            None => break,
        }
    }
    let written = ctor::written(cx, class, &slots, args, named)?;
    slots.retain(|name, s| {
        !s.hidden
            && !s.decl.hooked
            && !s.decl.is_static
            && accessible(w, s)
            && !cx.class_body_hooked(class, name)
    });
    let unset: HashMap<String, String> = slots
        .iter()
        .filter(|(_, s)| s.decl.hint_span.is_some() && !s.decl.has_default && !s.decl.promoted)
        .filter(|(name, _)| !written.contains(**name))
        .map(|(name, s)| ((*name).to_owned(), s.owner.to_owned()))
        .collect();
    if unset.is_empty() || may_be_a_parameter(w, var) || imports_a_frame_reader(w) {
        return None;
    }
    let plain = slots.into_keys().map(str::to_owned).collect();
    Some(Fresh { plain: Rc::new(plain), unset })
}

/// Whether the parser read the class and its traits without recovering from an error.
fn is_whole(cx: &Cx, file: usize, cd: &ClassDecl) -> bool {
    let whole = |file: usize| cx.units[file].tree.parse_errors().is_empty();
    whole(file) && cx.reached_traits(file, cd).iter().all(|(file, _)| whole(*file))
}

/// The builtins that read or write a local without naming it. PHP refuses to call them
/// through a value, so each use spells its name, or an alias of a `use function`.
const FRAME_READERS: [&str; 3] = ["compact", "extract", "get_defined_vars"];

/// Whether the scope's file gives a [`FRAME_READERS`] function another name.
fn imports_a_frame_reader(w: &WalkCx) -> bool {
    let at = w.scope.stmts.first().map_or(0, |s| s.span.start);
    w.cx.tree().ctx_at(at).fn_imports.values().any(|target| {
        FRAME_READERS.iter().any(|f| target.trim_start_matches('\\').eq_ignore_ascii_case(f))
    })
}

/// Whether `text` spells the name of a [`FRAME_READERS`] function, in any case.
fn names_a_frame_reader(text: &str) -> bool {
    text.as_bytes().split(|b| !b.is_ascii_alphanumeric() && *b != b'_').any(|word| {
        FRAME_READERS.iter().any(|f| word.eq_ignore_ascii_case(f.as_bytes()))
    })
}

/// Whether `var` may be a parameter of the scope: `func_get_args()` and a callee's
/// `debug_backtrace()` hand back what a parameter holds now, without naming it.
fn may_be_a_parameter(w: &WalkCx, var: &str) -> bool {
    !matches!(w.scope.owner, ScopeOwner::TopLevel)
        && w.cx.scope_params(w.scope).is_none_or(|params| params.iter().any(|p| p.name == var))
}

/// Whether the scope the walk is in provably reaches the property. The other answers are an
/// `Error` of its own, or a `__get`.
fn accessible(w: &WalkCx, slot: &Slot) -> bool {
    if slot.decl.visibility == Visibility::Public {
        return true;
    }
    let Some(scope) = w.enclosing_class.filter(|_| class_scope_known(w.scope)) else {
        return false;
    };
    scope.eq_ignore_ascii_case(slot.owner)
        || (slot.decl.visibility == Visibility::Protected
            && w.cx.is_a(scope, slot.owner) == IsA::Yes)
}

/// How a statement may mention a fresh object without ending the claim.
enum Mention<'s> {
    /// `$o->p`, where PHP reads the value.
    Read(&'s str),
    /// `$o->p = e;`, a statement of its own.
    Write(&'s str),
    /// `$o = e;`, which drops the claim with the binding.
    Rebind,
}

/// End, before `stmt` is judged, every claim it may falsify: one about a variable it
/// mentions in any way but [`Mention`]'s, and one about a property it assigns.
pub(crate) fn keep_fresh(cx: &Cx, stmt: &Stmt, store: &mut Store) {
    if store.fresh.is_empty() {
        return;
    }
    let Some(text) = cx.tree().source_slice(stmt.span) else {
        store.fresh.clear();
        return;
    };
    if text.is_empty() || names_a_frame_reader(text) {
        store.fresh.clear();
        return;
    }
    let mentioned: Vec<(u32, &str)> =
        variables(text).filter(|(_, name)| store.fresh.contains_key(*name)).collect();
    if mentioned.is_empty() {
        return;
    }
    let mut known: HashMap<u32, Mention> = HashMap::new();
    if matches!(stmt.kind, StmtKind::Assign { .. }) {
        known.insert(stmt.span.start, Mention::Rebind);
    }
    visit(std::slice::from_ref(stmt), &mut |s| {
        if let StmtKind::PropAssign { prop, .. } = &s.kind {
            known.insert(s.span.start, Mention::Write(prop));
        }
        let positions = s.read_positions();
        for pos in positions {
            if let ReadKind::Prop(read) = &pos.kind
                && reads_the_value(cx, positions, pos)
            {
                known.insert(pos.span.start, Mention::Read(&read.1));
            }
        }
    });
    for (at, name) in mentioned {
        let Some(fresh) = store.fresh.get_mut(name) else { continue };
        let kept = match known.get(&(stmt.span.start + at)) {
            Some(Mention::Read(prop)) => fresh.plain.contains(*prop),
            Some(Mention::Write(prop)) => {
                fresh.unset.remove(*prop);
                fresh.plain.contains(*prop)
            }
            Some(Mention::Rebind) => true,
            None => false,
        };
        if !kept {
            store.fresh.remove(name);
        }
    }
}

/// Every `$name` of `text`, wherever it is written, with the offset of its `$`.
fn variables(text: &str) -> impl Iterator<Item = (u32, &str)> {
    text.match_indices('$').filter_map(|(at, _)| {
        let rest = &text[at + 1..];
        let end = rest
            .find(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        Some((u32::try_from(at).ok()?, &rest[..end]))
    })
}

/// Report the read of `$var->prop` at `span` where the slot holds no value. The caller has
/// asked whether PHP reads the value there ([`reads_the_value`]). Answers whether it did, in
/// which case the read has no value for another check to judge.
pub(crate) fn check_uninitialized_property(
    w: &WalkCx,
    var: &str,
    prop: &str,
    store: &Store,
    span: Span,
    out: &mut Vec<Diagnostic>,
) -> bool {
    let Some(owner) = store.fresh.get(var).and_then(|f| f.unset.get(prop)) else { return false };
    let owner = w.cx.class_display_fqn(owner);
    let pos = w.cx.tree().position(span.start);
    out.push(Diagnostic {
        id: PROPERTY_UNINITIALIZED_ID,
        facet: None,
        fix: None,
        path: w.cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message: format!(
            "read of ${var}->{prop} before it holds a value — the property is typed and has \
             no default, the constructor does not write it, and nothing since the `new` has \
             — proven Error (Typed property {owner}::${prop} must not be accessed before \
             initialization)"
        ),
    });
    true
}

/// Whether `carrier` is `@` over nothing that could take the operand by reference: the
/// carrier hides an [`Carrier::Argument`] below it.
pub(crate) fn plainly_suppressed(
    positions: &[ReadPosition],
    pos: &ReadPosition,
) -> bool {
    pos.carrier == Carrier::Suppressed
        && !positions.iter().any(|p| {
            matches!(p.kind, ReadKind::Call)
                && p.span.start <= pos.span.start
                && pos.span.end <= p.span.end
        })
}
