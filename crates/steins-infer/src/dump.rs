//! The dump surface (ADR-0053): `debug.type` / `debug.phpdoc-type` / `debug.var-dump`
//! / `debug.trace` — requested introspection rendered from the env at the site, the
//! honest-incompleteness vocabulary, and the assertType emission the harness reads.

use std::collections::{HashMap, HashSet};

use steins_contract::ContractTy;
use steins_domain::{ArmKnown, Base, Certainty, Fact, IntRange, Refinement, ShapeFact, Key as VKey, Val};
use steins_phpdoc::{TagKind, scan_docblock};
use steins_syntax::{
    ArgValue, CallExpr, Callee, Comment, NameRef, RefKind, SourceTree, Span, Stmt, StmtKind,
};

use crate::fold::Folder;
use crate::global_consts::global_const_fact;
use crate::{
    DEBUG_PHPDOC_TYPE_ID, DEBUG_TRACE_ID, DEBUG_TYPE_ID, DEBUG_VAR_DUMP_ID, DUMP_PHPDOC_TYPE_FQN,
    DUMP_TYPE_FQN,
};
use crate::assert_harness::{ASSERT_SINK, AssertObservation, observers_muted};
use crate::assign::eval_coalesce_fact;
use crate::builtin_returns::{BuiltinRung, OptionalRungs, builtin_call_rung, builtin_return_floor};
use crate::cond::{eval_ternary_fact_strat, total_op_fact};
use crate::contract::IsA;
use crate::cx::Cx;
use crate::declared_property::declared_property_arms;
use crate::descent::{project_call_summary, project_method_summary, summary_binds};
use crate::env::{
    ContractArm, Known, Store, Stratum, array_literal_fact, class_const_class_fact, singleton_fact,
};
use crate::offsets::shape_read_at;
use crate::project::{Diagnostic, Fix, FixEdit, Res};
use crate::return_arms::{call_return_arms_by_name, method_return_arms_by_callee};
use crate::walk::WalkCx;

// ---------------------------------------------------------------------------
// The dump surface (ADR-0053): requested introspection — an "answered question".
// Emitted mid-walk at the call position, reading (never binding) the walk's facts
// (§7 / §10); the plain per-scope pass only (`descent.is_none()`), so a site is
// dumped once. The explicit pair (D3) is recognized by resolved FQN; `var_dump`
// (D4) by the PHP fallback rule. Rendering shares the ONE speller (`spell_arms`).
// ---------------------------------------------------------------------------

/// The honest-incompleteness rendering (ADR-0053 §7): the dump knows nothing faithful
/// to spell about the expression. Never a guess, never a `mixed` pretense.
const DUMP_UNKNOWN: &str = "unknown";

/// The rendering of a domain guards have subtracted to **nothing** (issue #429),
/// spelled as PHPStan's own dump spells the empty type. The opposite of
/// [`DUMP_UNKNOWN`] in every way: that one says the analysis has no faithful
/// answer, this one says the answer is that no value reaches here.
const DUMP_NEVER: &str = "*NEVER*";

/// The `debug.phpdoc-type` rendering when the contract carrier is empty (ADR-0053
/// §2): no declared `@param`/native envelope narrows the expression — never a
/// synthesized type.
const DUMP_NO_CONTRACT: &str = "no declared contract";

/// Which explicit dump the reserved FQN names (ADR-0053 §2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum DumpFamily {
    /// `PHPStan\dumpType($e)` → `debug.type`: the trust-ordered best value fact.
    Type,
    /// `PHPStan\dumpPhpDocType($e)` → `debug.phpdoc-type`: the declared arm list.
    PhpDocType,
}

/// A rendered dump fact plus whether it rode an `Asserted`-stratum premise (ADR-0053
/// §2 / ADR-0052 §5): an asserted fact carries an explicit `(asserted)` marker so the
/// introspection surface never launders a docblock claim into a proven value.
struct DumpRendering {
    text: String,
    asserted: bool,
}

impl DumpRendering {
    /// A value fact, marked when it rode an `Asserted` premise.
    fn of_fact(fact: &Fact, stratum: Stratum) -> Self {
        DumpRendering { text: render_dump_fact(fact), asserted: stratum == Stratum::Asserted }
    }

    /// A declared arm list, marked when any arm is `Asserted`; `None` when the list
    /// has no faithful spelling and the next rung should answer.
    fn of_arms(cx: &Cx, arms: &[ContractArm]) -> Option<Self> {
        let text = render_contract_arms(cx, arms)?;
        let asserted = arms.iter().any(|a| a.stratum == Stratum::Asserted);
        Some(DumpRendering { text, asserted })
    }

    fn unknown() -> Self {
        DumpRendering { text: DUMP_UNKNOWN.to_owned(), asserted: false }
    }
}

/// The resolved function FQN a call names (ADR-0001), lowercase-normalized —
/// definition-insensitive (no index lookup, ADR-0053 §5: the reserved dump pair
/// is recognized regardless of whether a userland definition exists). Mirrors
/// [`Cx::resolve_function`]'s name computation but yields the FQN string.
pub(crate) fn resolved_fn_fqn(cx: &Cx, r: &NameRef) -> String {
    match r.kind {
        RefKind::FullyQualified => r.raw.to_ascii_lowercase(),
        RefKind::Qualified => {
            let ctx = cx.tree().ctx_at(r.offset);
            let first_len = r.raw.find('\\').unwrap_or(r.raw.len());
            let first = &r.raw[..first_len];
            let fqn = if let Some(t) = ctx.class_imports.get(&first.to_ascii_lowercase()) {
                format!("{t}{}", &r.raw[first_len..])
            } else if ctx.namespace.is_empty() {
                r.raw.clone()
            } else {
                format!("{}\\{}", ctx.namespace, r.raw)
            };
            fqn.to_ascii_lowercase()
        }
        RefKind::Unqualified => {
            let ctx = cx.tree().ctx_at(r.offset);
            let name = r.raw.to_ascii_lowercase();
            // A `use function` import resolves the name outright.
            if let Some(t) = ctx.fn_imports.get(&name) {
                return t.to_ascii_lowercase();
            }
            // Otherwise PHP tries the current-namespace candidate first; the global
            // fallback (bare `name`, no separator) never matches a reserved `PHPStan\`
            // FQN, so the namespace candidate is the only one recognition needs.
            if ctx.namespace.is_empty() {
                name
            } else {
                format!("{}\\{}", ctx.namespace.to_ascii_lowercase(), name)
            }
        }
        // ADR-0049 A8: `namespace\name` resolves against the enclosing namespace only
        // (no imports, no global fallback). In the global namespace it is `name` itself.
        RefKind::Relative => {
            let ctx = cx.tree().ctx_at(r.offset);
            let name = r.raw.to_ascii_lowercase();
            if ctx.namespace.is_empty() {
                name
            } else {
                format!("{}\\{}", ctx.namespace.to_ascii_lowercase(), name)
            }
        }
    }
}

/// Which explicit dump a `Callee::Function` call is, recognized by resolved FQN
/// (ADR-0053 §5): the reserved `PHPStan\` pair, definition-insensitive and
/// case-insensitive. `None` for every other call.
fn dump_family(cx: &Cx, call: &CallExpr) -> Option<DumpFamily> {
    let Callee::Function(_) = &call.receiver else { return None };
    let r = call.callee_ref.as_ref()?;
    match resolved_fn_fqn(cx, r).as_str() {
        DUMP_TYPE_FQN => Some(DumpFamily::Type),
        DUMP_PHPDOC_TYPE_FQN => Some(DumpFamily::PhpDocType),
        _ => None,
    }
}

/// Whether a call resolves to the **global** `var_dump()` under PHP's own name
/// resolution and fallback rule (ADR-0053 §5 / D4) — the `debug.var-dump` trigger.
/// The six enumerated legs:
///
/// - (a) `\var_dump($e)` — always;
/// - (b) unqualified in the root namespace — always;
/// - (c) unqualified in `namespace Foo;` — only if `Foo\var_dump` is provably
///   undefined (ambiguous or Unknown ⇒ no dump — silence is the safe side);
/// - (d) `Foo\var_dump($e)` qualified, or `use function Foo\var_dump;` — never;
///   `use function var_dump;` importing the global still dumps;
/// - (e) a method `$o->var_dump()` — never (different symbol space);
/// - (f) first-class/string callables — never (no argument expression to dump).
fn recognizes_var_dump(cx: &Cx, call: &CallExpr) -> bool {
    let Callee::Function(_) = &call.receiver else { return false };
    let Some(r) = call.callee_ref.as_ref() else { return false };
    name_reaches_global_var_dump(cx, r)
}

