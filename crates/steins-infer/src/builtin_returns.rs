//! Builtin return facts (ADR-0056 R1): the reflected envelope seeds the value
//! domain and a curated row refines strictly within it. The admission gate is
//! factored into pure functions so every leg is unit-testable without a sidecar;
//! the declared-return floor (ADR-0069) and the shape-builtin rows live here too.

// The resource family lives in `resource`; these keep the paths its callers import.
pub(crate) use crate::resource::{
    ResourceEffects, apply_resource_effects, bind_produced_places, escape_mentioned_resources,
    proven_resource_state, resource_call_effects, socket_pair_places, store_holds_resource,
};

use std::collections::{HashMap, HashSet};

use steins_contract::{ContractTy, normalize};
use steins_domain::{Base, Certainty, Fact, Refinement, ShapeFact, Key as VKey, Val};
use steins_syntax::ArgValue;

use crate::by_value::value_stratum;
use crate::cx::Cx;
use crate::dispatch::BuiltinCallee;
use crate::env::{ContractArm, HeapRes, Known, Store, Stratum, array_literal_fact, singleton_fact};
use crate::refine::{flatten_arms, refine_declared_arms, seed_shape_fact};
use crate::remembered::{self, Lanes};
use crate::resource::{builtin_resource_arms, resource_fold_return_fact};
use crate::fold::Folder;
use crate::shape_projection::{
    shape_projection_fact, witnessed_family_fact, witnessed_projection_fact,
};
use crate::transfers::{arg_dispatch_return_fact, declared_arm_known, transfer_arg_known};

// ---------------------------------------------------------------------------
// Builtin return facts (ADR-0056 R1): the reflected envelope seeds the value
// domain; a curated row refines strictly within it. The admission gate of §2 is
// factored into pure functions so every leg is unit-testable without a sidecar.
// ---------------------------------------------------------------------------

/// Combine a reflected return-type string with an optional curated refinement
/// into the value-domain [`Fact`] to seed (ADR-0056 §1–2), or `None` when nothing
/// representable can be seeded.
///
/// * The **reflected envelope** is `return_type` lowered to a single-base fact
///   (`bool`, `int`, `string`, `float`, or their `?T` nullable form). A multi-base
///   union, a non-scalar, or `mixed` is not representable as one [`Fact`] and
///   yields `None` — the union case belongs to the contract-lane arms (§4).
/// * A **curated refinement** (a phpdoc type string like `int<0, max>`) is
///   admitted only when `minor_matches_pin` holds (the A11 pin, §2), it lowers to
///   the SAME base as the envelope, AND the envelope extensionally subsumes it
///   ([`normalize::subsumes`] `== Yes`). Otherwise the envelope stands alone.
///   Curation may narrow within the envelope; it may never widen or cross bases.
pub(crate) fn admit_return_fact(return_type: &str, curated: Option<&str>, minor_matches_pin: bool) -> Option<Fact> {
    let envelope_ty = steins_contract::lower_str(return_type)?;
    let envelope = envelope_fact(&envelope_ty)?;
    // No curated row, or the minor pin fails: the envelope stands alone.
    let Some(curated) = curated.filter(|_| minor_matches_pin) else {
        return Some(envelope);
    };
    // The curated refinement must lower, be extensionally subsumed by the
    // envelope (curated ⊆ reflected, the §1.2 subset check), and share the
    // envelope's base. Any failure keeps the envelope alone (never widens).
    let refined = steins_contract::lower_str(curated).and_then(|cty| {
        if normalize::subsumes(&envelope_ty, &cty).is_yes() {
            contractty_to_fact(&cty).filter(|f| fact_base(f) == fact_base(&envelope))
        } else {
            None
        }
    });
    Some(refined.unwrap_or(envelope))
}

/// The scalar base of a [`General`]/[`Refined`] fact (`None` for the finite
/// layers, which the return-fact path never produces).
///
/// [`General`]: Fact::General
/// [`Refined`]: Fact::Refined
fn fact_base(f: &Fact) -> Option<Base> {
    match f {
        Fact::General { base, .. } | Fact::Refined { base, .. } => Some(*base),
        // A union has no single base — that is what it is for.
        Fact::Union { .. } => None,
        // The array stratum has no scalar base.
        Fact::Singleton(_) | Fact::OneOf(_) | Fact::Shape { .. } => None,
    }
}

/// Lower a reflected envelope [`ContractTy`] to the single-base value-domain
/// [`Fact`] it seeds, or `None` when not a single representable scalar base: a
/// bare `Base(b)` → `General{b}`, a two-member `?T` union → `General{b, nullable}`.
/// Everything else (multi-base unions, non-scalars, `mixed`) yields `None`.
pub(crate) fn envelope_fact(ty: &ContractTy) -> Option<Fact> {
    match ty {
        ContractTy::Base(b) => Some(Fact::General { base: *b, nullable: false }),
        // **Still the nullable pair only, and now that is a decision** (issue
        // #339). Generalising `Fact::Union` here was tried and reverted: the
        // reflected declaration is coarse by construction (`abs` declares
        // `int|float`), while ADR-0069's curated floor carries the sharp row
        // (`int<1, max>|0|float`). The envelope rung sits ABOVE the floor, so a
        // wider envelope *shadows* the sharper row — 13 nsrt rows regressed from
        // `int<0, max>|float` to `int|float` on exactly that path. Widening waits
        // on whether the floor may refine *within* a union envelope (ADR-0061 §2's
        // question for the type rung), its own decision.
        ContractTy::Union(members) if members.len() == 2 && members.iter().any(|m| matches!(m, ContractTy::Null)) => {
            let base = members.iter().find_map(|m| match m {
                ContractTy::Base(b) => Some(*b),
                _ => None,
            })?;
            Some(Fact::General { base, nullable: true })
        }
        _ => None,
    }
}

/// Fold a declared union's members into one [`Fact`] through the domain's join
/// (issue #339), or `None` if any member does not lift.
///
/// `null` is not a member here but a flag: it lowers to `Fact::Singleton(Null)`
/// and the join folds it into `nullable` on the way, which is the same thing the
/// old two-member special case did by hand.
fn union_envelope(members: &[ContractTy]) -> Option<Fact> {
    let mut acc: Option<Fact> = None;
    for m in members {
        let f = match m {
            ContractTy::Null => Fact::Singleton(Val::Null),
            ContractTy::Base(b) => Fact::General { base: *b, nullable: false },
            ContractTy::IntIn(r) => Fact::refined(Base::Int, Refinement::Int(*r), false),
            // No float refinement in the lattice: the honest member is `float`.
            ContractTy::FloatIn(_) => Fact::General { base: Base::Float, nullable: false },
            ContractTy::StrWith(p) => Fact::refined(Base::String, Refinement::Str(*p), false),
            // Anything else — a class, a shape, a callable, a nested union —
            // is not a scalar arm, so the union has no fact form.
            _ => return None,
        };
        acc = Some(match acc {
            None => f,
            Some(prev) => prev.join(&f)?,
        });
    }
    acc
}

