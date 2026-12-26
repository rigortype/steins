//! Which calls name a callee declared `never` (ADR-0109 §2.1, issue #554), for the marks of
//! [`crate::condition_point`] alone.
//!
//! A mark can only take a definite finding down to the possibly grade, so the answer is yes
//! wherever a declaration the call may resolve to says `never`: by its hint, by its docblock's
//! `@return`, or, where it writes no `@return` of its own, by the one it inherits. Nothing is
//! pruned on this reading; [`crate::walk`] keeps the stricter one.
//!
//! One rule (D19): **a call's candidates are closed only by declarations whose edits the replay
//! digest already follows; every other call is open, and the names answer for it.**
//!
//! 1. **The names.** Is the member, or the magic method that would stand in for it, declared
//!    `never` anywhere in the project ([`NeverNames`]) or by the engine ([`ENGINE_NEVER`])? A hash
//!    lookup; where it says no, nothing else is read.
//! 2. **The arms.** The receiver is read as arms ([`Arm`]), and each is asked by itself. One
//!    that may run a `never` marks the call.
//! 3. **An arm.** An open one is marked: the names have answered. A closed one is asked what PHP
//!    would run on that class ([`Asked::runs_never`]), and on every class below it where the arm
//!    is a bound.
//!
//! ```text
//! arm                                            read as
//! ---------------------------------------------- ----------------------------------------------
//! `(new C)->m()`, `C::m()`, `self::m()`,         that class and no other
//!   `parent::m()`, `new C`, an allocated `C`
//! `$this->m()`, `static::m()`, each class of a   that class and every one below it
//!   declared type, a test, an intersection
//! a receiver of no known class, a type that      open
//!   names none, `$this` in a trait, a closure
//!   or an anonymous class
//!
//! what a class says of `m`, going up             answer
//! ---------------------------------------------- ----------------------------------------------
//! `m` declared, with a hint or a `@return`       that word, where the call may reach it by
//!                                                its visibility; else what the class says
//!                                                beside it: a tag, then the magic method's
//! `m` declared, with neither                     the word it inherits
//! a `@method never m()` tag                      `never`
//! a `@mixin` tag, before `m` is declared         open
//! a name declared twice, or by nobody            open
//! an `as` that gives `m`, or a collision         open
//! an engine class                                its own; below one, the names
//! nothing                                        the magic method's
//! ```
//!
//! Every spelling of a call comes to [`Asked::method`], and so to the same steps in the same
//! order: the declaration the call reaches, a `@method` tag, a `@mixin` tag, the magic method,
//! and all of them again of each class below a bound. What the spelling decides is [`By`]:
//!
//! ```text
//! spelling                                       arms                  magic methods
//! ---------------------------------------------- --------------------- ---------------------
//! `$o->m()`, `[$o, 'm']`, `$o->__invoke()`       the receiver's        `__call`
//! `[$x, 'm']`, `$x` of no known class            open                  both
//! `C::m()`, `'C::m'`, `['C', 'm']`,              the class             `__callStatic`, or
//!   `[C::class, 'm']`, `self::`, `static::`,                           `__call` with a
//!   `parent::`                                                         `$this` of it
//! `new C`, `new self`, `new static`              the class             none
//! `$o()`, `call_user_func($o)`                   the value's           none; of any
//!                                                                      visibility
//! ```
//!
//! Before it, `__invoke` and `call` of what may be a closure run the closure
//! ([`Asked::member`]). `call_user_func` and its three kin call their first argument as `$f()`
//! does. `f(...)` is the function `f`; `$o->m(...)`, `C::m(...)` and a pair in a variable are
//! values the walk has no target of, and open.
//!
//! A declaration, an adaptation and a `new` are read from the lowered tree, and a docblock by
//! the phpdoc scanner and parser. [`spells_never`] alone looks at raw text: where it finds no
//! word, no parse would.
//!
//! A value is closed where the walk holds every callable it may be: a closure, `f(...)`, the
//! string or the pair that names one, an object of a class. A value known by a callable type is
//! open whatever return the type writes, since a `never` callable is a subtype of any.
//!
//! What calls something without a call position (a callback handed to another function, a
//! magic property read) is not asked: ADR-0109 §2.1 lists those shapes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use steins_contract::ContractTy;
use steins_domain::Fact;
use steins_phpdoc::{MagicTagKind, Type as PType, TypeAliasBody, TypeKind, parse_type};
use steins_syntax::{
    ArgValue, CallExpr, Callee, ClassDecl, ClosureRef, CommentKind, MethodDecl, NameRef,
    Receiver, RefKind, ReflectedOf, RetHintKind, Scope, ScopeOwner, SourceTree, Span,
    StaticClass, Visibility,
};

use crate::builtin_returns::builtin_method_row;
use crate::contract::{IsA, local_alias, parse_envelopes};
use crate::cx::Cx;
use crate::env::{ClosureTarget, Known, Store, arg_of_val};
use crate::trait_composition::Open;
use crate::walk::WalkCx;

/// The names a declaration of the run says `never` under: functions by lowercase FQN, methods
/// by lowercase simple name, whatever class-like holds them. `unnamed` is that something with
/// no name to call it by says so: a closure, or a signature a docblock writes.
#[derive(Default)]
pub(crate) struct NeverNames {
    functions: HashSet<String>,
    methods: HashSet<String>,
    unnamed: bool,
    memo: Memo,
}

/// What the run has read of the classes it was asked about. Each answer is a function of the
/// project alone, not of the file that asks.
#[derive(Default)]
struct Memo {
    /// Per class-like, by file and offset: its docblock, read once.
    words: Mutex<HashMap<(usize, u32), Arc<ClassWords>>>,
    /// Per lowercase class and method.
    held: Mutex<HashMap<(String, String), Arc<Held>>>,
    /// Per lowercase class and method ([`may_be_documented`]).
    documented: Mutex<HashMap<(String, String), bool>>,
    /// Per lowercase class, what the project writes directly below it.
    children: OnceLock<HashMap<String, Vec<Child>>>,
    /// Per lowercase class, the classes below it; `None` where an anonymous one is.
    below: Mutex<HashMap<String, Option<Arc<[String]>>>>,
}