/// The name-resolution core of [`recognizes_var_dump`] (legs a–d; e/f are call-
/// shape questions its caller answers). Split out so the ADR-0070 survival
/// gate's dump-read recognition ([`is_dump_read_site`]) shares it verbatim.
///
/// [`is_dump_read_site`]: crate::walk::is_dump_read_site
pub(crate) fn name_reaches_global_var_dump(cx: &Cx, r: &NameRef) -> bool {
    match r.kind {
        // (a) `\var_dump` — the global builtin (a single segment, no namespace).
        RefKind::FullyQualified => r.raw.eq_ignore_ascii_case("var_dump"),
        // (d) `Foo\var_dump` — a qualified name resolves elsewhere.
        // A8: `namespace\var_dump` is relative to the current namespace with NO global
        // fallback, so it never denotes the global builtin — never a dump.
        RefKind::Qualified | RefKind::Relative => false,
        RefKind::Unqualified => {
            if !r.raw.eq_ignore_ascii_case("var_dump") {
                return false;
            }
            let ctx = cx.tree().ctx_at(r.offset);
            // (d) `use function ...\var_dump;` — resolves to the import target; only a
            // `use function var_dump;` naming the global is still the trigger.
            if let Some(t) = ctx.fn_imports.get("var_dump") {
                return t.eq_ignore_ascii_case("var_dump");
            }
            // (b) the root namespace: always the global.
            if ctx.namespace.is_empty() {
                return true;
            }
            // (c) in a namespace: only if `Ns\var_dump` is provably undefined (index
            // Absent) AND the dam is clear (dynamic code could otherwise mint it,
            // leaving existence Unknown — silence, the free safe side).
            let ns_fqn = format!("{}\\var_dump", ctx.namespace).to_ascii_lowercase();
            matches!(cx.index.resolve_function(&ns_fqn), Res::Absent) && cx.dam.is_clear()
        }
    }
}

/// A first-class callable `f(...)` (ADR-0049 §6 shape): a non-positional call with
/// all of `args`/`named_args` empty and no spread. It creates a `Closure`, not a
/// call — there is no argument expression at the site to dump (ADR-0053 §5 leg f),
/// and a reserved-name first-class callable is not a dumping call either.
pub(crate) fn is_first_class_callable(call: &CallExpr) -> bool {
    !call.positional_only && call.args.is_empty() && call.named_args.is_empty() && !call.has_spread
}

/// Render a value-domain [`Fact`] for the dump surface (ADR-0053 §7). Finite layers
/// (`Singleton`/`OneOf`) render value-precisely — the literal itself, not its base
/// type (what PHPStan's constant types render too). This reverses ADR-0053 §9's
/// collapse-to-base pin for the dump path only (the annotate/docblock renderer
/// keeps base-collapsed spelling — see [`render_finite_precise`]). Abstract layers
/// (`Refined`/`General`) render as the phpdoc keyword ladder, reusing the speller's
/// `preds_keyword` for refined strings. No faithful spelling renders [`DUMP_UNKNOWN`].
pub(crate) fn render_dump_fact(fact: &Fact) -> String {
    if let Some(members) = fact.finite_members() {
        return render_finite_precise(members).unwrap_or_else(|| DUMP_UNKNOWN.to_owned());
    }
    match fact {
        Fact::Refined { base: Base::Int, refinement: Refinement::Int(r), nullable } => {
            with_null(int_range_keyword(*r), *nullable)
        }
        Fact::Refined { base: Base::String, refinement: Refinement::Str(p), nullable } => {
            with_null(steins_contract::spell::preds_keyword(*p), *nullable)
        }
        Fact::Refined { base, nullable, .. } => with_null(base_keyword(*base).to_owned(), *nullable),
        Fact::General { base, nullable } => with_null(base_keyword(*base).to_owned(), *nullable),
        // A union spells arm by arm through this same speller, joined by `|`
        // (issue #339) — `int|non-decimal-int-string` is the abstract form of
        // what the finite layers have always printed as `1|'x'`. The arms carry
        // no `null`; the union's own flag adds it once, at the end.
        Fact::Union { arms, nullable } => {
            let spelled: Vec<String> = arms
                .iter()
                .map(|(base, known)| {
                    let arm = match known {
                        ArmKnown::Refined(r) => Fact::refined(*base, *r, false),
                        ArmKnown::Whole => Fact::General { base: *base, nullable: false },
                        // A bool-literal arm is one value, and the finite path above
                        // spells a value precisely: `string|true`, not `string|bool`
                        // (ADR-0093 §2).
                        ArmKnown::Bool(b) => Fact::Singleton(Val::Bool(*b)),
                    };
                    render_dump_fact(&arm)
                })
                .collect();
            with_null(spelled.join("|"), *nullable)
        }
        // The abstract array stratum (ADR-0062 `Fact::Shape`, S2): routed through
        // the same ONE speller as the contract-arm and concrete-value paths.
        Fact::Shape { shape, nullable } => render_shape_fact(shape, *nullable),
        // Finite layers are handled above.
        Fact::Singleton(_) | Fact::OneOf(_) => unreachable!("finite_members handled above"),
    }
}

/// Spell an abstract [`ShapeFact`] for the dump surface (ADR-0062 §6, D4) — the
/// same array-vocabulary decision [`render_contract_arms`]'s `Shape` arm and
/// [`render_finite_precise`]'s concrete-array path make, run over the flow-side
/// fact form. Every field/tail slot recurses through [`render_dump_fact`] (the
/// domain's `Fact` is recursive, ADR-0062 §3). [`describe_fact`] inherits it for
/// `phpdoc.*-mismatch` messages, so the diagnostic and dump surfaces agree.
///
/// No declared-arm fallback for a `None` field slot ([`render_shape_fact_flow`]
/// is the variant that has one) — every caller here has no arm list in hand
/// (a nested field, or a caller with none to offer).
///
/// [`describe_fact`]: crate::describe_fact
pub(crate) fn render_shape_fact(shape: &ShapeFact, nullable: bool) -> String {
    render_shape_fact_flow(shape, nullable, &[])
}

/// [`render_shape_fact`] with a **declared-arm fallback** for a field whose
/// value-lane slot is `None` (issue #424): `steins-contract::to_fact`'s
/// float/int floor deliberately never lowers a `float`-typed field, so that
/// field's slot is `None` from the seed — sound while the shape is freshly
/// seeded (the caller spells straight from the arm lane then, S3), but once
/// S4 flow-refines ANY key of the same array the render switches to this
/// fact-lane speller, and without a fallback the float sibling would degrade
/// to `mixed` for no reason of its own. `fallback_arms` is searched
/// (`steins_contract::spell::spell_shape_field`) only for fields whose slot
/// is empty — a populated slot (the narrowing's own finding) always wins.
fn render_shape_fact_flow(
    shape: &ShapeFact,
    nullable: bool,
    fallback_arms: &[ContractArm],
) -> String {
    use steins_domain::{KeyClass, Presence, Tail};

    let is_list = shape.is_list == Certainty::Yes;
    // The degenerate forms (A-G1) spell as the generic vocabulary, not a brace
    // shape with only a tail: `array`, `array<K, V>`, `list<T>` — both what they
    // lowered from and what they round-trip back to. `covers` does not gate this:
    // a fieldless covers-bearing fact still spells the generic keyword (PHPStan's
    // own `non-empty-array` for an `array_key_exists` join).
    if shape.fields.is_empty()
        && let Tail::Unsealed { key, value } = &shape.tail
    {
        let val = value.as_ref().map(|f| render_dump_fact(f));
        // Printed only where narrower than `array-key`; dropped for a list.
        let key_text = match key {
            KeyClass::ArrayKey => None,
            KeyClass::Int => Some("int"),
            KeyClass::Str => Some("string"),
        };
        // A key-agnostic, value-agnostic tail IS plain `array`. A denotational
        // `No` (never `Yes`, handled above) is Phan's `associative-array`.
        let not_list = shape.is_list == Certainty::No;
        let body = steins_contract::spell::spell_generic_array(
            is_list,
            not_list,
            shape.non_empty,
            key_text,
            val.as_deref(),
        );
        return with_null(body, nullable);
    }
    // Field order follows PROVENANCE (issue #327): a shape that witnessed its
    // construction prints the order it saw (`['b'=>1,'a'=>$x]` is
    // `array{b: 1, a: int}`, matching the reference implementation). A shape with
    // a merely *declared* order keeps canonical key order — Steins saying
    // `array{b: int, a: string}` is an order-agnostic key set (ADR-0062 §2, RFC
    // #14939), the registered divergence between the two provenances.
    let ordered: Vec<&(VKey, Presence, Option<Box<Fact>>)> = match &shape.order {
        Some(order) => order
            .iter()
            .filter_map(|k| shape.fields.iter().find(|(fk, _, _)| fk == k))
            .collect(),
        None => shape.fields.iter().collect(),
    };
    let fields: Vec<(VKey, bool, String)> = ordered
        .into_iter()
        .filter(|(_, p, _)| !matches!(p, Presence::Absent))
        .map(|(k, p, slot)| {
            let value = slot.as_ref().map_or_else(
                || shape_field_fallback(fallback_arms, k).unwrap_or_else(|| "mixed".to_owned()),
                |f| render_dump_fact(f),
            );
            (k.clone(), p.is_required(), value)
        })
        .collect();
    let tail = match &shape.tail {
        Tail::Sealed => steins_contract::spell::ShapeTail::Sealed,
        Tail::Unsealed { key: KeyClass::ArrayKey, value: None } => {
            steins_contract::spell::ShapeTail::Untyped
        }
        Tail::Unsealed { key, value } => {
            let val_spelling = value.as_ref().map_or_else(|| "mixed".to_owned(), |f| render_dump_fact(f));
            let key_spelling = match key {
                KeyClass::ArrayKey => None,
                KeyClass::Int => Some("int".to_owned()),
                KeyClass::Str => Some("string".to_owned()),
            };
            steins_contract::spell::ShapeTail::Typed { key: key_spelling, value: val_spelling }
        }
    };
    let body = steins_contract::spell::spell_shape(is_list, shape.non_empty, &fields, &tail);
    with_null(body, nullable)
}

