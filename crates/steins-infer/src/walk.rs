//! The linear-trace walk: [`analyze_scope`] over one scope with a given initial
//! env, [`WalkCx`], the statement loop [`walk_trace`] and dead-path marking.
//!
//! `walk_trace` runs one fixed phase pipeline per statement. The phases that are
//! not here have a module each: the call phase in `stmt_calls`, the read-position
//! and return-type checks in `stmt_checks`, the structured loops in `loops`; the
//! entry state is `entry_state`'s and the by-value survivors are `by_value`'s.

use std::collections::{HashMap, HashSet};

use steins_domain::{Fact, Key, Val};
use steins_phpdoc::Type as PType;
use steins_syntax::{
    ArgValue, CallExpr, Callee, CondExpr, EnforcedTop, NameRef, NativeType, OperandSpan, RefKind,
    Scope, ScopeOwner, Span, Stmt, StmtKind,
};

use crate::enum_case_guard::forget_asserted_cases;
use crate::fold::Folder;
use crate::annotate::LineFact;
use crate::assert_harness::record_subject_probe;
use crate::asserts::apply_stmt_asserts;
use crate::assign::apply_assign;
use crate::branch::{GuardChainCoverage, guard_chain_subject, walk_if, walk_match};
use crate::builtin_returns::{
    ResourceEffects, apply_resource_effects, escape_mentioned_resources, resource_call_effects,
};
use crate::by_value::by_value_survivors;
use crate::condition_point::{self, SideEntry, inherits_guarded, mark_guarded};
use crate::conjunct_writes::{cond_rebinds, mask_stale_conjuncts};
use crate::const_object::judge_const_write;
use crate::cx::Cx;
use crate::descent::{
    apply_call_escape_and_sweep, checkable_calls, refused_exit, return_heap_object,
    return_value_fact, scope_class,
};
use crate::dispatch::resolve_call_target;
use crate::dump::{adopted_trace_docblock, emit_trace_annotations};
use crate::entry_state::seed_entry_state;
use crate::env::{
    AllocId, Descent, EscapeLogFrame, ExitContribution, GuardSeed, GuardVar, HeapRes, Known, Store,
    Stratum, SummaryCtx,
};
use crate::foreach_check::check_foreach_subject;
use crate::guard_sweep::sweep_guard_regions;
use crate::header_reads::check_header;
use crate::heap::apply_prop_assign;
use crate::heap_alias::{
    apply_hidden_heap_effects, escape_stored_objects, escape_unspelled_reads,
};
use crate::liveness;
use crate::loops::walk_loop;
use crate::operands::check_operand_sites;
use crate::out_params::{
    apply_produced_places, apply_stmt_out_param_seeds, stmt_out_param_seeds, stmt_produced_places,
};
use crate::predicates::apply_type_narrowing;
use crate::project::{Diagnostic, FnResolution};
use crate::rebind;
use crate::remembered::{self, RememberCache};
use crate::refine::{
    apply_class_narrowing, apply_inline_var_casts, apply_refinements, collect_guard_calls_any,
    collect_refine,
};
use crate::return_arms::return_envelope_arms;
use crate::shapes::{apply_offset_append, apply_offset_write, apply_shape_narrowing};
use crate::stmt_calls::{StmtCalls, check_stmt_calls};
use crate::narrow::narrow_paths;
use crate::oneof_guard;
use crate::stmt_checks::{check_read_positions, check_return_value};
use crate::try_catch::walk_try;
use crate::uninitialized::keep_fresh;
use crate::undecided_exit::{Leaves, header_may_leave};
use crate::value_conds::sweep_value_conds;

/// The `assert` statement's vocabularies over one path of its condition (ADR-0052
/// §5, ADR-0106 §2.2): the type predicates, the scalar refinements, the arm and
/// shape lanes and the remembered call results, in `walk_if`'s order. `then` is
/// `true` from the statement and from every path the driver rebuilds.
fn apply_assert_vocabularies(
    w: &WalkCx,
    folder: &mut dyn Folder,
    cond: &CondExpr,
    then: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    apply_type_narrowing(w.cx, cond, then, env, store);
    let mut refs = Vec::new();
    collect_refine(cond, then, &mut refs);
    apply_refinements(&refs, env, store, Stratum::Verified);
    // The declared-arm lane, in the same order `walk_if` applies it
    // (issue #391): `apply_refinements` above reaches the VALUE lane
    // only, and a `T|false` binding has no value-lane carrier at all
    // (`seed_refined_scalar_fact` mints one only for a refinement
    // *within* one base), so without this call `assert($x !== false)`
    // narrowed nothing while its `if` twin narrowed to `string`. The
    // arm lane is a subtraction carrier (ADR-0052 §2 / the 2026-08-01
    // `Value`-subtrahend note): each surviving arm keeps its own
    // stratum, so a `Verified` arm cannot launder and an `Asserted`
    // one cannot be promoted by having been asserted about.
    apply_class_narrowing(w, folder, cond, then, store);
    // The assert lowering models its argument as a `CondExpr`, so both
    // `assert(isset(...))` and the DR2 type-predicate vocabulary
    // (`assert(is_string($x))`) route through the same `if`-guard
    // narrowing with no assert-specific plumbing (ADR-0064 §5).
    apply_shape_narrowing(w.cx, cond, then, env, store, true);
    // A call the assertion narrowed answers the same narrowing at its next
    // identical call (ADR-0102).
    remembered::produce(w, folder, cond, then, env, store);
}

