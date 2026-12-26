//! Class-world method resolution (ADR-0001 sound dispatch), project-wide: resolving
//! a call target along the inheritance chain, exact / guarded / static-named
//! resolution, and the private-visibility block.

use std::collections::HashSet;

use steins_syntax::{
    Callee, ClassDecl, MethodDecl, Receiver, Scope, ScopeOwner, StaticClass, Visibility,
};

use crate::contract::{GenericCarry, IsA};
use crate::cx::Cx;
use crate::declared_receiver::declared_receiver_conjuncts;
use crate::descent::summary_only;
use crate::env::{Store, Stratum, arms_stratum};
use crate::inaccessible::private_invisible;
use crate::walk::{FrameClass, frame_class, frame_is_unknown, note_unproven};

// ---------------------------------------------------------------------------
// Class-world method resolution (ADR-0001 sound dispatch), project-wide.
// ---------------------------------------------------------------------------

/// A method resolved through a project inheritance chain.
pub(crate) struct ResolvedMethod<'a> {
    pub(crate) method: &'a MethodDecl,
    pub(crate) declaring_class: &'a ClassDecl,
    class_file: usize,
    /// The class of the chain that holds it and its file: `declaring_class`, or the class
    /// that imports it where that is a trait.
    holder: (usize, &'a ClassDecl),
}

/// The outcome of walking a class's inheritance chain for a method.
pub(crate) enum Resolution<'a> {
    Found(ResolvedMethod<'a>),
    NotFoundChainComplete,
    Unknown,
}

/// What a chain walk is being asked for (ADR-0049 A18).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainMode {
    /// **Dispatch**: the declaration whose body the runtime will run. An abstract
    /// declaration has no body, a method a trait gives the class is walked once with
    /// its receiver open rather than per call (ADR-0105), and a trait composition
    /// that declines may hold any name — all three are `Unknown`.
    Dispatch,
    /// **Declaration only** (ADR-0049 A16): the declaration whose *return envelope*
    /// binds the runtime one. PHP enforces return covariance at class-declaration
    /// time, so an abstract declaration's envelope is a sound upper bound under
    /// every implementation, and so is a parent's under a trait-imported override.
    /// A method a trait gives the class answers its own declaration (ADR-0105 C2);
    /// where the composition declines, the walk goes on to the parent as before (A18).
    Declaration,
}

/// Walk `start_fqn`'s project inheritance chain for a concrete `method`.
pub(crate) fn resolve_in_chain<'a>(cx: &Cx<'a>, start_fqn: &str, method: &str) -> Resolution<'a> {
    resolve_in_chain_mode(cx, start_fqn, method, ChainMode::Dispatch)
}

/// [`resolve_in_chain`] under an explicit [`ChainMode`] — the walk both resolvers
/// share, differing only in the two refusals ADR-0049 A18 re-examined.
pub(crate) fn resolve_in_chain_mode<'a>(
    cx: &Cx<'a>,
    start_fqn: &str,
    method: &str,
    mode: ChainMode,
) -> Resolution<'a> {
    let mut cur = start_fqn.to_owned();
    let mut seen: HashSet<String> = HashSet::new();
    loop {
        if !seen.insert(cur.to_ascii_lowercase()) {
            return Resolution::Unknown;
        }
        let Some((cfile, cd)) = cx.find_class(&cur) else {
            return Resolution::Unknown; // chain leaves the project
        };
        // What the class holds, its own methods before its traits' (ADR-0105 C1, C2).
        // A composition that declines refuses `Dispatch`; under `Declaration` (A18)
        // the walk goes on to the parent, whose envelope bounds a trait-imported
        // override by return covariance, so a name the class or a parent declares
        // still answers.
        match cx.held_method(cfile, cd, method) {
            Err(_) if mode == ChainMode::Dispatch => return Resolution::Unknown,
            Err(_) | Ok(None) => {}
            Ok(Some(m)) => {
                // `Dispatch` descends into the body that runs. A trait method's body
                // is walked once with its receiver open, never per importer (v1),
                // and an abstract declaration has no body.
                return if mode == ChainMode::Dispatch && (m.decl.is_abstract || m.imported()) {
                    Resolution::Unknown
                } else {
                    Resolution::Found(ResolvedMethod {
                        method: m.decl,
                        declaring_class: m.owner,
                        class_file: m.file,
                        holder: (cfile, cd),
                    })
                };
            }
        }
        match &cd.parent {
            None => return Resolution::NotFoundChainComplete,
            Some(pref) => cur = cx.units[cfile].tree.resolve_class_fqn(pref),
        }
    }
}