/// The declared spelling of field `k`, read off `arms` — the first arm whose
/// `Shape` declares `k` wins ([`steins_contract::spell::spell_shape_field`]).
/// `None` when no arm declares it (an unsealed-tail addition the guard
/// admitted, or `arms` itself carries nothing shaped). Issue #424's fallback:
/// [`render_shape_fact_flow`]'s only caller of this.
fn shape_field_fallback(arms: &[ContractArm], k: &VKey) -> Option<String> {
    arms.iter().find_map(|a| steins_contract::spell::spell_shape_field(&a.ty, k))
}

/// Value-precise spelling of a finite value set (`Singleton`/`OneOf` members) for
/// the dump surface: int/float/bool literals verbatim, string literals through the
/// shared speller's escaping ([`steins_contract::spell::string_literal`]), `null`
/// as `null`, and (ADR-0062 §6) an array member through the shared D4 spelling
/// ([`steins_contract::spell::spell_val`]: `list{…}` or `array{…}`, recursing).
/// Members sorted+deduped, joined with `|`. `None` only for an empty slice
/// (unreachable from `Fact::finite_members`).
fn render_finite_precise(members: &[Val]) -> Option<String> {
    let mut vals = members.to_vec();
    vals.sort();
    vals.dedup();
    // Emit in the canonical spelling order `summarize_vals` fixes (int, float,
    // string, bool, null) — kept stable and PHPStan-shaped for readable output.
    let mut parts: Vec<String> = Vec::with_capacity(vals.len());
    parts.extend(vals.iter().filter_map(|v| match v {
        Val::Int(n) => Some(n.to_string()),
        _ => None,
    }));
    parts.extend(vals.iter().filter_map(|v| match v {
        Val::Float(f) => Some(steins_domain::php_float_repr(*f)),
        _ => None,
    }));
    parts.extend(vals.iter().filter_map(|v| match v {
        // A byte string has no phpdoc literal spelling, so the dump surface shows
        // PHP's own escape form instead of a lossy character.
        Val::Str(s) => Some(
            s.as_str().map_or_else(|| s.to_php_literal(), steins_contract::spell::string_literal),
        ),
        _ => None,
    }));
    // Both bool literals present == the whole `bool` type — PHPStan renders `bool`,
    // not `false|true`. A single bool literal stays precise.
    match (vals.contains(&Val::Bool(true)), vals.contains(&Val::Bool(false))) {
        (true, true) => parts.push("bool".to_owned()),
        (true, false) => parts.push("true".to_owned()),
        (false, true) => parts.push("false".to_owned()),
        (false, false) => {}
    }
    if vals.contains(&Val::Null) {
        parts.push("null".to_owned());
    }
    // Array members: D4 spelling, appended last (scalars first, arrays after).
    parts.extend(vals.iter().filter_map(|v| match v {
        Val::Array(_) => Some(steins_contract::spell::spell_val(v)),
        _ => None,
    }));
    (!parts.is_empty()).then(|| parts.join("|"))
}

/// Append `|null` when the fact admits null (the honest nullable spelling).
fn with_null(s: String, nullable: bool) -> String {
    if nullable { format!("{s}|null") } else { s }
}

/// The bare phpdoc keyword for a scalar base.
fn base_keyword(b: Base) -> &'static str {
    match b {
        Base::Int => "int",
        Base::Float => "float",
        Base::String => "string",
        Base::Bool => "bool",
    }
}

/// Fold each enum whose **whole** declared case set is present back into one
/// [`ContractTy::Class`] arm (issue #429) — the inverse of
/// [`expand_enum_case_arms`], applied at the rendering boundary only.
///
/// Purely a spelling rule, and it belongs on this side of the ADR-0052 §4 cut for
/// the reason the ADR states: the expansion is what makes the domain finite and
/// subtractable, while `Suit` and `Suit::Hearts|Suit::Spades|Suit::Clubs` denote
/// one set, so which of the two a reader sees is rendering policy. The collapsed
/// arm keeps the first case arm's position, so declaration order survives.
///
/// [`expand_enum_case_arms`]: crate::refine::expand_enum_case_arms
fn collapse_whole_enums(cx: &Cx, tys: impl Iterator<Item = ContractTy>) -> Vec<ContractTy> {
    let tys: Vec<ContractTy> = tys.collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for ty in &tys {
        if let ContractTy::EnumCase { enum_fqn, .. } = ty {
            *counts.entry(enum_fqn.as_str()).or_default() += 1;
        }
    }
    let whole: HashSet<&str> = counts
        .into_iter()
        .filter(|(fqn, n)| cx.enum_case_names(fqn).is_some_and(|all| all.len() == *n))
        .map(|(fqn, _)| fqn)
        .collect();
    if whole.is_empty() {
        return tys;
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: Vec<ContractTy> = Vec::with_capacity(tys.len());
    for ty in &tys {
        match ty {
            ContractTy::EnumCase { enum_fqn, .. } if whole.contains(enum_fqn.as_str()) => {
                if seen.insert(enum_fqn.as_str()) {
                    out.push(ContractTy::Class(enum_fqn.clone()));
                }
            }
            other => out.push(other.clone()),
        }
    }
    out
}

/// How an int interval spells on the dump surface — shares
/// [`steins_contract::spell::int_range_keyword`] with the contract-arm path so
/// the two can't disagree about a range (issue #90). [`describe_fact`] keeps its
/// own keyword prose since a finding message reads better with phpdoc sugar.
///
/// [`describe_fact`]: crate::describe_fact
fn int_range_keyword(r: IntRange) -> String {
    steins_contract::spell::int_range_keyword(r)
}

/// Render a narrowed contract-fact arm list (ADR-0052 §1 carrier) for the dump
/// surface, or `None` when the list has no faithful spelling (the caller falls to
/// honest unknown).
///
/// One speller now, [`steins_contract::spell::spell_arms`], for scalar arms and
/// class arms alike — including the **mixed** lists ADR-0093 §3 adopted:
/// `DateTime|false`, `'foo'|stdClass`, `stdClass|false|null`. Before that ruling
/// this function kept a second loop for the *pure* class/`null` case and refused
/// every mixture, so `date_create($s)` dumped `unknown` while its `DateTime|false`
/// arms sat in the lane, spellable, fifty lines away.
///
/// Two things this side owns that the speller cannot, both needing the class
/// index: the whole-enum collapse below, and **source casing** — a class arm
/// stores a normalized (lowercased) FQN, and PHPStan prints what the declaration
/// wrote, so each class-shaped arm is re-cased through [`Cx::class_display_fqn`]
/// on the way in, at every depth: a class nested inside an array arm
/// (`array<DateTime>`) is re-cased as a top-level one is, since issue #699 made
/// `resolve_class_arms` resolve it in the first place.
///
/// An enum whose cases are ALL still present collapses back to the enum's own
/// name first (issue #429): the expanded case set and the declaration denote the
/// same thing, and a reader who narrowed nothing must be shown what they wrote.
pub(crate) fn render_contract_arms(cx: &Cx, arms: &[ContractArm]) -> Option<String> {
    let mut tys: Vec<ContractTy> = collapse_whole_enums(cx, arms.iter().map(|a| a.ty.clone()))
        .into_iter()
        .map(|ty| source_cased(cx, ty))
        .collect();
    // The float arms as PHPStan's `TypeCombinator` prints them: `float<0, 1>|
    // float<1, 2>` is `float<0.0, 2.0>`, `float|float<0, 1>` is `float`. Only
    // the float family: the general `dedup_arms` would fold `int|float` to
    // `float`, since a `float` *contract* admits ints, which no dump may print.
    steins_contract::normalize::absorb_float_arms(&mut tys);
    steins_contract::spell::spell_arms(&tys)
}

/// Recover a class-shaped arm's DECLARED casing (`datetime` → `DateTime`), the
/// one thing [`render_contract_arms`] must do before handing the list to a
/// speller that has no class index. Everything else passes through untouched.
fn source_cased(cx: &Cx, ty: ContractTy) -> ContractTy {
    match ty {
        // `Suit::Hearts`, PHPStan's own spelling, with the enum's declared casing
        // recovered the way a class arm's is (issue #429).
        ContractTy::EnumCase { enum_fqn, case } => {
            ContractTy::EnumCase { enum_fqn: cx.class_display_fqn(&enum_fqn), case }
        }
        other => other.map_class_names(&mut |n| cx.class_display_fqn(n)),
    }
}

/// The dump spelling of a declared lane the branch's guards NARROWED (issue #429),
/// or `None` when the lane says no more than the declaration and the rungs below
/// should answer.
///
/// Two things qualify, and only two:
///
/// * a lane **subtracted to nothing** ([`Store::contract_emptied`]) —
///   [`DUMP_NEVER`]. Every arm was `Verified` and every guard that deleted one was
///   a native runtime test, so this is the statement that no value reaches the
///   position, not a guess;
/// * a lane that is entirely enum cases of ONE enum and holds **fewer than all**
///   of them. The unnarrowed case set denotes exactly what `Suit` denotes, and
///   spelling out every case there would make an untouched parameter dump as a
///   union nobody wrote.
///
/// Mixed lanes, class lanes, scalar lanes and the array vocabulary all decline:
/// their narrowing has other carriers with their own dump rungs, and this one
/// exists for the domain that has no other home.
fn narrowed_lane_dump(cx: &Cx, store: &Store, var: &str) -> Option<String> {
    if store.contract_emptied(var) {
        return Some(DUMP_NEVER.to_owned());
    }
    let arms = store.contract_arms(var)?;
    let mut of: Option<&str> = None;
    for a in arms {
        let ContractTy::EnumCase { enum_fqn, .. } = &a.ty else { return None };
        if *of.get_or_insert(enum_fqn.as_str()) != enum_fqn.as_str() {
            return None;
        }
    }
    if cx.enum_case_names(of?).is_some_and(|all| all.len() == arms.len()) {
        return None;
    }
    render_contract_arms(cx, arms)
}

/// Does a carrier below rung 2b already prove `var` a proper subtype of `class`
/// (issue #909)? The carrier is the one rung 2c or 3 would render: the heap's
/// lower-bound class when there is one, else every surviving declared arm (a
/// class or enum case that is-a `class`). An empty lane proves nothing.
///
/// Only a `Verified` carrier in an unpoisoned scope counts. A `@param` arm says
/// less than the guard the walk just executed, and a reference, `extract` or a
/// by-reference capture can rebind the variable behind a carrier the guard
/// itself re-checked.
///
/// An intersection arm does not count although it may be is-a `class`: the arm
/// renderer has no spelling for it, so yielding would print `unknown` where the
/// guard class is the better answer.
fn carrier_is_a(cx: &Cx, store: &Store, var: &str, class: &str, poisoned: bool) -> bool {
    if poisoned {
        return false;
    }
    // A proper subtype only: a carrier naming the guard class itself says no
    // more than the `Member`.
    let is_a = |sub: &str| {
        !sub.trim_start_matches('\\').eq_ignore_ascii_case(class.trim_start_matches('\\'))
            && cx.is_a(sub, class) == IsA::Yes
    };
    let arm_is_a = |a: &ContractArm| {
        a.stratum == Stratum::Verified
            && match &a.ty {
                ContractTy::Class(c) => is_a(c),
                ContractTy::EnumCase { enum_fqn, .. } => is_a(enum_fqn),
                _ => false,
            }
    };
    // The heap object comes from a native hint only, so it is `Verified`, and
    // it renders first (rung 2c).
    if let Some(obj) = store.obj_of(var) {
        return is_a(&obj.class);
    }
    store.contract_arms(var).is_some_and(|arms| !arms.is_empty() && arms.iter().all(arm_is_a))
}

/// The `Known::bound` provenance every S4 flow refinement stamps on a shape
/// fact. Two things read it: `annotate` (as prose) and [`shape_is_flow_refined`]
/// (as the dump-preference signal), which is why it is a constant rather than a
/// literal at each site.
pub(crate) const SHAPE_REFINED: &str = "narrowed array shape";

/// Has this shape fact been refined by the flow, rather than merely seeded from a
/// declaration? Two independent signals, since S4 operators leave different
/// traces: a witnessed field is presence promotion's own record (ADR-0062 §3),
/// and [`SHAPE_REFINED`] covers operators with no structural mark
/// (`set_non_empty`, `set_is_list`, `mark_absent`, the collapse mint).
fn shape_is_flow_refined(fact: &Fact, known: &Known) -> bool {
    if known.bound.as_deref() == Some(SHAPE_REFINED) {
        return true;
    }
    let Fact::Shape { shape, .. } = fact else { return false };
    shape
        .fields
        .iter()
        .any(|(_, p, _)| matches!(p, steins_domain::Presence::Required { witnessed: true }))
}

/// A dump argument and what it is read against: the one context every rung of
/// [`best_dump_type`] reads.
struct DumpArg<'d, 'a, 'w> {
    w: &'d WalkCx<'a, 'w>,
    value: &'d ArgValue,
    env: &'d HashMap<String, Known>,
    store: &'d Store,
    /// The argument's span start — the provenance anchor for the issue-#60
    /// value-lane descent (its findings are suppressed, so this surfaces only in
    /// the bound params' internal provenance strings).
    span_start: u32,
    /// Whether the §2.7 resource folds (ADR-0097) may answer for this argument:
    /// true only where nothing else in the dumping call runs before it, since the
    /// handle's state is read on the store the statement started with. See
    /// `resource::folds`' module doc.
    fold_resources: bool,
}

