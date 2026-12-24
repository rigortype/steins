//! The declared-receiver lane (ADR-0049 §8 / S6): member absence on a receiver the
//! contract layer declares, routed by the minimum stratum of the declaration, so a
//! docblock claim never manufactures a proof-layer finding.

use steins_contract::{ContractTy, normalize};
use steins_domain::Base;
use steins_syntax::{CallExpr, Callee, ClassDecl, Receiver};

use std::cell::Cell;
use std::collections::HashSet;

use crate::contract::{IsA, ProjectIsa};
use crate::cx::Cx;
use crate::early_binding::redammed;
use crate::env::{ArmGuard, ContractArm, Store, Stratum};
use crate::project::{Diagnostic, Res};
use crate::fold::Folder;
use crate::{
    CALL_ON_NON_OBJECT_ID, CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, PHPDOC_UNDEFINED_METHOD_ID,
};
use crate::absence::{ChainWalk, magic_obstacles_in_reach, walk_method_chain};

// ---------------------------------------------------------------------------
// The declared-receiver lane (ADR-0049 §8 / S6), routed by minimum stratum
// (ADR-0049 A13): `call.undefined-method` when every arm is `Verified`,
// `phpdoc.undefined-method` when any arm is `Asserted`.
//
// S2 fires on a proven-exact receiver (`class_exact`); S6 fires on a receiver
// whose *declared* type — native `C $o`, phpdoc `@param User|Guest`, narrowed
// by branch analysis (N4) to a surviving contract-arm list — provably lacks
// the method under a stricter ladder ("conditional is not enough", §8): each
// arm must clear the §4 chain legs AND **descendant closure** (a subclass,
// incl. `eval`-minted, could define the method). A13 routes the id: a native
// declaration is runtime-enforced (`Verified`), a docblock claim is not
// (`Asserted`) — ADR-0052 N2's minimum over the lane decides, all `Verified`
// → [`CALL_UNDEFINED_METHOD_ID`] (same id/claim as S2, ADR-0022), any
// `Asserted` → [`PHPDOC_UNDEFINED_METHOD_ID`]. No id renamed or added.
//
// An arm that is never an object fails the call as well (issue #1289): `null` unless the
// call is `?->`, a scalar or an array always. The lane reports when every arm fails, and
// a lane with no class arm at all reports [`CALL_ON_NON_OBJECT_ID`].
//
// Disjointness from S2 is over sites (S2 owns `class_exact`, S6 requires
// NOT-exact), so the two never double-report. The Asserted half accepts
// Asserted premises (ADR-0052 §5, e.g. a `@param` refinement); both halves
// respect `absence_family_available` and the A11 version-skew demotion of the
// is-a verdicts they delete on ([`GuardReader`]).
// ---------------------------------------------------------------------------

/// The `(receiver-var, method, nullsafe)` an S6 claim can rest on, or `None` when out
/// of scope (silence). Only a plain `$var->method(...)` qualifies — static/`$this`/
/// `new`/dynamic forms, and the first-class-callable shape are excluded exactly as S2
/// excludes them. `?->` is admitted for a lane with a scalar or array arm alone
/// ([`split_lane`]).
fn phpdoc_undefined_method_receiver(call: &CallExpr) -> Option<(&str, &str, bool)> {
    // Leg (l): the first-class-callable form builds a Closure, never a call.
    if !call.positional_only && call.args.is_empty() {
        return None;
    }
    match &call.receiver {
        Callee::Method { receiver: Receiver::Var(v), method, nullsafe } => {
            Some((v, method, *nullsafe))
        }
        _ => None,
    }
}

/// The project-wide descendant enumeration of a union member (ADR-0049 §8 / A4).
pub(crate) enum DescendantClosure<'a> {
    /// `final` (or an enum): no subclass can exist, so the arm is immune —
    /// no descendant scan, no dam needed.
    Immune,
    /// Descendant declarations are **completely enumerated**: every declared
    /// class either provably is-a the member (collected here) or provably is
    /// not, over both halves of an Ambiguous FQN with alias-edge parent
    /// matching. Still requires the dam clear (an `eval`-minted subclass)
    /// before it closes.
    Enumerated(Vec<(usize, &'a ClassDecl)>),
    /// Tainted — Unknown ⇒ silence: an anonymous class could extend the
    /// member (invisible to the index), a candidate's is-a is Unknown
    /// (incomplete hierarchy, or a walk that read the catalog on a PHP-minor
    /// skew, A11), or the member is Ambiguous/absent.
    Obstacle,
}

/// Whether declaration `cd` (in file `file`) provably **is-a** `target`
/// (lowercase FQN), walking its own inheritance edges directly rather than
/// the deduped index, so an Ambiguous declaration still counts (A4). A
/// direct edge to the *same index site* as `target` counts as `Yes`, folding
/// literal `class_alias` edges into parent matching. Deeper hops defer to
/// `is_a`, the trinary oracle as arm deletion reads it ([`Cx::deletion_is_a`],
/// or a [`GuardReader`]), whose `Unknown` taints the enumeration.
fn decl_is_a(
    cx: &Cx,
    file: usize,
    cd: &ClassDecl,
    target: &str,
    is_a: &dyn Fn(&str, &str) -> IsA,
) -> IsA {
    let tree = &cx.units[file].tree;
    let arm_site = match cx.index.resolve_class(target) {
        Res::Unique(s) => Some(s),
        _ => None,
    };
    let mut edges: Vec<String> = Vec::new();
    if let Some(p) = &cd.parent {
        edges.push(tree.resolve_class_fqn(p));
    }
    for i in &cd.implements {
        edges.push(tree.resolve_class_fqn(i));
    }
    if cd.is_enum {
        edges.push("UnitEnum".to_owned());
        if cd.enum_backing.is_some() {
            edges.push("BackedEnum".to_owned());
        }
    }
    let mut any_unknown = false;
    for e in &edges {
        let en = e.trim_start_matches('\\');
        if en.eq_ignore_ascii_case(target) {
            return IsA::Yes;
        }
        // Alias-edge / site-identity parent match (A4).
        if let (Some(a), Res::Unique(es)) = (arm_site, cx.index.resolve_class(en))
            && es == a
        {
            return IsA::Yes;
        }
        match is_a(en, target) {
            IsA::Yes => return IsA::Yes,
            IsA::Unknown => any_unknown = true,
            IsA::No => {}
        }
    }
    if any_unknown { IsA::Unknown } else { IsA::No }
}

/// Enumerate the project-wide descendant set of a union member (ADR-0049 §8 / A4).
/// A query-style whole-universe function (ADR-0048): recomputed per run, no ordering
/// dependence. See [`DescendantClosure`].
pub(crate) fn descendant_closure<'a>(cx: &Cx<'a>, arm_fqn: &str) -> DescendantClosure<'a> {
    // Must resolve Unique — an Ambiguous/absent member cannot be closed.
    let Some((_, arm_cd)) = cx.find_class(arm_fqn) else {
        return DescendantClosure::Obstacle;
    };
    // `final` or an enum has no subclass — extending it is fatal — so the arm
    // is immune (A9 already gated finality via `absence_family_available`).
    if arm_cd.is_final || arm_cd.is_enum {
        return DescendantClosure::Immune;
    }
    // A4: an anon class is invisible to the index, so any one whose
    // extends/implements edge could reach the member taints closure.
    for unit in cx.units {
        for edge in unit.tree.anonymous_class_edges() {
            let refs = edge.parent.iter().chain(edge.implements.iter());
            for r in refs {
                let efqn = unit.tree.resolve_class_fqn(r);
                let en = efqn.trim_start_matches('\\');
                if en.eq_ignore_ascii_case(arm_fqn) {
                    return DescendantClosure::Obstacle;
                }
                // is-a-or-Unknown ⇒ a possible invisible descendant.
                match cx.deletion_is_a(en, arm_fqn) {
                    IsA::Yes | IsA::Unknown => return DescendantClosure::Obstacle,
                    IsA::No => {}
                }
            }
        }
    }
    // Over ALL declarations, not the deduped index — both halves of an
    // Ambiguous FQN count (A4). One Unknown candidate taints the whole closure.
    let mut descendants: Vec<(usize, &'a ClassDecl)> = Vec::new();
    for (fi, unit) in cx.units.iter().enumerate() {
        for cd in unit.tree.classes() {
            if cd.fqn.eq_ignore_ascii_case(arm_fqn) {
                continue; // the member itself (Unique — resolved above).
            }
            match decl_is_a(cx, fi, cd, arm_fqn, &|sub, sup| cx.deletion_is_a(sub, sup)) {
                IsA::Yes => descendants.push((fi, cd)),
                IsA::Unknown => return DescendantClosure::Obstacle,
                IsA::No => {}
            }
        }
    }
    DescendantClosure::Enumerated(descendants)
}


