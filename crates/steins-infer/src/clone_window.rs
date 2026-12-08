//! The **clone window** of a readonly property (PHP 8.3, widened by 8.6's readonly
//! defaults): while a `__clone` runs, each readonly property of the object being
//! cloned may be written once more, however it was first initialized. The window is
//! per object and closes when `clone` returns.
//!
//! `readonly.reassigned` counts a write from the first proven one, and an object a
//! scope enters with counts the readonly properties every construction writes as
//! written already: a promoted one, and on 8.6 one with a default (the *construction
//! set*). That count is a proof only where the object cannot be the copy a running
//! `__clone` holds. Every cell below was run on PHP 8.2.33, 8.3.33, 8.4.25, 8.5.10
//! and 8.6.0 (a default needs 8.6); "8.3+" is every version from 8.3:
//!
//! ```text
//! writer          how a __clone reaches it            object      8.2   8.3+  entry counts
//! --------------- ----------------------------------- ----------- ----- ----- ------------
//! __clone         it is the __clone (first write)     $this       Error ok    none
//! __clone         second write, or after parent's     $this       Error Error none; the
//!                                                                             first write
//! method          $this->m(), self::m(), Base::m(),   $this       Error ok    none
//!                 m(...), a method m reaches
//! method          no __clone names it (an empty one,  $this       Error Error the set
//!                 one that calls other methods)
//! constructor     a `new` runs no __clone             $this       Error Error the set
//! closure, hook   defined in, or run from, a __clone  $this       Error ok    none where a
//!                                                                             __clone exists
//! any             -                                   clone $x,   Error Error the set and
//!                                                     returned                $x's writes
//! method          a __clone hands `$this` out         parameter   Error ok    none
//! method          no __clone hands `$this` out        parameter   Error Error the set
//! function, or a  a __clone hands `$this` out         parameter   Error ok on 8.3; Error
//! class outside                                                   from 8.4 unless the
//! the property's                                                  property is public(set)
//! family                                                          (the set, on a floor
//!                                                                 of 8.4)
//! ```
//!
//! What a `__clone` reaches is read off its text and the text of every method it
//! names, transitively ([`CloneHook`]). Whatever its text cannot show counts as
//! reaching every method of its class and handing `$this` out: an anonymous class's
//! `__clone` (no declaration carries its body), a trait adaptation (it may alias any
//! method to `__clone`), a trait that cannot be read. A class whose `extends` line
//! leaves the project at a class the engine does not declare may inherit a `__clone`
//! that is not on record, so its entries count nothing. A project whose whole
//! declared range lies below 8.3 has no window ([`clone_window_exists`]).
//!
//! Not modelled, so silent: a second write made by two calls of one reached method
//! (`$this->reset(); $this->reset();`), and every write past a `__clone` that hands
//! `$this` out, the `__clone`'s own included.

use std::collections::{HashMap, HashSet};

use steins_syntax::{ClassDecl, NameRef, PropertyDecl, RefKind, ScopeOwner, Span};

use crate::contract::IsA;
use crate::cx::Cx;
use crate::site::engine::declares_engine_class;

/// The magic method that opens the window.
const CLONE: &str = "__clone";

/// What one `__clone` can reach.
#[derive(Debug, Clone, Default)]
pub(crate) struct CloneHook {
    /// The identity of the class that declares it; `None` for one that may run on any
    /// class (a trait's).
    owner: Option<String>,
    /// The lowercase names of the methods its text, or the text of a method it
    /// reaches, calls on the object being cloned.
    reach: HashSet<String>,
    /// Whether `$this` leaves a text it reaches (passed, stored, captured as a
    /// callable, a dynamic member): any holder of the object may then write it.
    escapes: bool,
}