/// A resolved call target.
pub(crate) struct CallTarget<'a> {
    pub(crate) method: &'a MethodDecl,
    pub(crate) declaring_class: &'a ClassDecl,
    pub(crate) class_file: usize,
    pub(crate) this_exact: Option<String>,
    /// The class-level generic carries the **receiver object** holds (ADR-0032's
    /// 2026-08-15 amendment, issue #362) — what a `@return template-type<T, …>` on
    /// the target reads `T` out of.
    ///
    /// Filled by the exact `Receiver::Var` arm, which is the one arm with a heap
    /// object in hand at resolution; for a `Receiver::New`, **after** resolution, by
    /// the caller that mints it (issue #386); and by the **non-exact**
    /// `Receiver::Var` arm with that object's *declared* carries only (issue #388),
    /// a `@param Helper<Model> $h` saying as much about a descendant of `Helper` as
    /// about a `Helper`. **Empty everywhere else**, and each emptiness is a stated
    /// §3 contribution rather than an omission: a `$this` receiver saw no
    /// constructor and its enclosing docblock states no parameterization of the
    /// instance, and a static call has no receiver.
    ///
    /// The `new` arm used to be empty for a **value-IR** reason, measured in issue
    /// #374: [`Receiver::New`] carried the class reference and nothing else, so the
    /// constructor's arguments — which [`Cx::infer_generic_carry`] needs, and which
    /// the same expression in *argument* position kept as
    /// `ArgValue::New(class, args, named)` — were gone before any of this ran. They
    /// travel with the receiver now, so [`receiver_new_object`] can mint the object
    /// and fill this from its carries.
    ///
    /// [`receiver_new_object`]: crate::method_call::receiver_new_object
    pub(crate) receiver_carries: Vec<GenericCarry>,
    /// The caller variable naming the receiver **object** whose copy seeds the
    /// callee's `$this` (ADR-0086 §3, the receiver leg): the receiver is the zeroth
    /// argument, and this is how [`descend`] finds it in the caller's store.
    ///
    /// Filled by the exact `Receiver::Var` arm and by nothing else, this being the
    /// one receiver whose object is a **caller variable's** — which is all this
    /// field names. A `Receiver::New`'s object exists too, but it is minted by the
    /// caller ([`receiver_new_object`]) and handed to the descent as
    /// [`ThisSeed::ReceiverNew`], no variable being involved. Each remaining
    /// receiver seeds nothing and keeps its `$this` from [`seed_this_object`]:
    ///
    /// * `Receiver::This` — a `$this`-origin receiver is pre-escaped by
    ///   construction (ADR-0036), so [`copy_for_descent`] would drop its
    ///   non-readonly props anyway; seeding nothing is the same entry state, minus
    ///   a copy.
    /// * a **non-exact** `Receiver::Var` (a laundered `$this` alias, `clone $this`,
    ///   a declared parameter's seed) — it resolves through `resolve_guarded`, which
    ///   proves no receiver identity at all, so there is no object the callee is
    ///   entitled to (audit G1). Its *declared* carries still travel, above: they
    ///   are a fact about the class, not about the instance.
    /// * `Receiver::New` and `Callee::Construct` — no heap object exists yet at the
    ///   point the target resolves (the value-IR limit measured in issue #374).
    /// * a static call — no receiver.
    ///
    /// [`descend`]: crate::descent::descend
    /// [`receiver_new_object`]: crate::method_call::receiver_new_object
    /// [`ThisSeed::ReceiverNew`]: crate::descent::ThisSeed::ReceiverNew
    /// [`seed_this_object`]: crate::heap::seed_this_object
    /// [`copy_for_descent`]: crate::heap::copy_for_descent
    pub(crate) receiver_var: Option<String>,
    /// `true` exactly when [`resolve_declaration_target`] answered this target and the
    /// dispatch resolver did not — the declaration-only path of ADR-0049 A16.
    ///
    /// Read by one consumer, [`enforced_top`](Self::enforced_top): A16 states that an
    /// unrepresentable hint (`: array` among them) leaves the declaration path saying
    /// nothing, and issue #603 keeps that gate shut while opening the proven-target one.
    pub(crate) declaration_only: bool,
}

impl CallTarget<'_> {
    /// The enforced top the target's return hint declares (issue #603), withheld on the
    /// declaration-only path so ADR-0049 A16's silence survives unchanged.
    pub(crate) fn enforced_top(&self) -> Option<steins_syntax::EnforcedTop> {
        if self.declaration_only { None } else { self.method.ret_top }
    }
}