/// What a ladder established about one member on one class-like, on one candidate of
/// an arm, or on a whole arm: the four outcomes of a chain walk ([`ChainWalk`]) after
/// its A2i/A2ii legs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Held {
    /// Every chain is closed and lacks both the member and the magic fallback.
    Absent,
    /// The member is declared on every chain.
    Declared,
    /// Every chain is closed, lacks the member and holds the magic fallback.
    Magic,
    /// A leg refused, or the chains disagree: nothing is proven.
    Unknown,
}

/// Apply the A2i re-dam and the A2ii boot-surface homonym legs to a walk, keeping
/// its verdict only when both clear.
fn walked(cx: &Cx, folder: &mut dyn Folder, walk: &ChainWalk) -> Held {
    let (verdict, fqns, any_conditional) = match walk {
        ChainWalk::Absent { fqns, any_conditional, .. } => (Held::Absent, fqns, *any_conditional),
        ChainWalk::Declared { fqns, any_conditional } => (Held::Declared, fqns, *any_conditional),
        ChainWalk::Magic { fqns, any_conditional } => (Held::Magic, fqns, *any_conditional),
        ChainWalk::Unknown => return Held::Unknown,
    };
    // A2i: a conditional declaration in the chain re-dams the claim.
    if redammed(cx, any_conditional) {
        return Held::Unknown;
    }
    // A2ii homonym: every chain FQN must be answered NOT-present by the boot surface.
    if fqns.iter().all(|fqn| folder.boot_surface_class_like(fqn) == Some(false)) {
        verdict
    } else {
        Held::Unknown
    }
}

/// One candidate's chain walk (issue #1092): a magic-member docblock tag in the reach
/// of `name` (A14) is `Unknown` whatever the question, then [`walk_method_chain`] with
/// the caller's magic fallback.
fn candidate_walk(
    cx: &Cx,
    file: usize,
    cd: &ClassDecl,
    name: &str,
    method: &str,
    magic: Option<&str>,
) -> ChainWalk {
    if !magic_obstacles_in_reach(cx, name).is_empty() {
        return ChainWalk::Unknown;
    }
    walk_method_chain(cx, file, cd, name, method, magic, None)
}

/// One descendant of an arm, judged by its **whole chain** (issue #1092): an
/// ancestor outside the arm's hierarchy that declares the method, or holds the magic
/// fallback the caller asks about, counts, as it does at runtime. A magic-member
/// docblock tag in its reach (A14), an enum (A3) or a trait, a trait composition that
/// declines, and any obstacle on the chain are `Unknown`.
fn descendant_verdict(
    cx: &Cx,
    folder: &mut dyn Folder,
    file: usize,
    cd: &ClassDecl,
    method: &str,
    magic: Option<&str>,
) -> Held {
    let walk = candidate_walk(cx, file, cd, &cd.fqn, method, magic);
    walked(cx, folder, &walk)
}

/// The walk of the class-like `fqn` names, under the A14/A2i/A2ii legs, or `Unknown`
/// when the name does not resolve to one project declaration.
fn named_verdict(
    cx: &Cx,
    folder: &mut dyn Folder,
    fqn: &str,
    method: &str,
    magic: Option<&str>,
) -> Held {
    match cx.find_class(fqn) {
        Some((file, cd)) => walked(cx, folder, &candidate_walk(cx, file, cd, fqn, method, magic)),
        None => Held::Unknown,
    }
}

/// The magic fallback a call `$var->m()` honours, and `is_callable([$var, 'm'])` with it.
pub(crate) const CALL_FALLBACK: Option<&str> = Some("__call");

/// Run the full §8 ladder for one class-like of a narrowed contract arm, with no
/// guard read. The candidates are the class-like and its complete descendant set;
/// the verdict is [`Held::Absent`] when every candidate's chain lacks the method and
/// the `magic` fallback. Instance calls only — the declared-receiver lane is
/// `$var->m()`, which passes [`CALL_FALLBACK`]; `method_exists` passes `None`, since
/// it reports declared methods only and a `__call` never makes it true.
fn arm_member_verdict(
    cx: &Cx,
    folder: &mut dyn Folder,
    arm_fqn: &str,
    method: &str,
    magic: Option<&str>,
) -> Held {
    // §4 chain closure over the arm's own ancestor chain (S2's walk and legs).
    let anchor = named_verdict(cx, folder, arm_fqn, method, magic);
    match anchor {
        Held::Unknown => return Held::Unknown,
        // Every inhabitant of the arm is-a the arm, and so holds what its chain
        // declares: no descendant can take the method away.
        Held::Declared => return Held::Declared,
        Held::Absent | Held::Magic => {}
    }
    // Descendant closure (A4): the arm is final-immune, or its descendant set
    // is fully enumerated AND the dam is clear (an `eval`-minted subclass),
    // and every descendant's chain agrees with the arm's.
    match descendant_closure(cx, arm_fqn) {
        DescendantClosure::Immune => {}
        DescendantClosure::Obstacle => return Held::Unknown,
        DescendantClosure::Enumerated(descendants) => {
            if !cx.dam.is_clear() {
                return Held::Unknown; // eval could mint a subclass carrying the method.
            }
            for (dfile, dcd) in descendants.iter().filter(|(_, d)| instances_count(d, magic)) {
                if descendant_verdict(cx, folder, *dfile, dcd, method, magic) != anchor {
                    return Held::Unknown;
                }
            }
        }
    }
    anchor
}