/// Lower a curated refinement [`ContractTy`] to a value-domain [`Fact`] (ADR-0056
/// §1.2), or `None` when not a scalar refinement the domain carries: the base
/// layer, the two Refined refinements (`int<lo, hi>`, string predicates), and a
/// two-member `?T` nullable wrapper. Unions past the nullable pair, and
/// non-scalars, yield `None` — the envelope stands alone.
fn contractty_to_fact(ty: &ContractTy) -> Option<Fact> {
    match ty {
        ContractTy::Base(b) => Some(Fact::General { base: *b, nullable: false }),
        ContractTy::IntIn(r) => Some(Fact::refined(Base::Int, Refinement::Int(*r), false)),
        ContractTy::FloatIn(_) => Some(Fact::General { base: Base::Float, nullable: false }),
        ContractTy::StrWith(p) => Some(Fact::refined(Base::String, Refinement::Str(*p), false)),
        // An all-`StrWith` intersection is one predicate set (issue #240), folded
        // by `steins_contract::inter_str_preds` — the same fold
        // `steins_contract::to_fact` and the arm speller read, never a second one
        // here. Every other `Inter` still returns `None`: the honest floor.
        ContractTy::Inter(members) => steins_contract::inter_str_preds(members)
            .map(|p| Fact::refined(Base::String, Refinement::Str(p), false)),
        // Any scalar union (issue #339), by the same fold the envelope path uses
        // — the nullable pair is now just its two-member case.
        ContractTy::Union(members) => union_envelope(members),
        _ => None,
    }
}

/// Add null admissibility to a single-base fact (the `?T` curated wrapper). `None`
/// for a finite fact (never produced here).
pub(crate) fn fact_with_null(f: &Fact) -> Option<Fact> {
    match f {
        Fact::General { base, .. } => Some(Fact::General { base: *base, nullable: true }),
        Fact::Refined { base, refinement, .. } => Some(Fact::refined(*base, *refinement, true)),
        Fact::Union { arms, .. } => Fact::union(arms.clone(), true),
        // The curated `?T` wrapper is a scalar path; a shape fact refuses
        // rather than acquiring nullability here.
        Fact::Singleton(_) | Fact::OneOf(_) | Fact::Shape { .. } => None,
    }
}

/// The value-domain fact to seed for a call to builtin `name` at a call site
/// (ADR-0056 R1), or `None` when no fact may be seeded. The call must resolve
/// **uniquely to the builtin**: any project user function sharing the simple name
/// shadows (or makes ambiguous) the builtin, so — exactly as [`Cx::try_fold`]
/// does — a simple-name collision refuses (conservative, never an FP). The fact
/// itself, and the sidecar/monkey-patch/pin gating, come from
/// [`Folder::builtin_return_fact`].
pub(crate) fn builtin_call_return_fact(cx: &Cx, folder: &mut dyn Folder, name: &str) -> Option<Fact> {
    if cx.index.has_simple_function(name) {
        return None;
    }
    folder.builtin_return_fact(name)
}

/// The `Known::bound` provenance a floor-seeded fact carries. A constant rather
/// than a literal at each site because two rungs stamp it and a reader comparing
/// them must see one string.
pub(crate) const CATALOG_FLOOR: &str = "declared in the builtin catalog, unverified";

/// The **declared-return floor** (ADR-0069, issues #73/#79): the bottom rung of the
/// return ladder, seeded from `steins_catalog::declared_return` as a declared-contract
/// **arm list**, every arm `Asserted`.
///
/// It fires exactly where [`builtin_call_return_fact`] yielded `None` for this
/// name — which is *per name*, not per run. `--no-php` (and the browser before
/// php-wasm loads) is only the total case; with a live engine the floor still
/// speaks where that engine is **silent** about a name: an extension the analyzing
/// PHP does not load, a builtin with no declared return type. Where the engine
/// answers, the caller never reaches here, so a static row can never outvote the
/// real thing — the consuming engine may not be the pinned one.
///
/// Three gates, and each is the same gate an existing rung already applies:
///
/// 1. **Project shadow wins** — `has_simple_function` refuses exactly as
///    [`builtin_call_return_fact`] does: a project function of the same simple name
///    shadows (or makes ambiguous) the builtin, and the project's own definition is
///    the better answer.
/// 2. **Version discipline** ([`floor_target_admits`]) — the A11-shaped target gate.
/// 3. **The lowering is the declared-return lowering** — `lower_str` →
///    [`flatten_arms`] → [`refine_declared_arms`] against an empty native list,
///    which is byte for byte the path a project function's `@return` takes at a call
///    site ([`fn_return_arms`], issue #60). One lowering, two provenances
///    (ADR-0069 §2). Issue #79 replaced the #73 `envelope_fact` rung with this one
///    rather than stacking a second: a bare base is a trivial arm set, so the
///    envelope case is subsumed, and a `string|false` row now seeds the same way.
///
/// The stratum is not returned: `refine_declared_arms` over an empty native list
/// marks every arm `Asserted`, and the proof layer's all-Verified premise rule then
/// keeps the fact out of every finding by construction. The absence family never
/// comes here at all — existence is a boot-surface fact, and this table answers only
/// about return types.
///
/// [`fn_return_arms`]: crate::fn_return_arms
pub(crate) fn builtin_return_floor(cx: &Cx, name: &str) -> Option<Vec<ContractArm>> {
    if cx.index.has_simple_function(name) {
        return None;
    }
    if !floor_target_admits(name, cx.php_target) {
        return None;
    }
    let declared = steins_catalog::declared_return(name)?;
    let arms = flatten_arms(steins_contract::lower_str(declared)?);
    // The resolver is the **identity** ([`catalog_class`]), a claim worth stating
    // now that mining admits class rows (`imageloadfont` = `GdFont`).
    //
    // `refine_declared_arms`' resolver exists to turn a *relative* class name in a
    // project docblock into an FQN against the declaring namespace. A functionMap
    // row has no declaring namespace: every class it names is a global builtin FQN
    // as PHP resolves it (`GdFont`, `CurlHandle`, already-qualified `ast\Node`).
    // Running a project namespace resolver over those would MANGLE them (`GdFont`
    // inside `namespace App;` would become `App\GdFont`), so identity is the only
    // correct resolver, matching the generation-time countersign. Same argument
    // for a class inside an array row's element type.
    refine_declared_arms(&[], arms, &catalog_class)
}

/// The builtins whose second parameter, `$return`, turns "print it and report success"
/// into "return it as a string", and what a literal `true` there leaves of the declared
/// floor. Run on PHP 8.5.11 against their failure modes:
///
/// ```text
/// call                              declared floor   with a literal `true`
/// --------------------------------- ---------------- -------------------------------
/// print_r($v, true)                 string|true      string  (resources, objects too)
/// var_export($v, true)              string|null      string  (NAN, resources: a string)
/// highlight_string($s, true)        string|bool      string  (garbage input: a string)
/// highlight_file($f, true)          string|bool      string|false (a missing file: false)
/// ```
const RETURN_STRING_BUILTINS: [&str; 3] = ["print_r", "var_export", "highlight_string"];