/// A class that writes another in its `extends` or `implements`.
enum Child {
    Named(String),
    Anonymous,
}

impl Memo {
    fn words_of(&self, cx: &Cx, file: usize, cd: &ClassDecl) -> Arc<ClassWords> {
        once_per_run(&self.words, (file, cd.span.start), || {
            let docs = docblocks(cx.units[file].tree, cd.docblock.as_deref(), cd.span.start);
            Arc::new(ClassWords::of(docs))
        })
    }
}

/// The answer `memo` keeps for `key`, computed with no lock held.
fn once_per_run<K: Eq + std::hash::Hash, V: Clone>(
    memo: &Mutex<HashMap<K, V>>,
    key: K,
    compute: impl FnOnce() -> V,
) -> V {
    let held = |m: &Mutex<HashMap<K, V>>| {
        m.lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned()
    };
    if let Some(hit) = held(memo) {
        return hit;
    }
    let value = compute();
    memo.lock().unwrap_or_else(PoisonError::into_inner).insert(key, value.clone());
    value
}

impl NeverNames {
    /// Gather the keys [`declared_never_of`] gives each file.
    pub(crate) fn from_keys(keys: impl Iterator<Item = String>) -> Self {
        let mut out = Self::default();
        let mut renames: Vec<(String, String)> = Vec::new();
        for key in keys {
            if key == UNNAMED {
                out.unnamed = true;
            } else if let Some(rename) = key.strip_prefix(RENAMED) {
                renames.extend(rename.split_once(' ').map(|(a, b)| (a.to_owned(), b.to_owned())));
            } else if let Some(method) = key.strip_prefix(METHOD) {
                out.methods.insert(method.to_owned());
            } else {
                out.functions.insert(key);
            }
        }
        // A `use` may rename what another renamed.
        while renames.iter().any(|(from, to)| {
            out.methods.contains(from) && out.methods.insert(to.clone())
        }) {}
        out
    }

    /// Every key, sorted: what a persisted walk was made under.
    pub(crate) fn sorted_keys(&self) -> Vec<String> {
        let methods = self.methods.iter().map(|m| format!("{METHOD}{m}"));
        let unnamed = self.unnamed.then(|| UNNAMED.to_owned());
        let mut out: Vec<String> =
            self.functions.iter().cloned().chain(methods).chain(unnamed).collect();
        out.sort_unstable();
        out
    }

    /// Whether anything of the run says `never`: what a callee the walk cannot name may be.
    pub(crate) fn any(&self) -> bool {
        self.unnamed || !self.functions.is_empty() || !self.methods.is_empty()
    }
}

/// What a method's key starts with, and no function's does.
const METHOD: &str = "::";

/// The one key that names nothing ([`NeverNames::unnamed`]).
const UNNAMED: &str = ":";

/// What a trait adaptation's key starts with: `=stop halt` for `stop as halt`.
const RENAMED: &str = "=";

/// The engine's methods declared `never`, by PHP 8.6.1's reflection; the return catalog keeps
/// no row for them.
const ENGINE_NEVER: [(&str, &str); 2] = [("EmptyIterator", "current"), ("EmptyIterator", "key")];

/// The builtins that call the callable in their first argument, once and at once.
const CALLS_ITS_FIRST: [&str; 4] =
    ["call_user_func", "call_user_func_array", "forward_static_call", "forward_static_call_array"];