/// One arm of the declared-receiver lane: the class FQNs a receiver of the arm
/// satisfies all of, and the positive class guards that passed over the arm on this
/// path ([`ContractArm::guards`]).
pub(crate) struct LaneArm<'s> {
    pub(crate) conjuncts: Vec<String>,
    pub(crate) guards: &'s [ArmGuard],
    /// The negative class guards that passed over the arm on this path
    /// ([`ContractArm::excluded`], issue #1167).
    pub(crate) excluded: &'s [ArmGuard],
    /// The arm types an `Asserted` subtraction deleted beside this arm
    /// ([`ContractArm::asserted_deleted`]).
    pub(crate) deleted: &'s [ContractTy],
}

/// Read a narrowed contract-arm lane as the declared-receiver lane's arms — per
/// arm, the **conjunct list** of class FQNs a receiver of that arm must satisfy
/// *all* of, with the arm's guards — or `None` when the lane is out of scope
/// (silence).
///
/// Three arm shapes, and only three (issue #238's intersection consumption):
/// `Class(f)` (one conjunct, pre-#238 behaviour); `Inter([Class, …])` (the
/// conjuncts of a declared `Foo&Bar` receiver); anything else — silence (a
/// scalar/array/null arm means the receiver may not be an object, which the method
/// finding alone reads as a failing arm, [`split_lane`]; an
/// intersection with a non-class member, `Foo&callable` or a template arm,
/// names a constraint this lane cannot close over).
///
/// **#234: an uninhabited arm is SILENCE.** An intersection the posture
/// proves empty ([`normalize::provably_uninhabited`]) takes the whole lane
/// out — no value inhabits it, so every claim about it is vacuous. FP-safe:
/// `final Svc & MockObject` naturally collapses to nothing, and a
/// no-conjunct lane would make every method call on it provably-absent —
/// under `dg/bypass-finals`, where the mock subclass genuinely exists, a
/// false positive on the proof layer (ADR-0049 A13). Posture is read from
/// the context's [`RuntimePostures::final_keyword`], never assumed: under
/// [`FinalKeyword::Stripped`] the emptiness leg doesn't run and members are
/// looked up as the union.
///
/// [`RuntimePostures::final_keyword`]: crate::RuntimePostures::final_keyword
/// [`FinalKeyword::Stripped`]: steins_contract::normalize::FinalKeyword::Stripped
pub(crate) fn declared_receiver_conjuncts<'s>(
    cx: &Cx,
    arms: &'s [ContractArm],
) -> Option<Vec<LaneArm<'s>>> {
    let oracle = ProjectIsa { cx };
    let lane = arms.iter().map(|a| lane_arm(cx, &oracle, a)).collect::<Option<Vec<_>>>()?;
    (!lane.is_empty()).then_some(lane)
}

/// One arm of [`declared_receiver_conjuncts`], or `None` when the lane cannot read it.
fn lane_arm<'s>(cx: &Cx, oracle: &ProjectIsa, a: &'s ContractArm) -> Option<LaneArm<'s>> {
    let conjuncts = match &a.ty {
        ContractTy::Class(f) => vec![f.clone()],
        ContractTy::Inter(members) => {
            // A member this lane cannot close over refuses the whole arm.
            let mut conjuncts: Vec<String> = Vec::with_capacity(members.len());
            for m in members {
                let ContractTy::Class(f) = m else { return None };
                conjuncts.push(f.clone());
            }
            if conjuncts.is_empty() {
                return None;
            }
            // #234: an arm no value can inhabit is not a receiver.
            if normalize::provably_uninhabited(&a.ty, oracle, cx.postures.final_keyword) {
                return None;
            }
            conjuncts
        }
        _ => return None,
    };
    Some(LaneArm {
        conjuncts,
        guards: &a.guards,
        excluded: &a.excluded,
        deleted: &a.asserted_deleted,
    })
}

/// The member questions [`judge_arm`] asks, one implementation per member kind: the
/// method lane here, the property lane in `absence.rs`.
pub(crate) trait MemberLadder {
    /// The unguarded §8 verdict of one conjunct: its own chain and its whole
    /// descendant closure, each candidate judged by its chain.
    fn conjunct(&mut self, cx: &Cx, fqn: &str) -> Held;
    /// Whether the class-like `fqn` names provably holds the member on its own chain,
    /// so every value that is-a it holds it.
    fn declares(&mut self, cx: &Cx, fqn: &str) -> bool;
    /// Whether the legs that judge a name rather than a chain clear on the anchor
    /// (A14 reach, A2i, A2ii), so its descendants may speak for it.
    fn anchor_clear(&mut self, cx: &Cx, fqn: &str) -> bool;
    /// One candidate declaration, judged by its full chain.
    fn candidate(&mut self, cx: &Cx, file: usize, cd: &ClassDecl) -> Held;
    /// Whether an admitted candidate's verdict is read at all: one with no instances of
    /// its own may be passed over when its concrete descendants are candidates too.
    fn speaks_for(&self, _cd: &ClassDecl) -> bool {
        true
    }
}

/// What the lane established about one arm (issue #1095).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ArmFate {
    /// The guards admit no candidate of the arm, in a closed universe: no value
    /// reaches this site through it, so the arm drops out of the union.
    Dead,
    /// The arm has inhabitants here; what they hold.
    Live(Held),
}

/// One judged arm: its fate, its declared spelling (`A`, `A&B`), and whether a
/// candidate was excluded by an `Asserted` guard alone, so the verdict rests on a
/// docblock claim (ADR-0049 A13).
pub(crate) struct ArmJudgement {
    pub(crate) fate: ArmFate,
    pub(crate) display: String,
    pub(crate) rests_on_assert: bool,
}

/// The declared spelling of one conjunct: the declaration's own name, or the last
/// segment of a name no project file declares, in its builtin casing.
fn conjunct_display(cx: &Cx, fqn: &str) -> String {
    match cx.find_class(fqn) {
        Some((_, cd)) => cd.name.clone(),
        None => {
            let display = cx.class_display_fqn(fqn);
            display.rsplit('\\').next().unwrap_or(&display).to_owned()
        }
    }
}

/// Whether declaration `cd` (in `file`) is-a `target`, itself included: the name, its
/// identity (a literal `class_alias`), the implicit `Stringable` a `__toString` gives,
/// then its own edges ([`decl_is_a`]), each walk read through `read`.
fn candidate_is_a(read: &GuardReader, file: usize, cd: &ClassDecl, target: &str) -> IsA {
    let cx = read.cx;
    let target = target.trim_start_matches('\\');
    if cd.fqn.eq_ignore_ascii_case(target)
        || cx.class_identity(&cd.fqn).eq_ignore_ascii_case(&cx.class_identity(target))
    {
        return IsA::Yes;
    }
    match decl_is_a(cx, file, cd, target, &|sub, sup| read.is_a(sub, sup)) {
        IsA::No if cx.class_identity(target) == "stringable" => {
            match cx.held_method(file, cd, "__toString") {
                Ok(Some(_)) => IsA::Yes,
                Ok(None) => IsA::No,
                Err(_) => IsA::Unknown,
            }
        }
        verdict => verdict,
    }
}