/// Resolve a method/static/constructor `receiver` to a project target.
pub(crate) fn resolve_call_target<'a>(
    cx: &Cx<'a>,
    receiver: &Callee,
    store: &Store,
    this_exact: Option<&str>,
    enclosing_class: Option<&str>,
    poisoned: bool,
) -> Option<CallTarget<'a>> {
    match receiver {
        Callee::Construct { class } => {
            let fqn = cx.class_fqn(class);
            let exact = Some(fqn.clone());
            resolve_exact(cx, &fqn, "__construct", CallForm::Construct, enclosing_class, exact)
        }
        Callee::Method { receiver: Receiver::New { class, .. }, method, .. } => {
            let fqn = cx.class_fqn(class);
            resolve_exact(cx, &fqn, method, CallForm::Instance, enclosing_class, Some(fqn.clone()))
        }
        Callee::Method { receiver: Receiver::Var(v), method, .. } => {
            if poisoned {
                return None;
            }
            let obj = store.obj_of(v)?;
            let class = obj.class.clone();
            if obj.class_exact {
                // An allocation-proven receiver (`$x = new Foo(); $x->m()`) dispatches
                // exactly — the precise dispatch. It is also the one arm holding a
                // heap object, so it is the one arm that can hand the target the
                // receiver's generic carries (issue #362). Read here, before the
                // statement's own escape/sweep pass runs: a receiver call sweeps the
                // value carries it is about to read, and the read must see the state
                // the call was made against.
                let carries = obj.targs.clone();
                let mut target = resolve_exact(
                    cx, &class, method, CallForm::Instance, enclosing_class, Some(class.clone()),
                )?;
                target.receiver_carries = carries;
                // And the object itself, for the descent's `$this` seed (ADR-0086
                // §3): the receiver is the zeroth argument, so the same exactness
                // that made the dispatch precise makes the copy admissible.
                target.receiver_var = Some(v.clone());
                Some(target)
            } else {
                // A lower-bound receiver — a laundered `$this` alias (`$u = $this`),
                // `clone $this`, or a declared parameter's seed (issue #388) — is NOT
                // exact (audit G1): fall back to the same final/private override guard
                // `Receiver::This` uses, so an overridable method on it never resolves
                // to the enclosing declaration.
                let mut target =
                    resolve_guarded(cx, &class, method, CallForm::Instance, enclosing_class)?;
                // Its **declared** carries still read (issue #388). A carry names the
                // class that declares the templates, not the runtime class, so a
                // `@param Helper<Model> $h` says exactly as much about a descendant of
                // `Helper` as about a `Helper` — which is why the exactness this arm
                // lacks is not the exactness the read needs. Only declared carries can
                // be here at all: a value carry is minted where an allocation proved
                // one, and an allocation is exact.
                target.receiver_carries = obj.declared_targs();
                // `receiver_var` stays `None`: this arm proves no receiver identity,
                // so the callee is entitled to no `$this` copy (ADR-0086 §3).
                Some(target)
            }
        }
        Callee::Method { receiver: Receiver::This, method, .. } => {
            let enclosing = enclosing_class?;
            match this_exact {
                Some(exact) => resolve_exact(
                    cx, exact, method, CallForm::Instance, enclosing_class, Some(exact.to_owned()),
                ),
                None => resolve_guarded(cx, enclosing, method, CallForm::Instance, enclosing_class),
            }
        }
        Callee::Static { class: StaticClass::SelfKw, method } => {
            let enclosing = enclosing_class?;
            resolve_guarded(cx, enclosing, method, CallForm::Static, enclosing_class)
        }
        Callee::Static { class: StaticClass::Parent, method } => {
            let parent = cx.parent_fqn(enclosing_class?)?;
            resolve_static_named(cx, &parent, method, enclosing_class)
        }
        Callee::Static { class: StaticClass::Named(name), method } => {
            let fqn = cx.class_fqn(name);
            resolve_static_named(cx, &fqn, method, enclosing_class)
        }
        Callee::Static { class: StaticClass::Static, .. } => None,
        // A depth-1 property-fetch receiver is never a dispatch target (ADR-0052 §7):
        // the method is not resolved from the heap object — silent, like `Dynamic`.
        Callee::Method { receiver: Receiver::Prop { .. }, .. } => None,
        Callee::Function(_) | Callee::DynamicVar(_) | Callee::Dynamic | Callee::InPlace(_) => None,
    }
}

/// Resolve an exact-receiver instance/constructor call (no override guard).
pub(crate) fn resolve_exact<'a>(
    cx: &Cx<'a>,
    class: &str,
    method: &str,
    form: CallForm,
    enclosing_class: Option<&str>,
    this_exact: Option<String>,
) -> Option<CallTarget<'a>> {
    let r = method_php_runs(cx, class, method, form, enclosing_class, ChainMode::Dispatch)?;
    Some(CallTarget {
        method: r.method,
        declaring_class: r.declaring_class,
        class_file: r.class_file,
        this_exact,
        receiver_carries: Vec::new(),
        receiver_var: None,
        declaration_only: false,
    })
}

// ---------------------------------------------------------------------------
// Which method the runtime runs.
// ---------------------------------------------------------------------------

/// How a call is written, as far as PHP's method lookup asks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallForm {
    /// `$o->m()`.
    Instance,
    /// `C::m()`, `self::m()`, `parent::m()`.
    Static,
    /// `new C()`.
    Construct,
}