/// The keys of everything `tree` declares `never`, by hint or docblock, and of the names its
/// trait adaptations give ([`NeverNames`]).
pub(crate) fn declared_never_of(tree: &SourceTree) -> Vec<String> {
    let named = tree.classes().iter().flat_map(|c| &c.trait_aliases);
    let anonymous = tree.anonymous_class_edges().iter().flat_map(|c| &c.trait_aliases);
    let mut out: Vec<String> = named
        .chain(anonymous)
        .map(|a| format!("{RENAMED}{} {}", a.method, a.alias).to_ascii_lowercase())
        .collect();
    // Nothing says a word the file does not spell.
    if spells_never(tree.source_from(0).unwrap_or_default()) {
        out.extend(never_keys(tree));
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn never_keys(tree: &SourceTree) -> Vec<String> {
    let functions = tree
        .functions()
        .iter()
        .filter(|f| {
            written_never(tree, f.ret_span)
                || documented(tree, f.docblock.as_deref(), f.span.start, &[]) == Some(true)
        })
        .map(|f| f.fqn.to_ascii_lowercase());
    let methods = tree.classes().iter().flat_map(|c| {
        let words = ClassWords::of(docblocks(tree, c.docblock.as_deref(), c.span.start));
        let declared: Vec<String> = c
            .methods
            .iter()
            .filter(|m| method_says(tree, m, &words.aliases) == Some(true))
            .map(|m| m.name.clone())
            .collect();
        declared.into_iter().chain(words.tagged)
    });
    // An anonymous class has no declaration here: its methods are known by their bodies.
    let anonymous = tree.scopes().iter().filter_map(|s| match &s.owner {
        ScopeOwner::AnonMethod { method, .. } if scope_says(s) => Some(method.clone()),
        _ => None,
    });
    let of_anonymous = tree.reflected_docs().iter().flat_map(|doc| match &doc.of {
        ReflectedOf::Declaration => Vec::new(),
        ReflectedOf::AnonymousClass => ClassWords::of(std::iter::once(doc.text.as_str())).tagged,
        ReflectedOf::AnonymousMethod(name) => {
            let says = docblock_says(Some(&doc.text), &[]) == Some(true);
            says.then(|| name.clone()).into_iter().collect()
        }
    });
    let mut docs = tree.comments().iter().filter(|c| c.kind == CommentKind::DocBlock);
    let unnamed = tree
        .scopes()
        .iter()
        .any(|s| matches!(s.owner, ScopeOwner::Closure { .. }) && scope_says(s))
        || docs.any(|doc| signature_says(&doc.text));
    let methods = methods.chain(anonymous).chain(of_anonymous);
    functions
        .chain(methods.map(|m| format!("{METHOD}{}", m.to_ascii_lowercase())))
        .chain(unnamed.then(|| UNNAMED.to_owned()))
        .collect()
}

/// Whether anything of the run says `never`.
pub(crate) fn any_declared_never(w: &WalkCx) -> bool {
    w.cx.declared_never.is_some_and(NeverNames::any)
}

/// [`declared_never`] of the call at `span`, which the lowering kept no [`CallExpr`] of:
/// `new self`, `new static` and `new parent` by the class, any other by anything of the
/// project.
pub(crate) fn unlowered_declared_never(
    w: &WalkCx,
    span: Span,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    let Some(names) = w.cx.declared_never else { return false };
    let asked = Asked { w, names, env, store };
    match w.cx.tree().keyword_new_at(span) {
        Some(class) => asked.method(&[asked.static_class(class)], "__construct", By::New),
        None => names.any(),
    }
}

/// Whether a declaration `call` may resolve to says it never returns.
pub(crate) fn declared_never(
    w: &WalkCx,
    call: &CallExpr,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    let Some(names) = w.cx.declared_never else { return false };
    let asked = Asked { w, names, env, store };
    match &call.receiver {
        Callee::Function(_) => call.callee_ref.as_ref().is_some_and(|r| {
            asked.function(r)
                || asked.calls_its_first(r) && match (call.args.first(), &call.named_args[..]) {
                    (Some(first), _) => asked.callable(&first.value),
                    (None, named) => named
                        .iter()
                        .find(|a| a.name == "callback")
                        .map_or_else(|| names.any(), |a| asked.callable(&a.value)),
                }
        }),
        Callee::Method { receiver, method, .. } => {
            let closure = match receiver {
                Receiver::Var(name) => asked.held_closure(name),
                _ => None,
            };
            asked.member(closure, &asked.receiver(receiver), method, By::Object)
        }
        Callee::Static { class, method } => {
            asked.method(&[asked.static_class(class)], method, By::Class)
        }
        Callee::Construct { class } => {
            asked.method(&[Arm::Exact(w.cx.class_fqn(class))], "__construct", By::New)
        }
        Callee::DynamicVar(name) => asked.variable(name),
        Callee::Dynamic | Callee::InPlace(_) => match &call.dynamic_callee {
            Some(value) => asked.callable(value),
            None => names.any(),
        },
    }
}

/// One of the classes a call may dispatch on.
enum Arm {
    /// This class and no other.
    Exact(String),
    /// This class and whatever is below it.
    Below(String),
    /// Any.
    Open,
}

fn is_closure(class: &str) -> bool {
    class.trim_start_matches('\\').eq_ignore_ascii_case("closure")
}

/// What a method is called by, which says what may stand in for it, and whose private one runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    /// An object: `$o->m()`, `[$o, 'm']`.
    Object,
    /// An object or the name of a class, whichever the value is: `[$x, 'm']`.
    Either,
    /// A class: `C::m()`, `'C::m'`, `['C', 'm']`.
    Class,
    /// `new C`.
    New,
    /// The object itself, called: `$o()`.
    Value,
}

impl By {
    /// The methods PHP runs where the class has none of the name, or none the call may reach.
    fn magic(self) -> &'static [&'static str] {
        match self {
            By::Object => &["__call"],
            // `__call` where the call has a `$this` of the class.
            By::Either | By::Class => &["__callstatic", "__call"],
            By::New | By::Value => &[],
        }
    }

    /// Whether a private method of the class the call is in is the one PHP runs on an object
    /// of that class, whatever a class below declares.
    fn an_object(self) -> bool {
        matches!(self, By::Object | By::Either | By::Value)
    }
}

/// The class a call is made in, which decides what a private or protected method is to it.
enum Caller {
    /// No class: a function's body.
    Outside,
    In(String),
    /// One the scope does not say: a trait's, a closure's, an anonymous class's, an include's.
    Unknown,
}

/// What a class docblock says of its methods.
#[derive(Default)]
struct ClassWords {
    /// The methods its `@method` tags declare `never`.
    tagged: Vec<String>,
    /// Its type aliases that stand for `never`.
    aliases: Vec<String>,
    /// Whether it has a `@mixin` tag, in any of its spellings.
    mixin: bool,
}

/// Whether the traits of `cd` may give it a method `name` that no composition table holds: one
/// of them declares it, an adaptation renames one to it, or one is not found.
fn trait_may_give(cx: &Cx, file: usize, cd: &ClassDecl, name: &str) -> bool {
    std::iter::once((file, cd)).chain(cx.reached_traits(file, cd)).any(|(file, cd)| {
        cd.methods.iter().any(|m| m.name.eq_ignore_ascii_case(name))
            || cd.trait_aliases.iter().any(|a| a.alias.eq_ignore_ascii_case(name))
            || misses_a_trait(cx, file, cd)
    })
}

/// Whether `cd` imports a trait nobody declares, or several files do.
fn misses_a_trait(cx: &Cx, file: usize, cd: &ClassDecl) -> bool {
    let tree = cx.units[file].tree;
    cd.used_traits.iter().any(|r| cx.find_class(&tree.resolve_class_fqn(r)).is_none())
}

impl ClassWords {
    /// Read the docblocks of one class-like.
    fn of<'t>(docblocks: impl Iterator<Item = &'t str>) -> Self {
        let mut out = Self::default();
        for text in docblocks {
            let never = spells_never(text);
            // The scanner knows the tag in this case alone.
            if !never && !text.contains("mixin") {
                continue;
            }
            let aliases = if never { never_aliases(text) } else { Vec::new() };
            for tag in steins_phpdoc::scan_magic_member_tags(text) {
                out.mixin |= tag.kind.is_mixin();
                if never && tag.kind == MagicTagKind::Method {
                    let written = &text[tag.tag_span.start as usize..tag.tag_span.end as usize];
                    out.tagged.extend(method_tagged_never(written, &aliases));
                }
            }
            out.aliases.extend(aliases);
        }
        out
    }
}

/// What a class, with the ones above it, holds under a method's name.
enum Held {
    /// One method, of this visibility, declared in `holder` or by a trait it uses.
    One { never: bool, visibility: Visibility, holder: String },
    /// None.
    Absent,
    /// Before the method's word is known, the way up meets what no tracked declaration answers.
    Open,
}

struct Asked<'a, 'w> {
    w: &'w WalkCx<'a, 'w>,
    names: &'w NeverNames,
    env: &'w HashMap<String, Known>,
    store: &'w Store,
}