/// Walk one scope's trace with a given initial environment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze_scope(
    cx: &Cx,
    folder: &mut dyn Folder,
    scope: &Scope,
    mut env: HashMap<String, Known>,
    mut store: Store,
    this_exact: Option<String>,
    mut descent: Option<Descent<'_>>,
    mut facts: Option<&mut Vec<LineFact>>,
    dead_out: Option<&mut Vec<Span>>,
    // Spans of default-less `match` statements this walk proved do not cover the
    // subject's Verified domain (ADR-0088 §5, issue #433) — the [`WalkCx::uncovered_matches`]
    // out-channel, same `Some`-only-for-the-plain-walk discipline as `dead_out`.
    uncovered_out: Option<&mut Vec<Span>>,
    ret_exits: Option<&mut Vec<ExitContribution>>,
    // The `$this`-snapshot out-channel (ADR-0057 C2, generalized by the 2026-08-17
    // amendment's D3): `Some` exactly where this walk's `$this` was seeded from a
    // caller object, so every exit records what the walk left it holding. Meaningful
    // only alongside `ret_exits`, which is what turns summary collection on at all.
    this_exits: Option<&mut Vec<ExitContribution>>,
    out: &mut Vec<Diagnostic>,
) {
    #[cfg(test)]
    if descent.is_some() {
        crate::descent::descent_count::note();
    }
    let enclosing_class = scope_class(scope);
    // The class scope this walk's property reads see through (issue #1159): a
    // descent's store arrives with its caller's reader, and reads here are the
    // callee's.
    store.reader = enclosing_class.map(str::to_owned);

    // The owning function/method's native return type, resolved once. Checking runs
    // only in the plain per-scope pass (`descent.is_none()`): a descent rebinds the
    // callee's params, not its return, so re-checking there would only duplicate the
    // per-scope finding.
    let ret_info: Option<(&NativeType, String)> =
        if descent.is_none() { cx.scope_return(scope) } else { None };
    // The enforced top of a bare `: array` / `: object` / `: iterable`, which lowers to
    // no native type and so is never in `ret_info`; the same plain-pass restriction.
    let ret_top: Option<(EnforcedTop, String)> =
        if descent.is_none() { cx.scope_return_top_named(scope) } else { None };
    // Same restriction for the `@return` phpdoc envelope; skipped where the native
    // return check already fired (no double-report).
    let ret_phpdoc: Option<(PType, String)> =
        if descent.is_none() { cx.scope_return_phpdoc(scope) } else { None };

    seed_entry_state(cx, scope, descent.is_none(), this_exact.as_deref(), &mut env, &mut store);
    if descent.is_none() {
        seed_captured_guards(cx, scope, &mut store);
    }

    // The allocation counter starts past any id already in the store (the seeded
    // `$this`), so a fresh `new`/`clone` never collides with it.
    let alloc_start = store.heap.keys().copied().max().map_or(0, |m| m + 1);
    // Return-fact summary collection (ADR-0057 T0): active only when the caller
    // requested exits. Native return arms resolved once, as the A2 drop oracle — the
    // lowered `NativeType` where the hint had one, else the enforced top of a bare
    // `: array`/`: object`/`: iterable` (ADR-0057 note, issue #603), which PHP checks
    // at this very boundary and which therefore drops a non-array exit just as `: int`
    // drops a string one.
    let summary = ret_exits.as_ref().map(|_| SummaryCtx {
        native: return_envelope_arms(
            cx.scope_return(scope).map(|(ty, _)| ty),
            cx.scope_return_top(scope),
        ),
        exits: std::cell::RefCell::new(Vec::new()),
        this_exits: this_exits.as_ref().map(|_| std::cell::RefCell::new(Vec::new())),
    });
    let w = WalkCx {
        cx,
        scope,
        enclosing_class,
        this_exact: this_exact.as_deref(),
        ret_info: &ret_info,
        ret_top: &ret_top,
        ret_phpdoc: &ret_phpdoc,
        dead: std::cell::RefCell::new(Vec::new()),
        uncovered_matches: std::cell::RefCell::new(Vec::new()),
        alloc: std::cell::Cell::new(alloc_start),
        heap_sweeps: std::cell::Cell::new(0),
        path_exits: std::cell::Cell::new(0),
        summary,
        remember: RememberCache::default(),
        labelled: liveness::holds_a_label(scope),
    };
    if descent.is_none() {
        READ_UNPROVEN.set(false);
    }
    let _frame = FrameGuard::enter(scope);
    liveness::enter_scope(&w, &mut store);
    // A nested walk's escapes name its own allocations (issue #1048).
    let _escapes = EscapeLogFrame::enter();
    let flow =
        walk_trace(&w, folder, &scope.stmts, &mut env, &mut store, &mut descent, &mut facts, false, out);
    if let Some(out) = ret_exits
        && let Some(sc) = w.summary
    {
        let mut exits = sc.exits.into_inner();
        let mut this_out = sc.this_exits.map(std::cell::RefCell::into_inner);
        // Untyped fallthrough is PHP's implicit `return null` (ADR-0057 §5). The
        // test is the **raw** written return hint (`ret_hint`), not whether Steins
        // lowers a representable `NativeType`: `void` / `never` / `: object` /
        // `: array` all leave `scope_return` as `None` but must not contribute null.
        // A written non-void hint that falls through is a boundary TypeError —
        // nothing is contributed (same as an A2-dropped exit). Generators refuse
        // summaries entirely (`join_summary`); they also skip fallthrough null.
        if flow == Flow::FellThrough {
            // The fall-through is a constructor's NORMAL exit and an ordinary
            // method's last one (ADR-0057 C2/D3): the `$this` the joined paths
            // reaching here left behind. Where `this` is no longer in the store — a
            // `Barrier` cleared it — the exit contributes the value floor, which per
            // §2.5 ends the component and lands the call on its decline floor.
            if let Some(te) = &mut this_out {
                te.push(this_exit_contribution(&store));
            }
            if scope.ret_hint.is_none() && !scope.is_generator {
                exits.push(ExitContribution::Fact(Fact::Singleton(Val::Null), Stratum::Verified));
            }
        }
        *out = exits;
        if let Some((sink, collected)) = this_exits.zip(this_out) {
            *sink = collected;
        }
    }
    if let Some(sink) = dead_out {
        sink.extend(w.dead.into_inner());
    }
    if let Some(sink) = uncovered_out {
        sink.extend(w.uncovered_matches.into_inner());
    }
}

/// One constructor-walk exit's contribution (ADR-0057 C2): the snapshot of the
/// callee's `$this`, or the value floor where `$this` is no longer in the store —
/// which per §2.5 ends the heap summary and drops the `new` site to the ADR-0086 §4
/// lexical floor. Shared by the `return;` classifier and the fall-through.
fn this_exit_contribution(store: &Store) -> ExitContribution {
    match store.obj_of("this") {
        Some(obj) => ExitContribution::Heap(Box::new(obj.clone())),
        None => ExitContribution::Floor,
    }
}

thread_local! {
    /// Whether the scope being walked is the top-level one — the frame whose
    /// locals are globals, so a builtin that runs userland through a
    /// non-`callable` argument (a generator under `iterator_to_array`, a
    /// `JsonSerializable` under `json_encode`) can rebind them by `global`.
    /// ADR-0070's mined certification is refused there (issue #637's adversarial
    /// review); set for the length of [`analyze_scope`]'s walk and restored
    /// after, so a descent into a callee reads its own frame.
    static FRAME_TOP_LEVEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };

    /// The class scope the walk is in, and its method (`crate::dispatch`). Set and restored
    /// as above.
    static FRAME_CLASS: std::cell::RefCell<FrameClass> =
        const { std::cell::RefCell::new(FrameClass::Unknown) };

    /// Whether this walk, or one it descended to, read a method that is not public from a
    /// class it cannot name (`crate::dispatch`). Cleared where a scope's own walk begins.
    static READ_UNPROVEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The class PHP judges a call's visibility from.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum FrameClass {
    /// None: the script or a function.
    Global,
    /// A method's or a property hook's (whose `method` is `None`).
    Named { class: String, method: Option<String> },
    /// A closure's, an arrow function's, a trait's or an anonymous class's method, whose
    /// class the walk cannot name; and wherever nothing is walked.
    Unknown,
}

impl FrameClass {
    fn of(scope: &Scope) -> Self {
        match &scope.owner {
            ScopeOwner::TopLevel | ScopeOwner::Function { .. } => Self::Global,
            ScopeOwner::Method { class, method } => {
                Self::Named { class: class.clone(), method: Some(method.clone()) }
            }
            ScopeOwner::PropertyHook { class, .. } => {
                Self::Named { class: class.clone(), method: None }
            }
            _ => Self::Unknown,
        }
    }
}

/// RAII for the frame above: the previous one comes back on drop.
struct FrameGuard {
    top_level: bool,
    class: FrameClass,
}

impl FrameGuard {
    fn enter(scope: &Scope) -> Self {
        Self {
            top_level: FRAME_TOP_LEVEL.replace(matches!(scope.owner, ScopeOwner::TopLevel)),
            class: FRAME_CLASS.replace(FrameClass::of(scope)),
        }
    }
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        FRAME_TOP_LEVEL.set(self.top_level);
        FRAME_CLASS.replace(std::mem::replace(&mut self.class, FrameClass::Unknown));
    }
}

/// The class scope the walk is in.
pub(crate) fn frame_class() -> FrameClass {
    FRAME_CLASS.with_borrow(FrameClass::clone)
}

/// Whether the walk is in a class it cannot name.
pub(crate) fn frame_is_unknown() -> bool {
    FRAME_CLASS.with_borrow(|frame| *frame == FrameClass::Unknown)
}

/// Whether this walk read a method that PHP may not run. See [`READ_UNPROVEN`].
pub(crate) fn read_unproven() -> bool {
    READ_UNPROVEN.get()
}

/// Record that it did.
pub(crate) fn note_unproven() {
    READ_UNPROVEN.set(true);
}

/// Whether the frame being walked is the top-level one, whose locals ARE the
/// globals — so a name in it can be rebound by any code that runs, through
/// `global $x` or `$GLOBALS['x']`, without the caller's source mentioning it.
/// See [`FRAME_TOP_LEVEL`].
pub(crate) fn frame_is_top_level() -> bool {
    FRAME_TOP_LEVEL.get()
}

/// Whether the mined by-value arm may certify in the frame being walked — every
/// frame but the top-level one. See [`FRAME_TOP_LEVEL`] and
/// [`steins_catalog::by_value_arg_frame`].
pub(crate) fn mined_arm_admitted() -> bool {
    !frame_is_top_level()
}