/// The method PHP runs for a call of `method` on `class` written in the class scope
/// `scope`, or `None` where it runs another or raises an `Error`.
/// Every resolver below answers through this, so a body it does not name is never walked
/// and a return type it does not name is never read.
///
/// ```text
/// the declaration found      $o->m()                        C::m()
/// -------------------------- ------------------------------ ---------------------------
/// public                     runs                           runs
/// protected, scope related   runs                           runs
///   to its root class
/// protected, otherwise       __call, else Error             __callStatic (__call where
///                                                           $this is a C), else Error
/// private, scope holds it    runs                           runs
/// private, otherwise         __call, else Error             as protected, otherwise
/// any, and scope declares    the scope's private one runs   no such rule
///   a private m that $o is-a
/// not static                 runs                           runs from an instance method of
///                                                           a class that is-a C, else Error
/// ```
///
/// `new C()` follows the first column without its magic and without the private rule. The
/// rows are run on PHP by `tests/it/method_php_runs.rs`.
///
/// A scope of `None` is what the caller has in hand, and the frame being walked says which
/// of three it is. A **named** class's is read from the frame and hides what the table
/// hides. The **global** one (the script, a function) sees no method that is not public. An
/// **unknown** one is a closure's or a trait method's, whose class the walk cannot name.
/// There the answer for a protected method depends on who asks (a private one is not
/// resolved, and a public one is as ever):
///
/// | Who asks | A protected method in an unknown scope |
/// | --- | --- |
/// | a check or a descent the walk made before issue #1174 | is resolved, magic method or not |
/// | the walk of a call that hands its callee nothing, and all inside it | is not |
/// | an object a call returned, judged at a parameter | is not, nor is one read after it ([`crate::walk::read_unproven`]) |
///
/// The split is there only because the scope is unknown. The first row is wrong both ways: a
/// closure in another class has `__call` answer where the walk reads the method, and one in
/// the class itself is read right. Reading the body in the class it is written in, a
/// rebound closure told apart, would replace all three rows.
fn method_php_runs<'a>(
    cx: &Cx<'a>,
    class: &str,
    method: &str,
    form: CallForm,
    scope: Option<&str>,
    mode: ChainMode,
) -> Option<ResolvedMethod<'a>> {
    // The rule is about another class than the scope's own, whose line below answers with
    // that same private method.
    let own_line = scope.is_some_and(|s| s.eq_ignore_ascii_case(class));
    if form == CallForm::Instance
        && !(own_line && mode == ChainMode::Dispatch)
        && let Some(shadow) = scope.and_then(|scope| scope_private(cx, class, method, scope))
    {
        return shadow.filter(|r| mode == ChainMode::Declaration || !r.method.is_abstract);
    }
    let Resolution::Found(r) = resolve_in_chain_mode(cx, class, method, mode) else { return None };
    let hidden = match r.method.visibility {
        Visibility::Public => false,
        Visibility::Private => private_blocked(&r, scope),
        // Its declaration is in the line of the class it was found from.
        Visibility::Protected if own_line => false,
        Visibility::Protected => match scope {
            Some(scope) => !protected_visible(cx, &r, scope),
            None => match frame_class() {
                FrameClass::Named { class, .. } => !protected_visible(cx, &r, &class),
                FrameClass::Global => true,
                FrameClass::Unknown if summary_only() => true,
                FrameClass::Unknown => {
                    note_unproven();
                    false
                }
            },
        },
    };
    if hidden {
        return None;
    }
    // PHP forwards the caller's `$this` to `C::m()` only where it is a `C`.
    let no_this = form == CallForm::Static
        && !r.method.is_static
        && (frame_is_static(cx) || !scope.is_some_and(|s| cx.is_a(s, class) == IsA::Yes));
    (!no_this).then_some(r)
}

/// Whether the frame being walked is a static method's, which has no `$this` for a `C::m()`
/// it writes to carry on.
fn frame_is_static(cx: &Cx) -> bool {
    let FrameClass::Named { class, method: Some(method) } = frame_class() else { return false };
    cx.own_method(&class, &method).is_some_and(|m| m.is_static)
}

/// Whether `receiver` is `C::m()` on a public instance method from a class that is proven no
/// `C`: PHP has no `$this` to run it with and raises an `Error`, so the call resolves to
/// nothing and yet runs no code that could write what the caller holds.
pub(crate) fn runs_nothing(cx: &Cx, receiver: &Callee, scope: Option<&str>) -> bool {
    let Callee::Static { class: StaticClass::Named(name), method } = receiver else { return false };
    let class = cx.class_fqn(name);
    matches!(resolve_in_chain(cx, &class, method), Resolution::Found(r)
        if !r.method.is_static && r.method.visibility == Visibility::Public)
        && scope.is_some_and(|s| cx.is_a(s, &class) == IsA::No)
}