/// One rung of [`best_dump_type`]: its rendering of the argument, or `None` to
/// let the next rung answer.
type DumpRung = fn(&DumpArg, &mut dyn Folder) -> Option<DumpRendering>;

/// The rungs of [`best_dump_type`], in trust order. Strictly first-match: no rung
/// carries state to a later one. The ternary and `??` rungs record the arms PHP
/// never evaluates as they answer ([`dump_ternary`]); that is a fact about the
/// source, and the same whichever rung runs next.
const DUMP_RUNGS: &[DumpRung] = &[
    dump_var,
    dump_offset_read,
    dump_ternary,
    dump_coalesce,
    dump_total_op,
    dump_prop_fact,
    dump_prop_declared,
    dump_global_const,
    dump_literal,
    dump_array_literal,
    dump_class_const,
    dump_union_fold,
    dump_call_summary,
    dump_method_summary,
    dump_builtin_call,
    dump_call_floor,
    dump_method_floor,
];

/// The best value fact of a dump argument, in the trust order (ADR-0052 §1 /
/// ADR-0037): a proven value fact, else the object holder's exact class / membership,
/// else the narrowed declared-arm list, else honest unknown. Drives `debug.type` and
/// `debug.var-dump` (identical rendering, identical fact source, ADR-0053 §2).
///
/// The ladder is [`DUMP_RUNGS`]; the first rung to answer wins.
fn best_dump_type(
    w: &WalkCx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    env: &HashMap<String, Known>,
    store: &Store,
    span_start: u32,
    fold_resources: bool,
) -> DumpRendering {
    let arg = DumpArg { w, value, env, store, span_start, fold_resources };
    let mut rendering = DUMP_RUNGS
        .iter()
        .find_map(|rung| rung(&arg, folder))
        .unwrap_or_else(DumpRendering::unknown);
    // A variable a condition past the path cap read (ADR-0106 §2.1): the cutoff
    // names itself, so a coarse dump is not read as the condition's whole proof.
    if let ArgValue::Var(name) = value
        && store.paths_capped.contains(name)
    {
        rendering.text.push_str(" (paths capped)");
    }
    rendering
}

/// A variable: its own lanes, in trust order, ending in honest unknown rather than
/// falling to the expression rungs below.
fn dump_var(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Var(name) = arg.value else { return None };
    let (cx, store) = (arg.w.cx, arg.store);
    // 1. A proven value fact (the four-layer value domain), carrying its stratum.
    if let Some(known) = arg.env.get(name)
        && let Some(fact) = &known.fact
    {
        // A-G1a, applied to spelling: declared fidelity the fact domain cannot
        // express (class-typed slots, exotic key contracts) lives in the ALIGNED
        // arm, and an UNREFINED shape fact is by construction a lossy lowering
        // of that one arm — so a freshly seeded binding spells from the arm
        // lane while both describe the same thing.
        //
        // **S4 flips it once flow refinement exists** (the S3 note at this site
        // said it would have to): a fact carrying a witnessed field, or one
        // minted by arm subtraction, states something the declared arm does
        // not, and spelling the arm would report the declaration back at a
        // caller who just narrowed it. [`shape_is_flow_refined`] is the test.
        if matches!(fact, Fact::Shape { .. })
            && !shape_is_flow_refined(fact, known)
            && let Some(arms) = store.contract_arms(name)
            && let Some(rendering) = DumpRendering::of_arms(cx, arms)
        {
            return Some(rendering);
        }
        // Flow-refined (or arm-less): the fact-lane spelling, same as the
        // fallthrough below — except a `Shape` still keeps a fallback to
        // the declared arms for any field the S4 narrowing didn't touch
        // (issue #424). `to_fact`'s float/int floor leaves such a field's
        // value-lane slot `None` from the seed; without this, the ONE
        // switch above (full arm text vs. full fact text) would make that
        // field read `mixed` the moment a sibling key got narrowed.
        if let Fact::Shape { shape, nullable } = fact {
            let fallback: Vec<ContractArm> = store
                .contract_arms(name)
                .unwrap_or(&[])
                .iter()
                .map(|a| ContractArm::new(source_cased(cx, a.ty.clone()), a.stratum))
                .collect();
            // A proven shape that takes a field from the declaration is, as a whole, a claim.
            let declared_field = shape.fields.iter().any(|(k, p, slot)| {
                slot.is_none()
                    && !matches!(p, steins_domain::Presence::Absent)
                    && shape_field_fallback(&fallback, k).is_some()
            });
            let fallback_claims = fallback.iter().any(|a| a.stratum == Stratum::Asserted);
            return Some(DumpRendering {
                text: render_shape_fact_flow(shape, *nullable, &fallback),
                asserted: known.stratum == Stratum::Asserted
                    || (declared_field && fallback_claims),
            });
        }
        return Some(DumpRendering::of_fact(fact, known.stratum));
    }
    // 1b. A declared lane the guards on this path have NARROWED (issue #429),
    //     above every object rung for rung 2b's reason: a guard the walk just
    //     executed is strictly stronger than the declaration it narrowed, and
    //     printing `Suit` inside `if ($s === Suit::Hearts)` would report the
    //     declaration back at a reader who had already refined it. An
    //     un-narrowed lane declines here and the declaration wins, exactly as
    //     before.
    if let Some(text) = narrowed_lane_dump(cx, store, name) {
        return Some(DumpRendering { text, asserted: false });
    }
    // 2. An object holder whose class the heap proved EXACT — the allocation's
    //    own class, rendered source-cased and namespace-qualified (matching
    //    PHPStan).
    if let Some(obj) = store.obj_of(name)
        && obj.class_exact
    {
        return Some(DumpRendering { text: cx.class_display_fqn(&obj.class), asserted: false });
    }
    // 2b. The N4 `Member{yes:[…]}` carrier (ADR-0052 §1): a var an `instanceof`
    //     guard bound to a class. A single-yes-member set renders that class; a
    //     multi-member set falls through. Bound at `Verified` (a live-branch
    //     `instanceof`) => never `(asserted)`.
    //
    //     Above the lower-bound heap class, not below it: since a declared
    //     parameter is a heap object (issue #388) the two co-occur, and a guard
    //     the walk just executed is strictly stronger than the declaration it
    //     narrowed — rendering `Box` inside `if ($b instanceof Sub)` would report
    //     the declaration back at a reader who had already refuted it.
    //
    //     It yields to a carrier already more specific than the guard (issue
    //     #909): a `Dog $d` under `instanceof Animal` is still a `Dog`, so the
    //     heap class or the surviving arm list renders below.
    if let Some(m) = store.member_of(name)
        && let [only] = m.yes.as_slice()
        && !carrier_is_a(cx, store, name, only, arg.w.scope.poisoned)
    {
        return Some(DumpRendering { text: cx.class_display_fqn(only), asserted: false });
    }
    // 2c. An object holder whose class is only a lower bound — a `$this` seed, a
    //     declared parameter, a returned non-exact object. Still the object's
    //     own fact and still above the declared arms, which for such a variable
    //     say the same thing one rung less directly.
    if let Some(obj) = store.obj_of(name) {
        return Some(DumpRendering { text: cx.class_display_fqn(&obj.class), asserted: false });
    }
    // 3. The narrowed declared-arm list (contract carrier).
    if let Some(arms) = store.contract_arms(name)
        && let Some(rendering) = DumpRendering::of_arms(cx, arms)
    {
        return Some(rendering);
    }
    // 4. Honest unknown.
    Some(DumpRendering::unknown())
}