/// Whether a walked (sub-)trace runs off its end (its successor is reachable) or
/// terminates (`return`/`throw`/`exit`, a statement-position call to a `: never`
/// callee, or an `if` where no branch falls through).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    FellThrough,
    Terminated,
}

/// Whether a statement-position call **provably** never returns, so the trace stops
/// at it exactly as a `throw` does (issue #599, ADR-0081 §9's leg 1).
///
/// The claim is the callee's own **native** `: never`, and nothing else. PHP fatals
/// if a `never` function returns, so the declaration is a runtime-enforced contract
/// — the `Verified` stratum ADR-0037 reserves for what the engine itself holds to,
/// which is what entitles this to *silence* the code after the call (ADR-0046: this
/// prunes findings, so the premise has to be the strong one).
///
/// Four declines, each a way the written name can mean something else at runtime:
///
/// * **A docblock's `@return never` is not read here.** It is `Asserted` (ADR-0069),
///   a comment's claim, and pruning on it would let a lying comment delete real code
///   from the analysis. `FunctionDecl::ret`/`MethodDecl::ret` cannot answer the
///   question either — `never`, `void`, `array` and an absent hint all lower to
///   `None` — so the hint is read back as WRITTEN off ADR-0078's `ret_span`, the
///   same way `purity::returns_void` reads the one signature fact it needs.
/// * **A conditional declaration declines** (ADR-0049 A2i, the
///   `function_exists`-guarded polyfill shape): which body binds is a load-order
///   fact, so the `never` on the one this index happens to hold proves nothing.
///   Ungated by the dam on purpose — the arity check re-dams because it is deciding
///   whether to *fire*, and this decides whether to go *quiet*.
/// * **A namespaced unqualified name that resolved through PHP's GLOBAL fallback
///   declines.** `namespace A; foo();` binds `A\foo` if anything defines it before
///   the call and `\foo` otherwise, so a global match is the answer only until it
///   is not. A `use function` import is compile-time and wins outright, so it is
///   not this shape and is kept.
/// * **Dispatch is the walk's existing machinery** ([`resolve_call_target`]): an
///   unresolved receiver, a `static::` late bound target, a property-fetch
///   receiver, a trait-using or off-project chain, an abstract declaration and a
///   privately-invisible method all answer `None` there and therefore fall through
///   here, exactly as they do today.
///
/// An **overridable** method's `never` is nevertheless trustworthy once resolved,
/// and that is a property of the bottom type rather than of the resolution: PHP's
/// return-type covariance admits only narrowing, and nothing is narrower than
/// `never`, so every override of a `: never` method must itself declare `never`.
/// The `final_or_private` guard [`resolve_call_target`] applies to `$this->`/`self::`
/// is therefore stricter than this claim needs — kept anyway, because it is the
/// dispatch rule the rest of the walk is calibrated on and loosening it here would
/// be a second, unmeasured change.
///
/// Two catalog gates deliberately do **not** apply, both because no catalog is read:
/// ADR-0052 A11's version-skew demotion ([`Cx::a11_demote_catalog`]) guards
/// catalog-backed is-a edges, and the mined [`steins_catalog::declared_return`] table
/// is `Asserted` by construction and could not premise a prune even if it carried a
/// row. It carries none: reflected against PHP 8.5.9, `exit` and `die` are the only
/// internal functions declaring `never`, and both lower to [`StmtKind::Exit`], a
/// terminator already. The builtin arm of this predicate is therefore empty by
/// measurement rather than by omission.
///
/// [`resolve_call_target`]: crate::dispatch::resolve_call_target
fn call_never_returns(w: &WalkCx, call: &CallExpr, store: &Store) -> bool {
    let cx = w.cx;
    match &call.receiver {
        Callee::Function(_) => {
            let Some(r) = call.callee_ref.as_ref() else { return false };
            let FnResolution::User(site) = cx.resolve_function(r) else { return false };
            let decl = cx.fn_decl(site);
            // The hint first, the resolution rule second: the hint is a span read
            // and the rule allocates, and every call in the corpus that is not a
            // `never` call stops at the read.
            !decl.conditional
                && declares_never(cx, site.file, decl.ret_span)
                && namespace_binding_is_settled(cx, r, &decl.fqn)
        }
        Callee::Method { .. } | Callee::Static { .. } => {
            let Some(t) = resolve_call_target(
                cx,
                &call.receiver,
                store,
                w.this_exact,
                w.enclosing_class,
                w.scope.poisoned,
            ) else {
                return false;
            };
            if t.declaring_class.conditional {
                return false;
            }
            declares_never(cx, t.class_file, t.method.ret_span)
        }
        // A constructor cannot declare a return type at all, and a dynamic callee
        // names no declaration to read.
        Callee::Construct { .. } | Callee::DynamicVar(_) | Callee::Dynamic | Callee::InPlace(_) => {
            false
        }
    }
}

/// Whether the native return hint at `ret_span` is written `never` in `file`.
///
/// `None` — no hint written at all — is not `never`; see [`call_never_returns`] for
/// why the docblock gets no say here.
pub(crate) fn declares_never(cx: &Cx, file: usize, ret_span: Option<Span>) -> bool {
    let Some(span) = ret_span else { return false };
    cx.units[file].tree.text_at(span).is_some_and(|t| t.trim().eq_ignore_ascii_case("never"))
}

/// Whether an unqualified call reference inside a namespace bound to the function it
/// resolved to for a reason that holds at every load order (see
/// [`call_never_returns`]'s third decline).
///
/// True for everything but the one hazard: a bare name written inside a non-empty
/// namespace, not covered by a `use function` import, that the project index matched
/// only in the global namespace. `resolved_fqn` is the resolved declaration's own
/// lowercase FQN, so the comparison is against what PHP would have preferred.
pub(crate) fn namespace_binding_is_settled(cx: &Cx, r: &NameRef, resolved_fqn: &str) -> bool {
    if r.kind != RefKind::Unqualified {
        return true;
    }
    let ctx = cx.tree().ctx_at(r.offset);
    let name = r.raw.to_ascii_lowercase();
    if ctx.namespace.is_empty() || ctx.fn_imports.contains_key(&name) {
        return true;
    }
    resolved_fqn == format!("{}\\{name}", ctx.namespace.to_ascii_lowercase())
}

/// Hand the guards variables hold at `stmt` to the closures it creates (ADR-0104): a by-value
/// capture snapshots the variable at creation, and an arrow function reads its parent's.
/// A name the statement itself may rebind is not handed on.
fn publish_guard_seed(w: &WalkCx, stmt: &Stmt, store: &Store) {
    let Some(seeds) = w.cx.guard_seeds else { return };
    if store.guard_vars.is_empty() || w.scope.poisoned {
        return;
    }
    let rebound = |n: &str| stmt.invalidated.iter().any(|e| e.name == n);
    let vars: HashMap<String, GuardVar> = store
        .guard_vars
        .iter()
        .filter(|(k, g)| !rebound(k) && !g.deps.iter().any(|d| rebound(d)))
        .map(|(k, g)| (k.clone(), g.clone()))
        .collect();
    if !vars.is_empty() {
        seeds.borrow_mut().push(GuardSeed { span: stmt.span, vars });
    }
}

/// Seed a closure or arrow function's store with the guards its creating statement held,
/// unless the scope is poisoned (a by-reference capture rewrites the variable after creation).
/// More than one snapshot of the same statement (a loop walks it twice) is merged, the first
/// to name a variable winning: a seed only ever adds a vouch, and a wrong one only silences.
fn seed_captured_guards(cx: &Cx, scope: &Scope, store: &mut Store) {
    let (ScopeOwner::Closure { def_offset }, Some(seeds)) = (&scope.owner, cx.guard_seeds) else {
        return;
    };
    if scope.poisoned {
        return;
    }
    let seeds = seeds.borrow();
    let Some(tightest) = seeds
        .iter()
        .filter(|s| s.span.start <= *def_offset && *def_offset < s.span.end)
        .map(|s| s.span)
        .min_by_key(|sp| sp.end - sp.start)
    else {
        return;
    };
    for s in seeds.iter().filter(|s| s.span == tightest) {
        for (k, g) in &s.vars {
            store.guard_vars.entry(k.clone()).or_insert_with(|| g.clone());
        }
    }
}