/// [`builtin_return_floor`] for one call: the declared floor, narrowed where the call
/// passes a literal `true` as `$return` (table above). The declaration is per name, but
/// those builtins never answer `null` or `true` in that mode, so the floor's other arms
/// would convict a call PHP cannot make fail (#950: `return var_export($v, true)` from
/// `: string`). `highlight_file` keeps its `false` arm: it is the failure mode.
pub(crate) fn builtin_return_floor_for_call(
    cx: &Cx,
    name: &str,
    args: &[ArgValue],
) -> Option<Vec<ContractArm>> {
    let arms = builtin_return_floor(cx, name)?;
    if !matches!(args.get(1), Some(ArgValue::Bool(true))) {
        return Some(arms);
    }
    let stratum = arms.iter().fold(Stratum::Verified, |acc, a| acc.min(a.stratum));
    if RETURN_STRING_BUILTINS.iter().any(|b| b.eq_ignore_ascii_case(name)) {
        return Some(vec![ContractArm::new(ContractTy::Base(Base::String), stratum)]);
    }
    if name.eq_ignore_ascii_case("highlight_file") {
        return Some(vec![
            ContractArm::new(ContractTy::Base(Base::String), stratum),
            ContractArm::new(ContractTy::LitBool(false), stratum),
        ]);
    }
    Some(arms)
}

/// The resolver a catalog row's class names take: the identity, less the leading
/// `\` a row may spell, which lowering keeps for a namespace resolver to read
/// (issue #699) and a resolved arm never carries.
fn catalog_class(name: &str) -> String {
    name.trim_start_matches('\\').to_owned()
}

/// The declared-return floor's **method** half (issue #673): the contract arms a
/// builtin `class::method` call seeds, every arm `Asserted`.
///
/// It is the last rung of the method return ladder, reached only where the project
/// chain answered nothing (`resolve_builtin_callee` is that reading, and refuses if
/// any project class on the receiver's chain declares the name). The lowering is
/// [`builtin_return_floor`]'s, verbatim and for the same reasons — the same
/// `lower_str` → [`flatten_arms`] → [`refine_declared_arms`] path against an empty
/// native list, and the same **identity** class resolver, since a functionMap row
/// has no declaring namespace and every class it names is a global builtin FQN.
///
/// Three gates, and the first two are this rung's own:
///
/// 1. **Inheritance, walked here rather than stored in the table.** A row is keyed
///    where functionMap puts it, so a `SplFileObject` receiver finds
///    `SplFileInfo::getPath` only by walking upward. That walk is sound because PHP
///    enforces return covariance at class-declaration time — a child cannot widen
///    the parent's promise — so the declaring class's **native, non-`mixed`**
///    engine envelope is an upper bound on every override (ADR-0049 A16), which is
///    a membership-direction claim about the *result* and needs no exactness about
///    the receiver. The miner is what makes the envelope native: it admits no row
///    the engine declared nothing or `mixed` for, precisely because those bound no
///    descendant. The walk is [`builtin_class_supers`]' transitive closure,
///    breadth-first so the nearest row wins; an unknown class contributes no supers
///    and simply ends its branch (ADR-0043's FP-safe absence), and a **shadow key**
///    on the way up ends the walk with no answer at all — see
///    [`builtin_method_row`].
/// 2. **The static form constrains, the instance form does not.** PHP lets `$o->m()`
///    call a `static` method, so an instance call accepts either kind of row. `C::m()`
///    on an instance method is a PHP 8 `Error` unless it is forwarding `$this` from
///    inside a class — the same parity `resolve_static_named` and
///    [`resolve_declaration_target`] already keep, so a call that never returns is
///    handed no envelope.
/// 3. **Version discipline** ([`builtin_method_target_admits`]) — the A11-shaped
///    target gate, keyed on the class the row was *found* on, since that is the row
///    whose minor moved.
///
/// The stratum is not returned, exactly as for the function half:
/// `refine_declared_arms` over an empty native list marks every arm `Asserted`, so
/// the proof layer's all-Verified premise rule keeps these arms out of every finding
/// by construction. An object-returning row is doubly excluded — the value domain has
/// no object inhabitant, so [`floor_value_fact`] finds no fact to seed either.
///
/// [`builtin_class_supers`]: steins_catalog::builtin_class_supers
/// [`resolve_declaration_target`]: crate::dispatch::resolve_declaration_target
pub(crate) fn builtin_method_return_floor(
    cx: &Cx,
    callee: &BuiltinCallee,
) -> Option<Vec<ContractArm>> {
    let (declared, is_static) =
        builtin_method_row(&callee.class, &callee.method, cx.php_target)?;
    if callee.static_call && !is_static && !callee.inside_class {
        return None;
    }
    let arms = flatten_arms(steins_contract::lower_str(declared)?);
    refine_declared_arms(&[], arms, &catalog_class)
}

/// The row a builtin `class::method` resolves to, walking the builtin hierarchy
/// upward from `class` — the inheritance half of [`builtin_method_return_floor`],
/// with the version gate applied at the class the row was found on.
///
/// Breadth-first over [`builtin_class_supers`], so the nearest declaration wins
/// where two ancestors both carry a row (`SplFileObject::key` shadows
/// `SplFileInfo`'s were there one). The frontier is deduplicated, which both
/// terminates on the diamond every SPL interface makes and bounds the walk.
///
/// **A shadow key ends the walk with no answer.** Climbing past a class reads "no
/// row here" as "inherit", and that reading is only sound where functionMap was
/// *silent* about the class. Where it stated a row the miner could not carry or
/// the engine refused, the map is saying the child's declaration differs — so
/// [`declared_method_return_blocked`] is asked at every class on the way up, ahead
/// of the row lookup, and a hit answers nothing at all. It is checked ahead
/// because it is the stronger fact; the two tables are disjoint by construction,
/// so the order cannot change which one answers, only which one is read first.
///
/// [`builtin_class_supers`]: steins_catalog::builtin_class_supers
/// [`declared_method_return_blocked`]: steins_catalog::declared_method_return_blocked
pub(crate) fn builtin_method_row(
    class: &str,
    method: &str,
    target: Option<&steins_db::PhpTarget>,
) -> Option<(&'static str, bool)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut frontier = vec![class.to_owned()];
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for name in &frontier {
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            if steins_catalog::declared_method_return_blocked(name, method) {
                return None;
            }
            if let Some(row) = steins_catalog::declared_method_return(name, method) {
                // A row found and then declined by the version gate ENDS the walk
                // rather than resuming it up the chain: the nearest declaration is
                // the one this call reaches, and a grandparent's row for the same
                // name is a different row, not a fallback for this one.
                return method_target_admits(name, method, target).then_some(row);
            }
            next.extend(
                steins_catalog::builtin_class_supers(name)
                    .unwrap_or_default()
                    .into_iter()
                    .map(str::to_owned),
            );
        }
        frontier = next;
    }
    None
}

/// The method floor's version gate (ADR-0069 §3, A11-shaped): the twin of
/// [`floor_target_admits`], keyed on `class::method`.
///
/// A `Some(m)` from the change oracle says the method's declared return type last
/// moved at minor `m`, so the mined row is known good only for a target lying wholly
/// at or above it. An **undeclared target admits**, the row being Asserted anyway; a
/// key the oracle does not list admits unconditionally.
pub(crate) fn method_target_admits(
    class: &str,
    method: &str,
    target: Option<&steins_db::PhpTarget>,
) -> bool {
    let Some(boundary) = steins_catalog::declared_method_return_changed_at(class, method) else {
        return true;
    };
    match target {
        Some(t) => t.floor >= boundary,
        None => true,
    }
}