/// The private-shadow rule (`ZEND_ACC_CHANGED`): from inside a class that declares a
/// PRIVATE `m`, `$c->m()` on any `$c` that is-a that class calls the private one, whatever
/// a subclass declares under the same name — a private method is not virtual, so the
/// declared chain's answer would be the wrong declaration. `None` where the rule does not
/// apply; `Some(None)` where it is undecided, since the is-a question must be proven and an
/// undecided hierarchy answers nothing rather than either declaration.
///
/// A private method the enclosing class imports from a trait is its own private method
/// (ADR-0105), and a composition that declines leaves the rule undecided.
pub(crate) fn scope_private<'a>(
    cx: &Cx<'a>,
    class: &str,
    method: &str,
    scope: &str,
) -> Option<Option<ResolvedMethod<'a>>> {
    let (file, cd) = cx.find_class(scope)?;
    let held = match cx.held_method(file, cd, method) {
        Ok(held) => held?,
        Err(_) => return Some(None),
    };
    if held.decl.visibility != Visibility::Private {
        return None;
    }
    match cx.is_a(class, scope) {
        IsA::Yes if !held.imported() => Some(Some(ResolvedMethod {
            method: held.decl,
            declaring_class: cd,
            class_file: file,
            holder: (file, cd),
        })),
        IsA::No => None,
        _ => Some(None),
    }
}

/// Whether `scope`, called from the frame being walked, is a method the frame may not see:
/// it is not public, and the frame's class is unknown. A walk that is only for the summary
/// does not enter one ([`method_php_runs`]).
pub(crate) fn runs_unproven(cx: &Cx, scope: &Scope) -> bool {
    let ScopeOwner::Method { class, method } = &scope.owner else { return false };
    frame_is_unknown()
        && cx.own_method(class, method).is_none_or(|m| m.visibility != Visibility::Public)
}

/// Whether PHP lets `scope` call the protected method `r`: `scope` is in the line of the
/// class that first declared it, above or below. An override is judged against the class
/// it overrides, so a sibling that shares that ancestor sees it; a constructor is, only
/// where the ancestor's is abstract (`crate::inaccessible::member_root` has the witnesses).
/// A relation that is not proven is not one.
fn protected_visible(cx: &Cx, r: &ResolvedMethod, scope: &str) -> bool {
    let related = |fqn: &str| {
        scope.eq_ignore_ascii_case(fqn)
            || cx.is_a(scope, fqn) == IsA::Yes
            || cx.is_a(fqn, scope) == IsA::Yes
    };
    let (mut file, mut cd) = r.holder;
    if related(&cd.fqn) {
        return true;
    }
    let mut seen: HashSet<String> = HashSet::from([cd.fqn.to_ascii_lowercase()]);
    while let Some(parent) = &cd.parent {
        let Some(next) = cx.find_class(&cx.units[file].tree.resolve_class_fqn(parent)) else {
            return false;
        };
        (file, cd) = next;
        if !seen.insert(cd.fqn.to_ascii_lowercase()) {
            return false;
        }
        match cx.held_method(file, cd, &r.method.name) {
            Err(_) => return false,
            Ok(Some(m)) if m.decl.visibility == Visibility::Private => return false,
            Ok(Some(m)) if (!r.method.is_constructor || m.decl.is_abstract) && related(&cd.fqn) => {
                return true;
            }
            Ok(_) => {}
        }
    }
    false
}

// ---------------------------------------------------------------------------
// The resolve-for-declaration path (ADR-0049 A16-A18, issue #619).
// ---------------------------------------------------------------------------