impl Asked<'_, '_> {
    /// Whether a function `r` may name says `never`.
    fn function(&self, r: &NameRef) -> bool {
        let name = r.raw.trim_start_matches('\\').to_ascii_lowercase();
        // `exit(...)` is a closure of the one builtin declared `never`; no function, and no
        // import, may have its name.
        if matches!(name.as_str(), "exit" | "die") {
            return true;
        }
        if self.names.functions.is_empty() {
            return false;
        }
        let ctx = self.w.cx.tree().ctx_at(r.offset);
        let has = |fqn: &str| self.names.functions.contains(&fqn.to_ascii_lowercase());
        let here = |n: &str| match ctx.namespace.as_str() {
            "" => has(n),
            ns => has(&format!("{ns}\\{n}")),
        };
        match r.kind {
            RefKind::FullyQualified => has(&name),
            RefKind::Relative => here(&name),
            RefKind::Qualified => {
                let (first, rest) = name.split_once('\\').unwrap_or((name.as_str(), ""));
                match ctx.class_imports.get(first) {
                    Some(target) => has(&format!("{target}\\{rest}")),
                    None => here(&name),
                }
            }
            RefKind::Unqualified => match ctx.fn_imports.get(&name) {
                Some(target) => has(target),
                None => here(&name) || has(&name),
            },
        }
    }

    /// Whether `r` may name a builtin that calls the callable in its first argument.
    fn calls_its_first(&self, r: &NameRef) -> bool {
        let ctx = self.w.cx.tree().ctx_at(r.offset);
        let name = r.raw.trim_start_matches('\\').to_ascii_lowercase();
        let global = match r.kind {
            RefKind::FullyQualified => Some(name.as_str()),
            // Past a namespace that has no such function, the global one.
            RefKind::Unqualified => Some(ctx.fn_imports.get(&name).unwrap_or(&name).as_str()),
            RefKind::Relative => ctx.namespace.is_empty().then_some(name.as_str()),
            RefKind::Qualified => None,
        };
        let global = global.map(|name| name.trim_start_matches('\\'));
        CALLS_ITS_FIRST.iter().any(|f| global.is_some_and(|name| name.eq_ignore_ascii_case(f)))
    }

    /// Whether calling the function `r` as a value calls something declared `never`, or may: one
    /// that calls its first argument is given it at a call that does not show it.
    fn function_value(&self, r: &NameRef) -> bool {
        self.function(r) || self.calls_its_first(r) && self.names.any()
    }

    /// Whether calling the value `v` calls something declared `never`, or may.
    fn callable(&self, v: &ArgValue) -> bool {
        match v {
            ArgValue::Var(name) => self.variable(name),
            ArgValue::Closure(c) => match c {
                ClosureRef::Anonymous { def_offset, .. } => self.closure(*def_offset),
                ClosureRef::FunctionName(f) | ClosureRef::Partial { callee: f, .. } => {
                    self.function_value(f)
                }
                ClosureRef::Method(_) => self.names.any(),
            },
            ArgValue::Str(s) => s.as_str().map_or_else(|| self.names.any(), |s| self.named(s)),
            ArgValue::New(class, ..) => self.invoked(&[Arm::Exact(self.w.cx.class_fqn(class))]),
            ArgValue::Array(items) => {
                let [(_, on), (_, method)] = items.as_slice() else { return self.names.any() };
                self.pair(on, method)
            }
            _ => self.names.any(),
        }
    }

    /// The callable `[on, 'method']`: the call `on->method()`, or `on::method()` where `on`
    /// names a class.
    fn pair(&self, on: &ArgValue, method: &ArgValue) -> bool {
        // `[$o, 'parent::m']` names a method of another class.
        let ArgValue::Str(method) = method else { return self.names.any() };
        let Some(method) = method.as_str().filter(|m| !m.contains("::")) else {
            return self.names.any();
        };
        match on {
            ArgValue::Var(v) if v == "this" => {
                self.member(None, &self.receiver(&Receiver::This), method, By::Object)
            }
            ArgValue::Var(v) => {
                let arms = self.receiver(&Receiver::Var(v.clone()));
                let open = arms.iter().any(|arm| matches!(arm, Arm::Open));
                let by = if open { By::Either } else { By::Object };
                self.member(self.held_closure(v), &arms, method, by)
            }
            ArgValue::New(class, ..) => {
                let arm = Arm::Exact(self.w.cx.class_fqn(class));
                self.member(None, &[arm], method, By::Object)
            }
            ArgValue::Closure(_) => {
                self.member(Some(self.callable(on)), &[exact("Closure")], method, By::Object)
            }
            ArgValue::Str(s) => {
                self.method(&[s.as_str().map_or(Arm::Open, exact)], method, By::Class)
            }
            ArgValue::ClassConst(class, name) if name.eq_ignore_ascii_case("class") => {
                self.method(&[self.static_class(class)], method, By::Class)
            }
            _ => self.member(None, &[Arm::Open], method, By::Either),
        }
    }

    /// The string callable `name`, which PHP reads as fully qualified.
    fn named(&self, name: &str) -> bool {
        if let Some((class, method)) = name.split_once("::") {
            return self.method(&[exact(class)], method, By::Class);
        }
        let raw = name.trim_start_matches('\\').to_owned();
        self.function_value(&NameRef { raw, kind: RefKind::FullyQualified, offset: 0 })
    }

    /// What calling the closure `$name` holds answers, where the walk knows which it is.
    fn held_closure(&self, name: &str) -> Option<bool> {
        if self.w.scope.poisoned {
            return None;
        }
        Some(match &self.env.get(name)?.closure.as_ref()?.target {
            ClosureTarget::Scope(def_offset) => self.closure(*def_offset),
            ClosureTarget::Named(f) => self.function_value(f),
            ClosureTarget::Method(_) => self.names.any(),
        })
    }