/// The immutable context shared across a scope's recursive branch walk (ADR-0031).
pub(crate) struct WalkCx<'a, 'w> {
    pub(crate) cx: &'w Cx<'a>,
    pub(crate) scope: &'w Scope,
    /// Whether the scope holds a label a `goto` may land on (ADR-0110).
    pub(crate) labelled: bool,
    pub(crate) enclosing_class: Option<&'w str>,
    pub(crate) this_exact: Option<&'w str>,
    pub(crate) ret_info: &'w Option<(&'a NativeType, String)>,
    /// The enforced top of the owner's return hint and the owner's display name; set
    /// only in the plain per-scope pass, like [`Self::ret_info`].
    pub(crate) ret_top: &'w Option<(EnforcedTop, String)>,
    pub(crate) ret_phpdoc: &'w Option<(PType, String)>,
    /// Proven-dead statement spans discovered during this walk. Only the plain
    /// per-scope walk's regions are universal truths — a binding descent's dead
    /// branches are dead only for that binding, so descents discard theirs.
    pub(crate) dead: std::cell::RefCell<Vec<Span>>,
    /// Spans of default-less `match` statements proven, on this walk, not to
    /// cover the subject's Verified domain (ADR-0088 §5, issue #433) — the
    /// dataflow half of the `throw.undeclared` `\UnhandledMatchError` gate. Same
    /// plain-walk-only discipline as [`Self::dead`]: a descent's hypothetical
    /// bindings are per-call-site, not a fact about the declaration, so a
    /// descent never pushes here (see [`walk_match`]'s `descent.is_none()`
    /// guard). The throw system correlates these against
    /// [`ThrowKind::New`]'s own span for the same construct (both trace back to
    /// the same CST `Match` node's start offset), so nothing pairs this set
    /// with a file index here — the caller does that.
    pub(crate) uncovered_matches: std::cell::RefCell<Vec<Span>>,
    /// A monotone allocation-id counter for this scope walk (ADR-0036). Shared
    /// across branch clones (they clone the `Store`, not this cell), so a `new` in
    /// one branch never collides with one in another that later joins.
    pub(crate) alloc: std::cell::Cell<AllocId>,
    /// How many times this walk has swept or cleared the heap's escaped objects
    /// (issue #1048): an unknown call, a write through an unresolved name, an
    /// unwalked construct, a barrier. Monotone and shared across branch clones like
    /// [`Self::alloc`], so a loop reads it around its body walk and learns whether
    /// any path of the body — one that `break`s included — did what its
    /// fall-through, built from the write sets alone, cannot see
    /// ([`crate::heap_alias`]).
    pub(crate) heap_sweeps: std::cell::Cell<u64>,
    /// How many places this walk has passed where control may leave the list it is in: a
    /// terminator, an exit inside an expression, a failing `assert`
    /// ([`crate::condition_point`]). Monotone and shared across branch clones as
    /// [`Self::heap_sweeps`] is: a construct reads it around its sides to learn whether
    /// every way in comes out after it.
    pub(crate) path_exits: std::cell::Cell<u64>,
    /// Return-fact summary collection (ADR-0057 T0): `Some` only while a callee
    /// body is walked for its summary. Each returning exit pushes its contribution
    /// here; the join happens in [`descend`].
    ///
    /// [`descend`]: crate::descent::descend
    pub(crate) summary: Option<SummaryCtx>,
    /// What the effect lane says about this frame's sites, and the statement being
    /// walked, for the remembered call results (ADR-0102). Lazy: a frame that
    /// remembers nothing resolves no site.
    pub(crate) remember: RememberCache<'a>,
}

impl WalkCx<'_, '_> {
    /// Mint a fresh allocation id for a `new`/`clone`.
    pub(crate) fn fresh_id(&self) -> AllocId {
        let id = self.alloc.get();
        self.alloc.set(id + 1);
        id
    }

    /// Record that this walk swept or cleared the escaped part of the heap — read
    /// by a loop around its body walk ([`Self::heap_sweeps`]).
    pub(crate) fn note_heap_sweep(&self) {
        self.heap_sweeps.set(self.heap_sweeps.get() + 1);
    }
}

/// Record every top-level statement span of the given traces as proven dead.
/// Nested constructs' calls lie within their statement's span, so containment
/// filtering over these covers them. (Skipped `elseif` *conditions* are not
/// yet marked — a literal-arg call inside one is vanishingly rare; TODO.)
pub(crate) fn mark_dead(w: &WalkCx, traces: &[&[Stmt]]) {
    let mut dead = w.dead.borrow_mut();
    for trace in traces {
        for stmt in *trace {
            dead.push(stmt.span);
        }
    }
}

/// Record one source extent as proven dead — an expression PHP's own evaluation
/// order proves is never reached (ADR-0052 §6: a `&&`/`||` operand the left side
/// short-circuits past, the untaken arm of a decided ternary, the right operand of
/// a `??` whose left is proven set-and-non-null).
///
/// Shares one consumer with [`mark_dead`], [`in_dead`], and one discipline: only a
/// decided verdict is recorded, and only the plain per-scope walk's regions escape
/// (a binding descent discards its own — its verdicts hold for that caller only).
pub(crate) fn mark_dead_span(w: &WalkCx, span: Span) {
    w.dead.borrow_mut().push(span);
}

/// Record a `&&`/`||` right operand a proven short-circuit never evaluates as dead:
/// its whole source extent, so a class reference or a constant fetch in it is covered
/// as well as a call (the file-wide `class.undefined` and `constant.undefined` passes
/// skip a reference in a dead region).
///
/// A connective the lowering synthesized has no extent ([`OperandSpan::NONE`]); its
/// operand is a fetch or a test of a variable, and the calls it carries, if any, are
/// recorded individually.
pub(crate) fn mark_dead_operand(w: &WalkCx, operand: &CondExpr, span: OperandSpan) {
    if !span.is_empty() {
        w.dead.borrow_mut().push(span.0);
        return;
    }
    let calls = collect_guard_calls_any(operand);
    if calls.is_empty() {
        return;
    }
    let mut dead = w.dead.borrow_mut();
    for call in calls {
        dead.push(call.span);
    }
}

/// Whether a byte position falls inside any proven-dead region.
pub(crate) fn in_dead(dead: &[Span], pos: u32) -> bool {
    dead.iter().any(|s| s.start <= pos && pos < s.end)
}

/// Apply a control-flow construct's write/read sets and hidden-exit floor — the
/// whole of what [`StmtKind::Opaque`] does, and the whole of what a structured
/// [`StmtKind::While`] does to the code that follows it (ADR-0027 ratchet: forget
/// only touched/branched variables, not the whole env).
///
/// When the subtree may `return`, a summary walk contributes the declared floor so
/// hidden exits join the visible ones (ADR-0057 A3; ADR-0075/#126 — without this a
/// sibling `return null` alone pins `Singleton(null)` and manufactures
/// `call.on-null` FPs). A walked `while` body keeps contributing it: what that walk
/// sees is a return read off a forgotten env, which is no stronger than the floor
/// and must not be mistaken for the whole exit set.
pub(crate) fn forget_construct_sets(
    w: &WalkCx,
    writes: &[String],
    reads: &[String],
    poisons: bool,
    may_return: bool,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    if poisons {
        env.clear();
        store.clear();
    } else {
        for v in writes.iter().chain(reads) {
            // A handle the construct names may have been closed inside it, and
            // the entry outlives the name for its aliases (ADR-0097 §2.4). An
            // object it names escapes the same way: the construct may have written
            // it, and the name may still hold it, unresolved (issue #1048).
            store.mark_escaped(v);
            store.sweep_object(v);
            env.remove(v);
            store.unbind(v);
        }
        // The construct is not walked, so a call or a write through an unresolved
        // name inside it is not seen: its fall-through takes the sweep either would
        // have made ([`crate::heap_alias`]).
        store.sweep_escaped();
    }
    w.note_heap_sweep();
    push_hidden_exit_floor(w, may_return);
}