/// The value-lane seed a floor arm list contributes: the single value-domain
/// [`Fact`] its arms denote, or `None` when they denote more than one.
///
/// Both abstract layers are reachable from here, through the lowering each already
/// owns — [`seed_shape_fact`] for an array arm (ADR-0062 S3), [`contractty_to_fact`]
/// for a scalar one. A builtin row and a project function's `@return array{…}` are
/// the same arm list by the time they arrive here, so the array vocabulary needed
/// no new seam.
///
/// The single-fact rule is why #73's pins survive every widening unchanged. A
/// one-arm row binds `$r = f(...)` to one fact, premising the contract-layer
/// return check. A genuinely multi-arm row (`string|false`, `false|array`) has no
/// single fact — the value domain carries no union layer over either vocabulary —
/// so it stays in the arm lane alone.
///
/// A `?T` **scalar** pair is one fact (`nullable` is a side flag), which is how
/// `?string` rows keep their #73 rendering. A `?array{…}` row is **not**:
/// [`fact_with_null`] refuses a shape, so it lives in the arm lane alone — a
/// designed refusal, the FP-safe side (the arms still carry the null).
///
/// A **class** row (`GdFont`, `?GdFont`, bare `object`) declines for a stronger
/// reason: the value domain has no object inhabitant at all (ADR-0035/0038), so
/// there is no fact to seed. Both lowerings say so independently
/// ([`contractty_to_fact`] has no `Class`/`ObjectAny` arm, `to_shape_fact` has
/// none either) — a class row is **arm-lane only**, unconditionally.
pub(crate) fn floor_value_fact(arms: &[ContractArm]) -> Option<Fact> {
    let (nulls, rest): (Vec<ContractArm>, Vec<ContractArm>) =
        arms.iter().cloned().partition(|a| matches!(a.ty, ContractTy::Null));
    let [only] = rest.as_slice() else { return None };
    let fact = match seed_shape_fact(&rest) {
        Some(shape) => shape,
        None => contractty_to_fact(&only.ty)?,
    };
    if nulls.is_empty() { Some(fact) } else { fact_with_null(&fact) }
}

/// Which rung of the builtin-call ladder answered ([`builtin_call_rung`]), with
/// its answer.
pub(crate) enum BuiltinRung {
    /// A §2.7 fold over a proven handle (ADR-0097), at its stratum.
    ResourceFold(Fact, Stratum),
    /// The argument-dependent rungs, at the arguments' stratum: a folded array
    /// that is no literal ([`Cx::unwitnessed_fold_fact`]), and ADR-0061 §1's
    /// shape rung.
    Shape(Fact, Stratum),
    /// The engine's reflected return envelope (ADR-0056 R1): `Verified`, read off
    /// the running engine's own arginfo (§2).
    Envelope(Fact),
    /// The resource-return arms and the heap resource the binding takes beside
    /// them (ADR-0056 §8, ADR-0097 §2.3).
    ResourceArms(Vec<ContractArm>, HeapRes),
    /// The declared-return floor (ADR-0069), every arm `Asserted`.
    Floor(Vec<ContractArm>),
    /// What a guard proved about this very call earlier in the frame (ADR-0102):
    /// the key's two lanes, each carrying the stratum its own rung gave it.
    Remembered(Lanes),
}

/// Which of the ladder's two seam-dependent rungs a seam asks
/// ([`builtin_call_rung`]).
#[derive(Clone, Copy)]
pub(crate) struct OptionalRungs {
    /// The §2.7 resource folds: only where no other call of the statement can
    /// have moved the handle's state first (`resource::folds`' module doc).
    pub(crate) resource_folds: bool,
    /// The resource-return arms: only at a seam that binds, since they come with
    /// a heap resource and only a binding has somewhere to put it.
    pub(crate) resource_arms: bool,
}

/// **The builtin-call ladder**, walked once: the first rung that answers for
/// `name(args)`, and which rung that was, or `None` when every rung declines.
///
/// 1. the §2.7 **resource folds** ([`resource_fold_return_fact`], ADR-0097),
///    above the shape rung because the two cannot both answer;
/// 2. the **argument-dependent** rungs, carrying the arguments' stratum: first
///    a folded array whose next append index its keys do not state, so the
///    fold made no literal of it ([`Cx::unwitnessed_fold_fact`]), then ADR-0061
///    §1's shape rung ([`shape_builtin_return_fact`]);
/// 3. the engine's **reflected envelope** ([`builtin_call_return_fact`]);
/// 4. the **resource-return arms** ([`builtin_resource_arms`], ADR-0056 §8),
///    below the envelope because they fire only where it structurally cannot
///    (PHP has no `resource` return-type syntax), and above the floor;
/// 5. the **declared-return floor** ([`builtin_return_floor`], ADR-0069),
///    reached only where the engine said nothing about the name.
///
/// Three seams climb it and each keeps its own sink: the assignment binds
/// (`apply_assign`), the dump renders, the operand position reads a fact
/// ([`builtin_operand_fact`]). A new rung goes here, once. [`OptionalRungs`]
/// says which of rungs 1 and 4 a seam asks.
///
/// **Poison.** Rungs 1 and 2 read the env and refuse a poisoned scope
/// themselves. Rungs 3–5 read nothing of the scope, and the ladder does not
/// refuse them: the assignment and the operand refuse a poisoned scope before
/// they ask (they bind and answer nothing there), while the dump asks in one
/// too and renders what the name declares.
#[allow(clippy::too_many_arguments)]
pub(crate) fn builtin_call_rung(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: Option<&Store>,
    poisoned: bool,
    rungs: OptionalRungs,
) -> Option<BuiltinRung> {
    // Above the five rungs, and over them: a call a guard narrowed earlier in the
    // frame answers what the guard proved (ADR-0102), which no rung below can say.
    let ladder = builtin_ladder(cx, folder, name, args, env, store, poisoned, rungs);
    remembered::compose(cx, ladder, name, args, store, poisoned)
}

/// The five rungs of [`builtin_call_rung`], the call's own answer.
#[allow(clippy::too_many_arguments)]
fn builtin_ladder(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: Option<&Store>,
    poisoned: bool,
    rungs: OptionalRungs,
) -> Option<BuiltinRung> {
    if rungs.resource_folds
        && let Some(store) = store
        && let Some((fact, stratum)) =
            resource_fold_return_fact(cx, folder, name, args, env, store, poisoned)
    {
        return Some(BuiltinRung::ResourceFold(fact, stratum));
    }
    if let Some((fact, stratum)) = cx
        .unwitnessed_fold_fact(name, args, env, poisoned, folder)
        .or_else(|| shape_builtin_return_fact(cx, folder, name, args, env, store, poisoned))
    {
        return Some(BuiltinRung::Shape(fact, stratum));
    }
    if let Some(fact) = builtin_call_return_fact(cx, folder, name) {
        return Some(BuiltinRung::Envelope(fact));
    }
    if rungs.resource_arms
        && let Some((arms, res)) = builtin_resource_arms(cx, folder, name)
    {
        return Some(BuiltinRung::ResourceArms(arms, res));
    }
    builtin_return_floor_for_call(cx, name, args).map(BuiltinRung::Floor)
}