/// [`candidate_is_a`] as a failed guard reads it (issue #1167): a name the
/// `class_alias` fold left ambiguous may bind to this very class, so a `No` on a
/// candidate the name may be is `Unknown`, the reflexive half of the rule the
/// supertype walk applies to the classes it enumerates ([`Cx::supertype_walk`]). A
/// positive guard keeps [`candidate_is_a`]: there an `Unknown` admits a candidate,
/// which would let an unresolved alias make the lane louder.
fn excluded_candidate_is_a(read: &GuardReader, file: usize, cd: &ClassDecl, target: &str) -> IsA {
    match candidate_is_a(read, file, cd, target) {
        IsA::No
            if read
                .cx
                .index
                .alias_candidates(target.trim_start_matches('\\'))
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&cd.fqn)) =>
        {
            IsA::Unknown
        }
        verdict => verdict,
    }
}

/// The strongest stratum among the guards that provably exclude a candidate, or
/// `None` when every guard may hold on it (an `Unknown` is-a admits).
fn excluded_by(guards: &[ArmGuard], is_a: impl Fn(&str) -> IsA) -> Option<Stratum> {
    let mut by: Option<Stratum> = None;
    for g in guards {
        if is_a(&g.fqn) == IsA::No {
            by = Some(match (by, g.stratum) {
                (Some(Stratum::Verified), _) | (_, Stratum::Verified) => Stratum::Verified,
                _ => Stratum::Asserted,
            });
        }
    }
    by
}

/// What the failed guards on an arm ([`LaneArm::excluded`]) establish about a class, or
/// about every candidate of an arm (issue #1167).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Exclusion {
    /// Some value may get past every failed guard.
    Stays,
    /// Every value is a class a failed guard named, at the strongest stratum that
    /// established it (the weakest over several candidates).
    Out(Stratum),
    /// None provably stays, and one may or may not be excluded: a guard on a
    /// `class_alias` name (which may not be declared when the test runs), or whose
    /// is-a verdict is otherwise `Unknown`. The arm may be dead, so nothing is claimed.
    Undecided,
}

/// [`Exclusion`] of one class, from its is-a verdict on each failed guard.
///
/// A guard on a name that reaches a project class only through `class_alias`
/// ([`Cx::class_name_only_aliased`]) never excludes with certainty: `instanceof`
/// never autoloads, so the test fails on the target's own instances whenever the
/// alias is not yet declared (a call in a branch not taken, after the guard, or in a
/// function never called). Its `Yes` is `Unknown`.
fn exclusion_of(cx: &Cx, excluded: &[ArmGuard], is_a: impl Fn(&str) -> IsA) -> Exclusion {
    let mut out: Option<Stratum> = None;
    let mut undecided = false;
    for g in excluded {
        match is_a(&g.fqn) {
            IsA::Yes if cx.class_name_only_aliased(&g.fqn) => undecided = true,
            IsA::Yes => {
                out = Some(match (out, g.stratum) {
                    (Some(Stratum::Verified), _) | (_, Stratum::Verified) => Stratum::Verified,
                    _ => Stratum::Asserted,
                });
            }
            IsA::Unknown => undecided = true,
            IsA::No => {}
        }
    }
    match out {
        Some(by) => Exclusion::Out(by),
        None if undecided => Exclusion::Undecided,
        None => Exclusion::Stays,
    }
}

/// [`Exclusion`] over a non-empty candidate set: `Out` only when every candidate is
/// excluded, `Stays` as soon as one provably gets past every failed guard.
fn candidates_excluded(
    read: &GuardReader,
    excluded: &[ArmGuard],
    candidates: &[(usize, &ClassDecl)],
) -> Exclusion {
    if excluded.is_empty() || candidates.is_empty() {
        return Exclusion::Stays;
    }
    let mut weakest = Stratum::Verified;
    let mut undecided = false;
    for (file, cd) in candidates {
        match exclusion_of(read.cx, excluded, |g| excluded_candidate_is_a(read, *file, cd, g)) {
            Exclusion::Stays => return Exclusion::Stays,
            Exclusion::Undecided => undecided = true,
            Exclusion::Out(by) => weakest = weakest.min(by),
        }
    }
    if undecided { Exclusion::Undecided } else { Exclusion::Out(weakest) }
}

/// The fate failed guards give an arm no positive guard excludes, and whether it rests
/// on a docblock's exclusion, or `None` when they leave it to [`unguarded_verdict`]
/// (issue #1167).
///
/// The candidates are the classes a value of the arm can be an instance of: the anchor
/// itself when it has instances of its own and may be every other conjunct, and its
/// descendants that may be every other conjunct. When every one is a class a failed
/// guard named, in a clear universe with a clear anchor (what [`read_guarded_arm`] asks
/// before an arm dies), no value reaches the site through the arm. An arm with no
/// candidate at all was never inhabited, and the failed guards change nothing about it.
fn unguarded_exclusion(
    read: &GuardReader,
    arm: &LaneArm,
    ladder: &mut dyn MemberLadder,
) -> Option<(ArmFate, bool)> {
    let cx = read.cx;
    if arm.excluded.is_empty() || !cx.dam.is_clear() {
        return None;
    }
    let (anchor, mut candidates) = guarded_candidates(read, arm)?;
    if let Some((file, cd)) = cx.find_class(anchor)
        && !(cd.is_interface || cd.is_abstract || cd.is_trait)
        && arm
            .conjuncts
            .iter()
            .filter(|c| !c.eq_ignore_ascii_case(anchor))
            .all(|c| candidate_is_a(read, file, cd, c) != IsA::No)
    {
        candidates.push((file, cd));
    }
    if !ladder.anchor_clear(cx, anchor) {
        return None;
    }
    match candidates_excluded(read, arm.excluded, &candidates) {
        Exclusion::Stays => None,
        Exclusion::Out(by) => Some((ArmFate::Dead, by == Stratum::Asserted)),
        Exclusion::Undecided => Some((ArmFate::Live(Held::Unknown), false)),
    }
}

/// Judge one arm of the declared-receiver lane against its guards (issue #1095).
///
/// The **declared type is its own witness**: a value spelled by the arm is admitted
/// when every guard may hold on some conjunct, and the arm is then read as before,
/// conjunct by conjunct over each one's whole descendant closure. Otherwise the
/// **anchor**, the first conjunct whose descendant set is closed, supplies the
/// candidates: its descendants that may be every other conjunct and every guard. None
/// admitted, in a clear universe, is [`ArmFate::Dead`]; a member some conjunct or
/// guard declares is held by every candidate; else each candidate is judged by its
/// full chain, so a member inherited from an intermediate class the guard excludes
/// still counts.
///
/// An arm the member is **absent** from still rests on a docblock when an `Asserted`
/// subtraction deleted an arm that may hold the member ([`LaneArm::deleted`], issue
/// #1107): the lying tag would have hidden it, so the verdict is `rests_on_assert`. A
/// member no deleted arm holds keeps the verdict as it was.
pub(crate) fn judge_arm(cx: &Cx, arm: &LaneArm, ladder: &mut dyn MemberLadder) -> ArmJudgement {
    let mut judged = judge_guarded_arm(cx, arm, ladder);
    if !judged.rests_on_assert
        && judged.fate == ArmFate::Live(Held::Absent)
        && arm.deleted.iter().any(|d| deleted_may_hold(cx, d, ladder))
    {
        judged.rests_on_assert = true;
    }
    judged
}