    /// Whether calling `$name` calls something declared `never`, or may: every candidate is
    /// asked where the walk holds them all, and anything of the project is one where it does
    /// not.
    fn variable(&self, name: &str) -> bool {
        if self.w.scope.poisoned {
            return self.names.any();
        }
        if let Some(says) = self.held_closure(name) {
            return says;
        }
        match self.env.get(name).and_then(|k| k.fact.as_ref()) {
            Some(Fact::Singleton(v)) => self.held_value(&arg_of_val(v)),
            Some(Fact::OneOf(vs)) => vs.iter().any(|v| self.held_value(&arg_of_val(v))),
            _ => self.invoked(&self.receiver(&Receiver::Var(name.to_owned()))),
        }
    }

    /// [`Self::callable`] of a value the walk holds, which is no variable's name.
    fn held_value(&self, v: &ArgValue) -> bool {
        if matches!(v, ArgValue::Var(_)) { self.names.any() } else { self.callable(v) }
    }

    /// Whether calling an object of `arms` calls something declared `never`, or may.
    fn invoked(&self, arms: &[Arm]) -> bool {
        self.member(None, arms, "__invoke", By::Value)
    }

    /// [`Self::method`] of a member of a value, which may be a closure: `__invoke` and `call`
    /// then run it. `closure` answers for the one the value holds, where the walk knows which.
    fn member(&self, closure: Option<bool>, arms: &[Arm], method: &str, by: By) -> bool {
        let runs = ["__invoke", "call"].iter().any(|m| m.eq_ignore_ascii_case(method));
        if let Some(says) = closure.filter(|_| runs) {
            return says;
        }
        runs && self.names.any() && arms.iter().any(|arm| self.may_be_a_closure(arm))
            || self.method(arms, method, by)
    }

    /// A class nobody declares may be `Closure` by another name.
    fn may_be_a_closure(&self, arm: &Arm) -> bool {
        let cx = self.w.cx;
        match arm {
            Arm::Exact(c) | Arm::Below(c) => {
                is_closure(c) || cx.find_class(c).is_none() && !engine_class(cx, c)
            }
            Arm::Open => true,
        }
    }

    /// The closure or arrow function written at `def_offset` in this file.
    fn closure(&self, def_offset: u32) -> bool {
        let documented = self.w.cx.tree().reflected_doc_at(def_offset);
        docblock_says(documented, &[]) == Some(true)
            || self.w.cx.closure_scope(def_offset).map_or_else(|| self.names.any(), scope_says)
    }

    /// The class `$this`, `self` and `static` start from, unless the body is a trait's, whose
    /// classes are the ones that import it.
    fn enclosing(&self) -> Option<String> {
        let class = self.w.enclosing_class?;
        let (_, decl) = self.w.cx.find_class(class)?;
        (!decl.is_trait).then(|| class.to_owned())
    }

    fn caller(&self) -> Caller {
        match self.enclosing() {
            Some(class) => Caller::In(class),
            None if matches!(self.w.scope.owner, ScopeOwner::Function { .. }) => Caller::Outside,
            None => Caller::Unknown,
        }
    }

    /// The arms of `$o->`. A `null` one calls nothing.
    fn receiver(&self, r: &Receiver) -> Vec<Arm> {
        let below = |classes: &[String]| classes.iter().cloned().map(Arm::Below).collect();
        let var = match r {
            Receiver::New { class, .. } => return vec![Arm::Exact(self.w.cx.class_fqn(class))],
            Receiver::Prop { .. } => return vec![Arm::Open],
            Receiver::This => {
                let exact = self.w.this_exact.map(|c| Arm::Exact(c.to_owned()));
                let arm = exact.or_else(|| self.enclosing().map(Arm::Below));
                return vec![arm.unwrap_or(Arm::Open)];
            }
            Receiver::Var(_) if self.w.scope.poisoned => return vec![Arm::Open],
            Receiver::Var(v) => v,
        };
        let object = self.store.obj_of(var);
        if let Some(o) = object.filter(|o| o.class_exact) {
            return vec![Arm::Exact(o.class.clone())];
        }
        if let Some(m) = self.store.members.get(var).filter(|m| !m.yes.is_empty()) {
            return below(&m.yes);
        }
        if let Some(arms) = self.store.contract_arms(var) {
            return arms.iter().flat_map(|arm| declared_arms(&arm.ty)).collect();
        }
        vec![object.map_or(Arm::Open, |o| Arm::Below(o.class.clone()))]
    }

    fn static_class(&self, class: &StaticClass) -> Arm {
        let arm = match class {
            StaticClass::Named(r) => Some(Arm::Exact(self.w.cx.class_fqn(r))),
            StaticClass::SelfKw => self.enclosing().map(Arm::Exact),
            StaticClass::Static => self.enclosing().map(Arm::Below),
            StaticClass::Parent => {
                self.enclosing().and_then(|c| self.w.cx.parent_fqn(&c)).map(Arm::Exact)
            }
        };
        arm.unwrap_or(Arm::Open)
    }

    /// Whether `method`, called on one of `arms`, may run one declared `never`: the one routine
    /// every call of a member comes to.
    fn method(&self, arms: &[Arm], method: &str, by: By) -> bool {
        let method = method.to_ascii_lowercase();
        let named = |m: &str| {
            self.names.methods.contains(m) || ENGINE_NEVER.iter().any(|(_, never)| *never == m)
        };
        (named(&method) || by.magic().iter().any(|m| named(m)))
            && arms.iter().any(|arm| self.arm(arm, &method, by))
    }

    /// [`Self::method`] of one arm, some name of which is declared `never` somewhere.
    fn arm(&self, arm: &Arm, method: &str, by: By) -> bool {
        let cx = self.w.cx;
        let (class, bound) = match arm {
            Arm::Open => return true,
            Arm::Exact(class) => (class, false),
            Arm::Below(class) => (class, true),
        };
        if by.an_object()
            && let Caller::In(from) = self.caller()
            && let Held::One { visibility: Visibility::Private, holder, .. } =
                &*self.held(&from, method)
            && holder.eq_ignore_ascii_case(&from)
        {
            match cx.is_a(class, &from) {
                IsA::Yes => return self.runs_never(&from, method, by),
                IsA::No if !bound => {}
                // An object of the bound may be one of `from` too.
                IsA::No | IsA::Unknown if self.runs_never(&from, method, by) => return true,
                IsA::No | IsA::Unknown => {}
            }
        }
        self.runs_never(class, method, by) || bound && self.below_runs_never(class, method, by)
    }