/// Resolve a call to the **declaration** its receiver's declared chain names, for
/// the return-envelope readers and nothing else (ADR-0049 A16).
///
/// [`resolve_call_target`] answers `None` for every receiver whose runtime class is
/// not proven — a non-`final` class, an overridable method, `$this` in an open
/// class — and that refusal is right for every consumer that *acts on* the resolved
/// method: [`descend`] walks its body, [`promote`] rewrites its call site,
/// [`apply_call_asserts`] applies its `@phpstan-assert` tags, and an override may
/// run instead of any of them. It is wrong for the one consumer that only asks
/// *what the call returns*: PHP enforces return covariance at class-declaration
/// time — a child cannot widen the parent's promise, and [`override_return_widens`]
/// already convicts the attempt — so the declaring method's return envelope is a
/// sound upper bound under every descendant. That is a membership-direction claim
/// about the result, which ADR-0049 A1 point 8 permits without the exactness bit.
///
/// So the two questions get two resolvers, and this is the second one. It is
/// reached only from [`method_return_arms_by_callee`], only after
/// [`resolve_call_target`] has declined, and what it yields is deliberately
/// impoverished: no exactness claim, no `this_exact`, no `receiver_var`, and no
/// carries beyond the ones the receiver's *declaration* states. Nothing here can
/// widen what a body-walking consumer sees, because no body-walking consumer calls
/// it.
///
/// The second return is the **receiver lane's minimum stratum** (A17/A13): a native
/// `C $o` is runtime-enforced and stays `Verified`, a docblock or `instanceof`-fact
/// carrier is `Asserted` and demotes the whole answer with it.
///
/// Two refusals are kept, both stated rather than incidental:
///
/// * **`@return static` / late static binding is deferred** (A19). Binding `static`
///   to the declared class is sound as an upper bound but spells the same as
///   `self`, losing the *calling* receiver's identity that `@return static` exists
///   to carry; the right mechanism is template binding over the receiver's arms,
///   which is not a dispatch question. [`override_return_widens`] already goes
///   silent on [`MethodDecl::ret_bound_keyword`] and this does the same.
/// * **A poisoned scope** answers nothing, exactly as the dispatch resolver does.
///
/// [`descend`]: crate::descent::descend
/// [`promote`]: crate::promote
/// [`apply_call_asserts`]: crate::asserts
/// [`override_return_widens`]: crate::overrides
/// [`method_return_arms_by_callee`]: crate::return_arms::method_return_arms_by_callee
pub(crate) fn resolve_declaration_target<'a>(
    cx: &Cx<'a>,
    receiver: &Callee,
    store: &Store,
    this_exact: Option<&str>,
    enclosing_class: Option<&str>,
    poisoned: bool,
) -> Option<(CallTarget<'a>, Stratum)> {
    if poisoned {
        return None;
    }
    let (class, method, stratum, carries) = match receiver {
        Callee::Construct { class } => {
            (cx.class_fqn(class), "__construct".to_owned(), Stratum::Verified, Vec::new())
        }
        Callee::Method { receiver: Receiver::New { class, .. }, method, .. } => {
            (cx.class_fqn(class), method.clone(), Stratum::Verified, Vec::new())
        }
        Callee::Method { receiver: Receiver::Var(v), method, .. } => {
            let (class, stratum) = declared_receiver_class(cx, store, v)?;
            // Only the receiver's **declared** carries travel, as in the dispatch
            // resolver's non-exact arm (issue #388): a carry names the class that
            // declares the templates, not the runtime class.
            let carries = store.obj_of(v).map(|o| o.declared_targs()).unwrap_or_default();
            (class, method.clone(), stratum, carries)
        }
        // A `$this` whose exactness is unproven still names its enclosing class as a
        // declared lower bound — the same fact `resolve_guarded` reads, minus the
        // finality guard. An exact `$this` never reaches here: `resolve_call_target`
        // answered it, or its chain walk refused for a reason the mode lift below
        // re-examines.
        Callee::Method { receiver: Receiver::This, method, .. } => {
            let class = this_exact.unwrap_or(enclosing_class?).to_owned();
            (class, method.clone(), Stratum::Verified, Vec::new())
        }
        Callee::Static { class: StaticClass::SelfKw, method } => {
            (enclosing_class?.to_owned(), method.clone(), Stratum::Verified, Vec::new())
        }
        Callee::Static { class: StaticClass::Parent, method } => {
            (cx.parent_fqn(enclosing_class?)?, method.clone(), Stratum::Verified, Vec::new())
        }
        Callee::Static { class: StaticClass::Named(name), method } => {
            (cx.class_fqn(name), method.clone(), Stratum::Verified, Vec::new())
        }
        // `static::` names no class here either (A19's question, from the receiver
        // side); a depth-1 property fetch is ADR-0052 §7's limit, untouched.
        Callee::Static { class: StaticClass::Static, .. }
        | Callee::Method { receiver: Receiver::Prop { .. }, .. }
        | Callee::Function(_)
        | Callee::DynamicVar(_)
        | Callee::Dynamic
        | Callee::InPlace(_) => return None,
    };
    let form = match receiver {
        Callee::Construct { .. } => CallForm::Construct,
        Callee::Static { .. } => CallForm::Static,
        _ => CallForm::Instance,
    };
    let r = method_php_runs(cx, &class, &method, form, enclosing_class, ChainMode::Declaration)?;
    // A19: `static`/`self`/`parent` return bounds are deferred with the reason.
    if r.method.ret_bound_keyword.is_some() {
        return None;
    }
    let target = CallTarget {
        method: r.method,
        declaring_class: r.declaring_class,
        class_file: r.class_file,
        this_exact: None,
        receiver_carries: carries,
        receiver_var: None,
        declaration_only: true,
    };
    Some((target, stratum))
}

// ---------------------------------------------------------------------------
// The builtin-receiver path (issue #673): where the project chain runs out.
// ---------------------------------------------------------------------------

/// What the builtin class-method return table is to be asked about at a call
/// site: the builtin class the receiver's declared chain ends at, the method
/// name, whether the call was written in static form, and the stratum the
/// receiver's own declaration rides at.
pub(crate) struct BuiltinCallee {
    pub(crate) class: String,
    pub(crate) method: String,
    /// `Foo::m()` / `self::m()` / `parent::m()`, as opposed to `$o->m()`. PHP
    /// lets an instance receiver call a static method, so only this direction
    /// constrains: a `::` call on a row the engine does not declare `static` is
    /// an `Error` unless it is forwarding `$this` from inside the class.
    pub(crate) static_call: bool,
    pub(crate) stratum: Stratum,
    /// Whether the call site sits inside a class at all — the one thing a
    /// static-form call needs beyond the row itself (see [`static_call`]).
    ///
    /// [`static_call`]: Self::static_call
    pub(crate) inside_class: bool,
}