/// Whether a deleted arm type may hold the member the ladder asks about: a class-like
/// unless its chain provably lacks it (an undecided chain counts as holding), an
/// intersection when a conjunct may, a type that has no members at all never, and any
/// other object-ish spelling (`object`, `callable`, `mixed`) always.
fn deleted_may_hold(cx: &Cx, ty: &ContractTy, ladder: &mut dyn MemberLadder) -> bool {
    match ty {
        ContractTy::Class(f) | ContractTy::EnumCase { enum_fqn: f, .. } => {
            ladder.conjunct(cx, f) != Held::Absent
        }
        ContractTy::Inter(members) => members.iter().any(|m| deleted_may_hold(cx, m, ladder)),
        ContractTy::Never
        | ContractTy::Null
        | ContractTy::Base(_)
        | ContractTy::IntIn(_)
        | ContractTy::FloatIn(_)
        | ContractTy::StrWith(_)
        | ContractTy::StrOpaque
        | ContractTy::LitInt(_)
        | ContractTy::LitFloat(_)
        | ContractTy::LitStr(_)
        | ContractTy::LitBool(_)
        | ContractTy::ArrayAny { .. }
        | ContractTy::ListOf { .. }
        | ContractTy::MapOf { .. }
        | ContractTy::Shape { .. }
        | ContractTy::Resource { .. } => false,
        _ => true,
    }
}

/// The is-a reader of the guarded-arm reading (issue #1095): each verdict as arm deletion
/// reads it ([`Cx::deletion_verdict`]), remembering whether A11 demoted one. The reading
/// admits a candidate on an `Unknown`, so a demoted `No` admits a candidate the catalog
/// rules out at the pin and can turn a dead arm live: a reading that met a demoted verdict
/// proves nothing ([`judge_guarded_arm`]). A walk the demotion leaves alone (project
/// source only, or `Unknown` already) is read as it is.
pub(crate) struct GuardReader<'c, 'a> {
    pub(crate) cx: &'c Cx<'a>,
    demoted: Cell<bool>,
}

impl<'c, 'a> GuardReader<'c, 'a> {
    pub(crate) fn new(cx: &'c Cx<'a>) -> Self {
        Self { cx, demoted: Cell::new(false) }
    }

    /// `sub` is-a `sup` as arm deletion reads it, noting a demotion.
    pub(crate) fn is_a(&self, sub: &str, sup: &str) -> IsA {
        let walk = self.cx.supertype_walk(sub, sup);
        let verdict = self.cx.deletion_verdict(walk);
        if verdict != walk.verdict {
            self.demoted.set(true);
        }
        verdict
    }

    /// Whether a verdict read so far was demoted (A11).
    pub(crate) fn demoted(&self) -> bool {
        self.demoted.get()
    }
}

/// [`judge_arm`] for the guards alone: the exclusion and the ladder, before the record.
/// A reading that met a verdict A11 demoted is `Unknown` ([`GuardReader`]).
fn judge_guarded_arm(cx: &Cx, arm: &LaneArm, ladder: &mut dyn MemberLadder) -> ArmJudgement {
    let read = GuardReader::new(cx);
    let judged = read_guarded_arm(&read, arm, ladder);
    if read.demoted() {
        return ArmJudgement {
            fate: ArmFate::Live(Held::Unknown),
            display: judged.display,
            rests_on_assert: false,
        };
    }
    judged
}

/// [`judge_guarded_arm`] with its is-a walks read through `read`.
fn read_guarded_arm(
    read: &GuardReader,
    arm: &LaneArm,
    ladder: &mut dyn MemberLadder,
) -> ArmJudgement {
    let cx = read.cx;
    let display: Vec<String> = arm.conjuncts.iter().map(|c| conjunct_display(cx, c)).collect();
    let judged = |fate: ArmFate, rests_on_assert: bool| ArmJudgement {
        fate,
        display: display.join("&"),
        rests_on_assert,
    };
    // A failed guard on a class the arm itself may be: the arm may be dead (#1167).
    match exclusion_of(cx, arm.excluded, |g| conjuncts_is_a(read, &arm.conjuncts, g)) {
        Exclusion::Out(by) => return judged(ArmFate::Dead, by == Stratum::Asserted),
        Exclusion::Undecided => return judged(ArmFate::Live(Held::Unknown), false),
        Exclusion::Stays => {}
    }
    let declared_by = excluded_by(arm.guards, |g| conjuncts_is_a(read, &arm.conjuncts, g));
    let Some(anchor_excluded_by) = declared_by else {
        if let Some((fate, rests_on_assert)) = unguarded_exclusion(read, arm, ladder) {
            return judged(fate, rests_on_assert);
        }
        return judged(ArmFate::Live(unguarded_verdict(read, arm, ladder)), false);
    };
    // A minted class could be the guard class, so an exclusion proves nothing while the
    // dam stands. A11's skew is judged per verdict, by `read`.
    if !cx.dam.is_clear() {
        return judged(ArmFate::Live(Held::Unknown), false);
    }
    let Some((anchor, descendants)) = guarded_candidates(read, arm) else {
        return judged(ArmFate::Live(Held::Unknown), false);
    };
    if !ladder.anchor_clear(cx, anchor) {
        return judged(ArmFate::Live(Held::Unknown), false);
    }
    let mut rests_on_assert = anchor_excluded_by == Stratum::Asserted;
    let mut admitted: Vec<(usize, &ClassDecl)> = Vec::new();
    for (file, cd) in descendants {
        match excluded_by(arm.guards, |g| candidate_is_a(read, file, cd, g)) {
            None => admitted.push((file, cd)),
            Some(Stratum::Asserted) => rests_on_assert = true,
            Some(Stratum::Verified) => {}
        }
    }
    if admitted.is_empty() {
        return judged(ArmFate::Dead, rests_on_assert);
    }
    match candidates_excluded(read, arm.excluded, &admitted) {
        Exclusion::Out(by) => {
            return judged(ArmFate::Dead, rests_on_assert || by == Stratum::Asserted);
        }
        Exclusion::Undecided => return judged(ArmFate::Live(Held::Unknown), rests_on_assert),
        Exclusion::Stays => {}
    }
    let guard_names = arm.guards.iter().map(|g| g.fqn.as_str());
    if arm.conjuncts.iter().map(String::as_str).chain(guard_names).any(|n| ladder.declares(cx, n)) {
        return judged(ArmFate::Live(Held::Declared), rests_on_assert);
    }
    let mut fold: Option<Held> = None;
    for (file, cd) in admitted {
        if !ladder.speaks_for(cd) {
            continue;
        }
        let held = ladder.candidate(cx, file, cd);
        if held == Held::Unknown || fold.is_some_and(|f| f != held) {
            return judged(ArmFate::Live(Held::Unknown), rests_on_assert);
        }
        fold = Some(held);
    }
    judged(ArmFate::Live(fold.unwrap_or(Held::Unknown)), rests_on_assert)
}