/// **The fact a builtin call in OPERAND position denotes** (issue #646) — the
/// same ladder the dump seam ([`crate::dump`]) and the assignment seam
/// ([`crate::assign`]) already climb, so one value has one answer however it is
/// spelled.
///
/// `value_operand_fact` fell through to [`transfer_arg_known`], which has a
/// `Var` rung, an array-literal rung and a literal rung and **no builtin-return
/// rung at all**. So `(string) rand()` reached the cast with nothing and took the
/// operator's floor, while `$r = rand(); (string) $r` reached it with the
/// catalog's `int` — two spellings of one value, two answers. This is the missing
/// rung, and it is the assignment seam's own ladder ([`builtin_call_rung`]), in
/// its order (ADR-0056 §9 made exactly this argument one seam earlier, for
/// arguments): the shape rung at the argument's stratum, the reflected envelope
/// at `Verified`, and the declared-return floor at `Asserted` — a catalog row is
/// a declaration, not a runtime answer (ADR-0069), so `(string) rand()` prints
/// `(asserted)` exactly as its hoisted twin does and can never premise a
/// proof-layer finding (ADR-0061 §3).
///
/// Two rungs are not asked. The §2.7 resource folds read the handle's state as
/// the statement started, and an operand is a composed spelling in which another
/// call may have run first (`resource::folds`' module doc). The resource-return
/// arms come with a heap resource, and an operand binds nothing.
///
/// **It answers no more than those two seams do.** A name the engine is silent
/// about and the catalog cannot describe declines, totally, and the operator
/// takes its own floor — which is what every operand of a builtin did before this
/// rung existed. A rung answering *more* would be a second source of truth and
/// would reintroduce the drift it closes. So a poisoned scope, in which the
/// assignment binds nothing, answers nothing here either.
pub(crate) fn builtin_operand_fact(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: Option<&Store>,
    poisoned: bool,
) -> Option<(Fact, Stratum)> {
    if poisoned {
        return None;
    }
    let rungs = OptionalRungs { resource_folds: false, resource_arms: false };
    match builtin_call_rung(cx, folder, name, args, env, store, poisoned, rungs)? {
        BuiltinRung::ResourceFold(fact, stratum) | BuiltinRung::Shape(fact, stratum) => {
            Some((fact, stratum))
        }
        BuiltinRung::Envelope(fact) => Some((fact, Stratum::Verified)),
        BuiltinRung::Floor(arms) => floor_operand_known(&arms),
        // What a guard proved of this call: the fact, else the arms read the way the
        // floor's are (the value lane they denote, then the declared lane).
        BuiltinRung::Remembered(lanes) => lanes.fact.or_else(|| floor_operand_known(&lanes.arms?)),
        // Not asked.
        BuiltinRung::ResourceArms(..) => None,
    }
}

/// The floor's **two** carriers, read the way a variable bound to them is read.
///
/// The assignment seam seeds both — the value lane through [`floor_value_fact`],
/// the arm lane with the arms themselves — and [`transfer_arg_known`]'s `Var`
/// rung then prefers whichever says more than the bare envelope. Reproducing that
/// preference here is what makes the agreement hold for a **multi-arm** row
/// (`realpath`'s `string|false`, which the value lane cannot seed and the arm
/// lane lowers through ADR-0085's union) and not only for `rand`'s single one.
fn floor_operand_known(arms: &[ContractArm]) -> Option<(Fact, Stratum)> {
    let value_lane = floor_value_fact(arms);
    if let Some(fact) = value_lane.clone()
        && !matches!(fact, Fact::General { .. })
    {
        return Some((fact, Stratum::Asserted));
    }
    if let Some((fact, stratum)) = declared_arm_known(arms)
        && !matches!(fact, Fact::General { .. })
    {
        return Some((fact, stratum));
    }
    value_lane.map(|f| (f, Stratum::Asserted))
}

/// The floor's version gate (ADR-0069 §3, A11-shaped): whether the project's
/// declared PHP target agrees with the minor the mined row was stated at.
///
/// `steins_catalog::declared_return_changed_at` is the change oracle — a
/// `Some(m)` says the builtin's declared return type last moved at minor `m`, so
/// the mined row is only known good for a target lying **wholly at or above** `m`
/// (stricter than "does not straddle": a target entirely below the boundary is
/// just as wrong).
///
/// An **undeclared target admits**: the row is Asserted anyway, and its consumers
/// tolerate that grade. A name the oracle does not list admits unconditionally.
pub(crate) fn floor_target_admits(name: &str, target: Option<&steins_db::PhpTarget>) -> bool {
    let Some(boundary) = steins_catalog::declared_return_changed_at(name) else {
        return true;
    };
    match target {
        Some(t) => t.floor >= boundary,
        None => true,
    }
}