/// A constant-key read against an abstract shape (ADR-0062 §4, S3): the declared
/// field's value slot. Every no-fact outcome (optional field, unknown slot,
/// declared absence) falls through.
fn dump_offset_read(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::OffsetRead { base, key } = arg.value else { return None };
    let poisoned = arg.w.scope.poisoned;
    let (read, stratum) = shape_read_at(base, key, arg.env, poisoned)?;
    Some(DumpRendering::of_fact(&read.into_fact()?, stratum))
}

/// A ternary `$c ? A : B` (ADR-0031, issue #625): the guard's verdict picks the
/// taken arm's fact, an undecided guard joins both. Above the fold for the reason
/// the `??` rung is: a ternary is never a literal the folder can reach, so without
/// this rung a fully-decided `true ? 1 : 2` dumped `unknown` while
/// `$t = true ? 1 : 2;` bound `1`. That asymmetry is the defect issue #625 names:
/// `eval_ternary_fact` existed and worked, and was wired into the assignment seam
/// alone. The stratum is the assignment seam's, from the same
/// `eval_ternary_fact_strat`, so the two seams cannot disagree about `(asserted)`
/// any more than about the fact itself.
///
/// # This rung marks the untaken arm dead, and that is deliberate
///
/// `eval_ternary_fact` records the untaken arm of a decided guard as proven
/// unevaluated (ADR-0052 §6). The alternative considered was a non-marking variant
/// for this seam, on the theory that the dump surface is a second reader and might
/// double-mark. It is not needed and it would be wrong:
///
/// - `emit_dumps` gates on `descent.is_none()`, so this runs exactly once per dump
///   site, in the plain per-scope walk — there is no second pass to double-mark
///   from.
/// - The deadness is true of the source, not of the seam that noticed it. PHP
///   evaluates one arm of a ternary wherever it is written, so a finding inside
///   `dumpType($x === 2 ? f("bad") : 0)` with `$x` proven `1` is the same false
///   positive the assignment seam already suppresses. Declining to mark here would
///   reintroduce, for deadness, exactly the by-seam disagreement this rung exists
///   to remove.
/// - The record is idempotent by construction: `w.dead` is read through
///   `in_dead`'s `any()` predicate, so a span pushed twice decides identically to
///   one pushed once. A duplicate would cost a `Span`, never a verdict.
fn dump_ternary(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Ternary { cond, then_val, then_span, else_val, else_span } = arg.value else {
        return None;
    };
    let (fact, stratum) = eval_ternary_fact_strat(
        arg.w,
        folder,
        cond,
        then_val,
        else_val,
        (*then_span, *else_span),
        arg.env,
        arg.store,
    )?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// A `??` chain (ADR-0052 §6 + ADR-0062 A-G11, S5): the spine's join under the
/// left-to-right `¬isset` premise ladder, where a KeyCover discharges. Above the
/// fold since a `??` is never a literal the folder can reach.
fn dump_coalesce(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Coalesce(a, b, rhs_span) = arg.value else { return None };
    let (fact, stratum) =
        eval_coalesce_fact(arg.w, folder, a, b, *rhs_span, arg.env, Some(arg.store))?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// A value-position operator — a comparison, `<=>`, a connective, `!`, a cast, a
/// concatenation or `isset(…)`, through `total_op_fact` — placed as the `??` rung
/// is. Total, so lower rungs never see one: the decided value where the operands
/// decide it, the operator's floor (`bool`, `int<-1, 1>`, the cast target's base,
/// `string`) where they do not, never `unknown`.
fn dump_total_op(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let poisoned = arg.w.scope.poisoned;
    let (fact, stratum) =
        total_op_fact(arg.w, folder, arg.value, arg.env, Some(arg.store), poisoned)?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// A depth-1 property fetch `$var->prop` (ADR-0052 §7, Gap B): the allocation-keyed
/// heap property fact (alias-correct, ADR-0036). Escaped-then-swept props carry no
/// fact and fall through to the declared floor below; a readonly prop survives.
/// Deeper chains (`$a->b->c`) lower to `Other`, never here.
fn dump_prop_fact(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::PropFetch { var, prop } = arg.value else { return None };
    if arg.w.scope.poisoned {
        return None;
    }
    let fact = arg.store.prop_fact(arg.w.cx, var, prop)?;
    Some(DumpRendering::of_fact(fact, arg.store.prop_stratum(var, prop)))
}

/// The same fetch with NO in-trace fact (ADR-0049 A20, issue #620): the property's
/// DECLARED type, read off the receiver's declared class through the
/// declared-receiver lane. Strictly below [`dump_prop_fact`] — a write the trace saw
/// states what this slot holds *now*, the declaration only what it may ever hold —
/// which is also why a written-then-swept or unspellable-rvalue write lands here
/// rather than on `unknown`: it recorded nothing to beat the floor.
fn dump_prop_declared(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::PropFetch { var, prop } = arg.value else { return None };
    if arg.w.scope.poisoned {
        return None;
    }
    let arms = declared_property_arms(arg.w.cx, arg.store, var, prop)?;
    DumpRendering::of_arms(arg.w.cx, &arms)
}

/// A bare global constant (ADR-0094, issue #598), above the literal rung for the
/// same reason the operator family sits there: the literal seam can only carry a
/// single value, and most of what ADR-0094 §3 rules is not one — `PHP_EOL`
/// defaults to the union `\"\\n\"|\"\\r\\n\"` and `PHP_VERSION_ID` to the range
/// the declared target spans. A single-valued constant answers the same either
/// way; the resolver is one function.
fn dump_global_const(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::GlobalConst(r) = arg.value else { return None };
    let (fact, stratum) = global_const_fact(arg.w.cx, r)?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// A resolved literal/foldable value fact, above every call rung below (a
/// fully-literal call folds to a Singleton, ADR-0056 §4). Stratum comes from the
/// resolution itself so a fold over an Asserted project-call summary stays
/// Asserted (issue #127).
fn dump_literal(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let (cx, poisoned) = (arg.w.cx, arg.w.scope.poisoned);
    let (lit, stratum) = cx.resolve_literal_strat(arg.value, arg.env, poisoned, folder)?;
    Some(DumpRendering::of_fact(&singleton_fact(&lit)?, stratum))
}

/// An array literal [`dump_literal`] could not prove whole (issue #327): the shape
/// its observed keys denote, with an unknown slot per unresolved element.
fn dump_array_literal(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Array(items) = arg.value else { return None };
    let (cx, poisoned) = (arg.w.cx, arg.w.scope.poisoned);
    let (fact, stratum) =
        array_literal_fact(cx, folder, items, arg.env, poisoned, Some(arg.store))?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// The `::class` magic constant (issue #236): FQN literal when written, the
/// `class-string` refinement when relative. Verified — PHP's own claim.
fn dump_class_const(arg: &DumpArg, _: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::ClassConst(sc, name) = arg.value else { return None };
    let fact = class_const_class_fact(arg.w.cx, arg.w.scope, sc, name)?;
    Some(DumpRendering::of_fact(&fact, Stratum::Verified))
}

/// The member-wise union fold (issue #74): a bounded union-of-constants argument
/// is enumerated, each combination folded through the same seam a literal call
/// takes, and the answers composed. Sits above every type rung below — this is a
/// value the real engine answered, member by member.
fn dump_union_fold(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Call(name, args) = arg.value else { return None };
    let poisoned = arg.w.scope.poisoned;
    let (fact, stratum, _prov) = arg.w.cx.try_union_fold(name, args, arg.env, poisoned, folder)?;
    Some(DumpRendering::of_fact(&fact, stratum))
}

/// A project-function call in argument position (issue #60): the T0 return-fact
/// summary, where the assignment ladder puts it (fold, then summary, then builtin
/// envelope, then arms). `summary_binds` keeps the two forms identical. Findings
/// go to a scratch since the dump surface never emits for the callee, and
/// `descent: None` is sound because `emit_dumps` runs only in the plain per-scope
/// pass.
fn dump_call_summary(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Call(name, args) = arg.value else { return None };
    let (cx, poisoned) = (arg.w.cx, arg.w.scope.poisoned);
    let mut scratch: Vec<Diagnostic> = Vec::new();
    let summary = project_call_summary(
        cx, folder, name, args, arg.env, arg.store, poisoned, arg.span_start, None, &mut scratch,
    )?;
    let sv = summary.value?;
    summary_binds(&sv.fact).then(|| DumpRendering::of_fact(&sv.fact, sv.stratum))
}

/// A method / static call in argument position (issue #386): the same rung, one
/// resolver over, and the same `summary_binds` gate — so `dumpType($b->get())` and
/// `$v = $b->get(); dumpType($v)` cannot disagree. `w` carries the frame, so
/// `$this->m()` and `self::m()` resolve here where the frame-less seams decline.
/// The **value** component only: an object result has no rendering in value
/// position (ADR-0057 B5), which is why `dumpType($b->makeFoo())` stays unknown.
fn dump_method_summary(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::MethodCall { callee, args, named } = arg.value else { return None };
    let w = arg.w;
    let mut scratch: Vec<Diagnostic> = Vec::new();
    let summary = project_method_summary(
        w.cx,
        folder,
        callee,
        args,
        named,
        arg.env,
        arg.store,
        w.this_exact,
        w.enclosing_class,
        w.scope.poisoned,
        arg.span_start,
        None,
        &mut scratch,
    )?;
    let sv = summary.value?;
    summary_binds(&sv.fact).then(|| DumpRendering::of_fact(&sv.fact, sv.stratum))
}

/// A builtin call the fold could not reach: the builtin-call ladder
/// ([`builtin_call_rung`]) the assignment seam climbs, so `dumpType(gettype($h))`
/// and `$t = gettype($h); dumpType($t)` answer the same string. The §2.7 folds only
/// where `fold_resources` allows them; the resource arms not at all, since nothing
/// binds here.
fn dump_builtin_call(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Call(name, args) = arg.value else { return None };
    let (cx, poisoned) = (arg.w.cx, arg.w.scope.poisoned);
    let rungs = OptionalRungs { resource_folds: arg.fold_resources, resource_arms: false };
    match builtin_call_rung(cx, folder, name, args, arg.env, Some(arg.store), poisoned, rungs)? {
        BuiltinRung::ResourceFold(fact, stratum) | BuiltinRung::Shape(fact, stratum) => {
            Some(DumpRendering::of_fact(&fact, stratum))
        }
        // The reflected envelope / admitted refinement (ADR-0056 R1): always
        // Verified, read off the engine's own arginfo.
        BuiltinRung::Envelope(fact) => Some(DumpRendering::of_fact(&fact, Stratum::Verified)),
        // The declared-return floor (ADR-0069): always `(asserted)` — the row is a
        // catalog declaration, not a runtime answer. Rendered through the same arm
        // speller [`dump_call_floor`] uses; a row with no spelling falls through.
        BuiltinRung::Floor(arms) => {
            let text = render_contract_arms(cx, &arms)?;
            Some(DumpRendering { text, asserted: true })
        }
        // What a guard proved of this very call (ADR-0102): the fact the key holds at
        // its own stratum, else its arms, `(asserted)` as far as any arm is.
        BuiltinRung::Remembered(lanes) => match lanes.fact {
            Some((fact, stratum)) => Some(DumpRendering::of_fact(&fact, stratum)),
            None => {
                let arms = lanes.arms?;
                let text = render_contract_arms(cx, &arms)?;
                Some(DumpRendering { text, asserted: arms.iter().any(|a| a.stratum == Stratum::Asserted) })
            }
        },
        // Not asked.
        BuiltinRung::ResourceArms(..) => None,
    }
}

/// The declared-return floor of an unresolved project call (issue #60): the
/// callee's `: string` is a fact the caller should see even with no summary
/// crossed. Exactly the arm list the assignment form seeds into the contract
/// store; no declared return type still falls to honest unknown.
fn dump_call_floor(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::Call(name, args) = arg.value else { return None };
    let (cx, poisoned) = (arg.w.cx, arg.w.scope.poisoned);
    let arms = call_return_arms_by_name(cx, folder, name, args, arg.env, arg.store, poisoned)?;
    DumpRendering::of_arms(cx, &arms)
}

/// The same floor for an unsummarized method/static call (issue #386): the
/// declared `: string` of the resolved target, which the assignment form seeds
/// into the contract store.
fn dump_method_floor(arg: &DumpArg, folder: &mut dyn Folder) -> Option<DumpRendering> {
    let ArgValue::MethodCall { callee, args, .. } = arg.value else { return None };
    let w = arg.w;
    let arms = method_return_arms_by_callee(
        w.cx,
        folder,
        callee,
        args,
        arg.env,
        arg.store,
        w.this_exact,
        w.enclosing_class,
        w.scope.poisoned,
    )?;
    DumpRendering::of_arms(w.cx, &arms)
}

/// The declared-side view of a dump argument (ADR-0053 §2, `debug.phpdoc-type`): the
/// contract-fact arm list (the declared envelope as narrowed by guards), or
/// `no declared contract` when the carrier is empty — never a synthesized type.
fn best_dump_phpdoc_type(
    cx: &Cx,
    folder: &mut dyn Folder,
    value: &ArgValue,
    env: &HashMap<String, Known>,
    store: &Store,
    poisoned: bool,
) -> DumpRendering {
    if let ArgValue::Var(name) = value
        && let Some(arms) = store.contract_arms(name)
        && let Some(text) = render_contract_arms(cx, arms)
    {
        return DumpRendering {
            text,
            asserted: arms.iter().any(|a| a.stratum == Stratum::Asserted),
        };
    }
    // A project call in argument position (issue #60): its declared envelope is the
    // same arm list the assignment form seeds into the contract store — parity
    // between `dumpPhpDocType(f(…))` and `$x = f(…); dumpPhpDocType($x)`.
    if let ArgValue::Call(name, cargs) = value
        && let Some(arms) = call_return_arms_by_name(cx, folder, name, cargs, env, store, poisoned)
        && let Some(text) = render_contract_arms(cx, &arms)
    {
        return DumpRendering {
            text,
            asserted: arms.iter().any(|a| a.stratum == Stratum::Asserted),
        };
    }
    // A method / static call in argument position (issue #386): the same parity, the
    // same speller. This surface has no `WalkCx`, so it holds no enclosing class —
    // `$this->m()`, `self::m()` and `parent::m()` decline here (through
    // `resolve_call_target`'s own arms) while `dumpType` next door resolves them.
    // Widening the signature to close that would thread a frame through the
    // declared-side dump for one receiver spelling; the declining direction is
    // silence, and the value-side dump is where a receiver is observed.
    if let ArgValue::MethodCall { callee, args, .. } = value
        && let Some(arms) =
            method_return_arms_by_callee(cx, folder, callee, args, env, store, None, None, poisoned)
        && let Some(text) = render_contract_arms(cx, &arms)
    {
        return DumpRendering {
            text,
            asserted: arms.iter().any(|a| a.stratum == Stratum::Asserted),
        };
    }
    // A builtin call, through the ADR-0069 floor (issue #79). Same parity claim, one
    // rung lower — the row IS a declared contract.
    if let ArgValue::Call(name, _) = value
        && let Some(arms) = builtin_return_floor(cx, name)
        && let Some(text) = render_contract_arms(cx, &arms)
    {
        return DumpRendering { text, asserted: true };
    }
    DumpRendering { text: DUMP_NO_CONTRACT.to_owned(), asserted: false }
}

/// The message frame around a rendered dump fact (ADR-0053 §7: wording is not a
/// contract, the rendered fact is). Carries the `(asserted)` marker when the fact
/// rode a docblock/assert premise.
fn dump_message(label: &str, r: &DumpRendering) -> String {
    let marker = if r.asserted { " (asserted)" } else { "" };
    format!("{label}: {}{marker}", r.text)
}

/// Emit the dump reports a recognized call site produces (ADR-0053 §7): the explicit
/// pair (D3) by resolved FQN, `var_dump` (D4) by the PHP fallback rule. One report
/// per positional argument; a zero-argument `dumpType()` still reports (fail-level,
/// "nothing to dump" — the committed call is a runtime fatal either way). Reads the
/// walk's facts at the call position; binds nothing (§10 §3).
///
/// `removal` is the enclosing statement's span when the dump call IS the whole
/// expression-statement, driving the fix payload (ADR-0010, issue #114): the
/// explicit pair's remedy is deleting that statement, so each finding there carries
/// the deletion as a first-class [`Fix`]. A dump embedded in a larger statement
/// (`$y = dumpType($x);`) gets `None` — deleting the statement would delete the
/// enclosing binding too. `debug.var-dump` never carries a fix: `var_dump()` is
/// legal working PHP, so deleting it is a judgment call.
pub(crate) fn emit_dumps(
    w: &WalkCx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    env: &HashMap<String, Known>,
    store: &Store,
    removal: Option<Span>,
    out: &mut Vec<Diagnostic>,
) {
    let cx = w.cx;
    if let Some(family) = dump_family(cx, call) {
        // A first-class callable `dumpType(...)` is a Closure, not a dumping call.
        if is_first_class_callable(call) {
            return;
        }
        let (id, label, call_name) = match family {
            DumpFamily::Type => (DEBUG_TYPE_ID, "dumped type", "PHPStan\\dumpType()"),
            DumpFamily::PhpDocType => {
                (DEBUG_PHPDOC_TYPE_ID, "dumped phpdoc type", "PHPStan\\dumpPhpDocType()")
            }
        };
        // The statement deletion, widened to swallow its whole line when the
        // statement stands alone (no blank gutter line left behind). A
        // multi-argument dump emits one finding per argument, each carrying this
        // same edit — the CLI's plan builder dedupes identical edits.
        let fix = removal.map(|span| {
            let span = cx.tree().whole_line_span(span);
            Fix {
                title: "remove the dump statement",
                edits: vec![FixEdit {
                    path: cx.path().to_owned(),
                    start: span.start,
                    end: span.end,
                    replacement: String::new(),
                }],
            }
        });
        // A dump with ONE argument runs nothing before that argument, so a
        // resource fold in it reads the state the handle is in (`resource::folds`);
        // a second argument could be a call that closes the handle first, and
        // withholds the folds from every argument of the call.
        let settled = call.args.len() == 1;
        if call.args.is_empty() {
            // Zero-argument explicit dump: still fail-level (§7) — the runtime fatal
            // stands regardless of what (nothing) it would dump.
            let pos = cx.tree().position(call.span.start);
            out.push(Diagnostic {
                id,
                facet: None,
                fix,
                path: cx.path().to_owned(),
                line: pos.line,
                column: pos.column,
                message: format!("{call_name} called with no argument — nothing to dump"),
            });
            return;
        }
        for arg in &call.args {
            let rendering = match family {
                DumpFamily::Type => {
                    best_dump_type(w, folder, &arg.value, env, store, arg.span.start, settled)
                }
                DumpFamily::PhpDocType => {
                    best_dump_phpdoc_type(cx, folder, &arg.value, env, store, w.scope.poisoned)
                }
            };
            let pos = cx.tree().position(arg.span.start);
            out.push(Diagnostic {
                id,
                facet: None,
                fix: fix.clone(),
                path: cx.path().to_owned(),
                line: pos.line,
                column: pos.column,
                message: dump_message(label, &rendering),
            });
        }
        return;
    }

    // var_dump (ADR-0053 D4): default-on, one `debug.type`-shaped report per argument,
    // same rendering and fact source as the explicit `debug.type`. A first-class
    // callable and a zero-argument `var_dump()` dump nothing (§2/§5 leg f).
    if recognizes_var_dump(cx, call) {
        if is_first_class_callable(call) || call.args.is_empty() {
            return;
        }
        // The same reading as the explicit family above.
        let settled = call.args.len() == 1;
        for arg in &call.args {
            let rendering =
                best_dump_type(w, folder, &arg.value, env, store, arg.span.start, settled);
            let pos = cx.tree().position(arg.span.start);
            out.push(Diagnostic {
                id: DEBUG_VAR_DUMP_ID,
                facet: None,
                fix: None,
                path: cx.path().to_owned(),
                line: pos.line,
                column: pos.column,
                message: dump_message("dumped type", &rendering),
            });
        }
    }
}

/// Whether the statement starting at `stmt_start` is itself a **declaration**
/// (function/class/interface/enum/trait). Declarations lower to
/// [`StmtKind::Barrier`], so the kind alone cannot say; the tree's declaration
/// indexes can — a named function's or class-like's name span falls inside the
/// declaration statement's own span and inside no other `Barrier`'s.
///
/// Matters because (ADR-0074 §6) a docblock a declaration owns is a contract
/// surface, never a statement trigger. The shared adoption query (`stmt_docblock`)
/// does not exclude declaration-owned docblocks, so this guard is load-bearing;
/// the trace-specific exclusion lives here, keeping the query itself shared.
fn stmt_is_declaration(tree: &SourceTree, span: Span) -> bool {
    let within = |s: Span| span.start <= s.start && s.start < span.end;
    tree.functions().iter().any(|f| within(f.span))
        || tree.classes().iter().any(|c| within(c.span))
}

/// The docblock the statement adopts as a trace-annotation trigger (ADR-0074
/// §6), or `None` for every deliberate silence: a docblock not adopted under the
/// shared statement-adoption rule (`stmt_docblock`, same query the inline-`@var`
/// cast reads), and a declaration statement's docblock (a contract surface,
/// inert at the emitter — see [`stmt_is_declaration`]). Resolved at the top of
/// the walk's per-statement step; flushed by [`emit_trace_annotations`] at exit.
pub(crate) fn adopted_trace_docblock<'a>(w: &'a WalkCx, stmt: &Stmt) -> Option<&'a Comment> {
    let tree = w.cx.tree();
    let comment = tree.stmt_docblock(stmt.span.start)?;
    // Only a `Barrier` can be a declaration statement (see `stmt_is_declaration`), so
    // every other kind skips the index scan outright. A const-receiver write was one
    // before issue #1154 and is still asked the question, so nothing moves.
    if matches!(stmt.kind, StmtKind::Barrier | StmtKind::ConstPropAssign { .. })
        && stmt_is_declaration(tree, stmt.span)
    {
        return None;
    }
    Some(comment)
}

/// Emit the trace-annotation reports a statement's adopted docblock asks for
/// (ADR-0074 §5/§6): a `/** @psalm-trace $x */` directly above the statement is
/// the docblock spelling of `PHPStan\dumpType($x)` — the same question, answered
/// through the same renderer ([`best_dump_type`]), against the statement's exit
/// facts (§5, Psalm semantics: "applied to the next statement", reporting what
/// it leaves behind), reported at the tag's own position. A comma list
/// (`@psalm-trace $a, $b`, §7) arrives as one tag per variable, emitting one
/// diagnostic each, independently rendered. Reads facts, binds nothing (§9).
///
/// `pending` is the adoption [`adopted_trace_docblock`] resolved at the step's
/// top — `None` flushes nothing. Called exactly once per statement, on
/// whichever exit it takes (divergent `return`s answer too, §5, or the common
/// bottom). A named variable with no fact renders honest `unknown`.
///
/// Plain per-scope pass only (gates on `descent.is_none()` like [`emit_dumps`]),
/// so an annotated site emits once.
pub(crate) fn emit_trace_annotations(
    w: &WalkCx,
    folder: &mut dyn Folder,
    pending: Option<&Comment>,
    stmt: &Stmt,
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<Diagnostic>,
) {
    let cx = w.cx;
    let Some(comment) = pending else { return };
    for tag in scan_docblock(&comment.text) {
        if tag.kind != TagKind::TraceTag {
            continue;
        }
        let Some(var) = tag.var_name.as_deref() else { continue };
        let name = var.trim_start_matches('$');
        let rendering = best_dump_type(
            w,
            folder,
            &ArgValue::Var(name.to_owned()),
            env,
            store,
            stmt.span.start,
            // A trace tag names a variable, which is not a call: no fold to ask.
            false,
        );
        // The diagnostic sits at the tag's own line/column: the tag span is
        // docblock-relative (`comment.text` is the exact source substring at
        // `comment.span`), so the comment's file span start maps it back.
        let pos = cx.tree().position(comment.span.start + tag.tag_span.start);
        out.push(Diagnostic {
            id: DEBUG_TRACE_ID,
            facet: None,
            fix: None,
            path: cx.path().to_owned(),
            line: pos.line,
            column: pos.column,
            // The label names the variable so the list form stays unambiguous;
            // the rendered fact after the final ": " is the parity-pinned
            // part, the frame wording is not a contract (§5).
            message: dump_message(&format!("traced type of {var}"), &rendering),
        });
    }
}

/// The resolved FQN of `PHPStan\Testing\assertType` (oracle idea B), lowercase-
/// normalized — the assertType harness recognizer key, matched exactly like the
/// dump family's [`DUMP_FQNS`], by resolved FQN (definition- and case-insensitive).
///
/// [`DUMP_FQNS`]: crate::DUMP_FQNS
pub(crate) const ASSERT_TYPE_FQN: &str = "phpstan\\testing\\asserttype";

/// Harness-only (oracle idea B): when the assertType sink is installed
/// ([`collect_assert_types`]), recognize a `PHPStan\Testing\assertType('T', $e)` call
/// by resolved FQN and record (expected string, Steins rendering of `$e`) — sharing
/// the D3 dump path ([`best_dump_type`]) verbatim. A no-op when the sink is absent,
/// so the check surface is byte-identical. Plain per-scope pass only, like
/// [`emit_dumps`].
///
/// [`collect_assert_types`]: crate::assert_harness::collect_assert_types
pub(crate) fn emit_asserts(
    w: &WalkCx,
    folder: &mut dyn Folder,
    call: &CallExpr,
    env: &HashMap<String, Known>,
    store: &Store,
) {
    // Fast path: no sink ⇒ not the harness ⇒ assertType is an ordinary call.
    if ASSERT_SINK.with(|s| s.borrow().is_none()) || observers_muted() {
        return;
    }
    let cx = w.cx;
    let Callee::Function(_) = &call.receiver else { return };
    let Some(r) = call.callee_ref.as_ref() else { return };
    if resolved_fn_fqn(cx, r) != ASSERT_TYPE_FQN {
        return;
    }
    // `assertType('Expected', $expr)` needs both positional arguments; a first-class
    // callable or a mis-arity call records nothing (there is no fact pair to observe).
    if call.args.len() < 2 {
        return;
    }
    let expected = assert_expected_string(cx, &call.args[0].value, env, w.scope.poisoned, folder);
    // The expected-type argument is evaluated first; a literal there runs no
    // code, and anything else withholds the resource folds (`resource::folds`).
    let settled = call.args[0].value.is_literal();
    let rendering =
        best_dump_type(w, folder, &call.args[1].value, env, store, call.args[1].span.start, settled);
    let pos = cx.tree().position(call.span.start);
    let obs = AssertObservation {
        path: cx.path().to_owned(),
        line: pos.line,
        column: pos.column,
        expected,
        got: rendering.text,
        asserted: rendering.asserted,
    };
    ASSERT_SINK.with(|s| {
        if let Some(buf) = s.borrow_mut().as_mut() {
            buf.push(obs);
        }
    });
}

/// The expected-type string an `assertType` first argument names: a plain string
/// literal, or a value Steins can fold to one; `None` for a `::class`/concatenation
/// the fold cannot reduce (the harness counts those as skipped, never a false match).
fn assert_expected_string(
    cx: &Cx,
    value: &ArgValue,
    env: &HashMap<String, Known>,
    poisoned: bool,
    folder: &mut dyn Folder,
) -> Option<String> {
    // A text lane (the harness compares this against a phpdoc type string), so a
    // non-UTF-8 literal is not an expected-type spelling at all.
    if let ArgValue::Str(s) = value {
        return s.as_str().map(ToOwned::to_owned);
    }
    match cx.resolve_literal(value, env, poisoned, folder) {
        Some(ArgValue::Str(s)) => s.as_str().map(ToOwned::to_owned),
        _ => None,
    }
}

#[cfg(test)]
mod dump_render_tests {
    //! ADR-0053 §7 — the dump fact renderer. Finite facts render **value-precisely**
    //! (the literal itself: `5`, `false`, `'abc'`); the abstract layers render the
    //! honest keyword ladder. Rendering, not the walk, is under test here; the
    //! end-to-end emitter is covered by the `dump_surface` integration test.
    //!
    //! The earlier ADR-0053 §9 pin — collapse a finite fact to its base type on the
    //! dump path — is reversed FOR THE DUMP PATH by the rendering-fidelity fix:
    //! value-precision is what the dump surface exists to show, and PHPStan itself
    //! renders constant types (`5`, `false`, `'a'`). The `annotate`/docblock
    //! renderer keeps the base-collapsed spelling unchanged (untouched byte-parity
    //! suite in `steins-edit`). §9's message *frame* is non-contractual; only the
    //! rendered fact changed.
    use super::*;
    use steins_domain::StrPreds;
    use crate::dump::render_dump_fact;

    fn i(n: i64) -> Val {
        Val::Int(n)
    }
    fn s(v: &str) -> Val {
        Val::Str(v.into())
    }

    #[test]
    fn finite_facts_render_value_precisely() {
        let r = |vals: &[Val]| render_dump_fact(&Fact::from_vals(vals.to_vec()).expect("nonempty"));
        // Singleton int / string, OneOf int / string-enum, dedup, nullable, bool.
        assert_eq!(r(&[i(5)]), "5");
        assert_eq!(r(&[s("abc")]), "'abc'");
        assert_eq!(r(&[i(1), i(2), i(3)]), "1|2|3");
        assert_eq!(r(&[s("GET"), s("POST")]), "'GET'|'POST'");
        assert_eq!(r(&[i(1), i(2), i(1)]), "1|2"); // dedup
        assert_eq!(r(&[i(1), Val::Null]), "1|null");
        // Both bool literals ⟺ the whole `bool` type (PHPStan renders `bool`, not
        // `false|true`); a lone literal stays precise.
        assert_eq!(r(&[Val::Bool(true), Val::Bool(false)]), "bool");
        assert_eq!(r(&[Val::Bool(true)]), "true");
        // `bool` joins other precise members (e.g. an int literal alongside).
        assert_eq!(r(&[i(1), Val::Bool(true), Val::Bool(false)]), "1|bool");
        // Floats keep a visible fractional part; strings stay precise alongside ints.
        assert_eq!(r(&[Val::Float(123.0)]), "123.0");
        assert_eq!(r(&[Val::Float(2.5)]), "2.5");
        assert_eq!(r(&[i(-5)]), "-5");
    }

    #[test]
    fn singleton_renders_the_php_literal_not_the_base_type() {
        // The dump surface renders the literal itself (value-precision — the ADR-0053
        // §9 collapse is reversed for this path), NOT the collapsed base `int`. A
        // string literal is single-quoted; `null` is `null`.
        assert_eq!(render_dump_fact(&Fact::Singleton(i(5))), "5");
        assert_eq!(render_dump_fact(&Fact::Singleton(s("abc"))), "'abc'");
        assert_eq!(render_dump_fact(&Fact::Singleton(Val::Bool(false))), "false");
        assert_eq!(render_dump_fact(&Fact::Singleton(Val::Null)), "null");
    }

    #[test]
    fn abstract_layers_render_the_honest_keyword_ladder() {
        // General: bare base, with nullability.
        assert_eq!(render_dump_fact(&Fact::General { base: Base::Int, nullable: false }), "int");
        assert_eq!(
            render_dump_fact(&Fact::General { base: Base::String, nullable: true }),
            "string|null"
        );
        // Refined int range: the interval, PHPStan's own spelling for every range
        // (issue #90 — `positive-int` is phpdoc input sugar, never dump output).
        assert_eq!(
            render_dump_fact(&Fact::refined(Base::Int, Refinement::Int(IntRange::POSITIVE), false)),
            "int<1, max>"
        );
        // Refined string: reuse the speller's own preds_keyword so a refined-string
        // dump and its spell_arms rendering agree.
        let numeric = Fact::refined(Base::String, Refinement::Str(StrPreds::NUMERIC.close()), false);
        assert_eq!(
            render_dump_fact(&numeric),
            steins_contract::spell::preds_keyword(StrPreds::NUMERIC.close())
        );
    }

    #[test]
    fn array_bearing_fact_spells_through_the_d4_array_vocabulary() {
        // ADR-0062 §6 flip: the array-vocabulary slice teaches the speller, so an
        // array-bearing fact is no longer an honest-unknown refusal. The empty
        // array is denotationally a Yes-list (array_is_list([]) is vacuously
        // true, §3), and it is the one shape issue #163 does not print the word
        // for: `array{}` already says "no keys at all" and re-parses to the very
        // same `Yes`.
        let fact = Fact::Singleton(Val::Array(vec![]));
        assert_eq!(render_dump_fact(&fact), "array{}");
    }

    #[test]
    fn concrete_array_values_spell_value_precisely() {
        // Point 3 of the S1 mission fixtures: a keyed non-list value spells its
        // keys under `array{…}`; a sequential value IS a key sequence (a concrete
        // array is order-witnessed) and spells positionally under `list{…}`,
        // stating the fact rather than the oracle's spelling of it (issue #163).
        let map = Fact::Singleton(Val::Array(vec![(VKey::Str("a".into()), s("v"))]));
        assert_eq!(render_dump_fact(&map), "array{a: 'v'}");
        let list = Fact::Singleton(Val::Array(vec![(VKey::Int(0), s("x")), (VKey::Int(1), s("y"))]));
        assert_eq!(render_dump_fact(&list), "list{'x', 'y'}");
    }

    #[test]
    fn shape_fact_spells_through_the_shared_speller() {
        // ADR-0062 S1 point 4: `Fact::Shape` spells through the shared speller, so
        // every consumer inherits the rendering for free.
        use steins_domain::{Presence, ShapeFact, Tail};
        let shape = ShapeFact::normalize(
            vec![(VKey::Str("a".into()), Presence::Required { witnessed: false }, None)],
            Tail::Sealed,
            steins_domain::Certainty::Maybe,
            false,
            Vec::new(),
        );
        let fact = Fact::Shape { shape: Box::new(shape), nullable: false };
        // `ShapeFact::normalize` sets `non_empty` from the `Required` field
        // itself (shape.rs), but a sealed shape's required key already proves
        // non-emptiness, so issue #159 stops printing the modifier twice.
        assert_eq!(render_dump_fact(&fact), "array{a: mixed}");
    }
}