/// The floor a construct with a hidden `return` owes the component (ADR-0057 C2/D3):
/// a hidden exit is an exit whose value and whose `$this` this walk never saw, so it
/// ends the component exactly as an unbound one does. Shared by every construct that
/// carries `may_return`, structured or not.
pub(crate) fn push_hidden_exit_floor(w: &WalkCx, may_return: bool) {
    if may_return
        && let Some(sc) = &w.summary
    {
        sc.exits.borrow_mut().push(ExitContribution::Floor);
        if let Some(te) = &sc.this_exits {
            te.borrow_mut().push(ExitContribution::Floor);
        }
    }
}

/// Walk an ordered statement (sub-)trace against a mutable env, threading the same
/// findings sink, descent, and facts. Returns whether the trace falls through.
/// Statements after a terminator are unreachable and are **not** walked (ADR-0031
/// closes ADR-0027's dead-fallthrough gap) — up to the next statement that holds a
/// `goto` label ([`Stmt::holds_label`], ADR-0103), where control may arrive from a
/// `goto` with anything bound. A label itself resumes the walk there with nothing
/// known. An `if` or `try` holding one is dead up to its label, which this walk
/// cannot enter mid-statement, so it is marked dead whole and the walk resumes
/// after it with nothing known (the label's tail inside it goes unwalked).
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_trace(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmts: &[Stmt],
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    guarded: bool,
    out: &mut Vec<Diagnostic>,
) -> Flow {
    let mut rest = stmts;
    loop {
        let cut = rest.iter().skip(1).position(|s| s.holds_label).map_or(rest.len(), |p| p + 1);
        let flow = walk_run(w, folder, &rest[..cut], env, store, descent, facts, guarded, out);
        if cut == rest.len() {
            return flow;
        }
        rest = &rest[cut..];
        if flow == Flow::Terminated {
            env.clear();
            store.clear();
            store.past_condition = true;
            if !matches!(rest[0].kind, StmtKind::Label { .. }) {
                mark_dead(w, &[&rest[..1]]);
                rest = &rest[1..];
                if rest.is_empty() {
                    // The `goto` into it may fall out of it: the list's end is reached.
                    return Flow::FellThrough;
                }
            }
        }
    }
}