/// Read a call's receiver for the **builtin** class-method return table
/// (issue #673) — the third resolver, reached only after both
/// [`resolve_call_target`] and [`resolve_declaration_target`] have declined.
///
/// The receiver is read exactly as [`resolve_declaration_target`] reads it
/// (ADR-0049 A17's declared-receiver lane: an allocation, an `instanceof` fact, a
/// narrowed one-class contract lane, a declared heap object), so a `SplFileObject $f`
/// parameter, a `new DOMDocument()` and a `?PDO` past its null guard all arrive here
/// the same way. What differs is where the name is then looked up.
///
/// **A builtin class never reaches [`resolve_in_chain`] as a project class.** It
/// has no `ClassDecl`, so `cx.find_class` misses and the chain walk answers
/// `Unknown` at its first step — which is why the two resolvers above declined and
/// why this one exists. [`builtin_root`] resumes that walk at exactly the point it
/// stopped: it follows the project `extends` chain and returns the first name the
/// project does not declare, refusing outright if any project class on the way
/// **declares the method itself**. That refusal is what keeps the two answers from
/// disagreeing for a project class extending a builtin — a child's own declaration
/// is the sharper and the correct answer, and it was already given by
/// `resolve_declaration_target`; this table answers the inherited names alone.
pub(crate) fn resolve_builtin_callee(
    cx: &Cx,
    receiver: &Callee,
    store: &Store,
    this_exact: Option<&str>,
    enclosing_class: Option<&str>,
    poisoned: bool,
) -> Option<BuiltinCallee> {
    if poisoned {
        return None;
    }
    let (class, method, static_call, stratum) = match receiver {
        Callee::Method { receiver: Receiver::New { class, .. }, method, .. } => {
            (cx.class_fqn(class), method.clone(), false, Stratum::Verified)
        }
        Callee::Method { receiver: Receiver::Var(v), method, .. } => {
            let (class, stratum) = declared_receiver_class(cx, store, v)?;
            (class, method.clone(), false, stratum)
        }
        Callee::Method { receiver: Receiver::This, method, .. } => {
            let class = this_exact.unwrap_or(enclosing_class?).to_owned();
            (class, method.clone(), false, Stratum::Verified)
        }
        Callee::Static { class: StaticClass::SelfKw, method } => {
            (enclosing_class?.to_owned(), method.clone(), true, Stratum::Verified)
        }
        Callee::Static { class: StaticClass::Parent, method } => {
            (cx.parent_fqn(enclosing_class?)?, method.clone(), true, Stratum::Verified)
        }
        Callee::Static { class: StaticClass::Named(name), method } => {
            (cx.class_fqn(name), method.clone(), true, Stratum::Verified)
        }
        // The same four silences the declaration path keeps: `static::` names no
        // class (A19 from the receiver side), a depth-1 property fetch is
        // ADR-0052 §7's limit, a constructor is the ADR-0036 exactness lane and
        // has no return envelope, and a function/dynamic callee has no receiver.
        Callee::Construct { .. }
        | Callee::Static { class: StaticClass::Static, .. }
        | Callee::Method { receiver: Receiver::Prop { .. }, .. }
        | Callee::Function(_)
        | Callee::DynamicVar(_)
        | Callee::Dynamic
        | Callee::InPlace(_) => return None,
    };
    Some(BuiltinCallee {
        class: builtin_root(cx, &class, &method)?,
        method,
        static_call,
        stratum,
        inside_class: enclosing_class.is_some(),
    })
}

/// The **builtin** class a project `extends` chain ends at, when the chain
/// declares `method` nowhere along the way.
///
/// Three outcomes, and the two refusals are the load-bearing half:
///
/// * a project class on the chain **declares the method** — refuse. The project's
///   own declaration is the answer, `resolve_declaration_target` already gave it,
///   and a table row on the inherited name must never compete with it.
/// * the chain **ends inside the project** (a root class with no `extends`) —
///   refuse. Nothing builtin is involved; the name is simply absent, which is the
///   absence family's question and not this table's.
/// * the chain **leaves the project** — that name is the answer, whether it is the
///   receiver's own class (`SplFileObject $f`, never declared here) or a builtin
///   ancestor of one that is (`class Reader extends SplFileObject`).
///
/// Only `extends` is followed, as [`resolve_in_chain_mode`] follows only `extends`:
/// a method reached through a builtin *interface* the project class implements is
/// not on this walk. A class that holds the name, its own or through a trait
/// (ADR-0105), refuses, and so does one whose trait composition declines: "not held
/// by the class" can be read as "inherited from the parent" only where the
/// composition answers.
fn builtin_root(cx: &Cx, class: &str, method: &str) -> Option<String> {
    let mut cur = class.to_owned();
    let mut seen: HashSet<String> = HashSet::new();
    loop {
        if !seen.insert(cur.to_ascii_lowercase()) {
            return None; // a cycle in the declared chain
        }
        let Some((cfile, cd)) = cx.find_class(&cur) else {
            return Some(cur); // the chain left the project: a builtin name
        };
        if !matches!(cx.held_method(cfile, cd, method), Ok(None)) {
            return None;
        }
        cur = cx.units[cfile].tree.resolve_class_fqn(cd.parent.as_ref()?);
    }
}