/// Which body an object enters, as the window reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry<'s> {
    /// `$this` in the constructor.
    Constructor,
    /// `$this` in `__clone`.
    Clone,
    /// `$this` in the named method of the class.
    Method(&'s str),
    /// `$this` in a body of the class no method declaration names: a closure, a
    /// property hook.
    Nested,
    /// A declared parameter object, written from the scope named.
    Param(Writer<'s>),
}

/// The class scope a write to a parameter object runs in, as PHP 8.4's
/// `protected(set)` reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Writer<'s> {
    /// No class scope: a free function, the top level.
    Free,
    /// A method or a property hook of the named class.
    Class(&'s str),
    /// A body whose class scope is not on record: a closure (which may be bound to
    /// any class), a trait's method, an anonymous class's.
    Open,
}

impl<'s> Entry<'s> {
    /// The entry of `$this` in a scope `owner` owns.
    pub(crate) fn of_this(owner: &'s ScopeOwner) -> Self {
        match owner {
            ScopeOwner::Method { method, .. } if method.eq_ignore_ascii_case("__construct") => {
                Self::Constructor
            }
            ScopeOwner::Method { method, .. } if method.eq_ignore_ascii_case(CLONE) => Self::Clone,
            ScopeOwner::Method { method, .. } => Self::Method(method),
            _ => Self::Nested,
        }
    }

    /// The entry of a declared parameter object in a scope `owner` owns.
    pub(crate) fn of_param(owner: &'s ScopeOwner) -> Self {
        Self::Param(match owner {
            ScopeOwner::TopLevel | ScopeOwner::Function { .. } => Writer::Free,
            ScopeOwner::Method { class, .. } | ScopeOwner::PropertyHook { class, .. } => {
                Writer::Class(class)
            }
            _ => Writer::Open,
        })
    }
}

/// Which of the construction set an entering object counts as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConstructionWrites<'s> {
    /// Every property of the set counts.
    all: bool,
    /// Where every PHP the project declares is 8.4 or later, the scope a write to a
    /// parameter object runs in: a readonly property is `protected(set)` there unless
    /// it says `public(set)`, and a write from outside its class's family is an
    /// `Error` before any window is asked.
    protected_set: Option<Writer<'s>>,
}

impl ConstructionWrites<'_> {
    /// Every property of the set counts.
    pub(crate) const ALL: Self = Self { all: true, protected_set: None };

    /// Whether `prop`, a readonly property of `class` in the construction set, counts.
    pub(crate) fn counts(self, cx: &Cx<'_>, class: &str, prop: &PropertyDecl) -> bool {
        if self.all {
            return true;
        }
        let Some(writer) = self.protected_set else { return false };
        let Some((declarer, public_set)) = declaration_of(cx, class, prop) else { return false };
        if public_set {
            return false;
        }
        match writer {
            Writer::Free => true,
            Writer::Class(scope) => {
                let scope = cx.class_identity(scope);
                cx.is_a(&scope, &declarer) == IsA::No && cx.is_a(&declarer, &scope) == IsA::No
            }
            Writer::Open => false,
        }
    }
}

/// Whether some PHP the analysis is about has the window: every PHP from 8.3 does, so
/// only a declared target whose whole range lies below 8.3 rules it out. An undeclared
/// or unreadable target may run on 8.3 or later.
pub(crate) fn clone_window_exists(cx: &Cx<'_>) -> bool {
    !cx.php_target.is_some_and(|t| t.ceiling.is_some_and(|c| c < (8, 3)))
}

/// Which of the construction set of an object of `class` (a lower bound) entering at
/// `entry` counts as written.
pub(crate) fn construction_writes<'s>(
    cx: &Cx<'_>,
    class: &str,
    entry: Entry<'s>,
) -> ConstructionWrites<'s> {
    let all = |all| ConstructionWrites { all, protected_set: None };
    if !clone_window_exists(cx) {
        return ConstructionWrites::ALL;
    }
    let id = cx.class_identity(class);
    let related = || hooks(cx).iter().filter(|h| related(cx, h, &id));
    match entry {
        // An explicit `__construct()` from a `__clone` is the one way back in.
        Entry::Constructor => all(!related().any(|h| h.reach.contains("__construct"))),
        Entry::Clone => all(false),
        Entry::Method(method) => {
            let method = method.to_ascii_lowercase();
            let reached = related().any(|h| h.escapes || h.reach.contains(&method));
            all(!chain_unclosed(cx, &id) && !reached)
        }
        Entry::Nested => all(!chain_unclosed(cx, &id) && related().next().is_none()),
        Entry::Param(writer) => ConstructionWrites {
            all: !chain_unclosed(cx, &id) && !related().any(|h| h.escapes),
            protected_set: cx.php_target.is_some_and(|t| t.floor >= (8, 4)).then_some(writer),
        },
    }
}

/// The identity of the class on `class`'s `extends` line that declares `prop`, and
/// whether the declaration spells `public(set)`; `None` for one not on that line (a
/// trait's), which is read as one that may be written from anywhere.
fn declaration_of(cx: &Cx<'_>, class: &str, prop: &PropertyDecl) -> Option<(String, bool)> {
    let mut current = cx.class_identity(class);
    let mut visited: HashSet<String> = HashSet::new();
    while let Some((file, cd)) = cx.find_class(&current) {
        if cd.properties.iter().any(|q| std::ptr::eq(q, prop)) {
            let text = cx.units[file].tree.text_at(prop.span)?;
            let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            return Some((current, squeezed.to_ascii_lowercase().contains("public(set)")));
        }
        let parent = cx.parent_fqn(&current)?;
        current = cx.class_identity(&parent);
        if !visited.insert(current.clone()) {
            return None;
        }
    }
    None
}