/// [`walk_trace`] over one run of statements no label interrupts.
#[allow(clippy::too_many_arguments)]
#[expect(clippy::too_many_lines, reason = "the phase order and step-2 match stay together (#769)")]
fn walk_run(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmts: &[Stmt],
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    descent: &mut Option<Descent<'_>>,
    facts: &mut Option<&mut Vec<LineFact>>,
    guarded: bool,
    out_all: &mut Vec<Diagnostic>,
) -> Flow {
    let cx = w.cx;
    let scope = w.scope;
    for (stmt_idx, stmt) in stmts.iter().enumerate() {
        // A binding descent proves nothing past a call whose `@phpstan-assert` a proven
        // value contradicted (ADR-0105 §2.6): the path goes on for its env, and what it
        // would report is withheld.
        let mut withheld: Vec<Diagnostic> = Vec::new();
        let out: &mut Vec<Diagnostic> =
            if descent.is_some() && store.withheld { &mut withheld } else { &mut *out_all };
        // 0. Statement-level inline `@var` casts (ADR-0073), applied before the
        // statement's own checks read the env. A tag above an `Assign` to the same
        // variable is erased by step 2's own rebind — the assignment-form `@var`
        // is a separate unsupported feature that stays silent. Plain per-scope pass
        // only (see `apply_inline_var_casts`).
        if descent.is_none() {
            apply_inline_var_casts(w, stmt, env, store);
        }
        // What this statement may do to an object that holds no value yet, before any of it
        // is judged (issue #1290).
        keep_fresh(cx, stmt, store);
        // 0-bis. The fact-liveness gate (ADR-0110): what this statement may rewrite while
        // it is evaluated is forgotten here, before anything below reads the env.
        let run = liveness::enter(w, folder, stmt, env, store);
        // An operand may leave ahead of the ones judged with it (ADR-0109 §2.1).
        let leaves = Leaves::of(w, stmt, env, store);
        if leaves.inside {
            condition_point::pass_exit(w, env, store);
        }
        if descent.is_none() {
            // 0a. The ADR-0076 loop-subject probe, read from the entry env (after
            // the inline cast). Gated on an installed probe, so a normal check pays
            // one `is_some()` and sees no behaviour change.
            record_subject_probe(cx, stmt, env);
            // 0a-bis. `foreach.non-iterable` (ADR-0078, issue #192), judged from the
            // same entry env the probe above just read (nothing has touched `env`
            // for this construct yet). The match stays by span against the ADR-0076
            // enumeration even though `StmtKind::Foreach` now names the subject too
            // (issue #652): the site carries the rest of the shape this family reads,
            // and one construct wants one reader.
            if let Some(site) = cx.tree().foreach_sites().iter().find(|s| s.span == stmt.span) {
                check_foreach_subject(cx, site, env, scope.poisoned, out);
            }
            // 0a-ter. `type.invalid-operand` (ADR-0078, issue #191), judged from the
            // same entry env — an assignment's operands evaluate before its own
            // binding lands. Leaf statements only, so a branch's sites are judged
            // once, when the walk reaches them.
            check_operand_sites(cx, stmt, env, scope.poisoned, out);
        }
        // 0b. The trace annotation (ADR-0074, issue #94): a statement-adopted
        // `@psalm-trace $x` docblock asks the dump surface's question against this
        // statement's exit facts (§5, Psalm semantics: "applied to the next
        // statement", reporting what it leaves behind). The answer is flushed via
        // `.take()` on whichever exit this iteration takes — divergent `return`s in
        // step 2, or the common bottom — so every annotated site answers exactly
        // once. Plain per-scope pass only.
        let mut pending_trace = if descent.is_none() {
            adopted_trace_docblock(w, stmt)
        } else {
            None
        };
        // What the calls will do to the names and resources they are handed, read
        // before step 1 runs any of them and applied in step 5.
        let pre_call = PreCall::read(w, folder, stmt, env, store);
        // 0z. The ternaries and `&&`/`||` the statement evaluates, in any position: a
        // decided guard proves the arm or operand it skips dead (issue #928). Before the
        // calls are judged, because a call in a dead arm is not (ADR-0104).
        if descent.is_none() {
            sweep_guard_regions(w, folder, stmt, store);
            // The value-position `&&`/`||` and ternary conditions, judged against the
            // entry env (issue #1098).
            sweep_value_conds(w, folder, stmt, env, store);
            publish_guard_seed(w, stmt, store);
        }
        // 1. Check + descend every statically-named call this statement carries.
        let stmt_calls = check_stmt_calls(w, folder, stmt, env, store, descent, out);

        // 1z. The checks at the read positions this IR spells, judged against the
        // pre-statement env (`check_read_positions`), once per site in the plain
        // per-scope pass.
        if descent.is_none() {
            // The guard sweep ran at 0z, so a read position in a dead extent is not judged.
            check_read_positions(w, folder, stmt, env, store, out);
        }

        // 1y. A pipe's own judgments, from the reading beside the statement (issue #1178),
        // against the same entry env and store.
        let piped_calls = stmt.piped.as_deref().map(|piped| {
            crate::piped::judge_statement(w, folder, piped, env, store, descent, out)
        });

        // 1a. Escape + sweep (ADR-0036): passing an object into a call escapes it;
        // an unknown/overridable call — or any call an object was passed into —
        // sweeps every escaped object's non-readonly props. `$this` is pre-escaped,
        // so an overridable call on it sweeps it, while a resolved private/final
        // call with no object args leaves it intact. Then the `$this` copy-backs, over
        // whatever the sweeps left (ADR-0057's 2026-08-17 amendment, D4).
        // An object named in a value the lowering could not spell may have been
        // handed on by it (issue #1048) — before the sweep, which then covers it.
        escape_unspelled_reads(stmt.unspelled_reads(), store);
        apply_call_escape_and_sweep(w, &stmt.kind, env, store, &stmt_calls.this_backs);
        // The writes and the suspension the statement's kind does not spell: a
        // property written inside an expression, a `yield` (issue #1048).
        apply_hidden_heap_effects(w, stmt, env, store);

        // 1b. Return-type check (native + phpdoc contract).
        check_return_value(w, folder, stmt, env, store, descent, &stmt_calls, out);

        // 1c. Return summary (ADR-0057 T0 value component, T1 heap component): when a
        // descent is building this callee's summary, snapshot each returning exit.
        // Read here — before the return's own escape/invalidation effect (step 2) —
        // so the returned variable's env fact is still live and its object still
        // carries the escape bit it had **before** the return marked it (§2.1's
        // escaped-before-return). The join is deferred to `descend`; here we only
        // classify the exit (A2 drop/cross, A3 floor, T1 allocation).
        record_return_exit(w, folder, stmt, env, store, &stmt_calls);

        // 1d. The top-level rebind rule (issue #762): in the frame whose locals are
        // the globals, a statement that runs a userland body forgets every name the
        // frame holds — value lane, heap objects and heap resources alike — since
        // that body can rebind any of them without the statement naming it. After
        // the checks above, which judge the arguments as they were passed; before
        // step 2, so the statement's own binding (`$x = bump();`) lands after it.
        // An `if` forgets inside `walk_if` instead, once its condition is judged,
        // and a `try` inside `walk_try`, after its body has run.
        let rebinds = rebind::top_level_rebind_risk(cx, folder, &stmt.runs);
        if rebinds && !matches!(stmt.kind, StmtKind::If { .. } | StmtKind::Try { .. }) {
            env.clear();
            store.clear();
            w.note_heap_sweep();
        }

        // 2. Apply the statement's own effect on the environment + compute its flow.
        let flow = match &stmt.kind {
            // A label is reached from any `goto` naming it (ADR-0103).
            StmtKind::Barrier | StmtKind::Label { .. } => {
                env.clear();
                store.clear();
                store.past_condition |= matches!(stmt.kind, StmtKind::Label { .. });
                w.note_heap_sweep();
                Flow::FellThrough
            }
            // A const-receiver write (issue #1154) is judged against the object its constant
            // holds, in the plain per-scope pass like a `$var->prop = …` (the guard-blind
            // descent binding is no place for it), and then it is the barrier it was before:
            // whatever the walk knew may alias that object.
            StmtKind::ConstPropAssign { recv, prop, value, span, .. } => {
                if descent.is_none() {
                    judge_const_write(
                        w, folder, recv, prop, value, span.start, guarded, env, store, out,
                    );
                }
                env.clear();
                store.clear();
                w.note_heap_sweep();
                Flow::FellThrough
            }
            // A destructuring assignment (issue #288) is a barrier that also names
            // the reads its source undergoes (judged above against the pre-statement
            // env); the env effect is the barrier's, since the pattern's targets are
            // writes this walk does not model.
            StmtKind::Destructure { .. } => {
                env.clear();
                store.clear();
                w.note_heap_sweep();
                Flow::FellThrough
            }
            // The A-G8 invalidation table: barrier semantics, plus the base
            // binding's array shape carried across with the key promoted/removed.
            StmtKind::OffsetWrite { base, keys, value } => {
                // A handle stored into an array escapes (ADR-0097 §2.4).
                escape_mentioned_resources(value, store);
                let guarded = inherits_guarded(value, None, env, store);
                apply_offset_write(w, folder, base, keys, Some(value), env, store);
                store.roots.remove(base);
                mark_guarded(guarded, base, env, store);
                Flow::FellThrough
            }
            StmtKind::OffsetUnset { base, key } => {
                apply_offset_write(w, folder, base, std::slice::from_ref(key), None, env, store);
                store.roots.remove(base);
                Flow::FellThrough
            }
            // `$var[] = v` (issue #636): the same containment, with the landing
            // key computed rather than read from the source.
            StmtKind::OffsetAppend { base, value } => {
                escape_mentioned_resources(value, store);
                let guarded = inherits_guarded(value, None, env, store);
                apply_offset_append(w, folder, base, value, env, store);
                store.roots.remove(base);
                mark_guarded(guarded, base, env, store);
                Flow::FellThrough
            }
            // `echo` assigns nothing on its own; anything it *can* mutate (embedded
            // assignment / by-ref call) is in `invalidated` (step 3). Reading a
            // variable in an echo no longer forgets it (ADR-0031 precision payoff).
            StmtKind::Echo(_) => Flow::FellThrough,
            // A still-`Opaque` construct (an unstructured `switch`) forgets what it may write
            // AND what it branches on (ADR-0027) since the trace does not model its
            // control flow. When the subtree may `return`, a summary walk
            // contributes the declared floor so hidden exits join the visible ones
            // (ADR-0057 A3; ADR-0075/#126 — without this a sibling `return null`
            // alone pins Singleton(null) and manufactures call.on-null FPs).
            StmtKind::Opaque { writes, reads, poisons, may_return } => {
                forget_construct_sets(w, writes, reads, *poisons, *may_return, env, store);
                condition_point::pass_exit(w, env, store);
                Flow::FellThrough
            }
            // A structured `try` (the ADR-0027 `try` amendment, issue #943).
            StmtKind::Try { .. } => {
                let flow =
                    walk_try(w, folder, stmt, rebinds, env, store, descent, facts, guarded, out);
                oneof_guard::mark_thinned(env, &[]);
                condition_point::mark_all(env, store);
                flow
            }
            // The structured loops (ADR-0027 amendment): `walk_loop` holds each one's rule.
            StmtKind::While { .. }
            | StmtKind::For { .. }
            | StmtKind::Foreach { .. }
            | StmtKind::DoWhile { .. } => {
                let flow = walk_loop(w, folder, stmt, env, store, descent, facts, guarded, out);
                // A body may leave by `return`, `throw` or `break` on a path the header
                // does not decide.
                oneof_guard::mark_thinned(env, &[]);
                flow
            }
            // A statement-position call to a resolved `: never` callee is a
            // terminator (issue #599), and the arm below is the `Throw`/`Exit` arm
            // verbatim for that reason: the branch it ends contributes nothing to
            // the join, so a guard whose arm ends in one subtracts, and the code
            // after it stops being analyzed. Judged AFTER step 1, so the call is
            // checked and descended exactly as it was before it terminated anything.
            StmtKind::Call(call) if call_never_returns(w, call, store) => {
                for v in &stmt.invalidated {
                    env.remove(&v.name);
                    store.unbind(&v.name);
                }
                emit_trace_annotations(w, folder, pending_trace.take(), stmt, env, store, out);
                w.path_exits.set(w.path_exits.get() + 1);
                return Flow::Terminated;
            }
            StmtKind::Call(_) => Flow::FellThrough,
            // `assert($expr)` narrows the fall-through env with the guard's
            // true-branch refinements (ADR-0052 §5, amended 2026-07-25 — owner
            // ruling: `assert($expr)` reads as `if (!$expr) throw`, unconditionally,
            // at `Verified` stratum; `zend.assertions` is never consulted).
            StmtKind::Assert { cond } => {
                // With its stale conjuncts masked, as a branch applies it, over an
                // env that has forgotten what the condition rebinds — the statement
                // carries no invalidation set of its own (#654).
                for v in cond_rebinds(w.cx, cond) {
                    env.remove(&v);
                    store.unbind(&v);
                }
                // A failed `assert` throws, so a test the walk cannot decide is one
                // behind which an enum case is forgotten (issue #631).
                forget_asserted_cases(w, folder, cond, env, store);
                let entry = SideEntry::read(w, cond, true, &[], env, store);
                let masked = mask_stale_conjuncts(w.cx, cond);
                // Through the path driver (ADR-0106 §2.2): `assert(is_int($n) ||
                // is_float($n))` leaves `$n` the join of its two paths.
                let (cond, poisoned) = (masked.as_ref(), w.scope.poisoned);
                narrow_paths(w, folder, cond, true, env, store, poisoned, &mut |f, c, t, e, s| {
                    apply_assert_vocabularies(w, f, c, t, e, s);
                });
                w.path_exits.set(w.path_exits.get() + 1);
                entry.enter(w, folder, env, store);
                Flow::FellThrough
            }
            // Terminators: the trace stops; the remainder is unreachable.
            StmtKind::Return { value, .. } => {
                // `return $o;` escapes the returned object (ADR-0036), and a
                // returned handle — named anywhere in the operand — escapes the
                // same way (ADR-0097 §2.4).
                if let ArgValue::Var(v) = value {
                    store.mark_escaped(v);
                }
                escape_stored_objects(value, store);
                escape_mentioned_resources(value, store);
                for v in &stmt.invalidated {
                    env.remove(&v.name);
                    store.unbind(&v.name);
                }
                // A `return $x;` under the annotation still answers (ADR-0074
                // §5): flush the pending trace at this divergent exit.
                emit_trace_annotations(w, folder, pending_trace.take(), stmt, env, store, out);
                w.path_exits.set(w.path_exits.get() + 1);
                return Flow::Terminated;
            }
            // `break`/`continue` end the block they sit in, so they end this
            // sub-trace: the statements after one are unreachable, and a branch
            // ending in one contributes nothing to its `if`'s join. Identical to
            // the `Throw`/`Exit` arm for that reason — and NOT the `Barrier` these
            // used to lower to, which fell through with a cleared env and so
            // erased, through the join, everything the rest of a loop body knew
            // (issue #649).
            StmtKind::LoopJump { .. } | StmtKind::Throw { .. } | StmtKind::Exit { .. } => {
                for v in &stmt.invalidated {
                    env.remove(&v.name);
                    store.unbind(&v.name);
                }
                // A diverging `throw`/`exit` under the annotation still
                // answers (ADR-0074 §5).
                emit_trace_annotations(w, folder, pending_trace.take(), stmt, env, store, out);
                w.path_exits.set(w.path_exits.get() + 1);
                return Flow::Terminated;
            }
            StmtKind::Assign { var, value, span, call } => {
                // A pipe's value is bound as the reading beside the statement has it.
                let read = crate::piped::bound(w, stmt, env, store).zip(piped_calls.as_ref());
                let ((bound, bound_call), calls) =
                    read.unwrap_or(((value, call.as_ref()), &stmt_calls));
                let mut found = Vec::new();
                apply_assign(
                    w,
                    folder,
                    var,
                    bound,
                    bound_call,
                    span.start,
                    env,
                    store,
                    facts,
                    calls.summary.as_ref(),
                    calls.ctor_heap.as_ref(),
                    calls.return_arms.as_deref(),
                    &mut found,
                );
                match &stmt.piped {
                    Some(piped) if read.is_some() => {
                        crate::piped::keep_at_pipes(w, piped, found, out);
                    }
                    _ => out.append(&mut found),
                }
                crate::existence::remember_guard_var(w, stmt, store, var, value);
                Flow::FellThrough
            }
            StmtKind::PropAssign { target_var, prop, value, span, .. } => {
                // Property checks run only in the plain per-scope pass (like the
                // return check): a binding descent rebinds the callee's params to
                // hypothetical caller values that in-body guards (unmodeled here)
                // would narrow — checking a descent-bound property write is
                // guard-blind and unsound. The heap update always runs so reads
                // within the descent still resolve.
                let checks_enabled = descent.is_none();
                apply_prop_assign(
                    w, folder, target_var, prop, value, span.start, guarded, checks_enabled, env,
                    store, out,
                );
                Flow::FellThrough
            }
            StmtKind::If { cond, then_trace, elseifs, else_trace, heads } => {
                // ADR-0088 §5 (issue #448): a `match (true)`/`match (false)`
                // guard chain with no `default` desugars to exactly this shape
                // (`else_trace: None`, issue #431) — the coverage question
                // `walk_match` asks of a by-value `match` must still be asked
                // here. `scope.guard_chain_no_default` is the structural,
                // span-keyed record of which `If`s are such a chain (computed
                // off the CST, independently of this trace — ADR-0031 keeps
                // `StmtKind::If` itself free of the bit); `guard_chain_subject`
                // is the further restriction to a chain every arm of which
                // addresses one common variable, the only shape a single
                // `Store::contract` lane can answer for. Plain per-scope walk
                // only, mirroring `walk_match`'s own `descent.is_none()` gate.
                let chain = (descent.is_none() && else_trace.is_none())
                    .then(|| {
                        scope
                            .guard_chain_no_default
                            .iter()
                            .find(|s| s.start == stmt.span.start)
                            .and_then(|&span| {
                                guard_chain_subject(cond, elseifs)
                                    .map(|subject| GuardChainCoverage { span, subject })
                            })
                    })
                    .flatten();
                let flow = walk_if(
                    w, folder, cond, heads, then_trace, elseifs, else_trace.as_deref(),
                    chain.as_ref(), rebinds, env, store, descent, facts, out,
                );
                // PHP throws where the walk falls through a chain no arm of which matched.
                let chain = &scope.guard_chain_no_default;
                if else_trace.is_none() && chain.iter().any(|s| s.start == stmt.span.start) {
                    condition_point::pass_exit(w, env, store);
                }
                flow
            }
            StmtKind::Match { subject, head, arms, default, default_lands, loose } => {
                let default = default.as_deref().map(|d| (d, default_lands.as_ref()));
                if header_may_leave(w, head, env, store) {
                    condition_point::pass_exit(w, env, store);
                }
                check_header(w, folder, head, env, store, descent, out.len(), out);
                if arms.iter().any(|a| header_may_leave(w, &a.head, env, store)) {
                    condition_point::pass_exit(w, env, store);
                }
                walk_match(
                    w, folder, subject, arms, default, *loose, stmt.span, env, store, descent,
                    facts, out,
                )
            }
        };

        // A write to a place a remembered call result names that no `unbind` saw: the
        // assignment's own target, an offset write's base (ADR-0102 §2.4, rule 1).
        remembered::forget_statement_writes(&stmt.kind, store);

        // 2-bis. What the statement ran may have written every exposed name (ADR-0110); an
        // assertion or an out-parameter below states what the name holds after that run.
        if !stmt.kind.is_structured() {
            run.leave(stmt, env, store);
        }

        // `$ok or die();`: the statement itself may leave (ADR-0109 §2.1).
        if flow == Flow::Terminated {
            w.path_exits.set(w.path_exits.get() + 1);
        } else if leaves.after {
            condition_point::pass_exit(w, env, store);
        }

        // 3 to 5. The asserts, the by-ref invalidation, then what `pre_call` read.
        settle_stmt(w, stmt, pre_call, env, store);

        // Flush the pending trace annotation at the iteration's common exit —
        // the statement's own effect (step 2), its assert narrowings (step 3)
        // and the by-ref invalidation (step 4) have all applied, so this env IS
        // the state the next statement would enter with (ADR-0074 §5's exit
        // facts). Covers the fall-through path and the diverging `If`/`Match`
        // below alike; the step-2 terminators flushed at their own `return`s.
        emit_trace_annotations(w, folder, pending_trace.take(), stmt, env, store, out);

        if flow == Flow::Terminated {
            // The rest of this trace is proven unreachable (ADR-0031).
            mark_dead(w, &[&stmts[stmt_idx + 1..]]);
            return Flow::Terminated;
        }
    }
    Flow::FellThrough
}