/// The class a `$var` receiver is **declared** to be, and the stratum that
/// declaration rides at (ADR-0049 A17): the declared-receiver lane's carrier, not a
/// heap object.
///
/// The heap object is the first refusal of the three #619 measured — the dispatch
/// resolver's non-exact arm opens `store.obj_of(v)?`, and
/// [`seed_declared_param_object`] declines a `?C` hint, a union, an `@param object`,
/// and every `@param` spelling other than a plain class. A17 lifts it by reading the
/// receiver the way S6 does, in the order that prefers the narrowest fact:
///
/// 1. an **allocation-proven** class (`class_exact`) — `Verified`, and the only
///    reason it reaches this function at all is a chain walk A18 re-examines;
/// 2. the **`instanceof` fact** bound by branch analysis when it names exactly one
///    class — the `@param object $foo` witness. Read at `Asserted`: [`Member`]
///    carries no stratum of its own, so the whole carrier takes the weaker grade
///    rather than guessing per site. (An `assert($foo instanceof Foo)` narrowing is
///    itself `Verified` by ADR-0052's 2026-07-25 amendment; only the
///    `@phpstan-assert` tag family is `Asserted`.);
/// 3. the **narrowed contract-arm lane**, when what survives is a single class arm
///    — a `?Reservation` parameter past its null guard is exactly this — at the
///    lane's own minimum stratum (A13);
/// 4. a **declared heap object**, which is what the dispatch resolver already had.
///
/// A surviving lane of two or more class arms declines: the answer would be the
/// union of two declarations' return envelopes, and a [`CallTarget`] names one
/// method. That is a floor this slice does not build, not a soundness limit.
///
/// [`seed_declared_param_object`]: crate::heap::seed_declared_param_object
/// [`Member`]: crate::env::Member
pub(crate) fn declared_receiver_class(cx: &Cx, store: &Store, var: &str) -> Option<(String, Stratum)> {
    if let Some(obj) = store.obj_of(var)
        && obj.class_exact
    {
        return Some((obj.class.clone(), Stratum::Verified));
    }
    if let Some(m) = store.members.get(var)
        && let [only] = m.yes.as_slice()
    {
        return Some((only.clone(), Stratum::Asserted));
    }
    if let Some(arms) = store.contract_arms(var) {
        if let Some(lane) = declared_receiver_conjuncts(cx, arms)
            && let [arm] = lane.as_slice()
            && let [only] = arm.conjuncts.as_slice()
        {
            return Some((only.clone(), arms_stratum(arms)));
        }
        return None;
    }
    store.obj_of(var).map(|o| (o.class.clone(), Stratum::Verified))
}

/// Resolve a `$this->`/`self::` call under the override guard.
fn resolve_guarded<'a>(
    cx: &Cx<'a>,
    class: &str,
    method: &str,
    form: CallForm,
    enclosing_class: Option<&str>,
) -> Option<CallTarget<'a>> {
    let r = method_php_runs(cx, class, method, form, enclosing_class, ChainMode::Dispatch)?;
    let declaring_final = r.declaring_class.is_final;
    let final_or_private =
        r.method.is_final || r.method.visibility == Visibility::Private || declaring_final;
    if !final_or_private {
        return None;
    }
    Some(CallTarget {
        method: r.method,
        declaring_class: r.declaring_class,
        class_file: r.class_file,
        this_exact: None,
        receiver_carries: Vec::new(),
        receiver_var: None,
        declaration_only: false,
    })
}

/// Resolve an explicit `Foo::m()` / `parent::m()` static call (exact).
fn resolve_static_named<'a>(
    cx: &Cx<'a>,
    class: &str,
    method: &str,
    enclosing_class: Option<&str>,
) -> Option<CallTarget<'a>> {
    let r = method_php_runs(
        cx, class, method, CallForm::Static, enclosing_class, ChainMode::Dispatch,
    )?;
    Some(CallTarget {
        method: r.method,
        declaring_class: r.declaring_class,
        class_file: r.class_file,
        this_exact: None,
        receiver_carries: Vec::new(),
        receiver_var: None,
        declaration_only: false,
    })
}

/// Whether a resolved `private` method is invisible at the call site: [`method_php_runs`]'s
/// private row, and what [`check_inaccessible_method`] reports, so the two never disagree.
///
/// [`check_inaccessible_method`]: crate::inaccessible::check_inaccessible_method
pub(crate) fn private_blocked(r: &ResolvedMethod, enclosing_class: Option<&str>) -> bool {
    r.method.visibility == Visibility::Private
        && private_invisible(&r.declaring_class.fqn, enclosing_class)
}