/// Whether one object may be both of the hook's class and of `class`: the hook's class
/// is `class`, an ancestor (whose `__clone` it inherits) or a possible subclass.
fn related(cx: &Cx<'_>, hook: &CloneHook, class: &str) -> bool {
    hook.owner.as_deref().is_none_or(|owner| {
        owner == class || cx.is_a(owner, class) != IsA::No || cx.is_a(class, owner) != IsA::No
    })
}

/// Whether `class`'s `extends` line leaves the project at a class no file declares
/// uniquely and the engine does not, whose `__clone` is not on record. An engine
/// class's own `__clone` writes no user property.
fn chain_unclosed(cx: &Cx<'_>, class: &str) -> bool {
    let mut visited: HashSet<String> = HashSet::new();
    let mut current = class.to_owned();
    loop {
        if cx.find_class(&current).is_none() {
            return !cx.class_absent(&current) || !declares_engine_class(&current);
        }
        let Some(parent) = cx.parent_fqn(&current) else { return false };
        current = cx.class_identity(&parent);
        if !visited.insert(current.clone()) {
            return false;
        }
    }
}

fn hooks<'c>(cx: &'c Cx<'_>) -> &'c [CloneHook] {
    cx.index.clone_hooks(|| build_hooks(cx))
}

/// Every `__clone` of the universe with what it reaches: a fact of its declarations,
/// built once, by whichever caller asks first.
fn build_hooks(cx: &Cx<'_>) -> Vec<CloneHook> {
    let opaque = |owner: Option<String>| CloneHook { owner, reach: HashSet::new(), escapes: true };
    // What the bodies of each method name reach, over every declaration of the name.
    let mut by_name: HashMap<String, TextReach> = HashMap::new();
    let mut out: Vec<CloneHook> = Vec::new();
    for name in cx.index.class_names() {
        let Some((file, cd)) = cx.find_class(name) else { continue };
        if cd.is_interface {
            continue;
        }
        let owner = (!cd.is_trait).then(|| cd.fqn.clone());
        if cd.trait_adapted || (cd.uses_traits && !traits_readable(cx, file, cd)) {
            out.push(opaque(owner.clone()));
        }
        for m in &cd.methods {
            let reach = m.body_span.map_or_else(TextReach::opaque, |span| {
                scan_body(cx, file, cd, span)
            });
            if m.name.eq_ignore_ascii_case(CLONE) {
                let TextReach { names, escapes } = reach.clone();
                out.push(CloneHook { owner: owner.clone(), reach: names, escapes });
            }
            let entry = by_name.entry(m.name.to_ascii_lowercase()).or_default();
            entry.names.extend(reach.names);
            entry.escapes |= reach.escapes;
        }
    }
    // An anonymous class's body is not on record: it may declare a `__clone` that
    // reaches anything its parent's methods can.
    out.extend(
        cx.index
            .anonymous_classes()
            .iter()
            .filter_map(|anon| anon.parent.as_deref())
            .map(|parent| opaque(Some(cx.class_identity(parent)))),
    );
    for hook in &mut out {
        let mut pending: Vec<String> = hook.reach.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            let Some(reach) = by_name.get(&name) else { continue };
            hook.escapes |= reach.escapes;
            for n in &reach.names {
                if hook.reach.insert(n.clone()) {
                    pending.push(n.clone());
                }
            }
        }
    }
    out
}

/// What the body at `span`, a method of `cd`'s, reaches.
fn scan_body(cx: &Cx<'_>, file: usize, cd: &ClassDecl, span: Span) -> TextReach {
    let tree = &cx.units[file].tree;
    let Some(text) = tree.text_at(span) else { return TextReach::opaque() };
    let own = cx.class_identity(&cd.fqn);
    // A class name resolves where it is written; a trait's body runs in any class.
    let names_own = |spelled: &str, at: usize| {
        if cd.is_trait {
            return true;
        }
        let raw = spelled.trim_start_matches('\\').to_owned();
        let kind = if spelled.starts_with('\\') {
            RefKind::FullyQualified
        } else if raw.contains('\\') {
            RefKind::Qualified
        } else {
            RefKind::Unqualified
        };
        let offset = span.start + u32::try_from(at).unwrap_or(u32::MAX);
        let named = cx.class_identity(&tree.resolve_class_fqn(&NameRef { raw, kind, offset }));
        named == own || cx.is_a(&own, &named) != IsA::No
    };
    scan(text, &names_own)
}