/// Whether an intersection of `conjuncts` is-a `guard` as the guarded-arm exclusion reads
/// it: `Yes` when some conjunct is, `No` when every conjunct provably is not, each walk read
/// through `read` (A11).
pub(crate) fn conjuncts_is_a(read: &GuardReader, conjuncts: &[String], guard: &str) -> IsA {
    let mut any_unknown = false;
    for c in conjuncts {
        match read.is_a(c, guard) {
            IsA::Yes => return IsA::Yes,
            IsA::Unknown => any_unknown = true,
            IsA::No => {}
        }
    }
    if any_unknown { IsA::Unknown } else { IsA::No }
}

/// The anchor of a guarded arm and its descendants that may be every other conjunct
/// (an `Unknown` is-a admits), or `None` when no conjunct's descendant set closes.
fn guarded_candidates<'a, 'n>(
    read: &GuardReader<'_, 'a>,
    arm: &'n LaneArm,
) -> Option<(&'n str, Vec<(usize, &'a ClassDecl)>)> {
    let cx = read.cx;
    for (i, anchor) in arm.conjuncts.iter().enumerate() {
        let descendants = match descendant_closure(cx, anchor) {
            DescendantClosure::Obstacle => continue,
            DescendantClosure::Immune => Vec::new(),
            DescendantClosure::Enumerated(ds) => ds,
        };
        let others = || arm.conjuncts.iter().enumerate().filter(move |(j, _)| *j != i);
        let inhabitants = descendants
            .into_iter()
            .filter(|(file, cd)| {
                others().all(|(_, c)| candidate_is_a(read, *file, cd, c) != IsA::No)
            })
            .collect();
        return Some((anchor, inhabitants));
    }
    None
}

/// An arm the guards do not exclude, read conjunct by conjunct as the unguarded lane
/// reads it: member lookup over an intersection is the union of its conjuncts (issue
/// #234), so one that declares the member is enough, and every conjunct must close
/// for absence. A conjunct no project file declares (a builtin interface) has no
/// closure to read: it is passed over when the arm has a project inhabitant whose
/// own chain speaks for it, and makes the arm `Unknown` otherwise.
fn unguarded_verdict(read: &GuardReader, arm: &LaneArm, ladder: &mut dyn MemberLadder) -> Held {
    let cx = read.cx;
    let mut opaque = false;
    let mut declared = false;
    let mut magic = false;
    for c in &arm.conjuncts {
        if arm.conjuncts.len() > 1 && cx.class_absent(c) {
            opaque = true;
            continue;
        }
        match ladder.conjunct(cx, c) {
            Held::Unknown => return Held::Unknown,
            Held::Declared => declared = true,
            Held::Magic => magic = true,
            Held::Absent => {}
        }
    }
    if declared {
        return Held::Declared;
    }
    if opaque && !has_project_inhabitant(read, arm) {
        return Held::Unknown;
    }
    if magic { Held::Magic } else { Held::Absent }
}

/// Whether some project declaration inhabits every conjunct of `arm` (an `Unknown`
/// is-a counts), read off the first project conjunct's closed descendant set.
fn has_project_inhabitant(read: &GuardReader, arm: &LaneArm) -> bool {
    let unguarded =
        LaneArm { conjuncts: arm.conjuncts.clone(), guards: &[], excluded: &[], deleted: &[] };
    guarded_candidates(read, &unguarded).is_some_and(|(_, inhabitants)| !inhabitants.is_empty())
}

/// The method questions of [`judge_arm`]: `method` under the `magic` fallback.
struct MethodLadder<'f, 'm> {
    folder: &'f mut dyn Folder,
    method: &'m str,
    magic: Option<&'m str>,
}

impl MemberLadder for MethodLadder<'_, '_> {
    fn conjunct(&mut self, cx: &Cx, fqn: &str) -> Held {
        arm_member_verdict(cx, self.folder, fqn, self.method, self.magic)
    }
    fn declares(&mut self, cx: &Cx, fqn: &str) -> bool {
        named_verdict(cx, self.folder, fqn, self.method, self.magic) == Held::Declared
    }
    fn anchor_clear(&mut self, cx: &Cx, fqn: &str) -> bool {
        named_verdict(cx, self.folder, fqn, self.method, self.magic) != Held::Unknown
    }
    fn candidate(&mut self, cx: &Cx, file: usize, cd: &ClassDecl) -> Held {
        descendant_verdict(cx, self.folder, file, cd, self.method, self.magic)
    }
    fn speaks_for(&self, cd: &ClassDecl) -> bool {
        instances_count(cd, self.magic)
    }
}

/// Whether a descendant candidate's own chain verdict is read. Under `method_exists`
/// (no magic fallback) an abstract class or an interface below the anchor is passed
/// over (issue #1103's review): it has no instances of its own, every concrete class
/// that is-a it is a candidate in its own right, and its interface leg, which can reach
/// a builtin interface the walk cannot enumerate, would otherwise leave the whole arm
/// `Unknown`. The call lanes keep reading every candidate, as before.
fn instances_count(cd: &ClassDecl, magic: Option<&str>) -> bool {
    magic.is_some() || !(cd.is_abstract || cd.is_interface)
}

/// The runtime type name of an arm no inhabitant of which is an object (issue #1289), as
/// the engine spells it in `Call to a member function m() on <type>`, or `None` for an arm
/// that may hold one. A `resource` arm is `None`: PHP 8 turned most handles into objects
/// while docblocks kept the word ([`ContractTy::Resource`]).
fn non_object_word(ty: &ContractTy) -> Option<&'static str> {
    match ty {
        ContractTy::Null => Some("null"),
        ContractTy::Base(Base::Int) | ContractTy::IntIn(_) | ContractTy::LitInt(_) => Some("int"),
        ContractTy::Base(Base::Float) | ContractTy::FloatIn(_) | ContractTy::LitFloat(_) => {
            Some("float")
        }
        ContractTy::Base(Base::String)
        | ContractTy::StrWith(_)
        | ContractTy::StrOpaque
        | ContractTy::LitStr(_) => Some("string"),
        ContractTy::Base(Base::Bool) => Some("bool"),
        ContractTy::LitBool(true) => Some("true"),
        ContractTy::LitBool(false) => Some("false"),
        ContractTy::ArrayAny { .. }
        | ContractTy::ListOf { .. }
        | ContractTy::MapOf { .. }
        | ContractTy::Shape { .. } => Some("array"),
        _ => None,
    }
}

/// A receiver lane split for the "every arm fails" fold (issue #1289).
struct SplitLane<'s> {
    /// The arms the class ladder judges.
    classes: Vec<LaneArm<'s>>,
    /// The runtime type names of the arms that are never an object, once each, in lane
    /// order. A method call on any of them raises an `Error`.
    non_objects: Vec<&'static str>,
}

/// Split `arms` into class arms and non-object arms, or `None` when some arm passes or
/// cannot be read (silence).
///
/// Under `?->` a `null` arm passes, so it refuses the lane, and so does a null the lane
/// does not spell ([`off_lane_types`]); a scalar or array arm fails all the same.
/// A lane of class arms alone keeps the `?->` exclusion of ADR-0049's leg (l), as before.
fn split_lane<'s>(cx: &Cx, arms: &'s [ContractArm], nullsafe: bool) -> Option<SplitLane<'s>> {
    if nullsafe && off_lane_types(arms).any(|ty| *ty == ContractTy::Null) {
        return None;
    }
    let oracle = ProjectIsa { cx };
    let mut split = SplitLane { classes: Vec::new(), non_objects: Vec::new() };
    for a in arms {
        match non_object_word(&a.ty) {
            Some("null") if nullsafe => return None,
            Some(word) if split.non_objects.contains(&word) => {}
            Some(word) => split.non_objects.push(word),
            None => split.classes.push(lane_arm(cx, &oracle, a)?),
        }
    }
    (!nullsafe || !split.non_objects.is_empty()).then_some(split)
}