/// The **argument-dependent** return rung (ADR-0061 §1) for the two ADR-0062 §4
/// transfers that read the abstract array stratum: `count($x)` and
/// `array_is_list($x)`. `None` — decline — is a first-class outcome, and the
/// caller falls through to the argument-insensitive envelope rung.
///
/// The rule fires only on a single-argument call whose one argument is a bare
/// variable or a depth-1 property fetch carrying a non-nullable [`Fact::Shape`]
/// — or a [`Fact::Singleton`] array, lifted to a shape ([`ShapeFact::lift`])
/// once the value lane's own order-dependent projections (issue #118) have
/// first refused the name, so a literal array is never worse off than a
/// declared one. A nullable base declines, a second argument declines
/// (`count($x, COUNT_RECURSIVE)` counts something else), and a project function
/// shadowing the name declines through [`builtin_call_return_fact`]'s own check.
///
/// **The admission gate is ADR-0061 §2's, unweakened**: seeded only when the
/// sidecar-backed envelope for this name exists AND the fact is extensionally
/// inside it (`envelope ⊔ out == envelope`). A rule claiming something the
/// running engine's own declaration disowns is discarded, never demoted.
///
/// **Stratum is ADR-0061 §3's derivation clause**: the output carries the
/// argument fact's stratum, `Asserted` for a declared shape — so
/// `count($declaredShape)` can never premise a proof-layer finding (A-G9's
/// corollary), while `count()` of a *proven* array folds to a Singleton unchanged.
pub(crate) fn shape_builtin_return_fact(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: Option<&Store>,
    poisoned: bool,
) -> Option<(Fact, Stratum)> {
    if poisoned {
        return None;
    }
    // The argument-DISPATCHED family (ADR-0064 seam ii, DR3) sits at the same
    // seam, one step earlier: its rules read arguments this rung's single-shape
    // pattern cannot even bind. Declining falls straight through to the shape
    // rung below, unchanged.
    if let Some(out) = arg_dispatch_return_fact(cx, folder, name, args, env, store) {
        return Some(out);
    }
    // **The subject binds by what it resolves to, not by how it was spelled**
    // (issue #328 L1). A bare variable reads the env; a property fetch reads the
    // allocation-keyed heap (ADR-0036), the same single lookup the assignment
    // form performs, so `count($o->p)` and `$v = $o->p; count($v)` cannot
    // disagree (issue #610) — an unbound receiver, an unknown or swept prop each
    // carry no fact and decline; an array written *at the call site* resolves
    // through the seeding ladder, so `count(['a' => $x, 'b' => $x])` is no
    // worse than the two-statement spelling.
    //
    // Deliberately only these four forms — every other spelling would need
    // resolving to find out it is not an array, and most calls reaching this
    // rung are not in the family at all.
    //
    // The `Call` form is what makes a projection *of* a projection compose
    // (`array_values(array_keys([…]))`, issue #329). It terminates because each
    // level strips one call from a finite expression.
    let seeded;
    let (subject_fact, subject_stratum) = match args {
        [ArgValue::Var(var), ..] => {
            let known = env.get(var)?;
            (known.fact.as_ref()?, known.stratum)
        }
        [ArgValue::PropFetch { var, prop }, ..] => {
            let store = store?;
            (store.prop_fact(cx, var, prop)?, store.prop_stratum(var, prop))
        }
        [ArgValue::Array(items), ..] => {
            seeded = cx
                .resolve_literal(&args[0], env, poisoned, folder)
                .and_then(|lit| singleton_fact(&lit))
                .map(|f| (f, value_stratum(cx, &args[0], env, store)))
                .or_else(|| array_literal_fact(cx, folder, items, env, poisoned, store))?;
            (&seeded.0, seeded.1)
        }
        [call @ ArgValue::Call(inner, inner_args), ..] => {
            seeded = match cx.resolve_literal_strat(call, env, poisoned, folder) {
                Some((lit, strat)) => (singleton_fact(&lit)?, strat),
                // A folded array the fold made no literal of is the same shape
                // here as bound to a variable first.
                None => cx.unwitnessed_fold_fact(inner, inner_args, env, poisoned, folder)?,
            };
            (&seeded.0, seeded.1)
        }
        _ => return None,
    };
    let [_, rest @ ..] = args else { return None };

    // **The value lane's own privilege** (ADR-0062 §2): a subject whose fact is a
    // witnessed `Val::Array` carries true insertion order, so the order-dependent
    // projection may be *executed* rather than widened. Taken before the shape
    // binding below, since a `Singleton` is not a `Fact::Shape`.
    //
    // A name that projection declines is not a dead end: the same entries LIFT to
    // a `ShapeFact` (issue #262) and fall through to the rung below exactly as a
    // seeded `Fact::Shape` would — a literal array only sharpens what that rung
    // can answer.
    let lifted;
    let shape: &ShapeFact = match subject_fact {
        Fact::Singleton(Val::Array(entries)) => {
            if let Some(out) = witnessed_projection_fact(cx, folder, name, entries, args, env, store) {
                return Some((out, derivation_stratum(cx, folder, args, env, store, subject_stratum)));
            }
            lifted = ShapeFact::lift(entries);
            &lifted
        }
        Fact::Shape { shape, nullable: false } => shape.as_ref(),
        _ => return None,
    };

    // **The positional projections, executed** (issue #328). A shape that
    // witnessed its own construction carries a realizable key sequence, so the
    // family may run over it instead of taking the key-set widening below. A
    // shape that witnessed nothing falls straight through (ADR-0062 §7's
    // declined import, stays declined).
    if let Some(order) = shape.witnessed_order() {
        let entries: Vec<(VKey, Option<Fact>)> = order
            .iter()
            .filter_map(|k| shape.field(k).map(|(_, _, slot)| (k.clone(), slot.clone().map(|f| *f))))
            .collect();
        if entries.len() == order.len()
            && let Some(out) =
                witnessed_family_fact(cx, folder, name, &entries, args, env, store)
        {
            return Some((out, derivation_stratum(cx, folder, args, env, store, subject_stratum)));
        }
    }

    let out = if rest.is_empty()
        && (name.eq_ignore_ascii_case("count") || name.eq_ignore_ascii_case("sizeof"))
    {
        let range = shape.count_range();
        if range.lo() == range.hi() {
            // The one place a shape has an exact size: a sealed, all-required
            // shape (ADR-0062 §4, mirroring PHPStan's own exactness).
            Fact::Singleton(Val::Int(range.lo()))
        } else {
            Fact::refined(Base::Int, Refinement::Int(range), false)
        }
    } else if rest.is_empty() && name.eq_ignore_ascii_case("array_is_list") {
        match shape.is_list {
            // The answer IS the denotational flag (§4's row) — no structural
            // inspection, and `Maybe` answers nothing.
            Certainty::Yes => Fact::Singleton(Val::Bool(true)),
            Certainty::No => Fact::Singleton(Val::Bool(false)),
            Certainty::Maybe => return None,
        }
    } else {
        // The positional-projection family (ADR-0062 S7) carries its own
        // admission gate — the reflected *declaration*, since its results are not
        // facts the scalar envelope path can name.
        let fact = shape_projection_fact(cx, folder, name, shape, args, env, store)?;
        return Some((fact, derivation_stratum(cx, folder, args, env, store, subject_stratum)));
    };

    let envelope = builtin_call_return_fact(cx, folder, name)?;
    (envelope.join(&out).as_ref() == Some(&envelope)).then_some((out, subject_stratum))
}

/// **ADR-0061 §3's derivation clause over every argument the call passes**: `min`
/// of the subject's own stratum and each other argument's.
///
/// For single-argument arms this is the subject's stratum unchanged; the
/// argument-reading arm (`array_slice`, issue #118) is where an offset read out
/// of a docblock-claimed binding can lower it. Computed **after** a rule has
/// produced a fact and never before, since most calls arriving here are not in
/// this family at all.
fn derivation_stratum(
    cx: &Cx,
    folder: &mut dyn Folder,
    args: &[ArgValue],
    env: &HashMap<String, Known>,
    store: Option<&Store>,
    subject: Stratum,
) -> Stratum {
    args.iter().fold(subject, |acc, v| {
        acc.min(
            transfer_arg_known(cx, folder, v, env, store)
                .map_or_else(|| value_stratum(cx, v, env, store), |(_, s)| s),
        )
    })
}

/// **The admission gate both symbolic-transfer rungs share** (ADR-0061 §2): the
/// running engine's own reflected *declaration* must be the one the rule was
/// written against, and — where the declaration pins too little on its own —
/// its arity must be too (ADR-0064 Amendment B).
///
/// Three refusals, each an existing rung already applied by hand before issue
/// #118 gave them one home:
///
/// 1. **A project function shadowing the simple name** is not the builtin.
/// 2. **A silent engine withholds.** No sidecar, an A9 monkey-patch, or a name
///    the engine declares nothing about: withheld rather than trusted.
/// 3. **A moved signature withholds.** An engine answering no arity withholds
///    exactly as a silent declaration does; a non-pinned arity means the
///    signature has moved and the rule is stale.
pub(crate) fn transfer_declaration_admits(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    declared: &[&str],
    arity: Option<(u32, u32)>,
) -> bool {
    if cx.index.has_simple_function(name) {
        return false;
    }
    let Some(reflected) = folder.builtin_return_type(name) else { return false };
    if !declared.iter().any(|d| d.eq_ignore_ascii_case(&reflected)) {
        return false;
    }
    match arity {
        None => true,
        Some(pin) => folder.builtin_param_counts(name) == Some(pin),
    }
}