/// Whether every trait `cd` imports is a project trait, whose methods (`__clone`
/// included) are on record as its own declarations.
fn traits_readable(cx: &Cx<'_>, file: usize, cd: &ClassDecl) -> bool {
    !cd.used_traits.is_empty()
        && cd.used_traits.iter().all(|r| {
            let name = cx.units[file].tree.resolve_class_fqn(r);
            cx.find_class(&name).is_some_and(|(_, tr)| tr.is_trait)
        })
}

/// What a body's text reaches on its own object.
#[derive(Debug, Clone, Default)]
struct TextReach {
    names: HashSet<String>,
    escapes: bool,
}

impl TextReach {
    fn opaque() -> Self {
        Self { names: HashSet::new(), escapes: true }
    }
}

/// Read a body's text for the methods it calls on its own object — `$this->m(`,
/// `$this?->m(`, `$this->m(...)`, and `Name::m(` where `Name` is `self`, `static`,
/// `parent` or a class `names_own` says may be the object's class or an ancestor
/// (`names_own` gets the spelling and its offset in the text) — and for `$this`
/// leaving it: a `$this` no `->` follows, or a dynamic member (`$this->$m`,
/// `$this->{…}`). Blanks and comments may stand between the tokens. Blunt by design,
/// as the constructor scan in `heap.rs` is: a match inside a string or a comment
/// counts, which only widens what the window covers.
fn scan(text: &str, names_own: &dyn Fn(&str, usize) -> bool) -> TextReach {
    let lex = Lex { bytes: text.as_bytes(), lower: text.to_ascii_lowercase() };
    let mut reach = TextReach::default();
    let mut i = 0usize;
    while let Some(off) = lex.lower[i..].find("$this") {
        let mut j = i + off + "$this".len();
        i = j;
        if lex.bytes.get(j).copied().is_some_and(is_name) {
            continue;
        }
        j = lex.skip_trivia(j);
        if lex.bytes.get(j) == Some(&b'?') {
            j += 1;
        }
        if !lex.lower[j..].starts_with("->") {
            reach.escapes = true;
            continue;
        }
        match lex.call_at(j + 2) {
            None => reach.escapes = true,
            Some((name, true)) => {
                reach.names.insert(name.to_owned());
            }
            Some((_, false)) => {}
        }
    }
    let mut i = 0usize;
    while let Some(off) = lex.lower[i..].find("::") {
        let at = i + off;
        i = at + 2;
        let Some((name, true)) = lex.call_at(i) else { continue };
        let mut end = at;
        while end > 0 && lex.bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        let mut begin = end;
        while begin > 0 && (is_name(lex.bytes[begin - 1]) || lex.bytes[begin - 1] == b'\\') {
            begin -= 1;
        }
        // `$x::m()` names a class through a value; a bare `$this` there already counts
        // as leaving the text.
        if begin == end || (begin > 0 && lex.bytes[begin - 1] == b'$') {
            continue;
        }
        let qualifier = &lex.lower[begin..end];
        if matches!(qualifier, "self" | "static" | "parent")
            || names_own(&text[begin..end], begin)
        {
            reach.names.insert(name.to_owned());
        }
    }
    reach
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || !b.is_ascii()
}

/// A body's text, as [`scan`] steps through it.
struct Lex<'t> {
    bytes: &'t [u8],
    lower: String,
}

impl Lex<'_> {
    /// The first byte at or past `j` that is no blank and in no comment.
    fn skip_trivia(&self, mut j: usize) -> usize {
        loop {
            while self.bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            let rest = &self.lower[j.min(self.lower.len())..];
            if rest.starts_with("/*") {
                j = rest.find("*/").map_or(self.bytes.len(), |e| j + e + 2);
            } else if rest.starts_with("//") || (rest.starts_with('#') && !rest.starts_with("#[")) {
                j = rest.find('\n').map_or(self.bytes.len(), |e| j + e + 1);
            } else {
                return j;
            }
        }
    }

    /// The lowercase name at `j` (past trivia) and whether a call's `(` follows it;
    /// `None` where no name stands there.
    fn call_at(&self, j: usize) -> Option<(&str, bool)> {
        let start = self.skip_trivia(j);
        let mut end = start;
        while self.bytes.get(end).copied().is_some_and(is_name) {
            end += 1;
        }
        (start < end).then(|| {
            (&self.lower[start..end], self.bytes.get(self.skip_trivia(end)) == Some(&b'('))
        })
    }
}