/// The types a value of the receiver may have beside the lane's own arms, on a docblock's
/// word alone: an arm an `Asserted` subtraction deleted, and a native arm the lane does
/// not spell ([`ContractArm::unspelled`]).
fn off_lane_types(arms: &[ContractArm]) -> impl Iterator<Item = &ContractTy> {
    arms.iter().flat_map(|a| a.asserted_deleted.iter().chain(&a.unspelled))
}

/// Judge one `$var->method()` against the receiver's narrowed contract-arm lane and emit
/// a finding iff **every** arm the guards leave alive fails: a class arm that provably
/// lacks the method under the ADR-0049 §8 ladder, or an arm that is never an object
/// (issue #1289). Any other verdict on any live arm is silence.
///
/// With a class arm in the lane the claim is an undefined method, and the id is
/// [`declared_receiver_id`]'s call (A13 routing, see above). With none it is
/// [`check_non_object_lane`]'s.
pub(crate) fn check_phpdoc_undefined_method(
    cx: &Cx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    store: &Store,
    poisoned: bool,
    out: &mut Vec<Diagnostic>,
) {
    if poisoned {
        return;
    }
    let Some((var, method, nullsafe)) = phpdoc_undefined_method_receiver(call) else {
        return;
    };
    // Disjointness with S2: an exact receiver is S2's, never S6's.
    if store.is_exact(var) {
        return;
    }
    // Guard-respect leg (issue #1289): a held `is_callable([$var, 'm'])` vouched the call
    // for this binding, whatever the lane says of it.
    if store.vouches_var_method(var, method) {
        return;
    }
    // The narrowed declared-type arm lane (N4's accessor). No lane ⇒ nothing
    // declared to close over.
    let Some(arms) = store.contract_arms(var) else {
        return;
    };
    let Some(lane) = split_lane(cx, arms, nullsafe) else {
        return;
    };
    if lane.classes.is_empty() {
        check_non_object_lane(cx, call, arms, &lane.non_objects, nullsafe, out);
        return;
    }
    // A9 (monkey-patch) + A2ii: without a live sidecar, or with a
    // runtime-redefinition extension loaded, the id is silent.
    if !folder.absence_family_available() {
        return;
    }
    let mut ladder = MethodLadder { folder, method, magic: CALL_FALLBACK };
    let Some(absence) = lane_lacks_member(cx, &lane.classes, &mut ladder, true) else {
        return;
    };
    // The claim is "every arm fails", so a type a docblock alone keeps off the lane and
    // that may hold the method makes it rest on that docblock.
    let off_lane_holds = off_lane_types(arms).any(|ty| deleted_may_hold(cx, ty, &mut ladder));
    // A13: minimum over the participating (post-narrowing) arms, computed
    // here so it can never drift from the arms the claim rests on; a dead arm or a
    // candidate only a positive `@phpstan-assert` excluded leaves the claim resting
    // on that docblock.
    let id = if absence.rests_on_assert || off_lane_holds {
        PHPDOC_UNDEFINED_METHOD_ID
    } else {
        declared_receiver_id(arms)
    };

    let classes = absence.arms.join("|");
    let (narrowed, tail) = if lane.non_objects.is_empty() {
        (classes.clone(), String::new())
    } else {
        let others = lane.non_objects.join("|");
        let tail = format!("; {OTHER_ARMS_FAIL} (Call to a member function on {others})");
        (format!("{classes}|{others}"), tail)
    };
    let message = format!(
        "call to undefined method {classes}::{method}() — declared receiver ${var} narrowed to {{{narrowed}}}, \
         hierarchy and descendants fully enumerated, no __call, no @method/@property/@mixin{tail}"
    );
    push_receiver_finding(cx, call, id, message, out);
}

/// The clause that opens the tail of a finding whose lane mixes class arms with others.
const OTHER_ARMS_FAIL: &str = "every other arm is an Error";

/// The clause a [`check_non_object_lane`] finding carries.
const NO_OBJECT_ARM: &str = "no object arm left in its declared type";

/// The finding for a lane with no class arm at all (`?int $v; $v->m()`, issue #1289):
/// `call.on-non-object`, whose premise is `Verified` alone (ADR-0052 §5), so any
/// `Asserted` arm, and any type a docblock keeps off the lane that may be an object, is
/// silence. A lane of `null` alone is
/// [`CALL_ON_NULL_ID`]'s, which reads the value lane.
fn check_non_object_lane(
    cx: &Cx,
    call: &CallExpr,
    arms: &[ContractArm],
    non_objects: &[&str],
    nullsafe: bool,
    out: &mut Vec<Diagnostic>,
) {
    let Some((var, method, _)) = phpdoc_undefined_method_receiver(call) else { return };
    if non_objects.is_empty()
        || non_objects == ["null"]
        || arms.iter().any(|a| a.stratum != Stratum::Verified)
        || off_lane_types(arms).any(|ty| non_object_word(ty).is_none())
    {
        return;
    }
    let op = if nullsafe { "?->" } else { "->" };
    let ty = non_objects.join("|");
    let message = format!(
        "method call ${var}{op}{method}() — ${var} is proven {ty} on this path, {NO_OBJECT_ARM} — \
         proven Error (Call to a member function on {ty})"
    );
    push_receiver_finding(cx, call, CALL_ON_NON_OBJECT_ID, message, out);
}

/// Emit one declared-receiver finding at the call's position.
fn push_receiver_finding(
    cx: &Cx,
    call: &CallExpr,
    id: &'static str,
    message: String,
    out: &mut Vec<Diagnostic>,
) {
    let pos = cx.tree().position(call.span.start);
    out.push(Diagnostic {
        id,
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        message,
        facet: None,
        fix: None,
    });
}

/// Drop a non-class-arm finding of this lane where the value lane already reported the
/// same call (issue #1289): `call.on-null` or `call.on-non-object`, from the scope's own
/// walk or from a binding descent out of any file, names the receiver's value and says
/// the same `Error`. One site gets one finding, and the more specific one stays.
///
/// Read off the finished findings because a descent's finding lands in its caller's
/// block; the clause in the message is the lane's mark, since a persisted finding carries
/// nothing else to tell the two emitters apart.
pub(crate) fn drop_doubled_receiver_findings(out: &mut Vec<Diagnostic>) {
    let folded = |d: &Diagnostic| match d.id {
        CALL_ON_NON_OBJECT_ID => d.message.contains(NO_OBJECT_ARM),
        CALL_UNDEFINED_METHOD_ID | PHPDOC_UNDEFINED_METHOD_ID => {
            d.message.contains(OTHER_ARMS_FAIL)
        }
        _ => false,
    };
    if !out.iter().any(&folded) {
        return;
    }
    let by_value: HashSet<(String, u32, u32)> = out
        .iter()
        .filter(|d| matches!(d.id, CALL_ON_NULL_ID | CALL_ON_NON_OBJECT_ID) && !folded(d))
        .map(|d| (d.path.clone(), d.line, d.column))
        .collect();
    out.retain(|d| !folded(d) || !by_value.contains(&(d.path.clone(), d.line, d.column)));
}