/// **The extensional leg of ADR-0061 §2's gate**, which the declaration pin
/// above cannot carry on its own.
///
/// The pin says the engine still declares what the rule was written against. It
/// says nothing about the rule's OUTPUT being *inside* that declaration — a
/// second question, and the one ADR-0061 §2 actually names ("the output is an
/// extensional subset of the reflected envelope"). Where the reflected
/// declaration lowers to a value-domain [`Fact`], this asks it, through the same
/// domain join ADR-0056 §1.2 runs over curated rows rather than a second copy of
/// that machinery: `envelope ⊔ out == envelope`.
///
/// The scalar UNIONS are why this exists. [`envelope_fact`] refuses them for
/// *seeding* — a coarse `int|float` envelope would shadow the sharper ADR-0069
/// floor row — but refusing to seed a union is not refusing to *check against*
/// one, and `abs`, `array_sum` and `array_product` declare exactly `int|float`.
/// The refusal that made the arithmetic family's envelope unusable as a seed is
/// what makes it usable as a bound.
///
/// A declaration with no `Fact` form leaves the pin standing alone, unchanged:
/// `array` and `array|string|null` for the shape transfers, bare `mixed` for
/// `min`/`max`, and — inside this very family — `pow`'s `object|int|float`,
/// whose `object` arm no `Fact` names. That is ADR-0061 §2's recorded cost — "a
/// builtin reflecting no representable envelope hosts no rung to refine
/// within" — and not a bypass: the declaration and its arity still countersign
/// the rule, which is the whole authority those rules ever had.
pub(crate) fn transfer_envelope_admits(
    cx: &Cx,
    folder: &mut dyn Folder,
    name: &str,
    declared: &[&str],
    arity: Option<(u32, u32)>,
    out: &Fact,
) -> bool {
    if !transfer_declaration_admits(cx, folder, name, declared, arity) {
        return false;
    }
    let Some(reflected) = folder.builtin_return_type(name) else { return false };
    declared_envelope_admits(&reflected, out)
}

/// [`transfer_envelope_admits`]'s pure core — the subset check itself, over a
/// reflected declaration STRING, so every leg of it is unit-testable without a
/// sidecar (this module's standing discipline).
///
/// `true` when the declaration has no `Fact` form: nothing to be inside is not
/// the same as being outside, and the declaration pin is what carries such a
/// rule. See [`transfer_envelope_admits`] for why that is a recorded cost and
/// not a bypass.
pub(crate) fn declared_envelope_admits(reflected: &str, out: &Fact) -> bool {
    let Some(envelope) =
        steins_contract::lower_str(reflected).as_ref().and_then(contractty_to_fact)
    else {
        return true;
    };
    envelope.join(out).as_ref() == Some(&envelope)
}

#[cfg(test)]
mod return_fact_admission_tests {
    //! ADR-0056 §1–2 — the pure admission-gate core ([`admit_return_fact`] and its
    //! helpers), tested without a sidecar. Covers: the reflected envelope alone for
    //! each single representable base; the un-representable cases (multi-base union,
    //! non-scalar, `mixed`/`void`); and the three curated-refinement legs — admitted
    //! (subset ∧ pinned), rejected by a failed subset check, and rejected by a minor
    //! mismatch. The R1 generated table is empty, so curation is exercised with
    //! hand-passed refinement strings here.
    use super::*;
    use crate::builtin_returns::admit_return_fact;
    use steins_contract::ContractTy;
    use crate::builtin_returns::{envelope_fact, floor_target_admits};

    #[test]
    fn envelope_alone_for_each_representable_base() {
        // A curated-less row (the R1 reality) seeds exactly the reflected base.
        assert_eq!(admit_return_fact("bool", None, true), Some(Fact::General { base: Base::Bool, nullable: false }));
        assert_eq!(admit_return_fact("int", None, true), Some(Fact::General { base: Base::Int, nullable: false }));
        assert_eq!(admit_return_fact("string", None, true), Some(Fact::General { base: Base::String, nullable: false }));
        assert_eq!(admit_return_fact("float", None, true), Some(Fact::General { base: Base::Float, nullable: false }));
        // A `?T` nullable envelope carries nullability.
        assert_eq!(admit_return_fact("?string", None, true), Some(Fact::General { base: Base::String, nullable: true }));
    }

    #[test]
    fn unrepresentable_envelopes_seed_nothing() {
        // A multi-base union (`int|false`) is not a single value-domain fact — the
        // union case is deferred (§4), so R1 seeds nothing rather than a wrong arm.
        assert_eq!(admit_return_fact("int|false", None, true), None);
        assert_eq!(admit_return_fact("string|int|false", None, true), None);
        // Non-scalars and the top/void keywords never seed.
        assert_eq!(admit_return_fact("array", None, true), None);
        assert_eq!(admit_return_fact("object", None, true), None);
        assert_eq!(admit_return_fact("mixed", None, true), None);
        assert_eq!(admit_return_fact("void", None, true), None);
        assert_eq!(admit_return_fact("DateTime", None, true), None);
    }

    #[test]
    fn curated_refinement_admitted_when_subset_and_pinned() {
        // `count(): int` envelope refined to `int<0, max>` — a subset of `int` — is
        // admitted at the pinned minor, yielding a Refined (narrower) int fact.
        let got = admit_return_fact("int", Some("int<0, max>"), true).expect("some fact");
        assert!(
            matches!(got, Fact::Refined { base: Base::Int, .. }),
            "the admitted refinement must be a Refined int, got {got:?}"
        );
        assert_ne!(got, Fact::General { base: Base::Int, nullable: false }, "must be narrower than the envelope");
    }

    #[test]
    fn curated_string_refinement_admitted_within_string_envelope() {
        // R4 shape: `sha1(): string` envelope refined to `non-falsy-string` — a
        // subset of `string`, same base — is admitted at the pinned minor as a
        // Refined string fact (narrower than the bare string envelope).
        let got = admit_return_fact("string", Some("non-falsy-string"), true).expect("some fact");
        assert!(
            matches!(got, Fact::Refined { base: Base::String, .. }),
            "the admitted refinement must be a Refined string, got {got:?}"
        );
        assert_ne!(
            got,
            Fact::General { base: Base::String, nullable: false },
            "must be narrower than the string envelope"
        );
    }

    #[test]
    fn curated_refinement_rejected_when_not_a_subset() {
        // `non-empty-string` is NOT a subset of an `int` envelope (base mismatch):
        // the row is discarded and the envelope stands alone (never a wrong premise).
        assert_eq!(
            admit_return_fact("int", Some("non-empty-string"), true),
            Some(Fact::General { base: Base::Int, nullable: false })
        );
    }

    #[test]
    fn curated_refinement_rejected_on_minor_mismatch() {
        // A perfectly valid subset refinement is still NOT admitted when the project
        // PHP minor differs from PINNED_PHP (the A11 narrowing-direction guard, §2):
        // the envelope stands alone.
        assert_eq!(
            admit_return_fact("int", Some("int<0, max>"), false),
            Some(Fact::General { base: Base::Int, nullable: false })
        );
    }