    /// Whether `method`, called on an object of `class` itself, runs one declared `never`: the
    /// declaration the call reaches, else a `@method` or `@mixin` tag, else the magic method.
    fn runs_never(&self, class: &str, method: &str, by: By) -> bool {
        // [`held`] has read the tags of a class that declares no such method.
        let magic = || {
            by.magic().iter().any(|m| match &*self.held(class, m) {
                Held::One { never, .. } => *never,
                Held::Absent => false,
                Held::Open => true,
            })
        };
        let past = || self.may_be_documented(class, method) || magic();
        match &*self.held(class, method) {
            Held::Open => true,
            Held::Absent => magic(),
            // PHP calls an `__invoke` of any visibility.
            Held::One { never, .. } if by == By::Value => *never,
            Held::One { never, visibility, holder } => match self.reaches(*visibility, holder) {
                Some(true) => *never,
                Some(false) => past(),
                None => *never || past(),
            },
        }
    }

    /// Whether the call may reach a method of `visibility` that `holder` holds; `None` where the
    /// scope does not say. A protected method may be a sibling's, by a declaration above both.
    fn reaches(&self, visibility: Visibility, holder: &str) -> Option<bool> {
        let cx = self.w.cx;
        match (visibility, self.caller()) {
            (Visibility::Public, _) => Some(true),
            (_, Caller::Outside) => Some(false),
            (_, Caller::Unknown) => None,
            (Visibility::Private, Caller::In(from)) => Some(from.eq_ignore_ascii_case(holder)),
            (Visibility::Protected, Caller::In(from)) => {
                let kin = cx.is_a(&from, holder) == IsA::Yes || cx.is_a(holder, &from) == IsA::Yes;
                kin.then_some(true)
            }
        }
    }

    /// [`Self::runs_never`] of some class below `class`. Below an engine class the names alone
    /// are asked: no file declares the base, so a class of another file that starts to extend it
    /// would be no reason to walk this one again.
    fn below_runs_never(&self, class: &str, method: &str, by: By) -> bool {
        let cx = self.w.cx;
        if engine_class(cx, class) {
            let absent = matches!(&*self.held(class, method), Held::Absent);
            let named = |m: &str| self.names.methods.contains(m);
            return named(method)
                || absent && by.magic().iter().any(|m| named(m))
                || ENGINE_NEVER
                    .iter()
                    .any(|(c, m)| *m == method && cx.is_a(c, class) != IsA::No);
        }
        let memo = &self.names.memo;
        let below = once_per_run(&memo.below, class.to_ascii_lowercase(), || {
            classes_below(memo.children.get_or_init(|| children(cx)), class)
        });
        below.is_none_or(|classes| classes.iter().any(|c| self.runs_never(c, method, by)))
    }

    fn held(&self, class: &str, method: &str) -> Arc<Held> {
        let key = (class.trim_start_matches('\\').to_ascii_lowercase(), method.to_owned());
        once_per_run(&self.names.memo.held, key, || {
            Arc::new(held(self.w.cx, &self.names.memo, class, method))
        })
    }

    fn may_be_documented(&self, class: &str, method: &str) -> bool {
        let key = (class.trim_start_matches('\\').to_ascii_lowercase(), method.to_owned());
        let memo = &self.names.memo;
        once_per_run(&memo.documented, key, || may_be_documented(self.w.cx, memo, class, method))
    }
}

/// Every class of the project under each class it writes above it. A name nobody declares is
/// followed no further: [`descendant_closure`] gives up on every class where one is written, by
/// an edit no file asking has a dependence on.
///
/// [`descendant_closure`]: crate::declared_receiver::descendant_closure
fn children(cx: &Cx) -> HashMap<String, Vec<Child>> {
    let mut out: HashMap<String, Vec<Child>> = HashMap::new();
    let mut add = |tree: &SourceTree, r: &NameRef, child: Child| {
        let name = tree.resolve_class_fqn(r);
        // By the name of the declaration, where the one written is an alias.
        let up = cx.find_class(&name).map_or(name, |(_, cd)| cd.fqn.clone());
        out.entry(up.trim_start_matches('\\').to_ascii_lowercase()).or_default().push(child);
    };
    for unit in cx.units {
        for cd in unit.tree.classes() {
            for r in cd.parent.iter().chain(&cd.implements) {
                add(unit.tree, r, Child::Named(cd.fqn.clone()));
            }
        }
        for edge in unit.tree.anonymous_class_edges() {
            for r in edge.parent.iter().chain(&edge.implements) {
                add(unit.tree, r, Child::Anonymous);
            }
        }
    }
    out
}

/// The classes below `class`, or `None` where one of them has no name to ask.
fn classes_below(children: &HashMap<String, Vec<Child>>, class: &str) -> Option<Arc<[String]>> {
    let mut found: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo = vec![class.trim_start_matches('\\').to_ascii_lowercase()];
    while let Some(up) = todo.pop() {
        for child in children.get(&up).into_iter().flatten() {
            let Child::Named(name) = child else { return None };
            if seen.insert(name.to_ascii_lowercase()) {
                todo.push(name.to_ascii_lowercase());
                found.push(name.clone());
            }
        }
    }
    Some(found.into())
}

/// The class a string names, which is always fully qualified.
fn exact(class: &str) -> Arm {
    Arm::Exact(class.trim_start_matches('\\').to_owned())
}

/// The arms one arm of a declared type stands for: each class of an intersection is a bound.
fn declared_arms(ty: &ContractTy) -> Vec<Arm> {
    let class = |ty: &ContractTy| match ty {
        ContractTy::Class(class) => Some(Arm::Below(class.clone())),
        _ => None,
    };
    let arms: Vec<Arm> = match ty {
        ContractTy::Null => return Vec::new(),
        ContractTy::Inter(members) => members.iter().filter_map(class).collect(),
        ty => class(ty).into_iter().collect(),
    };
    if arms.is_empty() { vec![Arm::Open] } else { arms }
}

/// Whether `name` is a class of the engine and of no project file.
fn engine_class(cx: &Cx, name: &str) -> bool {
    cx.class_absent(name) && cx.catalog_class_holds(name.trim_start_matches('\\'))
}