/// What [`lane_lacks_member`] proved: the display names of the live arms, and
/// whether any judged arm rests on an `Asserted` guard.
pub(crate) struct LaneAbsence {
    pub(crate) arms: Vec<String>,
    pub(crate) rests_on_assert: bool,
}

/// The live arms of `lane` when **every** arm the guards leave alive provably lacks
/// the member and at least one is alive, or `None` (issue #1095). A dead arm drops out
/// of the union; any other verdict on a live arm — declared, the magic fallback, a
/// leg that couldn't close — is silence.
///
/// The one ladder both readers of the declared-receiver method lane share: the
/// finding ([`check_phpdoc_undefined_method`]) and the `method_exists`/`is_callable`
/// fold ([`declared_receiver_lacks_method`]), so a guard is dead exactly where the
/// lane would have reported inside it.
///
/// `read_record` says whether the verdict reads [`LaneArm::deleted`] (a finding does; a
/// "the method is absent" fold does not).
pub(crate) fn lane_lacks_member(
    cx: &Cx,
    lane: &[LaneArm],
    ladder: &mut dyn MemberLadder,
    read_record: bool,
) -> Option<LaneAbsence> {
    let mut absence = LaneAbsence { arms: Vec::with_capacity(lane.len()), rests_on_assert: false };
    for arm in lane {
        let judged = if read_record {
            judge_arm(cx, arm, ladder)
        } else {
            judge_guarded_arm(cx, arm, ladder)
        };
        match judged.fate {
            ArmFate::Dead => {}
            ArmFate::Live(Held::Absent) => absence.arms.push(judged.display),
            ArmFate::Live(_) => return None,
        }
        absence.rests_on_assert |= judged.rests_on_assert;
    }
    (!absence.arms.is_empty()).then_some(absence)
}

/// Whether the declared-receiver lane of `$var` **proves** `method` absent, under the
/// ladder [`check_phpdoc_undefined_method`] reports with, restricted to a lane that
/// reports on the proof layer: not poisoned, not an exact receiver (that is the exact
/// lane's), a non-empty narrowed lane every arm of which is `Verified`, a lane the
/// declared-receiver reading admits, a verdict no `@phpstan-assert` guard carries, and
/// a live absence family.
///
/// A `method_exists($var, 'm')` or `is_callable([$var, 'm'])` over such a receiver is
/// provably false (issue #930), so the body it guards is dead. `magic` is the fallback
/// the predicate honours: `None` for `method_exists`, which a `__call` never makes true,
/// so a chain holding only `__call` lacks the method for it; [`CALL_FALLBACK`] for
/// `is_callable`, which a `__call` does make true.
///
/// A non-object arm answers neither predicate with true (issue #1289): `is_callable`
/// returns false on it and `method_exists` throws a `TypeError`, so the body is dead for
/// it too. A `string` arm is the exception, since it may name a class that has the method.
pub(crate) fn declared_receiver_lacks_method(
    cx: &Cx,
    folder: &mut dyn Folder,
    store: &Store,
    poisoned: bool,
    var: &str,
    method: &str,
    magic: Option<&str>,
) -> bool {
    if poisoned || store.is_exact(var) {
        return false;
    }
    let Some(arms) = store.contract_arms(var) else { return false };
    if arms.iter().any(|a| a.stratum != Stratum::Verified) {
        return false;
    }
    let Some(lane) = split_lane(cx, arms, false) else { return false };
    if lane.non_objects.contains(&"string") {
        return false;
    }
    let fails = |ty: &ContractTy| non_object_word(ty).is_some_and(|w| w != "string");
    if lane.classes.is_empty() {
        return !lane.non_objects.is_empty() && off_lane_types(arms).all(fails);
    }
    if !folder.absence_family_available() {
        return false;
    }
    let mut ladder = MethodLadder { folder, method, magic };
    lane_lacks_member(cx, &lane.classes, &mut ladder, false).is_some_and(|a| !a.rests_on_assert)
        && off_lane_types(arms).all(|ty| {
            fails(ty) || (non_object_word(ty).is_none() && !deleted_may_hold(cx, ty, &mut ladder))
        })
}

/// Which arms of `arms` a `method_exists($var, 'm')` test proves no value of `$var`
/// reaches on the side where the call returned `holds` (issue #981), by the verdict of
/// the lane's ladder on each arm alone ([`judge_arm`], no magic fallback: a `__call`
/// never makes `method_exists` true).
///
/// Where the call held, an arm every inhabitant of which lacks `m` (`Absent`) cannot be
/// here; where it failed, an arm every inhabitant of which declares `m` (`Declared`)
/// cannot. A `Dead` arm, one the guards admit nothing of, is deleted on both sides. Any
/// other arm stays: an undecided verdict, a value that may not be an object (a scalar,
/// a `null`, a class-string), an arm the lane cannot read, and a verdict that rests on
/// a class only a `@phpstan-assert` excluded, which a native test must not turn into a
/// deletion. The caller checks the absence family and the receiver's exactness.
pub(crate) fn method_exists_dead_arms(
    cx: &Cx,
    folder: &mut dyn Folder,
    arms: &[ContractArm],
    method: &str,
    holds: bool,
) -> Vec<bool> {
    let oracle = ProjectIsa { cx };
    let mut ladder = MethodLadder { folder, method, magic: None };
    arms.iter()
        .map(|a| {
            let Some(arm) = lane_arm(cx, &oracle, a) else { return false };
            // The record routes a finding; "this arm lacks the method" is a fact about its
            // own chain, so the dead-arm decision ignores it.
            let judged = judge_guarded_arm(cx, &arm, &mut ladder);
            if judged.rests_on_assert {
                return false;
            }
            match judged.fate {
                ArmFate::Dead => true,
                ArmFate::Live(Held::Absent) => holds,
                ArmFate::Live(Held::Declared) => !holds,
                ArmFate::Live(Held::Magic | Held::Unknown) => false,
            }
        })
        .collect()
}

/// The declared-receiver lane's id for a narrowed arm lane (ADR-0049 A13):
/// proof-layer [`CALL_UNDEFINED_METHOD_ID`] when EVERY arm is `Verified`
/// (native, PHP-enforced), contract-layer [`PHPDOC_UNDEFINED_METHOD_ID`] as
/// soon as one arm is `Asserted`. [`Stratum::min`] folded over the lane —
/// ADR-0052 N2's rule, order-independent (ADR-0048). An `Asserted` arm never
/// launders into `Verified` upstream ([`refine_declared_arms`]).
///
/// [`refine_declared_arms`]: crate::refine_declared_arms
fn declared_receiver_id(arms: &[ContractArm]) -> &'static str {
    let min = arms.iter().fold(Stratum::Verified, |acc, a| acc.min(a.stratum));
    match min {
        Stratum::Verified => CALL_UNDEFINED_METHOD_ID,
        Stratum::Asserted => PHPDOC_UNDEFINED_METHOD_ID,
    }
}