    /// Issue #40 — the extensional leg of the transfer gate, over the scalar
    /// UNIONS the seeding path (`envelope_fact`) refuses. Refusing to *seed* a
    /// coarse union is not refusing to *check against* one, and `abs`'s
    /// `int|float` is the family's whole bound.
    #[test]
    fn a_transfer_output_is_checked_against_a_union_declaration() {
        use crate::builtin_returns::declared_envelope_admits;
        use steins_domain::{IntRange, Val};
        let non_negative =
            Fact::refined(Base::Int, Refinement::Int(IntRange::NON_NEGATIVE), false);
        // Inside `int|float`: an int refinement, a float, and either finite layer.
        assert!(declared_envelope_admits("int|float", &non_negative));
        assert!(declared_envelope_admits(
            "int|float",
            &Fact::General { base: Base::Float, nullable: false }
        ));
        assert!(declared_envelope_admits("int|float", &Fact::Singleton(Val::Int(0))));
        assert!(declared_envelope_admits("int|float", &Fact::Singleton(Val::Float(1.0))));
        assert!(declared_envelope_admits(
            "int|float",
            &Fact::from_vals(vec![Val::Int(1), Val::Float(1.0)]).expect("two values")
        ));
        // OUTSIDE it: a string, a bool, and a nullable int — each an arm the
        // engine's own declaration disowns, each discarded.
        assert!(!declared_envelope_admits(
            "int|float",
            &Fact::General { base: Base::String, nullable: false }
        ));
        assert!(!declared_envelope_admits("int|float", &Fact::Singleton(Val::Bool(true))));
        assert!(!declared_envelope_admits(
            "int|float",
            &Fact::refined(Base::Int, Refinement::Int(IntRange::NON_NEGATIVE), true)
        ));
        // A declaration with no `Fact` form leaves the pin alone — `pow`'s
        // `object` arm and `min`'s bare `mixed` are the family's two.
        assert!(declared_envelope_admits("object|int|float", &Fact::Singleton(Val::Bool(true))));
        assert!(declared_envelope_admits("mixed", &Fact::Singleton(Val::Bool(true))));
        assert!(declared_envelope_admits("array", &non_negative));
    }

    #[test]
    fn envelope_fact_shapes() {
        assert_eq!(envelope_fact(&ContractTy::Base(Base::Bool)), Some(Fact::General { base: Base::Bool, nullable: false }));
        // A non-nullable multi-base union → None.
        assert_eq!(
            envelope_fact(&ContractTy::Union(vec![ContractTy::Base(Base::Int), ContractTy::LitBool(false)])),
            None
        );
    }

    /// The ADR-0069 floor's version gate, against the real change oracle.
    ///
    /// The gate's own law, unit-tested against the mined data: `str_split` is the
    /// witness whose declared return type moved at 8.2. (Whether that particular
    /// name also carries an admitted row is a property of the mining, not of this
    /// gate — `declared_return_floor.rs` pins the end-to-end decline on a name that
    /// does.)
    #[test]
    fn floor_target_gate_declines_below_a_names_change_boundary() {
        use steins_db::{PhpTarget, PhpTargetSource};
        let target = |floor: (u16, u16), ceiling: Option<(u16, u16)>| PhpTarget {
            floor,
            ceiling,
            source: PhpTargetSource::Require,
            raw: "test".to_owned(),
        };
        // `str_split`'s declared return type moved at 8.2.
        assert_eq!(steins_catalog::declared_return_changed_at("str_split"), Some((8, 2)));

        // A STRADDLING target has no single answer — decline (the A11 shape).
        assert!(!floor_target_admits("str_split", Some(&target((8, 1), Some((8, 5))))));
        assert!(!floor_target_admits("str_split", Some(&target((8, 1), None))));
        // A target lying entirely BELOW the boundary is just as wrong: the mined row
        // states the type at the pin, which that project never runs.
        assert!(!floor_target_admits("str_split", Some(&target((8, 1), Some((8, 1))))));
        // Wholly at or above the boundary: the row is exactly what that range runs.
        assert!(floor_target_admits("str_split", Some(&target((8, 2), Some((8, 2))))));
        assert!(floor_target_admits("str_split", Some(&target((8, 3), None))));
        // An UNDECLARED target admits — the row is Asserted anyway, and its
        // consumers tolerate that grade (ADR-0069 §3).
        assert!(floor_target_admits("str_split", None));
        // A name the oracle does not list is admitted for every target: its declared
        // return type never moved across the supported line.
        assert!(floor_target_admits("str_repeat", Some(&target((8, 1), None))));
        assert!(floor_target_admits("str_repeat", None));
    }

    /// The method floor's version gate (issue #673), the same shape one key
    /// grammar over. It is unit-tested rather than fixtured because the three
    /// version-sensitive method keys all return `static`, so none of them has an
    /// admitted row at this pin — `the_method_table_and_its_version_oracle_are_disjoint_at_this_pin`
    /// is the tripwire that will demand the fixture when one does.
    #[test]
    fn the_method_target_gate_declines_below_a_keys_change_boundary() {
        use steins_db::{PhpTarget, PhpTargetSource};
        let target = |floor: (u16, u16), ceiling: Option<(u16, u16)>| PhpTarget {
            floor,
            ceiling,
            source: PhpTargetSource::Require,
            raw: "test".to_owned(),
        };
        // `DateTime::modify`'s declared return type moved at 8.3.
        let (c, m) = ("DateTime", "modify");
        assert_eq!(steins_catalog::declared_method_return_changed_at(c, m), Some((8, 3)));
        assert!(!method_target_admits(c, m, Some(&target((8, 1), Some((8, 5))))));
        assert!(!method_target_admits(c, m, Some(&target((8, 1), None))));
        assert!(!method_target_admits(c, m, Some(&target((8, 1), Some((8, 1))))));
        assert!(method_target_admits(c, m, Some(&target((8, 3), Some((8, 3))))));
        assert!(method_target_admits(c, m, Some(&target((8, 4), None))));
        // An undeclared target admits, and so does a key the oracle does not list.
        assert!(method_target_admits(c, m, None));
        assert!(method_target_admits("SplFileObject", "fgets", Some(&target((8, 1), None))));
    }

    /// The inheritance walk, exercised on the table rather than through a fixture,
    /// so a hierarchy regression names itself.
    #[test]
    fn the_method_row_walk_climbs_the_builtin_hierarchy_nearest_first() {
        // Declared on the receiver's own class.
        assert_eq!(builtin_method_row("SplFileObject", "fgets", None), Some(("string", false)));
        // Declared on a PARENT: `SplFileObject` has no `getPath` row, `SplFileInfo`
        // does, and the hierarchy table carries the edge (ADR-0043).
        assert_eq!(steins_catalog::declared_method_return("SplFileObject", "getPath"), None);
        assert_eq!(builtin_method_row("SplFileObject", "getPath", None), Some(("string", false)));
        // Nearest-first: `SplFileObject` declares `key` itself, so the walk stops
        // there rather than reaching any ancestor's row for the same name.
        assert_eq!(builtin_method_row("SplFileObject", "key", None), Some(("int", false)));
        // A class the hierarchy does not know contributes no supers and ends its
        // branch — absence is `Unknown`, never a wrong row (ADR-0043 §3).
        assert_eq!(builtin_method_row("NoSuchBuiltin", "getPath", None), None);
        assert_eq!(builtin_method_row("SplFileObject", "noSuchMethodAnywhere", None), None);
    }
}