/// Whether the engine's class `name` declares `method`, and `never`. The catalog has no row for
/// a method that declares no type, so `None` may also be one it does not know.
fn engine_method(cx: &Cx, name: &str, method: &str) -> Option<bool> {
    let name = name.trim_start_matches('\\');
    let never =
        ENGINE_NEVER.iter().any(|(c, m)| name.eq_ignore_ascii_case(c) && *m == method);
    (never || builtin_method_row(name, method, cx.php_target).is_some()).then_some(never)
}

/// What `class` holds under `method`: the nearest declaration on each way up, and past one that
/// writes neither a `never` hint nor a `@return`, the declaration it overrides, whose docblock
/// it inherits. A private method is overridden by nothing.
fn held(cx: &Cx, memo: &Memo, class: &str, method: &str) -> Held {
    let (mut open, mut never) = (false, false);
    let mut nearest: Option<(String, Visibility)> = None;
    let mut seen: HashSet<(String, bool)> = HashSet::new();
    // Each with whether a class below it has declared the method.
    let mut todo: Vec<(String, bool)> = vec![(class.to_owned(), false)];
    while let Some((name, mut declared)) = todo.pop() {
        if !seen.insert((name.to_ascii_lowercase(), declared)) {
            continue;
        }
        let Some((file, cd)) = cx.find_class(&name) else {
            if !engine_class(cx, &name) {
                open = true;
            } else if let Some(says) = engine_method(cx, &name, method).filter(|_| !declared) {
                never |= says;
                nearest.get_or_insert((name, Visibility::Public));
            }
            continue;
        };
        let words = |file: usize, cd: &ClassDecl| memo.words_of(cx, file, cd);
        let traits = || cx.reached_traits(file, cd).into_iter();
        match cx.held_method(file, cd, method) {
            // An adaptation (`insteadof`, `as`), two traits' methods of one name, or a trait
            // nobody declares: open for the names it touches.
            Err(why) if why == Open::Incomplete || trait_may_give(cx, file, cd, method) => {
                open = true;
            }
            Err(_) | Ok(None) if declared => {}
            Err(_) | Ok(None) => {
                let mut own = std::iter::once((file, cd)).chain(traits());
                let tagged = own.any(|(file, cd)| {
                    let words = words(file, cd);
                    open |= words.mixin;
                    words.tagged.iter().any(|m| m.eq_ignore_ascii_case(method))
                });
                if tagged {
                    never = true;
                    nearest.get_or_insert((cd.fqn.clone(), Visibility::Public));
                    continue;
                }
            }
            Ok(Some(m)) if declared && m.decl.visibility == Visibility::Private => {}
            Ok(Some(m)) => {
                nearest.get_or_insert((cd.fqn.clone(), m.decl.visibility));
                let says = |file: usize, owner: &ClassDecl, decl: &MethodDecl| {
                    method_says(cx.units[file].tree, decl, &words(file, owner).aliases)
                };
                if let Some(word) = says(m.file, m.owner, m.decl) {
                    never |= word;
                    continue;
                }
                declared = true;
                // A trait's method the class declares again.
                never |= traits().any(|(file, owner)| {
                    let mut of_name =
                        owner.methods.iter().filter(|m| m.name.eq_ignore_ascii_case(method));
                    of_name.any(|m| says(file, owner, m) == Some(true))
                });
                open |= misses_a_trait(cx, file, cd);
            }
        }
        todo.extend(above(cx, file, cd).map(|up| (up, declared)));
    }
    match nearest {
        _ if open => Held::Open,
        None => Held::Absent,
        Some((holder, visibility)) => Held::One { never, visibility, holder },
    }
}

/// Whether `class` or one above it has a `@method` tag that says `never` of `method`, or what
/// may stand for one: a `@mixin` tag, or a name nobody declares. Asked past a declaration the
/// call may not reach, which hides none of them.
fn may_be_documented(cx: &Cx, memo: &Memo, class: &str, method: &str) -> bool {
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo = vec![class.to_owned()];
    while let Some(name) = todo.pop() {
        if !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let Some((file, cd)) = cx.find_class(&name) else {
            if engine_class(cx, &name) {
                continue;
            }
            return true;
        };
        let mut own = std::iter::once((file, cd)).chain(cx.reached_traits(file, cd));
        if own.any(|(file, cd)| {
            let words = memo.words_of(cx, file, cd);
            words.mixin
                || words.tagged.iter().any(|m| m.eq_ignore_ascii_case(method))
                || misses_a_trait(cx, file, cd)
        }) {
            return true;
        }
        todo.extend(above(cx, file, cd));
    }
    false
}

/// The parent and the interfaces `cd` writes.
fn above<'a>(cx: &Cx<'a>, file: usize, cd: &'a ClassDecl) -> impl Iterator<Item = String> {
    let tree = cx.units[file].tree;
    cd.parent.iter().chain(&cd.implements).map(move |r| tree.resolve_class_fqn(r))
}

/// `text` at its first white space, and what follows it.
fn first_word(text: &str) -> Option<(&str, &str)> {
    text.split_once(char::is_whitespace).map(|(word, rest)| (word, rest.trim_start()))
}

/// The method a `@method` tag, `written` from its `@` on, declares, where its type says `never`.
fn method_tagged_never(written: &str, aliases: &[String]) -> Option<String> {
    let (_, rest) = first_word(written)?;
    let past_static = first_word(rest)
        .filter(|(word, _)| word.eq_ignore_ascii_case("static"))
        .map(|(_, tail)| tail);
    [Some(rest), past_static].into_iter().flatten().find_map(|rest| {
        let parsed = parse_type(rest).ok()?;
        let named = rest[parsed.consumed as usize..].trim_start();
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii();
        let (name, tail) = named.split_at(named.find(|c| !part(c))?);
        // The parameters, or first the templates.
        let is_method = !name.is_empty() && tail.trim_start().starts_with(['(', '<']);
        (is_method && says_never(&parsed.ty, "", aliases, 0)).then(|| name.to_owned())
    })
}