/// What a statement's calls do to the names and heap resources they are handed (the
/// out-parameter seeds, the produced places and the resource effects), read on the
/// entry env and store before step 1 checks or descends any of them, and applied by
/// [`settle_stmt`] over step 4's forgetting.
struct PreCall {
    seeds: Vec<(String, Fact, Stratum, u32)>,
    places: Vec<(String, Vec<(Key, HeapRes)>)>,
    resources: ResourceEffects,
}

impl PreCall {
    fn read(
        w: &WalkCx,
        folder: &mut dyn Folder,
        stmt: &Stmt,
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Self {
        // The statement-position out-parameter seeds (issue #595), read HERE and
        // applied in step 5. The input a cast consumes is what the variable held
        // before the call, and step 4 is about to forget exactly that — so the
        // read has to happen while the entry env still holds it.
        let stmt_out_seeds = stmt_out_param_seeds(w, folder, &stmt.kind, env, store);
        // The out-parameter **places** of the same statement (ADR-0098 §2.2):
        // `proc_open($cmd, $spec, $pipes)` hands back one handle per `pipe`
        // descriptor of a proven spec. Read here with the seeds above and for
        // the same reason — the spec is an argument, and step 4 is about to
        // forget the name it may be held in.
        let stmt_places = stmt_produced_places(w, folder, &stmt.kind, env);
        // What this statement's calls do to the heap resources they are handed
        // (ADR-0097 §2.4) — a close, a keeper, an escape — read on the same
        // pre-call store and applied beside the out-parameter seeds, after the
        // statement's checks have judged the arguments in the state they were passed in.
        let stmt_resources = resource_call_effects(
            w.cx,
            folder,
            w.scope.poisoned,
            &checkable_calls(&stmt.kind),
            Some(&stmt.invalidated),
            store,
        );
        Self { seeds: stmt_out_seeds, places: stmt_places, resources: stmt_resources }
    }
}

/// Step 1c of [`walk_trace`]: while a descent is building this callee's summary,
/// classify a `return`'s exit on the `$this` channel and the value channel
/// (ADR-0057). Nothing for any other statement, or outside a summary walk.
fn record_return_exit(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    env: &HashMap<String, Known>,
    store: &Store,
    stmt_calls: &StmtCalls,
) {
    // The `$this` channel first, and independently (ADR-0057 C2 as generalized by
    // D3): where this walk's `$this` came from a caller object, every exit records
    // what it holds — a constructor's bare `return;`, and an ordinary method's
    // value `return`, which summarizes its value on the other channel at the very
    // same exit. Read at the same instant, before the return's own effects.
    if let StmtKind::Return { .. } = &stmt.kind
        && let Some(te) = w.summary.as_ref().and_then(|sc| sc.this_exits.as_ref())
    {
        te.borrow_mut().push(this_exit_contribution(store));
    }
    if let StmtKind::Return { value, .. } = &stmt.kind
        && let Some(sc) = &w.summary
    {
        // Composition (A1): when the returned expression IS a call whose
        // summary step 1 captured, that summary is this exit's fact — `return
        // g(...)`, `return $o->m(...)`/`C::m(...)` (ADR-0075) cross the proven
        // fact. A constructor `return new Foo(...)` never composes (object
        // return is T1). A recursive/unbindable inner call left `stmt_calls.summary`
        // empty, falling through to the direct value fact (thence A3 floor).
        let composed = if matches!(value, ArgValue::New(..)) {
            None
        } else {
            stmt_calls
                .summary
                .as_ref()
                .and_then(|s| s.value.as_ref())
                .map(|sv| (sv.fact.clone(), sv.stratum))
        };
        let exit_fact = composed.or_else(|| return_value_fact(w, folder, value, env, store));
        let contrib = match exit_fact {
            // A2 — native-envelope violation. A boundary `TypeError` drops the exit
            // (record nothing); the callee's own `type.return-mismatch` is the standing
            // record. A value PHP converts there is an exit all the same.
            Some((fact, _)) if sc.native_violates(&fact) => refused_exit(w.cx, w.scope, &fact),
            // An informative exit within the envelope: it crosses with its stratum
            // (a phpdoc-only violation crosses HERE — the walk truth, A2).
            Some((fact, strat)) => Some(ExitContribution::Fact(fact, strat)),
            // A factless returning exit. T1: when it returns a locally-held
            // ALLOCATION, its snapshot is the heap component's contribution —
            // read strictly under the value classification, so the value
            // component's A3 semantics are what they were (a `Heap` exit joins
            // as a `Floor` on that side, which is what an object exit always
            // was). Otherwise A3 verbatim: degrade to the declared arm floor.
            None => Some(
                match return_heap_object(
                    w,
                    folder,
                    value,
                    env,
                    store,
                    stmt_calls.summary.as_ref(),
                    stmt_calls.ctor_heap.as_ref(),
                ) {
                    Some(obj) => ExitContribution::Heap(Box::new(obj)),
                    None => ExitContribution::Floor,
                },
            ),
        };
        if let Some(c) = contrib {
            sc.exits.borrow_mut().push(c);
        }
    }
}

/// Steps 3 to 5 of [`walk_trace`]: the `@phpstan-assert` narrowings, the by-ref
/// invalidation they and the by-value survivors are exempt from, and then what
/// [`PreCall`] read before the calls ran. The step-2 arms that return from the walk
/// directly skip all three.
fn settle_stmt(
    w: &WalkCx,
    stmt: &Stmt,
    pre_call: PreCall,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
) {
    let cx = w.cx;
    let scope = w.scope;
    let PreCall { seeds: stmt_out_seeds, places: stmt_places, resources: stmt_resources } =
        pre_call;

    // 3. Apply `@phpstan-assert` (Always) narrowings from every call in this
    // statement (Feature D), collecting the vars they establish. This runs
    // BEFORE the by-ref invalidation below so the replace-if-weaker decision
    // sees a proven `Singleton`/`OneOf` (kept over a weaker asserted fact); the
    // asserted vars are then protected from the conservative forget, since the
    // assertion helper's contract is a *stronger* statement than "the call may
    // have mutated this by reference".
    let mut asserted: HashSet<String> = HashSet::new();
    for call in checkable_calls(&stmt.kind) {
        if apply_stmt_asserts(w, call, env, store, &mut asserted) {
            // The helper throws where its assertion fails, as `assert` does.
            condition_point::pass_exit(w, env, store);
        }
    }

    // 4. After the statement, invalidate any variable handed to a call — except
    // one an assertion just narrowed (its post-call fact is known), except
    // one every occurrence of which is a proven by-value argument (ADR-0070),
    // and except a handle every occurrence of which a keeper or a closing
    // call received (ADR-0097 §2.4): a by-value builtin argument never rebinds
    // the variable, so the resource lane survives and only the heap state
    // moves (step 5).
    let (by_value, object_kept) =
        by_value_survivors(cx, scope.poisoned, &stmt.invalidated, env, store);
    for v in &stmt.invalidated {
        if asserted.contains(&v.name)
            || by_value.contains(v.name.as_str())
            || stmt_resources.kept.contains(&v.name)
        {
            continue;
        }
        env.remove(&v.name);
        store.unbind(&v.name);
    }
    // A kept object handle that reached a by-value call site OTHER than as a
    // direct argument — an offset root, `strstr($a['k'], …)` on an `ArrayAccess`
    // receiver — keeps the handle and loses the mutable state
    // (`by_value_survivors`' second set). A direct object argument is the
    // ADR-0036 escape rule's, which sweeps only for a callee that can reach
    // the object and keeps the carry through one that provably cannot; this
    // sweep must not second-guess it.
    let direct: HashSet<&str> = checkable_calls(&stmt.kind)
        .iter()
        .flat_map(|c| c.args.iter())
        .filter_map(|a| match &a.value {
            ArgValue::Var(v) => Some(v.as_str()),
            _ => None,
        })
        .collect();
    for v in object_kept {
        if !direct.contains(v) {
            store.sweep_object(v);
        }
    }

    // 5. Rebind what a proven by-ref write left behind (issue #595), over the
    // forgetting step 4 just did — the ADR-0077 §3.4 ordering at the statement
    // rung: the callee's stated write REPLACES the conservative drop rather
    // than racing it. Empty for every statement that carries no such call.
    apply_stmt_out_param_seeds(stmt_out_seeds, env, store);
    // The produced places, over the same forgetting: step 4's `unbind` of
    // `$pipes` is what dropped the previous call's places (ADR-0098 §2.3),
    // so these are this call's alone.
    apply_produced_places(w, stmt_places, store);
    // The heap resources' state transitions (ADR-0097 §2.4): a closing call's
    // return proves `Closed`, an escape forgets. By allocation id, so a name
    // step 4 dropped or the statement rebound still reaches the entry its
    // aliases share.
    apply_resource_effects(&stmt_resources, store);
}