/// The type aliases the class docblock `text` declares that stand for `never`.
fn never_aliases(text: &str) -> Vec<String> {
    steins_phpdoc::scan_type_aliases(text)
        .into_iter()
        .filter(|a| {
            local_alias(text, &a.name).is_some_and(|body| says_never(&body, text, &[], 1))
        })
        .map(|a| a.name)
        .collect()
}

/// Whether the docblock `text` writes a type that says `never` other than as a generic's
/// argument (`array<never, never>` is the empty array): the return of a `callable(): never`,
/// or an alias for one or the other.
fn signature_says(text: &str) -> bool {
    if !spells_never(text) {
        return false;
    }
    let tail = |tag: &steins_phpdoc::MagicMemberTag| {
        let written = &text[tag.tag_span.start as usize..tag.tag_span.end as usize];
        first_word(written).map(|(_, rest)| rest.to_owned())
    };
    let tags = steins_phpdoc::scan_docblock(text)
        .into_iter()
        .filter(|tag| tag.kind != steins_phpdoc::TagKind::Throws)
        .map(|tag| tag.type_text);
    let aliases = steins_phpdoc::scan_type_aliases(text).into_iter().filter_map(|a| match a.body {
        TypeAliasBody::Local(body) => Some(body),
        TypeAliasBody::Imported { .. } => None,
    });
    let members = steins_phpdoc::scan_magic_member_tags(text)
        .into_iter()
        .filter(|tag| !tag.kind.is_mixin())
        .filter_map(|tag| tail(&tag));
    tags.chain(aliases).chain(members).any(|written| match parse_type(&written) {
        Ok(parsed) => writes_never(&parsed.ty),
        // What the grammar does not read may be such a type.
        Err(_) => spells_never(&written),
    })
}

/// Whether `ty` holds `never` as a value's type or a signature's return.
fn writes_never(ty: &PType) -> bool {
    let bare = |ty: &PType| matches!(steins_contract::lower(ty), ContractTy::Never);
    match &ty.kind {
        TypeKind::Identifier(_) => bare(ty),
        TypeKind::Nullable(inner) => writes_never(inner),
        TypeKind::Union { types, .. } | TypeKind::Intersection(types) => {
            types.iter().any(writes_never)
        }
        TypeKind::Array(of) => !bare(of) && writes_never(of),
        TypeKind::Generic { args, .. } => {
            args.iter().any(|arg| !bare(&arg.ty) && writes_never(&arg.ty))
        }
        TypeKind::Callable(c) => {
            writes_never(&c.return_type) || c.params.iter().any(|p| writes_never(&p.ty))
        }
        TypeKind::ArrayShape(shape) => shape.items.iter().any(|item| writes_never(&item.value)),
        TypeKind::ObjectShape(items) => items.iter().any(|item| writes_never(&item.value)),
        TypeKind::OffsetAccess { base, .. } => writes_never(base),
        TypeKind::Conditional(c) => writes_never(&c.if_type) || writes_never(&c.else_type),
        TypeKind::TemplateDeclaration { bound, .. } => writes_never(bound),
        TypeKind::Unsupported(text) => spells_never(text),
        TypeKind::This | TypeKind::Const(_) => false,
    }
}

/// Whether `text` spells a word [`steins_contract::lower`] reads as `never` anywhere, in any
/// case: where it does not, no parse of it finds one.
fn spells_never(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["never", "no-return", "noreturn"].iter().any(|word| text.contains(word))
}

/// The docblocks of the declaration at `at`: the one it adopted, and PHP's where that is
/// another ([`SourceTree::reflected_docs`]).
fn docblocks<'t>(
    tree: &'t SourceTree,
    adopted: Option<&'t str>,
    at: u32,
) -> impl Iterator<Item = &'t str> {
    adopted.into_iter().chain(tree.reflected_doc_at(at))
}

/// [`docblock_says`] of the declaration at `at`: PHP's docblock, and any that says `never`.
fn documented(
    tree: &SourceTree,
    adopted: Option<&str>,
    at: u32,
    class: &[String],
) -> Option<bool> {
    let says = |doc| docblock_says(Some(doc), class);
    let any = docblocks(tree, adopted, at).any(|doc| says(doc) == Some(true));
    if any { Some(true) } else { says(tree.reflected_doc_at(at).or(adopted)?) }
}

/// What `m` says of its return, by its hint or its docblock; `None` where it says nothing.
/// `class` are the aliases of its class-like.
fn method_says(tree: &SourceTree, m: &MethodDecl, class: &[String]) -> Option<bool> {
    if written_never(tree, m.ret_span) {
        return Some(true);
    }
    documented(tree, m.docblock.as_deref(), m.span.start, class)
}

/// Whether the hint at `ret_span` is written `never`: the span is the type's own.
fn written_never(tree: &SourceTree, ret_span: Option<Span>) -> bool {
    ret_span
        .and_then(|span| tree.text_at(span))
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("never"))
}

/// Whether a closure's or an anonymous class's method body is declared `never`.
fn scope_says(scope: &Scope) -> bool {
    scope.ret_hint.is_some_and(|h| h.kind == RetHintKind::Never)
        || docblock_says(scope.docblock.as_deref(), &[]) == Some(true)
}

/// Whether the docblock's `@return` says `never`; `None` where it has none. An alias is read
/// where the docblock declares it, or among `class`, the ones for `never` of the class-like it
/// is in.
fn docblock_says(docblock: Option<&str>, class: &[String]) -> Option<bool> {
    let text = docblock.filter(|d| d.contains("return"))?;
    parse_envelopes(Some(text))?.ret.as_ref().map(|ty| says_never(ty, text, class, 0))
}

/// `never` in any spelling, a conditional type one side of which is, or an alias for either:
/// one `text` declares, or one of `class`.
fn says_never(ty: &PType, text: &str, class: &[String], depth: u8) -> bool {
    match &ty.kind {
        TypeKind::Conditional(c) => {
            [&c.if_type, &c.else_type].iter().any(|side| says_never(side, text, class, depth))
        }
        TypeKind::Identifier(name) if depth < 8 => {
            matches!(steins_contract::lower(ty), ContractTy::Never)
                || match local_alias(text, name) {
                    Some(body) => says_never(&body, text, class, depth + 1),
                    None => class.contains(name),
                }
        }
        _ => matches!(steins_contract::lower(ty), ContractTy::Never),
    }
}
