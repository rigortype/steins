//! PHPDoc declared-contract acceptance (ADR-0029 / ADR-0030 relation #1): pure set
//! semantics, no coercion, trinary judgment where only a definite `No` is ever
//! reported. Hosts the contract value (`CVal`), the declared envelopes and their
//! template shadow, the generic carry, and the project-wide is-a oracle.

use std::collections::{HashMap, HashSet};

use steins_contract::{ContractTy, ResourceState, normalize};
use steins_domain::{Certainty, Fact, PhpStr, Val};
use steins_phpdoc::{AssertKind, Type as PType, TagKind, Variance, parse_type, scan_docblock};
use steins_phpdoc::ast::{ConditionalSubject, ConstExpr, TypeKind as PKind, StringLit};
use steins_syntax::{
    ArgValue, NameRef, NativeType, NormKey, RefKind, ScalarType, StaticClass, TypeMember,
    normalize_array,
};

use crate::cx::Cx;
use crate::project::Res;
use crate::env::{CaseProps, Known, Store, arg_of_val, singleton_fact, val_of};
use crate::fold::Folder;
use crate::contract_touches_class;
use crate::builtin_returns::proven_resource_state;
use crate::env::HandleState;
use crate::generics::{
    accepts_carried_ty, accepts_shape, carry_for_owner, check_arraylike, domain_key,
    template_variances,
};
use crate::untyped::is_template_type;

// ---------------------------------------------------------------------------
// PHPDoc declared-contract acceptance (ADR-0029/0030 relation #1).
//
// A separate acceptance relation from the runtime one above: **pure set
// semantics, NO coercion** (a numeric string `"5"` does NOT satisfy `int`). The
// judgment is trinary — `Yes`/`No`/`Maybe` — and only a definite `No` (proven
// non-membership) is ever reported; `Maybe` is silent (the zero-FP side).
// ---------------------------------------------------------------------------

/// Intersection-style combine: `No` dominates, then `Maybe`, else `Yes`. Used
/// when *every* sub-obligation must hold (element/key membership, shape items).
/// This is exactly [`Certainty::and`], kept as a free function for the existing
/// call sites.
pub(crate) fn combine(a: Certainty, b: Certainty) -> Certainty {
    a.and(b)
}

/// A convenience alias inside this module: the phpdoc contract acceptance code
/// (ADR-0030) was written against a local `Tri`; it now shares the one project-wide
/// [`Certainty`] type (ADR-0031 — one trinary, never parallel ones).
use Certainty as Tri;

/// A proven value in contract terms: a scalar literal, an array of proven values
/// (normalized keys), or an object of an exact class (a `New` fact).
///
/// An object additionally carries its **class-level generic type arguments**
/// (ADR-0032 tier 3, issue #10, extended by issue #294): a set of
/// [`GenericCarry`] edges, each naming the class that *declares* the templates
/// its arguments align to. Empty when the class is non-generic or nothing could
/// be proven — the honest floor (acceptance answers `Maybe`, never a manufactured
/// `No`). Lives in the contract lane, not the object-free value lattice
/// (ADR-0035/0043 §4).
///
/// `Clone`/`PartialEq` exist because the carry survives a variable binding on
/// the heap ([`HeapObj::targs`], issue #295): cloned out at every use, compared
/// for identity at a branch join.
///
/// [`HeapObj::targs`]: crate::HeapObj::targs
#[derive(Clone, PartialEq)]
pub(crate) enum CVal {
    Scalar(ArgValue),
    Array(Vec<(NormKey, CVal)>),
    Object(String, Vec<GenericCarry>),
    /// A legacy PHP **resource** handle (ADR-0056 §8). No resource hierarchy to
    /// name, so the type is the fact — which is also why it needs no exactness flag
    /// where [`CVal::Object`] does. Being a resource is never a lower bound.
    ///
    /// `state` is read off the heap entry the variable refers to (ADR-0097
    /// §2.3): `Open` for a fresh handle nothing has touched, `Closed` for one a
    /// closing call returned from, `Unknown` where the handle escaped or the
    /// binding carries no heap entry. Only `Open` and `Closed` decide anything.
    Resource { state: HandleState },
}

/// One class-level generic parameterization an object carries: the FQN of the class
/// that **declares** the templates, plus one argument per declared template in
/// declaration order (issue #294).
///
/// Naming the owner is what makes the carry survive inheritance. Stage 1's carry
/// was a bare positional vector implicitly aligned to the object's *own* class;
/// that breaks for `final class IntBox extends Box` with `@extends Box<int>`,
/// where the object is `IntBox` but the templates are `Box`'s. Acceptance looks
/// up the edge whose owner **is** the class the contract names, silent when none
/// matches — never comparing one class's arguments against another's parameters.
#[derive(Clone, PartialEq)]
pub(crate) struct GenericCarry {
    /// The class declaring the `@template`s `args` aligns to (resolved FQN).
    pub(crate) owner: String,
    /// One argument per declared template, in declaration order.
    pub(crate) args: Vec<CArg>,
    /// The file whose namespace/`use` scope the argument *types* were written in
    /// — named by its diagnostic path, the stable file identity (issue #497) —
    /// with the offset that picks it. `None` for a value carry, which needs no
    /// resolution context. Class names inside a [`CArg::Ty`] are resolved here;
    /// a consumer that needs the file's per-run units index derives it through
    /// [`Self::site_index`].
    pub(crate) site: Option<(String, u32)>,
}

impl GenericCarry {
    /// [`Self::site`] with the file's per-run units index derived (issue #497),
    /// in the shape the namespace-resolution consumers take. `None` for a value
    /// carry — and for a path naming no unit of this run, which cannot happen for
    /// a carry minted from it but reads as "no resolution context", the silent
    /// side, if it ever did.
    pub(crate) fn site_index(&self, cx: &Cx) -> Option<(usize, u32)> {
        let (path, off) = self.site.as_ref()?;
        Some((cx.index.file_index_of(path)?, *off))
    }

    /// Whether every argument is a **declared** type ([`CArg::Ty`]) — an
    /// inheritance edge's `@extends Box<int>`, or a declared parameter's
    /// `@param Box<int> $b` (issue #388). Such a carry states what the author wrote
    /// about the class, which no method call changes and no lack of exactness
    /// weakens, so it survives a sweep and reads off a lower-bound receiver.
    ///
    /// A mixed carry can't occur (all-`Val` from a `new` site, or all-`Ty` from a
    /// declaration), but the predicate is written over the args to stay correct if
    /// one ever does.
    pub(crate) fn is_declared(&self) -> bool {
        self.args.iter().all(|a| matches!(a, CArg::Ty(_)))
    }
}

/// One parameterized inheritance edge as written — [`Cx::inheritance_edge_types`]'s
/// element, the pre-lowering half of a [`GenericCarry`] (issue #361).
///
/// Same gates, same owner keying; only the arguments differ, and they differ
/// because the two readers ask different questions of them. `site` is the class
/// docblock's own `(file, offset)`, which the arguments' class names were written
/// against — carrying it is what lets a reader lift an argument out of this
/// declaration without changing what its names mean.
pub(crate) struct InheritanceEdge {
    pub(crate) owner: String,
    pub(crate) args: Vec<PType>,
    pub(crate) site: (usize, u32),
}

/// One carried type argument. Two provenances: a `new` site proves a **value**
/// flowed in (tier-1 propagation feeding tier 3), an inheritance edge states a
/// **type** the author wrote.
///
/// The distinction is also what the binding-carry sweep reads (issue #295): a
/// `Val` is a fact about the values one object holds, invalidated by a mutating
/// receiver call; a `Ty` is declared and sweep-immune.
#[derive(Clone, PartialEq)]
pub(crate) enum CArg {
    /// A proven value from the `new` site (`new Box('x')` → `'x'`).
    Val(CVal),
    /// A type written on an inheritance edge (`@extends Box<int>` → `int`), lowered
    /// but with its class names still spelled as written (resolved against
    /// [`GenericCarry::site`] at the point of use).
    Ty(steins_contract::ContractTy),
}

/// The `@param`/`@return` phpdoc envelopes parsed off one declaration's docblock.
#[derive(Clone)]
pub(crate) struct Envelopes {
    /// Parameter name (no `$`) → declared phpdoc type.
    pub(crate) params: Vec<(String, PType)>,
    pub(crate) ret: Option<PType>,
    /// Parameter names (no `$`) that an assertion tag (`@phpstan-assert` &c.)
    /// targets on this declaration — the function is an **assertion helper** for
    /// them (see [`check_phpdoc_param`]). Property/`$this->…` targets excluded
    /// (say nothing about a call-site argument).
    ///
    /// [`check_phpdoc_param`]: crate::generics::check_phpdoc_param
    assert_params: HashSet<String>,
    /// Full assertion specs on this declaration (Feature D): asserted type applied
    /// to the caller's env after a call (`Always`), or in guard position
    /// (`IfTrue`/`IfFalse`). Property/`$this` targets excluded (as above).
    pub(crate) asserts: Vec<AssertSpec>,
}

/// One `@phpstan-assert[-if-true|-if-false] [!]<type> $param` spec (Feature D).
#[derive(Clone)]
pub(crate) struct AssertSpec {
    /// Target parameter name (no `$`).
    pub(crate) param: String,
    /// The asserted phpdoc type.
    pub(crate) ty: PType,
    /// Unconditional / conditional-on-true / conditional-on-false.
    pub(crate) kind: AssertKind,
    /// The negated form (`@phpstan-assert !T $x`): asserts NOT `T`.
    pub(crate) negated: bool,
}

impl Envelopes {
    pub(crate) fn param(&self, name: &str) -> Option<&PType> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }

    /// Whether `name` is an assertion target on this declaration, in which case its
    /// `@param` states a **post**-condition and checking arguments against it is a
    /// category error (see [`check_phpdoc_param`]).
    ///
    /// [`check_phpdoc_param`]: crate::generics::check_phpdoc_param
    pub(crate) fn is_assert_target(&self, name: &str) -> bool {
        self.assert_params.contains(name)
    }

    /// Neutralize every envelope identifier naming a template from `shadow` (issue
    /// #5): a `@template`-declared name is a template parameter, not a class, and
    /// must not lower to a class contract that would reject real arguments. Applied
    /// in two idempotent stages — [`parse_envelopes`] applies this declaration's own
    /// `@template` names, a member-check site applies the enclosing class-like's.
    pub(crate) fn shadow_templates(&mut self, shadow: &TemplateShadow) {
        if shadow.is_empty() {
            return;
        }
        for (_, t) in &mut self.params {
            neutralize_templates(t, shadow);
        }
        if let Some(t) = &mut self.ret {
            neutralize_templates(t, shadow);
        }
        for s in &mut self.asserts {
            neutralize_templates(&mut s.ty, shadow);
        }
    }

    /// Resolve every `template-type<…>` node in every envelope to the type it
    /// denotes (issue #361) — the declaration-side half of [`Cx::envelopes_of`],
    /// applied to the same three places [`Self::shadow_templates`] rewrites.
    ///
    /// Runs **after** this declaration's own `@template` shadow and **before** the
    /// enclosing class-like's, which is what makes the two template levels come out
    /// right without a second pass: a function-level `T` has already become its
    /// bound or an opaque node, so `template-type<Box<T>, Box, 'T'>` projects
    /// exactly what `@return T` would; a class-level `T` is still an identifier
    /// here, so the projection yields the name and the member site's shadow
    /// neutralizes it afterwards, as it does for any other class-level template.
    pub(crate) fn resolve_template_types(&mut self, cx: &Cx, file: usize, off: u32) {
        for (_, t) in &mut self.params {
            cx.resolve_template_types(t, file, off);
        }
        if let Some(t) = &mut self.ret {
            cx.resolve_template_types(t, file, off);
        }
        for s in &mut self.asserts {
            cx.resolve_template_types(&mut s.ty, file, off);
        }
    }

    /// Expand every in-scope type alias in every envelope (issue #472), over the
    /// same three places [`Self::shadow_templates`] rewrites.
    ///
    /// **Runs after the `@template` shadow of its own scope**: by the time the
    /// class-like's table runs, every declared template name — the member's own
    /// from [`parse_envelopes`], the class-like's from the member-check site — has
    /// already been rewritten, so there is no identifier left for a same-named
    /// alias to capture. Upstream asks the aliases first (issue #1192), so a
    /// template an alias in force also names keeps no bound
    /// ([`TemplateShadow::yielding_to`]) and floors to opaque. The function's or
    /// the method's own table runs before the class-like's shadow, so its alias
    /// wins a class-level template of the same name, as upstream's does.
    ///
    /// Nothing later re-reads what this plants: the two rewrites a substituted body
    /// still owes — the declaring class-like's template shadow, and `template-type`
    /// resolution — are applied to the body itself, at its declaring site
    /// ([`Cx::expand_alias`]).
    pub(crate) fn resolve_aliases(&mut self, cx: &Cx, table: &AliasTable) {
        if table.is_empty() {
            return;
        }
        for (_, t) in &mut self.params {
            cx.resolve_aliases(t, table);
        }
        if let Some(t) = &mut self.ret {
            cx.resolve_aliases(t, table);
        }
        for s in &mut self.asserts {
            cx.resolve_aliases(&mut s.ty, table);
        }
    }
}

/// The lowercased set of `@template` names a docblock declares — the *shadow set*
/// (issue #5). A name here is a template parameter, not a class, inside the
/// docblock's own `@param`/`@return`/`@var` types (and, when this is a class-like's
/// docblock, inside every member docblock).
///
/// **Case-insensitive by decision.** PHPStan treats template names as
/// case-sensitive, so strictly `@template Model` would not shadow `@param model`.
/// Steins folds case instead: over-shadowing only ever *silences* a diagnostic;
/// the identifier pipeline already normalizes to lowercase; and the only
/// divergence from PHPStan is staying silent where it would still resolve the
/// class, the safe side (ADR-0029).
///
/// Each name also carries its declared **bound**, when that bound is one Steins can
/// stand behind — see [`TemplateShadow`] and [`vocabulary_bound`].
pub(crate) fn template_names_of(docblock: Option<&str>) -> TemplateShadow {
    let Some(text) = docblock else { return TemplateShadow::default() };
    let shadow = declared_templates(text);
    // A template beside an alias of the same name is the alias upstream
    // (`TypeNodeResolver` asks the alias resolver before the template map,
    // issue #1192). Steins keeps the template and drops its bound, so the name
    // floors to opaque instead of standing for a bound the alias may contradict.
    // Only a bound has anything to yield, and the names come from the memoized
    // table ([`alias_decls_of`]), so a class-like's member sites do not rescan it.
    if shadow.bounds.is_empty() || !text.contains("-type") {
        return shadow;
    }
    let decls = alias_decls_of(text);
    shadow.yielding_to(decls.entries.keys().map(String::as_str))
}

/// The `@template` names a docblock declares, with the bounds Steins reads —
/// [`template_names_of`] before any alias of the same name takes a bound away.
fn declared_templates(text: &str) -> TemplateShadow {
    let mut shadow = TemplateShadow::default();
    for decl in steins_phpdoc::scan_template_decls(text) {
        let key = decl.name.to_ascii_lowercase();
        if let Some(bound) = decl.bound.as_deref().and_then(vocabulary_bound) {
            shadow.bounds.insert(key.clone(), bound);
        }
        shadow.names.insert(key);
        // `decl.variance` is scanned (issue #293) but not consumed: a bound is
        // judged the same way whatever the variance. Issue #294's inheritance
        // edges are what read it.
    }
    shadow
}

/// The `@template` names in force over a docblock, each with the *upper bound* it
/// was declared with where Steins reads that bound (issue #293).
///
/// Two things ride together because they are two answers to the same question —
/// "what does this bare identifier mean here?". A name with no usable bound means
/// *opaque*; a name with one means *at most that bound*, which is what ADR-0032
/// tier 1 calls the declared bound "participating as an upper-bound contract".
#[derive(Debug, Clone, Default)]
pub(crate) struct TemplateShadow {
    /// Every declared template name, lowercased.
    names: HashSet<String>,
    /// The subset whose declared bound Steins reads, keyed by the same lowercased
    /// name. Always a subset of `names`.
    bounds: HashMap<String, PType>,
}

impl TemplateShadow {
    /// Whether this docblock declares no templates at all — the overwhelmingly
    /// common case, and the one every shadow stage short-circuits on.
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether `name` (already lowercased) is a declared template name.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// The declared bound Steins reads for `name` (already lowercased), if any.
    pub(crate) fn bound(&self, name: &str) -> Option<&PType> {
        self.bounds.get(name)
    }

    /// The same names with every bound dropped, so the shadow leaves a bounded
    /// template as an opaque node naming it rather than as its bound — the view the
    /// call-site binder needs to see where a bounded name was written (see
    /// [`Cx::bindable_envelopes_of`]). Never the view a check reads.
    pub(crate) fn without_bounds(&self) -> Self {
        Self { names: self.names.clone(), bounds: HashMap::new() }
    }

    /// The same names with the bound dropped from every one an alias in force
    /// also names (issue #1192): upstream resolves such a name as the alias, so
    /// the bound is no answer Steins may give, and the opaque node is the floor.
    pub(crate) fn yielding_to<'s>(mut self, aliases: impl IntoIterator<Item = &'s str>) -> Self {
        if self.bounds.is_empty() {
            return self;
        }
        for name in aliases {
            self.bounds.remove(&name.to_ascii_lowercase());
        }
        self
    }

    /// Fold another docblock's declarations in — the class-level stage extended by
    /// a member's own `@template` names. A member redeclaring a class-level name
    /// wins, bound and all, which matches PHP shadowing.
    pub(crate) fn extend(&mut self, other: Self) {
        for name in other.names {
            self.bounds.remove(&name);
            self.names.insert(name);
        }
        self.bounds.extend(other.bounds);
    }
}

/// What a class-like binds one type-alias name to (issue #472). Three arms,
/// because "declared but unusable" is a different answer from "not an alias" and
/// confusing the two is the wrong-`No` hazard: an alias name that fell out of the
/// table goes back to [`steins_contract::lower`]'s class catch-all.
#[derive(Debug, Clone)]
enum AliasBody {
    /// `@phpstan-type Name <type>` with a body that parsed, and with the alias's
    /// own `<…>` parameters when it is generic (issue #1192) — empty otherwise.
    Local { ty: PType, params: Vec<AliasParam> },
    /// `@phpstan-import-type Name from Other` — resolved against `Other`'s own
    /// table, at the site the alias is used.
    Imported { owner: String, name: String },
    /// Declared, and nothing usable came of it: an unparsable body, an
    /// `Unsupported` node, a `from` clause that named no owner. Floors to
    /// `Opaque` — never to a class.
    Floor,
}

/// Whether a use spelled `Name<…>` reaches this alias rather than a generic
/// class of the same name: a local alias that declares parameters, or an import
/// (whose owner decides, and whose plain alias then floors rather than becoming
/// a class — the silent side of upstream's reading).
fn takes_arguments(body: &AliasBody) -> bool {
    match body {
        AliasBody::Local { params, .. } => !params.is_empty(),
        AliasBody::Imported { .. } => true,
        AliasBody::Floor => false,
    }
}

/// Replace every bare identifier naming a generic alias's parameter by what the
/// parameter stands for (issue #1192). Exact spelling, as upstream's template
/// names are; a `\`-qualified name is a class. What is substituted in is not
/// walked again: it was finished where it was written.
fn substitute_alias_params(ty: &mut PType, map: &[(String, PType)]) {
    if map.is_empty() {
        return;
    }
    if let PKind::Identifier(name) = &ty.kind {
        if let Some((_, value)) = map.iter().find(|(n, _)| n == name) {
            ty.kind = value.kind.clone();
        }
        return;
    }
    for_each_child_type_mut(ty, &mut |child| substitute_alias_params(child, map));
}

/// One parameter of a generic type alias (`B of int = int` of `@phpstan-type
/// Pair<A, B of int = int> …`, issue #1192), read as phpdoc-parser 2.6 reads it:
/// the callable template grammar. The lower bound (`super`) is parsed and not
/// kept — `TypeAlias::mapArguments` judges an argument against the upper bound
/// alone.
#[derive(Debug, Clone)]
struct AliasParam {
    name: String,
    bound: Option<PType>,
    default: Option<PType>,
}

/// The type aliases a class-like's docblock puts in force over its own member
/// docblocks (issue #472), keyed by the **lowercased** name.
///
/// **Case-insensitive by decision**, for the same reason [`template_names_of`]
/// folds case: the identifier pipeline normalizes to lowercase anyway, and
/// over-matching an alias can only replace a name that would otherwise have been
/// read as a class — the side ADR-0029 calls safe.
///
/// Carries the declaring site with the entries, because a body is text written in
/// *that* docblock: the `use` scope that resolves its class names, and the
/// `@template` names that shadow inside it, are the declaring class-like's, not
/// the using member's.
#[derive(Debug, Clone, Default)]
pub(crate) struct AliasTable {
    /// What the docblock declares, parsed once per docblock text
    /// ([`alias_decls_of`]) and shared by every site that reads it.
    decls: std::rc::Rc<AliasDecls>,
    /// The declaring class-like's `(file, offset)` — the namespace and `use`
    /// scope a body's class names resolve in.
    site: (usize, u32),
    /// Whether a local body is read **where it is written** (issue #1192): the
    /// aliases a function's or a method's own docblock declares, used by that
    /// same docblock's tags. Such a body is not re-spelled fully qualified — it
    /// does not travel — and must not be: the stages that run after it (the
    /// enclosing class-like's `@template` shadow and its alias table) match on
    /// the bare spellings a qualification would erase.
    in_place: bool,
    /// The aliases in force **around** the declaring docblock and resolved by a
    /// later stage — a method's class-like's, for a method's own table. Read
    /// only for their names, to refuse a parameter or a template of the same
    /// name ([`Cx::expand_alias`], [`TemplateShadow::yielding_to`]).
    outer: std::rc::Rc<AliasDecls>,
}

/// The parsed declarations of one docblock: everything in an [`AliasTable`]
/// that depends on the text alone, which is why it can be shared.
#[derive(Debug, Default)]
struct AliasDecls {
    /// Keyed by the alias name **as spelled** (issue #670). Upstream's
    /// `NameScope::hasTypeAlias` is `array_key_exists($alias, …)` on the exact
    /// spelling, so `@phpstan-type Row int` beside `class Row {}` leaves `@param
    /// row` naming the class (a `class.nameCase` remark, not the alias). Folding
    /// case here would make that `row` the alias and convict `new Row()` —
    /// with the alias now winning a same-spelled collision, the fold is the one
    /// step that manufactures a `No` the oracle does not give.
    entries: HashMap<String, AliasBody>,
    /// The declaring class-like's `@template` shadow, applied to a substituted
    /// body so the invariant "no template name survives as a class" holds inside
    /// an alias exactly as it does outside one.
    shadow: TemplateShadow,
}

impl AliasTable {
    /// Whether this class-like declares no alias at all — the overwhelmingly
    /// common case, and the one every alias stage short-circuits on.
    pub(crate) fn is_empty(&self) -> bool {
        self.decls.entries.is_empty()
    }

    fn entries(&self) -> &HashMap<String, AliasBody> {
        &self.decls.entries
    }
}

/// The [`AliasDecls`] of one docblock text, parsed once per thread and shared
/// (issue #1192's review): a class-like's table is read at every member-check
/// site, a method's at every call, an import's owner at every use, and a
/// 2000-alias docblock re-parsed per call turned call sites × aliases into the
/// cost. The parse is a function of the text alone — the site is attached per
/// read, and every budget charge stays per use — so the memo changes no
/// answer. Keyed by the text's address and length, and verified against a copy
/// of the text, so a reused address with other text parses afresh.
fn alias_decls_of(text: &str) -> std::rc::Rc<AliasDecls> {
    type Memo = HashMap<(usize, usize), (Box<str>, std::rc::Rc<AliasDecls>)>;
    thread_local! {
        static MEMO: std::cell::RefCell<Memo> = std::cell::RefCell::default();
        static EMPTY: std::rc::Rc<AliasDecls> = std::rc::Rc::default();
    }
    // Every alias tag spells `-type`; the docblocks that do not are the
    // overwhelming majority, and they declare nothing.
    if !text.contains("-type") {
        return EMPTY.with(std::rc::Rc::clone);
    }
    let key = (text.as_ptr() as usize, text.len());
    if let Some(hit) = MEMO.with(|m| {
        m.borrow().get(&key).filter(|(seen, _)| &**seen == text).map(|(_, d)| d.clone())
    }) {
        return hit;
    }
    let decls = std::rc::Rc::new(parse_alias_decls(text));
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= 4096 {
            m.clear(); // a bound on what a long-lived thread keeps.
        }
        m.insert(key, (text.into(), decls.clone()));
    });
    decls
}

/// The body a docblock declares for the plain alias `name`; `None` for one it imports or
/// does not declare.
pub(crate) fn local_alias(docblock: &str, name: &str) -> Option<PType> {
    match alias_decls_of(docblock).entries.get(name)? {
        AliasBody::Local { ty, params } if params.is_empty() => Some(ty.clone()),
        _ => None,
    }
}

/// The [`AliasTable`] a class-like docblock declares, read at `(file, off)`.
///
/// **Redeclaration follows PHPStan's resolution order, not source order**, and
/// that order has two axes, not one. `ClassReflection` merges the maps as
/// `array_merge($importedAliases, $localAliases)`, so a **local declaration
/// always beats an import** of the same name whatever the prefixes or the line
/// order; within each kind `PhpDocNodeResolver` reads the `@psalm-` spellings
/// and lets the `@phpstan-` ones overwrite. Hence the four passes below, in
/// that order — which is also why `aliases_local_type`, where the pair agrees,
/// reads as the single declaration its author meant. Within one prefix and kind
/// the later line wins, the same overwrite upstream performs.
pub(crate) fn type_aliases_of(docblock: Option<&str>, file: usize, off: u32) -> AliasTable {
    let Some(text) = docblock else { return AliasTable::default() };
    AliasTable { decls: alias_decls_of(text), site: (file, off), ..AliasTable::default() }
}

/// The parse behind [`type_aliases_of`], run once per docblock text
/// ([`alias_decls_of`]).
fn parse_alias_decls(text: &str) -> AliasDecls {
    let decls = steins_phpdoc::scan_type_aliases(text);
    let mut table = AliasDecls::default();
    for (imported, dialect) in [
        (true, steins_phpdoc::AliasDialect::Psalm),
        (true, steins_phpdoc::AliasDialect::PhpStan),
        (false, steins_phpdoc::AliasDialect::Psalm),
        (false, steins_phpdoc::AliasDialect::PhpStan),
    ] {
        for decl in decls.iter().filter(|d| {
            d.dialect == dialect
                && matches!(d.body, steins_phpdoc::TypeAliasBody::Imported { .. }) == imported
        }) {
            // A refused declaration binds nothing: its name is reported where the
            // docblock is walked (`unknown_vocabulary`), not silently rebound.
            if decl.refused {
                continue;
            }
            if steins_contract::is_type_vocabulary(&decl.name) {
                // `@phpstan-type int ShouldNotHappen` — and `integer`, `number`,
                // `list`, every other name the vocabulary already owns — binds
                // nothing, so `@param integer` stays `int`. NOT the shadowing
                // question (`is_shadowable_pseudo_type`): a class may shadow
                // `integer`, an alias declaration may not rebind it.
                continue;
            }
            let body = match &decl.body {
                steins_phpdoc::TypeAliasBody::Local(text) => {
                    local_alias_body(text, decl.templates.as_deref()).unwrap_or(AliasBody::Floor)
                }
                steins_phpdoc::TypeAliasBody::Imported { owner, name } if !owner.is_empty() => {
                    AliasBody::Imported { owner: owner.clone(), name: name.clone() }
                }
                steins_phpdoc::TypeAliasBody::Imported { .. } => AliasBody::Floor,
            };
            table.entries.insert(decl.name.clone(), body);
        }
    }
    // The shadow is only ever read to neutralize templates inside a substituted
    // body, so a class-like that binds no alias pays no second `@template` scan
    // — the overwhelmingly common case [`AliasTable::is_empty`] names.
    if !table.entries.is_empty() {
        table.shadow = declared_templates(text).yielding_to(table.entries.keys().map(String::as_str));
    }
    table
}

/// A local alias's body, parsed whole, with its own parameter list when it is
/// generic (issue #1192), or `None` when either half does not parse or plants
/// an opaque node — the declaration then floors.
///
/// NOT `parse_tag_type`: that one tolerates a trailing remainder, which is right
/// for `@return int description` and wrong here. `parseTypeAliasTagValue`
/// requires the type to run to the end of the tag, so `@phpstan-type Row int the
/// row` declares nothing upstream — prefix-parsing it to `int` would bind a type
/// the author did not write and reject what the alias admits.
fn local_alias_body(text: &str, templates: Option<&str>) -> Option<AliasBody> {
    let read = |text: &str| {
        let mut p = parse_type(text).ok().filter(|p| p.at_end && !type_has_unsupported(&p.ty))?;
        steins_contract::erase_key_templates(&mut p.ty);
        Some(p.ty)
    };
    let mut params = Vec::new();
    if let Some(list) = templates {
        for t in steins_phpdoc::parse_template_list(list).ok()? {
            let side = |ty: Option<PType>| -> Option<Option<PType>> {
                match ty {
                    None => Some(None),
                    Some(mut ty) if !type_has_unsupported(&ty) => {
                        steins_contract::erase_key_templates(&mut ty);
                        Some(Some(ty))
                    }
                    Some(_) => None,
                }
            };
            params.push(AliasParam { name: t.name, bound: side(t.bound)?, default: side(t.default)? });
        }
    }
    Some(AliasBody::Local { ty: read(text)?, params })
}

/// How many substitutions deep the alias rewrite goes. One for the use site,
/// one for an alias body that names another alias — the "one level, no walk"
/// bound ADR-0032's amendment set for `template-type` and issue #472 restates.
/// A name still standing at the bound floors, which is also what terminates a
/// cycle.
const ALIAS_DEPTH: u32 = 2;

/// How many type nodes the alias rewrite may build for one phpdoc type before
/// every further use floors (issue #1192). Depth alone does not bound the
/// result: a generic alias's argument is written at the use site, so
/// `X<X<X<…>>>` nests at one depth and grows by the body's fan-out per level,
/// and a parameter's default may name the one before it twice, so
/// `D<A, P1 = array{A, A}, P2 = array{P1, P1}, …>` doubles per parameter. Far
/// above any shape written by hand; a use that would pass it floors whole.
const ALIAS_BUDGET: usize = 4096;

/// The node count of a phpdoc type — what cloning it builds.
fn type_size(ty: &PType) -> usize {
    let mut n: usize = 1;
    for_each_child_type(ty, &mut |child| n = n.saturating_add(type_size(child)));
    n
}

/// One alias rewrite's allowance of built nodes ([`ALIAS_BUDGET`]), and the
/// **only** way alias text is copied or spliced: every node the rewrite builds
/// is charged here *before* it is built, and a charge that does not fit spends
/// the rest of the allowance, so every later use in the same type floors too.
///
/// The ways in, and what each charges:
///
/// - [`Self::copy`]: a declaration's text — a body, a parameter's bound or
///   default — taken out of the table to be finished at its declaring site,
///   and a use's arguments taken out of the use; its size.
/// - [`Self::regrow`]: what finishing a copy at its declaring site added — a
///   template replaced by its bound, a `template-type` node by the argument it
///   names; the growth. Re-spelling class names and planting holes add none.
/// - [`Self::fill`]: the values spliced into a finished text's
///   [`alias_hole`]s — the arguments into a body, the earlier parameters'
///   values into a default or a bound; each value's size per hole it fills.
/// - A nested alias inside a body is one more use: [`Cx::expand_alias`] again,
///   charged the same three ways.
///
/// Reading a declaration's table — an import's owner's included — copies
/// nothing: the parse is shared ([`alias_decls_of`]), and only what a use
/// copies out of it is charged, per use.
pub(crate) struct AliasWalk {
    spent: std::cell::Cell<usize>,
}

impl AliasWalk {
    fn new() -> Self {
        Self { spent: std::cell::Cell::new(0) }
    }

    /// Whether the allowance is gone.
    fn exhausted(&self) -> bool {
        self.spent.get() >= ALIAS_BUDGET
    }

    /// Spend `n` nodes, or spend everything and answer `None` when they do not
    /// fit.
    fn charge(&self, n: usize) -> Option<()> {
        let spent = self.spent.get().saturating_add(n);
        if spent > ALIAS_BUDGET {
            self.spent.set(ALIAS_BUDGET);
            return None;
        }
        self.spent.set(spent);
        Some(())
    }

    /// A copy of `ty`, charged by its size.
    fn copy(&self, ty: &PType) -> Option<PType> {
        self.charge(type_size(ty))?;
        Some(ty.clone())
    }

    /// Charge what a copy grew by since it measured `before` nodes.
    fn regrow(&self, ty: &PType, before: usize) -> Option<()> {
        self.charge(type_size(ty).saturating_sub(before))
    }

    /// Fill `ty`'s [`alias_hole`]s with `values`, charged by every value's size
    /// times the holes it fills — computed before anything is built.
    fn fill(&self, ty: &mut PType, values: &[PType]) -> Option<()> {
        fn cost(ty: &PType, sizes: &[usize], total: &mut usize) {
            match alias_hole_index(ty).and_then(|i| sizes.get(i)) {
                Some(n) => *total = total.saturating_add(*n),
                None => for_each_child_type(ty, &mut |child| cost(child, sizes, total)),
            }
        }
        let sizes: Vec<usize> = values.iter().map(type_size).collect();
        let mut total = 0;
        cost(ty, &sizes, &mut total);
        self.charge(total)?;
        fill_alias_holes(ty, values);
        Some(())
    }
}

/// The node a generic alias's parameter `i` is held as while the body is
/// finished at its declaring site, before the use site's arguments fill it
/// ([`AliasWalk::fill`]). An opaque node, so no stage of that finishing — the
/// declaring site's templates, aliases or class names — can capture the name.
fn alias_hole(i: usize, span: steins_phpdoc::ast::Span) -> PType {
    PType::new(span, PKind::Unsupported(format!("\u{1}{i}")))
}

/// Which parameter `ty` holds the place of, if it is an [`alias_hole`].
fn alias_hole_index(ty: &PType) -> Option<usize> {
    match &ty.kind {
        PKind::Unsupported(raw) => raw.strip_prefix('\u{1}')?.parse().ok(),
        _ => None,
    }
}

/// Replace every [`alias_hole`] by the value its parameter stands for. What is
/// filled in is not walked again: it was finished where it was written. Only
/// [`AliasWalk::fill`] calls this, after charging for it.
fn fill_alias_holes(ty: &mut PType, values: &[PType]) {
    if let Some(i) = alias_hole_index(ty) {
        if let Some(v) = values.get(i) {
            ty.kind = v.kind.clone();
        }
        return;
    }
    for_each_child_type_mut(ty, &mut |child| fill_alias_holes(child, values));
}

/// A `@template` bound Steins is willing to substitute for the template: one whose
/// text parses whole and lowers to a **vocabulary** contract — `array`, `int`,
/// `string`, `int|list<int>`, and their kin.
///
/// Deliberately narrow (issue #293). A **class** bound (`@template T of HasName`)
/// declines rather than being half-checked — admitting it would put a class
/// contract on every templated parameter in the corpus, an unmeasured surface
/// beyond the slice that closes `generics_template_bound_array`. `Opaque`,
/// `mixed`, and `object` decline too: none is information a check can act on.
///
/// Soundness is one-directional: whatever binds to `T` inhabits `T`, and `T` is
/// *at most* its bound, so judging against the bound can only miss violations,
/// never manufacture one.
fn vocabulary_bound(text: &str) -> Option<PType> {
    use steins_contract::ContractTy as C;
    let mut parsed = steins_phpdoc::parse_type(text).ok()?;
    if !parsed.at_end {
        return None; // trailing garbage — the no-envelope outcome (ADR-0029).
    }
    steins_contract::erase_key_templates(&mut parsed.ty);
    let lowered = steins_contract::lower(&parsed.ty);
    if matches!(lowered, C::Opaque | C::Mixed | C::ObjectAny) || contract_touches_class(&lowered) {
        return None;
    }
    Some(parsed.ty)
}

/// Hand every **child type** of one phpdoc node to `f`, once — the single place
/// the set of positions a phpdoc-type walk descends into is decided (issue #374).
///
/// Six walks over a [`PType`] live in this crate: the `@template` shadow
/// ([`neutralize_templates`]), the bare-identifier collection
/// ([`collect_bare_identifiers`]), the opaque-node test
/// ([`type_has_unsupported`]), the `template-type` rewrite
/// ([`Cx::resolve_template_types`]), the edge-argument qualification
/// ([`Cx::qualify_class_names`]) and the template-mention scan
/// ([`mentioned_templates`]). Written out by hand they disagreed about where they
/// went — the shadow stopped at a `Callable` and a `Conditional`, so a template
/// name written inside `\Closure(): T` was never shadowed and lowered as a class
/// named `T`, the issue #5 false positive one level down. Each walk now does its
/// own work at the node and recurses through here, so a position is either
/// descended into by all of them or by none.
///
/// **Every position holding a type**, and nothing else: the nullable/array
/// element, the union and intersection members, the generic arguments, an
/// offset access's base and offset, an array shape's values and its unsealed
/// tail's value and key, an object shape's values, a callable's parameter and
/// return types, a conditional's subject (when the subject is a type rather
/// than a `$param` name), target and both branches, and a template
/// declaration's bound (`K of B`, issue #1169).
///
/// **Not** the strings that merely *name* something: a [`PKind::Generic`]'s base
/// and a callable's identifier are references written as text, not child nodes, so
/// each walk decides about them itself — the mention scan counts a generic base,
/// the qualification re-spells it, the shadow leaves both alone. Nor a callable's
/// own `<T>` template list, which *declares* names instead of using them.
///
/// [`mentioned_templates`]: crate::mentioned_templates
pub(crate) fn for_each_child_type(ty: &PType, f: &mut dyn FnMut(&PType)) {
    match &ty.kind {
        PKind::Nullable(inner) | PKind::Array(inner) => f(inner),
        PKind::Union { types, .. } | PKind::Intersection(types) => {
            for t in types {
                f(t);
            }
        }
        PKind::Generic { args, .. } => {
            for a in args {
                f(&a.ty);
            }
        }
        PKind::OffsetAccess { base, offset } => {
            f(base);
            f(offset);
        }
        PKind::ArrayShape(s) => {
            for it in &s.items {
                f(&it.value);
            }
            if let Some(tail) = &s.unsealed {
                f(&tail.value);
                if let Some(k) = &tail.key {
                    f(k);
                }
            }
        }
        PKind::ObjectShape(items) => {
            for it in items {
                f(&it.value);
            }
        }
        PKind::Callable(c) => {
            for p in &c.params {
                f(&p.ty);
            }
            f(&c.return_type);
        }
        PKind::Conditional(c) => {
            if let ConditionalSubject::Type(t) = &c.subject {
                f(t);
            }
            f(&c.target);
            f(&c.if_type);
            f(&c.else_type);
        }
        PKind::TemplateDeclaration { bound, .. } => f(bound),
        PKind::Identifier(_) | PKind::This | PKind::Const(_) | PKind::Unsupported(_) => {}
    }
}

/// [`for_each_child_type`] for the walks that rewrite. The two enumerate the same
/// positions in the same order, and are written adjacently so they stay that way.
fn for_each_child_type_mut(ty: &mut PType, f: &mut dyn FnMut(&mut PType)) {
    match &mut ty.kind {
        PKind::Nullable(inner) | PKind::Array(inner) => f(inner),
        PKind::Union { types, .. } | PKind::Intersection(types) => {
            for t in types {
                f(t);
            }
        }
        PKind::Generic { args, .. } => {
            for a in args {
                f(&mut a.ty);
            }
        }
        PKind::OffsetAccess { base, offset } => {
            f(base);
            f(offset);
        }
        PKind::ArrayShape(s) => {
            for it in &mut s.items {
                f(&mut it.value);
            }
            if let Some(tail) = &mut s.unsealed {
                f(&mut tail.value);
                if let Some(k) = &mut tail.key {
                    f(k);
                }
            }
        }
        PKind::ObjectShape(items) => {
            for it in items {
                f(&mut it.value);
            }
        }
        PKind::Callable(c) => {
            for p in &mut c.params {
                f(&mut p.ty);
            }
            f(&mut c.return_type);
        }
        PKind::Conditional(c) => {
            if let ConditionalSubject::Type(t) = &mut c.subject {
                f(t);
            }
            f(&mut c.target);
            f(&mut c.if_type);
            f(&mut c.else_type);
        }
        PKind::TemplateDeclaration { bound, .. } => f(bound),
        PKind::Identifier(_) | PKind::This | PKind::Const(_) | PKind::Unsupported(_) => {}
    }
}

/// Rewrite every **bare, unqualified** identifier naming a template from `shadow`
/// to its declared bound, or to an opaque node when it has none (issue #5,
/// extended by #293). The neutral node is [`PKind::Unsupported`], which lowers
/// to `ContractTy::Opaque` and rides `accepts` as `Maybe` — the same silence a
/// template gets today when it names no existing class. A bounded template
/// becomes its bound instead (`T` under `@template T of array` reads as
/// `array`), keeping the template's own span so a diagnostic still points at
/// the `@param`. A `\`-qualified or namespaced reference is **never** shadowed.
/// Idempotent; recurses through every composite [`for_each_child_type_mut`]
/// enumerates — a callable's signature and a conditional's branches included
/// (issue #374), which is where the shadow used to stop and leak.
///
/// A substituted bound is **not** re-walked: it is a type this docblock did not
/// write at this position, and the shadow's subject is what the author wrote.
pub(crate) fn neutralize_templates(ty: &mut PType, shadow: &TemplateShadow) {
    if let PKind::Identifier(name) = &mut ty.kind {
        if name.contains('\\') {
            return;
        }
        let key = name.to_ascii_lowercase();
        if let Some(bound) = shadow.bounds.get(&key) {
            ty.kind = bound.kind.clone();
        } else if shadow.contains(&key) {
            let raw = std::mem::take(name);
            ty.kind = PKind::Unsupported(raw);
        }
        return;
    }
    for_each_child_type_mut(ty, &mut |child| neutralize_templates(child, shadow));
}

/// Parse the `@param`/`@return` envelopes from a raw docblock, or `None` when the
/// declaration carries no docblock or no envelope-bearing tag. A tag whose type
/// fails to parse (or carries an `Unsupported` node) contributes no envelope; the
/// other tags are unaffected (ADR-0029). `@var`/`@throws` are out of scope.
///
/// The context-free half of [`Cx::envelopes_of`], which since issue #1192 reaches
/// it through [`parse_envelopes_under`] with an alias-aware view. One reader is left,
/// which asks a docblock for `never` before any context exists
/// ([`crate::declared_never`]); the unit tests pin the parse itself here.
pub(crate) fn parse_envelopes(docblock: Option<&str>) -> Option<Envelopes> {
    parse_envelopes_under(docblock, &|shadow| shadow)
}

/// [`parse_envelopes`] with the declaration's own `@template` shadow passed through
/// `view` before it is applied — the one seam [`Cx::bindable_envelopes_of`] needs
/// to keep bounded names visible, without a second copy of the tag walk.
fn parse_envelopes_under(
    docblock: Option<&str>,
    view: &dyn Fn(TemplateShadow) -> TemplateShadow,
) -> Option<Envelopes> {
    let parsed = parsed_envelopes(docblock?);
    let (env, templates) = parsed.as_deref()?;
    let mut env = env.clone();
    // Shadow this declaration's own `@template` names (issue #5); a member-check
    // site additionally applies the enclosing class-like's class-level templates
    // (idempotent second stage).
    if !templates.is_empty() {
        env.shadow_templates(&view(templates.clone()));
    }
    Some(env)
}

/// The envelopes a docblock's tags write and its `@template` names, `None` for a docblock that
/// writes no envelope. A function of the text alone, asked at every call of what it documents,
/// so it is memoized as [`alias_decls_of`] is, by the text's address, length and a copy.
type ParsedEnvelopes = Option<std::rc::Rc<(Envelopes, TemplateShadow)>>;

fn parsed_envelopes(text: &str) -> ParsedEnvelopes {
    type Memo = HashMap<(usize, usize), (Box<str>, ParsedEnvelopes)>;
    thread_local! {
        static MEMO: std::cell::RefCell<Memo> = std::cell::RefCell::default();
    }
    let key = (text.as_ptr() as usize, text.len());
    if let Some(hit) = MEMO.with_borrow(|m| {
        m.get(&key).filter(|(seen, _)| &**seen == text).map(|(_, parsed)| parsed.clone())
    }) {
        return hit;
    }
    let parsed = parse_envelope_tags(text)
        .map(|env| std::rc::Rc::new((env, template_names_of(Some(text)))));
    MEMO.with_borrow_mut(|m| {
        if m.len() >= 256 {
            m.clear(); // a bound on what a long-lived thread keeps.
        }
        m.insert(key, (text.into(), parsed.clone()));
    });
    parsed
}

fn parse_envelope_tags(text: &str) -> Option<Envelopes> {
    // A `@phpstan-`/`@psalm-` prefixed tag overrides the plain one for the same
    // target (PHPStan precedence; ADR-0029): a later prefixed tag wins, a plain
    // one never displaces a prefixed one.
    let mut params: Vec<(String, PType)> = Vec::new();
    let mut param_prefixed: HashSet<String> = HashSet::new();
    let mut ret: Option<PType> = None;
    let mut ret_prefixed = false;
    let mut assert_params: HashSet<String> = HashSet::new();
    let mut asserts: Vec<AssertSpec> = Vec::new();
    for tag in scan_docblock(text) {
        // An assertion tag targeting a parameter marks it an assert-helper param
        // (its `@param` is a post-condition; ADR-0030). Property targets are inert.
        // All three kinds (Always/IfTrue/IfFalse) and the negated form exempt alike
        // since the parameter is not *constrained* on entry. Also recorded for
        // post-call application (Feature D).
        if let TagKind::Assert { kind: akind, negated } = tag.kind
            && !tag.property_target
            && let Some(var) = &tag.var_name
        {
            let name = var.trim_start_matches('$').to_owned();
            assert_params.insert(name.clone());
            if let Some(ty) = parse_tag_type(&tag.type_text) {
                asserts.push(AssertSpec { param: name, ty, kind: akind, negated });
            }
            continue;
        }
        match tag.kind {
            TagKind::Param => {
                let Some(var) = &tag.var_name else { continue };
                let name = var.trim_start_matches('$').to_owned();
                let Some(ty) = parse_tag_type(&tag.type_text) else { continue };
                match params.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => {
                        // Replace only if we are not downgrading precedence.
                        if tag.prefixed || !param_prefixed.contains(&name) {
                            slot.1 = ty;
                        }
                    }
                    None => params.push((name.clone(), ty)),
                }
                if tag.prefixed {
                    param_prefixed.insert(name);
                }
            }
            TagKind::Return => {
                let Some(ty) = parse_tag_type(&tag.type_text) else { continue };
                if tag.prefixed || (ret.is_none() && !ret_prefixed) {
                    ret = Some(ty);
                    ret_prefixed = tag.prefixed;
                }
            }
            TagKind::Var | TagKind::Throws => {}
            // Conditional purity is an effect contract (ADR-0063), not a type
            // envelope; `conditional_purity` is its consumer.
            TagKind::ConditionalPurity(_) => {}
            // Assertion tags are consumed above (collected into `assert_params`);
            // they never contribute a `@param`/`@return` envelope.
            TagKind::Assert { .. } => {}
            // The trace annotation (ADR-0074) is a statement-level introspection
            // trigger, never a declaration envelope; its consumer is the
            // statement-docblock emitter, not this seam.
            TagKind::TraceTag => {}
            // Interop envelopes: consumed in Slice 2 (#303)
            TagKind::InteropEnvelope(_) => {}
        }
    }
    // Return an envelope set whenever there is anything to check *or* any assertion
    // to remember: an assert-only docblock still carries the exemption fact.
    if !(!params.is_empty() || ret.is_some() || !assert_params.is_empty()) {
        return None;
    }
    Some(Envelopes { params, ret, assert_params, asserts })
}

/// Parse one tag's type text into a phpdoc [`PType`], or `None` on a parse error
/// or an `Unsupported` node (no envelope — silence is safe).
///
/// **Order matters, and it is fixed by [`parse_envelopes`]:** this runs on the tag
/// text as written, *before* the `@template` shadow rewrites anything. The opaque
/// nodes the shadow (and the `template-type` rewrite) plant are therefore never
/// seen here — were the order the other way round, extending the shadow into a
/// callable signature (issue #374) would have started dropping every
/// `\Closure(): T` envelope instead of merely silencing the class named `T`.
///
/// A template an array declares for its key (`array<K of B, V>`, issue #1169) is
/// read here as the plain array containing it ([`steins_contract::erase_key_templates`]),
/// *after* the opaque-node test: a mention of `K` becomes an opaque node at its
/// position, as an unbounded `@template` name does, rather than dropping the tag.
pub(crate) fn parse_tag_type(text: &str) -> Option<PType> {
    let mut ty = parse_tag_type_as_written(text)?;
    steins_contract::erase_key_templates(&mut ty);
    Some(ty)
}

/// [`parse_tag_type`] without the dependent-array reading: the type as its
/// author spelled it, for a walk that reports on spellings rather than meanings.
pub(crate) fn parse_tag_type_as_written(text: &str) -> Option<PType> {
    let parsed = parse_type(text).ok()?;
    (!type_has_unsupported(&parsed.ty)).then_some(parsed.ty)
}

/// Whether a phpdoc type subtree contains an `Unsupported` node anywhere — a
/// grammar construct kept as raw text, in any position [`for_each_child_type`]
/// reaches. The parser plants none today (it reports an error instead); the nodes
/// this finds are the ones the shadow and the `template-type` decline write, both
/// of which run after its one caller.
pub(crate) fn type_has_unsupported(ty: &PType) -> bool {
    if matches!(ty.kind, PKind::Unsupported(_)) {
        return true;
    }
    let mut found = false;
    for_each_child_type(ty, &mut |child| found = found || type_has_unsupported(child));
    found
}

/// What the declared-side rewrite concluded about one `template-type<…>` node
/// (issue #361). Three outcomes, because two different things are *not* an answer
/// and they must not be confused.
enum Projection {
    /// The named template argument, decided from declarations — the node becomes it.
    Resolved(PKind),
    /// Nothing here is decidable from declarations, and nothing later will decide
    /// it either: the node becomes `Unsupported`, lowering to `Opaque` and legible
    /// as declined.
    Declined,
    /// The subject is a **template name**, so the answer lives at a call site, not
    /// in a declaration. The node is left exactly as written — it already floors to
    /// `Opaque` (issue #360), and the carry readers (#362/#363) need to see the
    /// spelling that a rewrite would have erased.
    Deferred,
}

impl<'a> Cx<'a> {
    /// [`parse_envelopes`] plus the declared-side `template-type` rewrite (issue
    /// #361) — the one constructor every envelope consumer with a declaration
    /// context in hand should use.
    ///
    /// `file`/`off` locate the docblock's namespace and `use` scope: the owner
    /// argument is a class *reference*, and which class it names is exactly the
    /// question those two answer. Every consumer supplies them — the last site that
    /// could not, an inherited constructor's `@param`, was reached by teaching
    /// [`Cx::find_ctor`] to report the file that declared it (issue #374).
    ///
    /// The declaration's **own** type aliases expand here too (issue #1192), after
    /// its own `@template` shadow — a template still wins a same-named alias, the
    /// silent side ([`Envelopes::resolve_aliases`]) — and before every stage a
    /// member-check site adds, so a method's alias shadows its class-like's.
    pub(crate) fn envelopes_of(&self, docblock: Option<&str>, file: usize, off: u32) -> Option<Envelopes> {
        self.envelopes_under(docblock, file, off, &|shadow| shadow)
    }

    /// [`Self::envelopes_of`] with this declaration's own **bounded** `@template`
    /// names left as opaque nodes naming them, instead of rewritten to their bounds
    /// (issue #293's substitution). The call-site template binder's view: a bound
    /// erases the spelling the binder matches on, so `@param T $items` under `@template
    /// T of array` would otherwise leave nothing to bind. Every bound stays in the
    /// shadow [`template_names_of`] returns, which is where the reader that consumes
    /// such a binding checks it — this view is never judged against directly.
    pub(crate) fn bindable_envelopes_of(
        &self,
        docblock: Option<&str>,
        file: usize,
        off: u32,
    ) -> Option<Envelopes> {
        self.envelopes_under(docblock, file, off, &|shadow| shadow.without_bounds())
    }

    /// The body of [`Self::envelopes_of`] and [`Self::bindable_envelopes_of`]:
    /// the declaration's own `@template` shadow through `view`, then its own
    /// aliases, then `template-type`.
    ///
    /// A bounded template that an alias in force also names — the declaration's
    /// own ([`template_names_of`]) or its class-like's ([`AliasTable::outer`]) —
    /// loses its bound: upstream reads the name as the alias, and Steins floors.
    fn envelopes_under(
        &self,
        docblock: Option<&str>,
        file: usize,
        off: u32,
        view: &dyn Fn(TemplateShadow) -> TemplateShadow,
    ) -> Option<Envelopes> {
        let aliases = self.function_aliases_at(docblock, file, off);
        let mut env = parse_envelopes_under(docblock, &|shadow| {
            view(shadow.yielding_to(aliases.outer.entries.keys().map(String::as_str)))
        })?;
        env.resolve_aliases(self, &aliases);
        env.resolve_template_types(self, file, off);
        Some(env)
    }

    /// The [`AliasTable`] the docblock of the declaration at `(file, off)` puts
    /// in force over its own tags (issue #1192), read [`AliasTable::in_place`].
    ///
    /// PHPStan 2.4 reads `@phpstan-type` / `@psalm-type` / `@phpstan-import-type`
    /// above a `Function_`, a `ClassMethod` and a property hook
    /// (`FileTypeMapper`'s `functionTypeAlias*` nodes) — not above a closure, an
    /// arrow function or a statement — and resolves a name against them before
    /// the enclosing class-like's table (`UsefulTypeAliasResolver::resolveTypeAlias
    /// WithArguments` asks `resolveFunctionTypeAlias` before
    /// `resolveLocalTypeAlias`), so a method's alias shadows its class-like's.
    /// So the owner decides: only a function's or a method's own docblock
    /// declares anything here. Steins builds no envelopes for a property hook.
    ///
    /// A method's table also carries its class-like's alias names as
    /// [`AliasTable::outer`]: those resolve at the member-check site, after this
    /// stage, and a parameter or template of the same name must already yield.
    fn function_aliases_at(&self, docblock: Option<&str>, file: usize, off: u32) -> AliasTable {
        let empty = AliasTable::default();
        // Cheap gate: every alias tag spells `-type`, and without an alias of
        // its own a docblock needs the class-like's names only for a template
        // with a bound to drop — the docblocks with neither are the
        // overwhelming majority, and they skip the owner lookup below.
        let Some(text) = docblock else { return empty };
        let declares = text.contains("-type");
        if !declares
            && !(text.contains("template")
                && steins_phpdoc::scan_template_decls(text).iter().any(|d| d.bound.is_some()))
        {
            return empty;
        }
        let Some(tree) = self.units.get(file).map(|u| &**u.tree) else { return empty };
        let class = if tree.functions().iter().any(|f| f.span.start == off) {
            None
        } else {
            match tree.classes().iter().find(|c| c.methods.iter().any(|m| m.span.start == off)) {
                Some(cd) => Some(cd),
                None => return empty, // a closure, an arrow function: no owner.
            }
        };
        let mut table = if declares {
            type_aliases_of(docblock, file, off)
        } else {
            AliasTable { site: (file, off), ..AliasTable::default() }
        };
        table.in_place = true;
        if let Some(text) = class.and_then(|cd| cd.docblock.as_deref()) {
            table.outer = alias_decls_of(text);
        }
        table
    }

    /// Rewrite every `template-type<Subject, Owner, 'TName'>` node in one phpdoc
    /// type to the type it denotes (issue #361), in place. Idempotent, and applied
    /// where envelopes are built rather than where they are lowered: finding
    /// `'TName'`'s position needs the owner's `@template` list out of the project
    /// index, which the contract lane has no access to (ADR-0030's one-relation
    /// discipline — this is a rewrite, not a second evaluator).
    ///
    /// Three subject shapes resolve, and each is a *declaration* reading:
    ///
    /// - **A spelled parameterization of the owner** — `template-type<Box<int>,
    ///   Box, 'T'>` is `int`, positionally, by the owner's own template order.
    /// - **A one-level inheritance edge to the owner** — `IntBox` declaring
    ///   `@extends Box<int>` gives `int`. One level, no walk: a subject that
    ///   reaches the owner through a generic intermediate is a *substitution*
    ///   problem, and a class declaring its own `@template`s is the case ADR-0032's
    ///   amendment already settles the other way ("own templates win").
    /// - **The owner parameterized by a template name** — `template-type<Box<T>,
    ///   Box, 'T'>` is `T`, whatever `T` has become by the time this runs.
    ///
    /// Everything else declines to `Unsupported`, never to a manufactured class:
    /// an unknown owner, a template name the owner does not declare, an arity
    /// disagreement between the spelled arguments and that list, an unrelated
    /// subject, a union/shape/callable subject. Arguments are rewritten before the
    /// node itself, so a nested utility resolves inside-out.
    ///
    /// Variance does **not** gate a projection. `@template-covariant T` states what
    /// the author expects of *substitution*, which is why #294 gates acceptance on
    /// it; reading an argument out by position asks nothing about substitution at
    /// all.
    pub(crate) fn resolve_template_types(&self, ty: &mut PType, file: usize, off: u32) {
        for_each_child_type_mut(ty, &mut |child| self.resolve_template_types(child, file, off));
        // The node itself, after its arguments (inside-out).
        let PKind::Generic { base, args } = &ty.kind else { return };
        if !is_template_type(base, args.len()) {
            return;
        }
        match self.project_template_type(args, file, off) {
            Projection::Resolved(kind) => ty.kind = kind,
            Projection::Declined => {
                // The written spelling is kept as the opaque node's text, so the
                // dump surface and every renderer still say what was declined.
                let raw = ty.to_string();
                ty.kind = PKind::Unsupported(raw);
            }
            Projection::Deferred => {}
        }
    }

    /// The verdict for one `template-type<…>` node, given its three arguments —
    /// the whole decision procedure of [`Self::resolve_template_types`].
    fn project_template_type(
        &self,
        args: &[steins_phpdoc::ast::GenericArg],
        file: usize,
        off: u32,
    ) -> Projection {
        // The owner: a class reference, and one that must declare templates for a
        // positional index into them to mean anything.
        let PKind::Identifier(owner_name) = &args[1].ty.kind else { return Projection::Declined };
        let owner_fqn = self.resolve_pclass(file, off, owner_name);
        let Some((_, od)) = self.find_class(&owner_fqn) else { return Projection::Declined };
        let names = od
            .docblock
            .as_deref()
            .map(steins_phpdoc::scan_template_names)
            .unwrap_or_default();
        if names.is_empty() {
            return Projection::Declined;
        }
        // The template name: a quoted literal, matched exactly first. The
        // case-insensitive retry is the same concession `template_names_of` makes —
        // PHPStan's names are case-sensitive, and folding case can only ever pick a
        // template the author plainly meant.
        let PKind::Const(ConstExpr::Str(StringLit::Single(want) | StringLit::Double(want))) =
            &args[2].ty.kind
        else {
            return Projection::Declined;
        };
        let Some(i) = names
            .iter()
            .position(|n| n == want)
            .or_else(|| names.iter().position(|n| n.eq_ignore_ascii_case(want)))
        else {
            return Projection::Declined;
        };
        match &args[0].ty.kind {
            // (a) The owner, parameterized right here. Same docblock, same
            // namespace scope — the argument needs no re-spelling to travel.
            PKind::Generic { base, args: spelled } => {
                if class_key(&self.resolve_pclass(file, off, base)) != class_key(&owner_fqn)
                    || spelled.len() != names.len()
                {
                    return Projection::Declined;
                }
                Projection::Resolved(spelled[i].ty.kind.clone())
            }
            // (b) A bare class name, or (c) a template name.
            PKind::Identifier(subject) => {
                let subject_fqn = self.resolve_pclass(file, off, subject);
                if !self.is_known_class(&subject_fqn) {
                    // Not a class at all: a function- or class-level template, whose
                    // argument is only known where a value flowed in. Left as
                    // written for #362/#363.
                    return Projection::Deferred;
                }
                if class_key(&subject_fqn) == class_key(&owner_fqn) {
                    // The owner itself, unparameterized: it has no argument to give.
                    return Projection::Declined;
                }
                if self.declares_templates(&subject_fqn) {
                    // A generic subject reaching the owner through its own templates
                    // is substitution, not lookup (ADR-0032: own templates win, and
                    // the walk does not recurse).
                    return Projection::Declined;
                }
                let mut matching = self
                    .inheritance_edge_types(&subject_fqn)
                    .into_iter()
                    .filter(|e| class_key(&e.owner) == class_key(&owner_fqn));
                let Some(edge) = matching.next() else { return Projection::Declined };
                if matching.next().is_some() {
                    return Projection::Declined; // two edges to one owner: say nothing.
                }
                let (efile, eoff) = edge.site;
                let mut arg = edge.args[i].clone();
                self.qualify_class_names(&mut arg, efile, eoff);
                Projection::Resolved(arg.kind)
            }
            // (c) again, in the spelling the shadow leaves behind. By the time this
            // runs, [`parse_envelopes`] has already neutralized the declaration's own
            // `@template` names, so a function-level `T` subject is an `Unsupported`
            // node rather than an identifier — the *same* case as a bare template
            // name, and it must be left alone for the same reason. Declining here
            // would rewrite the node and erase the spelling #363 matches on.
            PKind::Unsupported(_) => Projection::Deferred,
            // (d) A union, an intersection, a shape, a callable, `$this`, a
            // literal — no class whose templates could be indexed. PHPStan unions
            // over a union subject's class names; Steins declines in this slice.
            _ => Projection::Declined,
        }
    }

    /// Rewrite every **bare, unqualified** identifier naming an in-scope type
    /// alias to the type that alias names (issue #472), in place. The `@template`
    /// shadow's sibling: same walk, same "a `\`-qualified reference is never
    /// touched" rule, and the same reason for existing — a name that means
    /// something other than a class must not reach the class catch-all.
    ///
    /// Two things can happen to a name the table knows, and only the first is a
    /// resolution:
    ///
    /// - **The alias expands.** The node becomes the body, re-spelled for where it
    ///   landed, with one more level of alias expansion inside it.
    /// - **Anything else floors** to an opaque node: an unparsable body, an import
    ///   whose owner is unknown or does not declare the name, a body still naming
    ///   an alias at [`ALIAS_DEPTH`] — which is also what makes a cycle terminate —
    ///   and a use that would splice more than [`ALIAS_BUDGET`] nodes into the
    ///   type. Never `ContractTy::Class`, which is the whole point.
    ///
    /// **A class of the same name does not stop either** (issue #670). An alias
    /// colliding with an in-project class reads as the alias, because that is the
    /// order `ClassReflection::getTypeAliases` fixes upstream: it merges as
    /// `array_merge($imported, $local)` and `TypeNodeResolver::resolveIdentifier
    /// TypeNode` consults the alias map *before* the class one, so a declared
    /// alias always wins. #472 shipped the opposite call as the pseudo-type/class
    /// precedence rule (ADR-0029), and the divergence registry recorded it as the
    /// one entry there that was not a silence — the tie-break convicted a value
    /// the oracle admits. It is not a silence and so it is not registrable: the
    /// order changed instead.
    pub(crate) fn resolve_aliases(&self, ty: &mut PType, table: &AliasTable) {
        self.resolve_aliases_at(ty, table, 0, &AliasWalk::new());
    }

    fn resolve_aliases_at(
        &self,
        ty: &mut PType,
        table: &AliasTable,
        depth: u32,
        walk: &AliasWalk,
    ) {
        match &mut ty.kind {
            PKind::Identifier(name) => {
                // `\Row` names a class, whatever the docblock aliases. Unreachable
                // today — the table is keyed by bare names as spelled, so a
                // qualified spelling misses it anyway — and kept as the statement of
                // the invariant: a key normalization that ever stripped the leading
                // `\` would otherwise turn a class reference into an alias silently.
                if name.contains('\\') {
                    return;
                }
                // Exact spelling, not a case fold: `row` is not the alias `Row`
                // upstream, so it must not be one here (see [`AliasDecls::entries`]).
                let Some(body) = table.entries().get(name.as_str()) else { return };
                // A bare generic alias is the alias with no arguments: each
                // parameter takes its default, or floors without one.
                match self.expand_alias(body, table, depth, Vec::new(), walk) {
                    Some(expanded) => ty.kind = expanded.kind,
                    None => ty.kind = PKind::Unsupported(std::mem::take(name)),
                }
                return;
            }
            // `Pair<string, int>` — a generic alias applied (issue #1192). Only an
            // alias that declares parameters takes arguments: upstream answers a
            // plain alias spelled with `<…>` with `null` and reads the name as a
            // generic class, so that spelling stays what it was here too.
            PKind::Generic { base, args }
                if !base.contains('\\') && table.entries().get(base.as_str()).is_some_and(takes_arguments) =>
            {
                // The arguments are use-site text, so the use site finishes them:
                // their own aliases expand against this table here, at this depth
                // (the budget, not the depth, bounds `X<X<…>>`), and every later
                // stage of the use site — its class-like's templates and aliases,
                // the class names its lowering resolves — reaches them where they
                // land, because the body they land in was finished at its own site
                // first and is not walked again.
                for a in args.iter_mut() {
                    self.resolve_aliases_at(&mut a.ty, table, depth, walk);
                }
                let given: Option<Vec<PType>> = args.iter().map(|a| walk.copy(&a.ty)).collect();
                let body = &table.entries()[base.as_str()];
                match given.and_then(|given| self.expand_alias(body, table, depth, given, walk)) {
                    Some(expanded) => ty.kind = expanded.kind,
                    None => {
                        // Over budget, the written spelling is not kept: it is the
                        // nesting that was refused, and rendering it is that cost
                        // again. Nor is one holding an [`alias_hole`] (a floored use
                        // inside a body being finished), which renders as nothing.
                        let short = format!("{base}<…>");
                        let raw = if walk.exhausted() { short.clone() } else { ty.to_string() };
                        ty.kind = PKind::Unsupported(if raw.contains('\u{1}') { short } else { raw });
                    }
                }
                return;
            }
            _ => {}
        }
        for_each_child_type_mut(ty, &mut |child| self.resolve_aliases_at(child, table, depth, walk));
    }

    /// The type one [`AliasBody`] expands to, ready to be spliced in at a use site,
    /// or `None` when it floors. `args` are the use site's `<…>` arguments,
    /// already finished there (empty for a bare name).
    ///
    /// The body is text of the *declaring* docblock, so it is finished there before
    /// it travels: the declaring class-like's `@template` shadow and the
    /// declared-side `template-type` rewrite are applied at the declaring site (the
    /// two stages [`Cx::envelopes_of`] and the member-check sites run for an
    /// ordinary envelope), its own aliases expand one level, and its class names
    /// are made fully qualified the way an inheritance edge's argument is (issue
    /// #361) so an imported alias still names the same classes in the importing
    /// file. A body read [`AliasTable::in_place`] is not re-spelled: it does not
    /// travel.
    ///
    /// A generic alias's parameters are held as [`alias_hole`]s through all of
    /// that — a parameter is the alias's own name, which neither a template nor a
    /// class of the same spelling may capture (`TypeAlias::resolveWithMap` merges
    /// the parameters over the declaring scope's templates) — and filled with the
    /// arguments last, so an argument is never re-read at the declaring site.
    ///
    /// **A parameter named like an alias in force at the declaring site floors**
    /// the alias. Upstream's `TypeNodeResolver` asks the alias resolver before
    /// the template map, so such a parameter is the alias inside the body and the
    /// argument is ignored there; Steins does not reproduce that reading.
    fn expand_alias(
        &self,
        body: &AliasBody,
        table: &AliasTable,
        depth: u32,
        args: Vec<PType>,
        walk: &AliasWalk,
    ) -> Option<PType> {
        if depth >= ALIAS_DEPTH || walk.exhausted() {
            return None;
        }
        // The table the body is *written against* — the owner's for an import, this
        // one otherwise.
        let imported;
        let (owner_table, local) = match body {
            AliasBody::Floor => return None,
            AliasBody::Local { .. } => (table, body),
            AliasBody::Imported { owner, name } => {
                let owner_fqn = self.resolve_pclass(table.site.0, table.site.1, owner);
                let (ofile, od) = self.find_class(&owner_fqn)?;
                imported = type_aliases_of(od.docblock.as_deref(), ofile, od.span.start);
                (&imported, imported.entries().get(name)?)
            }
        };
        // One hop across the class boundary, not a chain of imports: re-importing
        // an import is the walk ADR-0032 declines.
        let AliasBody::Local { ty, params } = local else { return None };
        if params.is_empty() && !args.is_empty() {
            return None; // an imported plain alias spelled with arguments.
        }
        if params
            .iter()
            .any(|p| owner_table.entries().contains_key(&p.name) || owner_table.outer.entries.contains_key(&p.name))
        {
            return None;
        }
        let holes: Vec<(String, PType)> =
            params.iter().enumerate().map(|(i, p)| (p.name.clone(), alias_hole(i, ty.span))).collect();
        let values = self.bind_alias_params(params, args, (owner_table, table), ty.span, depth, walk)?;
        let mut ty = self.finish_alias_text(ty, &holes, owner_table, depth, walk)?;
        walk.fill(&mut ty, &values)?;
        Some(ty)
    }

    /// One piece of an alias declaration's text — its body, a parameter's bound
    /// or default — finished at its declaring site, with the parameters `subst`
    /// names replaced first (by [`alias_hole`]s, or by opaque nodes for the ones
    /// not bound yet).
    fn finish_alias_text(
        &self,
        text: &PType,
        subst: &[(String, PType)],
        owner: &AliasTable,
        depth: u32,
        walk: &AliasWalk,
    ) -> Option<PType> {
        let mut ty = walk.copy(text)?;
        let before = type_size(&ty);
        substitute_alias_params(&mut ty, subst);
        let (dfile, doff) = owner.site;
        neutralize_templates(&mut ty, &owner.decls.shadow);
        self.resolve_template_types(&mut ty, dfile, doff);
        walk.regrow(&ty, before)?;
        self.resolve_aliases_at(&mut ty, owner, depth + 1, walk);
        if !owner.in_place {
            self.qualify_class_names(&mut ty, dfile, doff);
        }
        Some(ty)
    }

    /// What each parameter of a generic alias stands for at one use, or `None`
    /// when the use is one upstream answers with an `ErrorType` — which accepts
    /// everything, so the alias floors here (issue #1192).
    ///
    /// `TypeAlias::mapArguments`, rule for rule: fewer arguments than the
    /// parameters without a default, or more than there are parameters, is an
    /// error; a missing argument takes its default, else its bound, else `mixed`,
    /// with the parameters before it substituted in (`Pair<A, B = A>`). A given
    /// argument must be a subtype of its parameter's bound — upstream asks
    /// `isSuperTypeOf(…)->yes()` — and here only a **proven** `Yes` of
    /// [`normalize::subsumes`] binds: an argument the relation cannot place
    /// under the bound floors the whole alias rather than binding a type upstream
    /// may have refused. So does an argument naming a class Steins does not know,
    /// which at a function's own stage may still be a template or an alias of the
    /// class-like that only a later stage reads.
    ///
    /// A given argument is kept as written at the use site (`table`); a default
    /// or a bound is owner text, finished at the owner's site, with the earlier
    /// parameters' values filled in.
    fn bind_alias_params(
        &self,
        params: &[AliasParam],
        args: Vec<PType>,
        (owner, table): (&AliasTable, &AliasTable),
        span: steins_phpdoc::ast::Span,
        depth: u32,
        walk: &AliasWalk,
    ) -> Option<Vec<PType>> {
        let required = params.iter().filter(|p| p.default.is_none()).count();
        if args.len() < required || args.len() > params.len() {
            return None;
        }
        let (ufile, uoff) = table.site;
        let mut values: Vec<PType> = Vec::with_capacity(params.len());
        let mut args = args.into_iter();
        for (i, p) in params.iter().enumerate() {
            // The parameters before this one are holes the values fill; the ones
            // from here on are templates upstream leaves unresolved, never a
            // class: opaque, as an unbounded `@template` name is.
            let side = |text: &PType, values: &[PType]| {
                let subst: Vec<(String, PType)> = params
                    .iter()
                    .enumerate()
                    .map(|(j, q)| {
                        let node = if j < i {
                            alias_hole(j, text.span)
                        } else {
                            PType::new(text.span, PKind::Unsupported(q.name.clone()))
                        };
                        (q.name.clone(), node)
                    })
                    .collect();
                let mut ty = self.finish_alias_text(text, &subst, owner, depth, walk)?;
                walk.fill(&mut ty, values)?;
                Some(ty)
            };
            // A given argument is moved in: it was charged where it was copied
            // out of the use.
            let value = match (args.next(), &p.bound) {
                (Some(arg), None) => arg,
                (Some(arg), Some(bound)) => {
                    let mut bound = side(bound, &values)?;
                    let mut checked = walk.copy(&arg)?;
                    self.qualify_class_names(&mut bound, ufile, uoff);
                    self.qualify_class_names(&mut checked, ufile, uoff);
                    if self.names_an_unknown_class(&checked)
                        || normalize::subsumes(&steins_contract::lower(&bound), &steins_contract::lower(&checked))
                            != Certainty::Yes
                    {
                        return None;
                    }
                    arg
                }
                (None, _) => match p.default.as_ref().or(p.bound.as_ref()) {
                    Some(fallback) => side(fallback, &values)?,
                    None => PType::new(span, PKind::Identifier("mixed".to_owned())),
                },
            };
            values.push(value);
        }
        Some(values)
    }

    /// Whether a fully qualified phpdoc type names a class Steins does not know —
    /// the argument a bound check cannot place.
    fn names_an_unknown_class(&self, ty: &PType) -> bool {
        let unknown = |name: &str| name.starts_with('\\') && !self.is_known_class(name);
        let here = match &ty.kind {
            PKind::Identifier(name) => unknown(name),
            PKind::Generic { base, .. } => unknown(base),
            _ => false,
        };
        let mut found = here;
        for_each_child_type(ty, &mut |child| found = found || self.names_an_unknown_class(child));
        found
    }

    /// Re-spell every class name in a type lifted out of *another* declaration's
    /// docblock so that it still names the same class where it lands (issue #361).
    ///
    /// An inheritance edge is written in the subclass's file, against that file's
    /// namespace and `use` scope; the envelope receiving the projected argument may
    /// be written anywhere. The carry solves this by remembering the edge's site
    /// ([`GenericCarry::site`]) and resolving late — a spliced AST node has nowhere
    /// to keep one, so the name is made fully qualified instead, which resolves the
    /// same everywhere.
    ///
    /// Every identifier that is **not vocabulary** is re-spelled, whether or not a
    /// class of that name is known (issue #665). `int` and its kin must stay bare
    /// or they would stop being keywords, which is what `is_type_vocabulary`
    /// decides — the same catch-all question `type_aliases_of` asks, so `self`,
    /// `static` and `never` stay as written for the same reason `int` does.
    ///
    /// Qualifying a name the edge's own context cannot resolve looks like turning
    /// a silence into a claim, and it is the opposite. An unqualified name that
    /// travels stays *relative*, so it resolves again wherever it lands: an
    /// imported `@phpstan-type Rows list<Thing>` written in `Vendor` where no
    /// `Vendor\Thing` exists arrived in an importing `App` file and found
    /// `App\Thing` — a definite contract over a class the owner never named.
    /// Upstream cannot make that mistake: `TypeAlias` stores the owner's
    /// `NameScope` and `TypeNodeResolver` returns
    /// `new ObjectType($nameScope->resolveStringName($name))`, so an unknown name
    /// is an unknown class **in the owner's namespace**. Spelling it fully
    /// qualified is how a node with nowhere to keep a scope says the same thing,
    /// and an unknown class is still held silent by `Cx::is_known_class`'s valve.
    ///
    /// Two names are not vocabulary by `is_type_vocabulary`'s catch-all and are
    /// still not classes where they stand:
    ///
    /// - `min`/`max` in the **bound position** of `int<…>` (issue #665). Upstream
    ///   reads them there by spelling (`TypeNodeResolver`: `->name === 'min'`),
    ///   and `lower_int_range` does the same, so a qualified `\App\max` is no
    ///   bound and the range floors to `Opaque`. They are exempt only in that
    ///   position: a class literally named `max` anywhere else is qualified like
    ///   any other, and inside `int<…>` upstream would not read it as a class
    ///   either.
    /// - The class of a **const fetch** (`Geo::MAP` in `key-of<Geo::MAP>`, or
    ///   bare as a type), issue #665's acceptance criterion. It is a class name
    ///   written against the owner's scope like any identifier, and it is
    ///   re-resolved where the body lands (`const_operand_shape` calls
    ///   `resolve_pclass` at the use site), so left relative it found the
    ///   importer's `App\Geo::MAP` instead of the owner's `Vendor\Geo::MAP`.
    fn qualify_class_names(&self, ty: &mut PType, efile: usize, eoff: u32) {
        let qualify = |name: &mut String| {
            if name.starts_with('\\') || steins_contract::is_type_vocabulary(name) {
                return;
            }
            let fqn = self.resolve_pclass(efile, eoff, name);
            *name = format!("\\{}", fqn.trim_start_matches('\\'));
        };
        // The names this node itself carries: an identifier, a generic's base,
        // and a const fetch's class. A callable's identifier (`Closure`) is
        // deliberately left alone — it names the callable vocabulary the
        // contract lane matches on, not a class the edge's file could re-spell.
        match &mut ty.kind {
            PKind::Identifier(name) => qualify(name),
            PKind::Generic { base, args } => {
                qualify(base);
                if is_range_base(base) {
                    for arg in args {
                        if !is_range_bound(&arg.ty) {
                            self.qualify_class_names(&mut arg.ty, efile, eoff);
                        }
                    }
                    return;
                }
            }
            // An empty class is a bare `CONST`, which names no class at all.
            PKind::Const(ConstExpr::Fetch { class, .. }) if !class.is_empty() => qualify(class),
            _ => {}
        }
        for_each_child_type_mut(ty, &mut |child| self.qualify_class_names(child, efile, eoff));
    }

    /// Resolve a call/return value to a proven [`CVal`] (scalars, arrays of proven
    /// values, or a `New` exact-class object), or `None` when not provable.
    pub(crate) fn resolve_cval(
        &self,
        value: &ArgValue,
        env: &HashMap<String, Known>,
        store: &Store,
        poisoned: bool,
        folder: &mut dyn Folder,
    ) -> Option<CVal> {
        match value {
            v if v.is_literal() => Some(CVal::Scalar(v.clone())),
            // `new Class(args)` — a proven object of exactly `Class`, carrying the
            // generic parameterizations it can prove: type-argument values flowing
            // in (ADR-0032 tier 3, issue #10) or, for a template-free class, the
            // ancestor parameterization its `@extends`/`@implements` documents
            // (issue #294). Empty carry when non-generic / unprovable (FP-safe).
            ArgValue::New(class_ref, args, _) if !poisoned => {
                let class = self.class_fqn(class_ref);
                let carry = self.infer_generic_carry(&class, args, env, store, poisoned, folder);
                Some(CVal::Object(class, carry))
            }
            // ADR-0043 stage 4: an enum case is an object value of its enum class,
            // so it can ride the is-a oracle against enum/interface phpdoc contracts.
            // An enum is never `@template`-parameterized → no generic carry.
            ArgValue::EnumCase(fqn, _) => Some(CVal::Object(fqn.clone(), Vec::new())),
            // A class-const access (`Foo::BAR`, `Suit::Hearts`) resolves env-free:
            // an enum case becomes an object, a literal const its value. `self`/
            // `parent` need an enclosing class, absent here → unresolved (silent).
            ArgValue::ClassConst(sc, name) => match self.resolve_class_const(sc, name, None)? {
                ArgValue::EnumCase(fqn, _) => Some(CVal::Object(fqn, Vec::new())),
                lit => self.resolve_cval(&lit, env, store, poisoned, folder),
            },
            ArgValue::EnumCaseProp { class, case, prop } => {
                self.enum_case_prop_literal(class, case, prop, None).map(CVal::Scalar)
            }
            ArgValue::Array(items) => {
                // A negative-key literal resolves alike on every supported minor
                // (ADR-0049 A22); only a key the source does not spell declines.
                let normalized = normalize_array(items)?;
                let mut out = Vec::with_capacity(normalized.len());
                for (k, v) in normalized {
                    out.push((k, self.resolve_cval(&v, env, store, poisoned, folder)?));
                }
                Some(CVal::Array(out))
            }
            ArgValue::Var(name) if !poisoned => {
                if let Some(k) = env.get(name) {
                    // A `OneOf` fact is not one proven value → not a `CVal`.
                    let v = k.singleton()?;
                    self.resolve_cval(&v, env, store, poisoned, folder)
                } else if let Some(state) = proven_resource_state(store, name) {
                    Some(CVal::Resource { state })
                } else if store.is_exact(name) {
                    // Only an EXACT object becomes a `CVal::Object` (audit G1): the
                    // phpdoc-acceptance consumer draws a No-side `is_a` conclusion,
                    // which a lower-bound `$this` would make unsound. An inexact
                    // object stays unresolved (silent).
                    //
                    // Generic type arguments DO travel through a variable binding
                    // (issue #295): the allocation records them, so
                    // `$x = new Box('x'); f($x)` judges both halves. A receiver
                    // method call has already swept the value half
                    // (`Store::sweep_targs`), keeping a post-mutation `f($x)` silent
                    // rather than convicting it on a stale argument.
                    store
                        .class_of(name)
                        .map(|c| CVal::Object(c.to_owned(), store.targs_of(name).to_vec()))
                } else {
                    None
                }
            }
            // The resolved value goes back through this function rather than
            // straight into `CVal::Scalar`, exactly as the `Var` arm above sends
            // its singleton back (issue #329). Previously `.map(CVal::Scalar)`
            // wrapped a resolved `Val::Array` in the scalar carrier, so
            // `take(array_values(['x']))` was convicted where the identical
            // `take(['x'])` was silent — same value, different provenance.
            ArgValue::Call(..) => {
                let lit = self.resolve_literal(value, env, poisoned, folder)?;
                self.resolve_cval(&lit, env, store, poisoned, folder)
            }
            _ => None,
        }
    }

    /// Resolve a phpdoc class name to its FQN in the callee file `cfile`'s context
    /// (offset `coff` picks the namespace/use scope where the docblock was written).
    pub(crate) fn resolve_pclass(&self, cfile: usize, coff: u32, name: &str) -> String {
        let raw = name.trim_start_matches('\\').to_owned();
        let kind = if name.starts_with('\\') {
            RefKind::FullyQualified
        } else if raw.contains('\\') {
            RefKind::Qualified
        } else {
            RefKind::Unqualified
        };
        self.units[cfile].tree.resolve_class_fqn(&NameRef { raw, kind, offset: coff })
    }

    /// Whether `fqn` names a **known class** — a Unique project class or a
    /// catalogued builtin (ADR-0043 stage 4), via the same closure predicate the
    /// is-a oracle uses ([`Self::ancestors_of`] returns `Some`). Only a known
    /// class may make a proven scalar a definite non-member; an unresolved bare
    /// identifier stays silent.
    pub(crate) fn is_known_class(&self, fqn: &str) -> bool {
        self.ancestors_of(fqn.trim_start_matches('\\')).is_some()
    }

    // -----------------------------------------------------------------------
    // ADR-0043 stage 3 — native object acceptance (definite-No opening).
    // -----------------------------------------------------------------------

    /// The proven exact class (namespace-resolved FQN) of an object-valued
    /// [`ArgValue`], or `None` when it is not a proven object. `New` resolves its
    /// written class reference in this file's context (matching the ADR-0036 heap
    /// `class_of`); an `EnumCase` already carries the resolved enum FQN.
    pub(crate) fn proven_object_class(&self, v: &ArgValue) -> Option<String> {
        match v {
            ArgValue::New(r, _, _) => Some(self.class_fqn(r)),
            ArgValue::EnumCase(fqn, _) => Some(fqn.clone()),
            _ => None,
        }
    }

    /// ADR-0043 stage 3 — does an object of exact class `class_fqn` **provably
    /// violate** the native type `ty`? A definite-No: `true` only when *every*
    /// union member definitively rejects an object of that class (any `Unknown`
    /// or accepting member makes the whole verdict silent). `nullable` is
    /// irrelevant to an object value — an object is never `null`.
    pub(crate) fn object_is_type_error(&self, ty: &NativeType, class_fqn: &str) -> bool {
        ty.members.iter().all(|m| self.member_rejects_object(m, class_fqn))
    }

    /// Whether `fqn` is the alias name of a literal `class_alias` in the universe that
    /// minted no class — its target is not a project class (an engine class, or a
    /// name nothing declares). Asked only of a name the index does not resolve, so a
    /// project's ordinary classes never pay for the scan.
    pub(crate) fn is_unminted_alias(&self, fqn: &str) -> bool {
        let fqn = fqn.trim_start_matches('\\');
        matches!(self.index.resolve_class(fqn), Res::Absent)
            // A catalog name cannot be minted, so it keeps its identity (ADR-0043), unless
            // its row is newer than the analysis floor: on that PHP the name is free.
            && !self.catalog_class_holds(&fqn.to_ascii_lowercase())
            && self.units.iter().any(|u| {
                u.tree.class_alias_edges().iter().any(|e| {
                    e.alias_fqn.trim_start_matches('\\').eq_ignore_ascii_case(fqn)
                })
            })
    }

    /// Whether the native type `ty` **definitively rejects** a resource
    /// (ADR-0056 §8) — every union member does, and `ty.nullable` is irrelevant
    /// because no resource is null.
    ///
    /// Stronger than [`Self::object_is_type_error`]: that version demotes `string`
    /// to a strict-mode-only reject, since a `__toString` object coerces into
    /// `string` in coercive mode. **There is no `__toResource`.** PHP offers a
    /// resource no coercion path into any scalar, in either mode — probed at 8.5.9:
    ///
    /// ```text
    /// function b(bool $x){} … b($h);  → must be of type bool, resource given
    /// function i(int $x){}  … i($h);  → must be of type int, resource given
    /// function s(string $x){} … s($h);→ must be of type string, resource given
    /// ```
    ///
    /// (all from a file with NO `declare(strict_types=1)`), so this predicate
    /// never consults [`Self::strict`] — the finding is mode-independent.
    ///
    /// An object member rejects too — a resource is not an instance of anything.
    /// This is the opposite of the `Maybe` the resource *contract* gives an
    /// object value (`unrepresentable_verdict`): there the docblock is the
    /// suspect (PHP 8 left `@param resource $ch` behind on params that now take
    /// a `CurlHandle`), here the *value* is proven, and a native `\CurlHandle`
    /// parameter handed a real `fopen()` stream is a genuine TypeError.
    pub(crate) fn resource_is_type_error(&self, ty: &NativeType) -> bool {
        ty.members.iter().all(|m| match m {
            TypeMember::Scalar(_) | TypeMember::BoolLiteral(_) => true,
            TypeMember::Instance { .. } | TypeMember::InstanceInter(_) => true,
        })
    }

    /// Whether a single union `member` **definitively rejects** an object of exact
    /// class `class_fqn`.
    ///
    /// Verified against PHP 8.5.8 (`php -r`):
    /// - `int`/`float`/`bool` (and `false`/`true` literals): no object — **not
    ///   even one with `__toString`** — coerces into these in either mode; passing
    ///   any object `TypeError`s → an unconditional definite reject.
    /// - `string`: a `__toString` object *does* coerce to a `string` parameter in
    ///   **coercive** mode (no error), while a plain object and **any** object in
    ///   **strict** mode `TypeError`. Steins does not (yet) prove the *absence* of
    ///   `__toString` across a class hierarchy, so a `string` member is a definite
    ///   reject only in **strict** mode; in coercive mode it stays silent
    ///   (Unknown), the FP-safe choice.
    /// - `Instance { fqn, .. }`: rejects iff the trinary is-a oracle proves non-membership
    ///   (`IsA::No`); `Yes` accepts and `Unknown` (incomplete hierarchy) is silent.
    ///
    /// A declared class that is the alias name of a literal `class_alias` the index
    /// does not mint — one whose target is an engine class (`class_alias('Closure',
    /// 'MyClosure')`) — rejects nothing (the #1060 review): an object passed to a
    /// `MyClosure` parameter may well be the class it names. A name nothing aliases
    /// keeps its proof, as ADR-0043's class-identity amendment rules.
    fn member_rejects_object(&self, m: &TypeMember, class_fqn: &str) -> bool {
        let rejects =
            |fqn: &str| !self.is_unminted_alias(fqn) && self.is_a(class_fqn, fqn) == IsA::No;
        match m {
            TypeMember::Instance { fqn, .. } => rejects(fqn),
            // An intersection (`A&B&…`) demands membership in **every** conjunct,
            // so it definitively rejects the moment the is-a oracle proves
            // non-membership in **any** one — an incomplete hierarchy on the rest
            // stays silent.
            TypeMember::InstanceInter(cs) => cs.iter().any(|c| rejects(&c.fqn)),
            TypeMember::Scalar(ScalarType::String) => self.strict(),
            TypeMember::Scalar(_) | TypeMember::BoolLiteral(_) => true,
        }
    }

    /// Resolve a [`StaticClass`] class-expression to its FQN (ADR-0043). `Named`
    /// resolves in this file's namespace context (source-cased); `self`/`parent`
    /// need the enclosing class; `static` (late static binding) stays unproven.
    fn resolve_static_class_fqn(&self, sc: &StaticClass, enclosing: Option<&str>) -> Option<String> {
        match sc {
            StaticClass::Named(r) => Some(self.class_fqn(r)),
            StaticClass::SelfKw => enclosing.map(str::to_owned),
            StaticClass::Parent => self.parent_fqn(enclosing?),
            StaticClass::Static => None,
        }
    }

    /// Resolve a class-constant / enum-case access `Class::NAME` to a proven value
    /// (ADR-0043 §2), or `None` when unresolvable/non-literal (→ silent).
    ///
    /// - `Class::class` → the FQN **string** literal. Only a written name
    ///   (`Named`) is resolved, preserving declared source casing (verified
    ///   against PHP 8.5.8 — `::class` yields the `use`-target's declared casing).
    ///   `self`/`parent`/`static::class` resolve only to the lowercase-normalized
    ///   index FQN, so emitting them risks a wrong-case string — left unproven.
    /// - An enum case → an [`ArgValue::EnumCase`] **object** value of the enum
    ///   class (never its backing scalar — an enum case is an object).
    /// - A class constant with a literal initializer → that literal, resolved
    ///   through the class/interface hierarchy (child overrides parent).
    pub(crate) fn resolve_class_const(
        &self,
        sc: &StaticClass,
        name: &str,
        enclosing: Option<&str>,
    ) -> Option<ArgValue> {
        if name.eq_ignore_ascii_case("class") {
            return match sc {
                StaticClass::Named(r) => {
                    Some(ArgValue::Str(PhpStr::from(self.class_fqn(r).trim_start_matches('\\'))))
                }
                _ => None,
            };
        }
        let fqn = self.resolve_static_class_fqn(sc, enclosing)?;
        if let Some((_, cd)) = self.find_class(&fqn)
            && cd.is_enum
            && cd.enum_cases.iter().any(|c| c.name == name)
        {
            return Some(ArgValue::EnumCase(cd.fqn.clone(), name.to_owned()));
        }
        self.resolve_const_literal(&fqn, name)
    }

    /// The properties of the enum case `sc::case` (issue #631): `name`, and `value`
    /// for a backed case. Both are PHP's own readonly slots, so a proven case fixes
    /// them.
    ///
    /// `None` unless one declaration answers: the class resolves uniquely to an
    /// enum declaring the case, neither conditionally declared nor in a file that
    /// failed to parse. `value` is `None` for a unit case, and for a backing value
    /// that is not written as a literal of the backing type.
    pub(crate) fn enum_case_props(
        &self,
        sc: &StaticClass,
        case: &str,
        enclosing: Option<&str>,
    ) -> Option<CaseProps> {
        let fqn = self.resolve_static_class_fqn(sc, enclosing)?;
        let (file, cd) = self.find_class(&fqn)?;
        if !cd.is_enum || cd.conditional || self.member_incomplete(file) {
            return None;
        }
        let decl = cd.enum_cases.iter().find(|c| c.name == case)?;
        let value = decl.value.clone().filter(|v| {
            matches!(
                (cd.enum_backing, v),
                (Some(ScalarType::Int), ArgValue::Int(_))
                    | (Some(ScalarType::String), ArgValue::Str(_))
            )
        });
        Some(CaseProps {
            enum_fqn: cd.fqn.clone(),
            case: case.to_owned(),
            name: singleton_fact(&ArgValue::Str(PhpStr::from(case)))?,
            value: value.as_ref().and_then(singleton_fact),
        })
    }

    /// The literal a written `sc::case->prop` denotes, by [`Self::enum_case_props`].
    pub(crate) fn enum_case_prop_literal(
        &self,
        sc: &StaticClass,
        case: &str,
        prop: &str,
        enclosing: Option<&str>,
    ) -> Option<ArgValue> {
        match self.enum_case_props(sc, case, enclosing)?.get(prop)? {
            Fact::Singleton(v) => Some(arg_of_val(v)),
            _ => None,
        }
    }

    /// The **normalized enum FQN** `sc::case` names, when `case` is one of a
    /// completely-known case set (issue #429). `None` for everything else: a
    /// class constant that is not a case, an enum whose declaration
    /// [`Cx::enum_case_names`] refuses to complete, an unresolvable `static::`.
    ///
    /// Asking through `enum_case_names` rather than the decl directly is what
    /// keeps the guard and the seed on one gate: a lane that was never expanded
    /// must not be subtracted from as though it had been.
    pub(crate) fn resolve_enum_case(
        &self,
        sc: &StaticClass,
        case: &str,
        enclosing: Option<&str>,
    ) -> Option<String> {
        let fqn = self.resolve_static_class_fqn(sc, enclosing)?;
        let (_, cd) = self.find_class(&fqn)?;
        self.enum_case_names(&fqn)?.iter().any(|c| c == case).then(|| cd.fqn.clone())
    }

    /// Resolve a class constant `fqn::name` to its literal value by walking the
    /// class's own consts, its directly-implemented interfaces' consts, then its
    /// parent chain (most-derived first, matching PHP constant override). Returns
    /// `None` on an unresolvable node or a name with no proven literal.
    fn resolve_const_literal(&self, fqn: &str, name: &str) -> Option<ArgValue> {
        let mut cur = fqn.to_owned();
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            if !seen.insert(cur.to_ascii_lowercase()) {
                return None;
            }
            let (file, cd) = self.find_class(&cur)?;
            if let Some((_, v)) = cd.consts.iter().find(|(n, _)| n == name) {
                return Some(v.clone());
            }
            for iref in &cd.implements {
                let ifqn = self.units[file].tree.resolve_class_fqn(iref);
                if let Some((_, icd)) = self.find_class(&ifqn)
                    && let Some((_, v)) = icd.consts.iter().find(|(n, _)| n == name)
                {
                    return Some(v.clone());
                }
            }
            let pref = cd.parent.as_ref()?;
            cur = self.units[file].tree.resolve_class_fqn(pref);
        }
    }

    /// The native type declared on the class constant `sc::name`, found where
    /// [`Self::resolve_class_const`] finds its literal (the class, its implemented interfaces,
    /// then the parent chain): `Some(Some(hint))` for a typed one (`const float X = 1;`),
    /// `Some(None)` for an untyped one, `None` where no declaration is found. A typed
    /// constant holds its **declared** type, so `const float X = 1` is `float(1)` at run time
    /// whatever the literal says.
    pub(crate) fn class_const_declared_type(
        &self,
        sc: &StaticClass,
        name: &str,
        enclosing: Option<&str>,
    ) -> Option<Option<&str>> {
        let mut cur = self.resolve_static_class_fqn(sc, enclosing)?;
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            if !seen.insert(cur.to_ascii_lowercase()) {
                return None;
            }
            let (file, cd) = self.find_class(&cur)?;
            let declared = |file: usize, cd: &steins_syntax::ClassDecl| {
                cd.const_decls.iter().find(|d| d.name == name).map(|d| {
                    d.hint_span.and_then(|span| self.units[file].tree.source_slice(span))
                })
            };
            if let Some(found) = declared(file, cd) {
                return Some(found);
            }
            for iref in &cd.implements {
                let ifqn = self.units[file].tree.resolve_class_fqn(iref);
                if let Some((ifile, icd)) = self.find_class(&ifqn)
                    && let Some(found) = declared(ifile, icd)
                {
                    return Some(found);
                }
            }
            let pref = cd.parent.as_ref()?;
            cur = self.units[file].tree.resolve_class_fqn(pref);
        }
    }

    /// Resolve an [`ArgValue`] to a proven value **without an environment** — a
    /// self-evident literal, a proven object (`new` / enum case), or a resolved
    /// class constant (ADR-0043). Feeds the native definite-No checks at the
    /// call/return sites. `enclosing` supplies `self`/`parent` for class-const
    /// resolution inside a method body (`None` at file scope).
    pub(crate) fn resolve_static_value(&self, v: &ArgValue, enclosing: Option<&str>) -> Option<ArgValue> {
        match v {
            _ if v.is_literal() => Some(v.clone()),
            ArgValue::New(..) | ArgValue::EnumCase(..) => Some(v.clone()),
            ArgValue::ClassConst(sc, name) => self.resolve_class_const(sc, name, enclosing),
            ArgValue::EnumCaseProp { class, case, prop } => {
                self.enum_case_prop_literal(class, case, prop, enclosing)
            }
            _ => None,
        }
    }

    /// The **trinary is-a oracle** (ADR-0043 §3): is a value of exact class
    /// `sub_fqn` an instance of `super_fqn`?
    ///
    /// - **`Yes`** — a supertype path exists: parent chain plus transitive
    ///   `implements` closure. Reflexive (`sub == super` is `Yes`).
    /// - **`No`** — only under a **completely enumerated hierarchy**: every
    ///   ancestor edge reachable from `sub` resolved (in-project or catalog
    ///   builtin), and `super` is absent from that closed set — the Certainty
    ///   discipline applied to subtyping.
    /// - **`Unknown`** — the enumeration is incomplete: an ancestor is
    ///   unresolvable, the chain leaves the project into an uncatalogued
    ///   builtin, or `sub`/`super` is itself unknown.
    ///
    /// Enums (ADR-0043): a lowered enum is-a its explicit `implements` plus the
    /// implicit `UnitEnum` interface, and a *backed* enum additionally is-a
    /// `BackedEnum` (which the catalog records as extending `UnitEnum`).
    ///
    /// A `use`d trait does **not** force `Unknown`: a trait adds methods, never
    /// types, so it cannot change the is-a relation — [`Self::ancestors_of`]
    /// ignores trait use.
    ///
    /// A walk that expanded a catalog row newer than the analysis floor answers
    /// `Unknown` ([`Self::versioned_verdict`]): on that floor the class may be the
    /// project's own polyfill, whose edges are not the row's (issue #1160).
    pub(crate) fn is_a(&self, sub_fqn: &str, super_fqn: &str) -> IsA {
        self.versioned_verdict(self.supertype_walk(sub_fqn, super_fqn))
    }

    /// A walk's verdict on every minor the analysis is about: `Unknown` when it
    /// expanded a builtin catalog row ([`SupertypeWalk::catalog`]) first declared after
    /// the analysis floor ([`SupertypeWalk::since`], [`Self::row_newer_than_floor`]),
    /// the walk's own verdict otherwise. An 8.6-only row read on an 8.5 floor describes
    /// a class that PHP lacks; a project that polyfills it in two places (so
    /// [`Self::find_class`] declines the name) runs its own class there, with its own
    /// edges (R-row of issue #1160). Every reader of a walk applies this leg;
    /// [`Self::deletion_verdict`] adds the run-wide skew to it.
    pub(crate) fn versioned_verdict(&self, walk: SupertypeWalk) -> IsA {
        if walk.catalog && self.row_newer_than_floor(walk.since) {
            IsA::Unknown
        } else {
            walk.verdict
        }
    }

    /// [`Self::is_a`] as **arm deletion** may read it: [`Self::deletion_verdict`] of the
    /// walk. Every consumer that deletes an arm, closes a descendant set or rules a
    /// stand-in class out on an is-a verdict asks this, never [`Self::is_a`].
    pub(crate) fn deletion_is_a(&self, sub_fqn: &str, super_fqn: &str) -> IsA {
        self.deletion_verdict(self.supertype_walk(sub_fqn, super_fqn))
    }

    /// A walk's verdict as arm deletion may read it (ADR-0049 A11, amended 2026-12-06):
    /// `Unknown` when the walk expanded a builtin catalog row
    /// ([`SupertypeWalk::catalog`]) and either the run is skewed against the catalog's
    /// verified window ([`Self::a11_demote_catalog`]) or one of the rows it expanded is
    /// newer than the analysis floor ([`SupertypeWalk::since`],
    /// [`Self::row_newer_than_floor`]); the walk's own verdict otherwise. Either demotes
    /// the verdict that rests on the catalog, `Yes` and `No` alike; a walk over project
    /// source alone keeps its verdict on every minor.
    ///
    /// The second leg is [`Self::versioned_verdict`]'s, which every reader applies.
    pub(crate) fn deletion_verdict(&self, walk: SupertypeWalk) -> IsA {
        if walk.catalog && self.a11_demote_catalog() {
            IsA::Unknown
        } else {
            self.versioned_verdict(walk)
        }
    }

    /// One walk of `sub_fqn`'s supertype closure toward `super_fqn`: the parent
    /// chain, every `implements` list on it, each interface's `extends`, an
    /// enum's implicit roots, and the catalog's builtin hierarchy past the
    /// project. [`Self::is_a`] reads the verdict; the throw lane
    /// ([`crate::throws::throw_subtype`]) reads [`SupertypeWalk::chain_closed`]
    /// as well, so the two never disagree about what the hierarchy holds
    /// (issue #852).
    pub(crate) fn supertype_walk(&self, sub_fqn: &str, super_fqn: &str) -> SupertypeWalk {
        let target = super_fqn.trim_start_matches('\\');
        // Names meet as identities ([`Self::class_identity`]), never as spellings: a
        // literal `class_alias` and a stub's `@alias` make two names one class.
        let target_id = self.class_identity(target);
        // `Stringable` is implicitly implemented by any class with a `__toString`
        // method (PHP 8.0+), invisible to the explicit parent/`implements` closure.
        // For this target only: a proven `__toString` is a definite `Yes`, and a
        // trait-using class (merged methods unmodeled — might declare
        // `__toString`) forces `Unknown` rather than an unsound `No`.
        let stringable_target = target_id == "stringable";
        // Each queued name carries whether it is provably an interface: named in
        // an `implements` list, or a supertype of an interface.
        let mut queue: Vec<(String, bool)> =
            vec![(sub_fqn.trim_start_matches('\\').to_owned(), false)];
        let mut seen: HashSet<String> = HashSet::new();
        let mut walk =
            SupertypeWalk { verdict: IsA::No, catalog: false, since: None, chain_closed: true };
        // Whether a visited class may implicitly gain `Stringable` via a trait.
        let mut maybe_stringable = false;
        while let Some((cur, interface)) = queue.pop() {
            let cur_id = self.class_identity(&cur);
            if cur_id == target_id {
                walk.verdict = IsA::Yes;
                return walk;
            }
            if !seen.insert(cur_id) {
                continue;
            }
            if let Some((file, cd)) = self.find_class(&cur) {
                // A `__toString` the class holds, its own or through a trait, makes it
                // `Stringable` (witnessed 8.5.11 for a trait's); a composition that
                // declines may hold one (ADR-0105).
                if stringable_target {
                    match self.held_method(file, cd, "__toString") {
                        Ok(Some(_)) => {
                            walk.verdict = IsA::Yes;
                            return walk;
                        }
                        Err(_) => maybe_stringable = true,
                        Ok(None) => {}
                    }
                }
                let edges = project_supers(self.units[file].tree, cd);
                queue.extend(edges.into_iter().map(|(fqn, i)| (fqn, i || interface)));
            } else if let Some(supers) = steins_catalog::builtin_class_supers(&cur) {
                // An edge resolved through the catalog (not an in-project class)
                // marks the whole verdict catalog-backed. The catalog records no
                // kinds, so only an interface's own supertypes are known interfaces.
                walk.catalog = true;
                walk.since = walk.since.max(steins_catalog::builtin_class_since(&cur));
                queue.extend(supers.into_iter().map(|s| (s.to_owned(), interface)));
            } else {
                // One unresolvable node leaves the closure open. An interface can
                // only add interfaces above it, so the class chain stays closed.
                walk.verdict = IsA::Unknown;
                walk.chain_closed &= interface;
            }
        }
        if stringable_target && maybe_stringable {
            walk.verdict = IsA::Unknown;
        }
        if walk.verdict == IsA::No
            && self
                .index
                .alias_candidates(&target.to_ascii_lowercase())
                .iter()
                .any(|candidate| seen.contains(candidate))
        {
            // The target is ambiguous because a `class_alias` names it beside another
            // declaration (the BC shim `class_alias(NewItem::class, OldItem::class)` next
            // to `if (false) { class OldItem extends NewItem {} }`), or because its edges
            // reach two classes, and the walk enumerated one of the classes it may be.
            // A target no enumerated class can be keeps its `No`.
            walk.verdict = IsA::Unknown;
        }
        if walk.verdict == IsA::No && self.target_unseen(target) {
            // The target names nothing the analysis can see, and a runtime-minted class
            // (a dynamic `class_alias`, an `eval`, an include) could be what it names —
            // the very class the walk enumerated. In a clear universe a name nothing
            // declares stays a proven `No`: that is `class.undefined`'s case, not this
            // walk's to soften.
            walk.verdict = IsA::Unknown;
        }
        walk
    }

    /// Whether `target` names no class the analysis can see (neither a project class,
    /// ambiguous ones included, nor a catalog one) **and** the universe can still mint
    /// one: a dam stands.
    fn target_unseen(&self, target: &str) -> bool {
        // A catalog row newer than the analysis floor names a class some PHP the
        // analysis is about lacks, so the universe may mint it there (issue #1160).
        let catalog = steins_catalog::builtin_class_display(target).is_some()
            && !self.row_newer_than_floor(steins_catalog::builtin_class_since(target));
        !self.dam.is_clear() && self.class_absent(target) && !catalog
    }

    /// The **direct** supertypes (parent + `implements`, plus an enum's implicit
    /// interfaces) of `fqn`, or `None` when `fqn` is an unknown external — which
    /// makes the is-a enumeration incomplete. A resolvable class with no
    /// supertypes returns an empty vector (fully enumerated, a root).
    pub(crate) fn ancestors_of(&self, fqn: &str) -> Option<Vec<String>> {
        if let Some((file, cd)) = self.find_class(fqn) {
            let supers = project_supers(self.units[file].tree, cd);
            Some(supers.into_iter().map(|(s, _)| s).collect())
        } else {
            steins_catalog::builtin_class_supers(fqn)
                .map(|s| s.into_iter().map(str::to_owned).collect())
        }
    }
}

/// The class-like whose supertypes [`supertype_names`] enumerates.
#[derive(Clone, Copy)]
pub enum Subject<'a> {
    /// A declaration, with the tree its references resolve in.
    Declared(&'a steins_syntax::SourceTree, &'a steins_syntax::ClassDecl),
    /// A `new class { … }`, with the tree it is written in.
    Anonymous(&'a steins_syntax::SourceTree, &'a steins_syntax::AnonClassEdge),
}

/// The names a class-like is declared to be a subtype of, and whether that list is whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supertypes {
    /// Every proper supertype name reached, in discovery order, each name once: the parent,
    /// its parents, every interface any of them implements and those interfaces' own
    /// parents. A supertype appears under the name it is referred to by and, where that
    /// reaches one project declaration, under the declaration's own name (a literal
    /// `class_alias` makes two; every literal alias that points at a reached declaration is
    /// listed too, lowercase). Spelled as written; compare ASCII case-insensitively.
    pub names: Vec<String>,
    /// `false` when the walk met a name it cannot read past: nothing declares it, several
    /// declarations share it, the builtin catalog holds no row for it, or the file that
    /// declares it did not parse cleanly (a recovered tree, or a name a replaced byte
    /// spans). Its supertypes are then unknown, and `names` may lack some.
    pub complete: bool,
}

/// The **proper** supertype closure of `subject`, over `classes` and the `units` it was
/// built from: the enumeration the engine's own is-a walk (`Cx::supertype_walk`) makes (parent chain, `implements`
/// lists, an interface's own parents, an enum's implicit `UnitEnum`/`BackedEnum`, the
/// catalog's builtin hierarchy past the project), as names rather than as a verdict toward
/// one target. A trait is not a supertype and has none; cycles end on a visited set.
///
/// A project declaration's tree is read only when the walk reaches it (a warm run decodes
/// it then), so a caller that never asks decodes nothing.
#[must_use]
pub fn supertype_names(
    classes: &crate::project::ClassIndex,
    units: &[crate::FileUnit<'_>],
    subject: Subject<'_>,
) -> Supertypes {
    let index = classes.index();
    let mut queue: Vec<String> = match subject {
        Subject::Declared(_, cd) if cd.is_trait => Vec::new(),
        Subject::Declared(tree, cd) => {
            project_supers(tree, cd).into_iter().map(|(n, _)| n).collect()
        }
        Subject::Anonymous(tree, edge) => edge
            .parent
            .iter()
            .chain(&edge.implements)
            .map(|r| tree.resolve_class_fqn(r))
            .collect(),
    };
    // Queued in the order written, popped from the front.
    queue.reverse();
    let mut out = Supertypes { names: Vec::new(), complete: true };
    let mut named: HashSet<String> = HashSet::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut name = |out: &mut Supertypes, n: &str| {
        if named.insert(n.to_ascii_lowercase()) {
            out.names.push(n.to_owned());
        }
    };
    while let Some(raw) = queue.pop() {
        let raw = raw.trim_start_matches('\\').to_owned();
        name(&mut out, &raw);
        let mut edges: Vec<String> = match index.resolve_class(&raw) {
            Res::Unique(site) => {
                let unit = &units[site.file];
                let cd = &unit.tree.classes()[site.index];
                if !visited.insert(cd.fqn.clone()) {
                    continue;
                }
                name(&mut out, cd.display.trim_start_matches('\\'));
                for alias in classes.names_at(site) {
                    name(&mut out, alias);
                }
                // A recovered tree may have lost or misplaced edges, and a name a replaced
                // byte spans is not the name written: what it says is not the whole story.
                out.complete &= unit.tree.parse_errors().is_empty() && !unit.tree.names_lossy();
                if cd.is_trait {
                    Vec::new()
                } else {
                    project_supers(unit.tree, cd).into_iter().map(|(n, _)| n).collect()
                }
            }
            Res::Ambiguous => {
                visited.insert(raw.to_ascii_lowercase());
                out.complete = false;
                Vec::new()
            }
            Res::Absent => {
                if !visited.insert(raw.to_ascii_lowercase()) {
                    continue;
                }
                if let Some(declared) = steins_catalog::builtin_class_alias(&raw) {
                    name(&mut out, declared);
                }
                match steins_catalog::builtin_class_supers(&raw) {
                    Some(supers) => supers.into_iter().map(str::to_owned).collect(),
                    None => {
                        out.complete = false;
                        Vec::new()
                    }
                }
            }
        };
        edges.reverse();
        queue.extend(edges);
    }
    out
}

/// A project class-like's direct supertypes, resolved in its own file, each
/// with whether it is provably an interface: everything but a class's `extends`
/// parent is one (an `implements` entry, any supertype of an interface, an
/// enum's implicit `UnitEnum`/`BackedEnum`).
pub(crate) fn project_supers(
    tree: &steins_syntax::SourceTree,
    cd: &steins_syntax::ClassDecl,
) -> Vec<(String, bool)> {
    let mut supers = Vec::new();
    if let Some(pref) = &cd.parent {
        supers.push((tree.resolve_class_fqn(pref), cd.is_interface));
    }
    for imp in &cd.implements {
        supers.push((tree.resolve_class_fqn(imp), true));
    }
    if cd.is_enum {
        supers.push(("UnitEnum".to_owned(), true));
        if cd.enum_backing.is_some() {
            supers.push(("BackedEnum".to_owned(), true));
        }
    }
    supers
}

/// What one supertype walk found ([`Cx::supertype_walk`], ADR-0043 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SupertypeWalk {
    /// The trinary verdict: `No` only when every ancestor edge resolved.
    pub(crate) verdict: IsA,
    /// Whether any traversed ancestor edge came from the builtin catalog (A11).
    pub(crate) catalog: bool,
    /// The newest `since` among the catalog rows the walk expanded
    /// ([`steins_catalog::builtin_class_since`]), `None` when every one is declared on
    /// every window minor (issue #1160, R-row). Read by [`Cx::deletion_verdict`].
    pub(crate) since: Option<(u16, u16)>,
    /// Whether every name the walk could not resolve was provably an interface,
    /// so the class chain itself is enumerated. An interface's supertypes are
    /// interfaces, so such a name can never lead to a class.
    pub(crate) chain_closed: bool,
}

/// The verdict of the trinary is-a oracle ([`Cx::is_a`], ADR-0043 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IsA {
    /// A supertype path exists (membership is proven).
    Yes,
    /// The hierarchy is completely enumerated and the target is absent from it
    /// (non-membership is proven under closure).
    No,
    /// The hierarchy is incomplete — no verdict (the FP-safe silence).
    Unknown,
}

/// The **project** is-a oracle for contract-arm subtraction (ADR-0052 N4): the
/// steins-infer implementor of steins-contract's [`normalize::IsaOracle`] seam.
/// Reads the real trinary hierarchy as arm deletion may ([`Cx::deletion_is_a`], so
/// the A11 version-skew demotion applies), keeping steins-contract free of any
/// steins-infer/catalog dependency.
pub(crate) struct ProjectIsa<'c, 'a> {
    pub(crate) cx: &'c Cx<'a>,
}

impl normalize::IsaOracle for ProjectIsa<'_, '_> {
    fn is_a(&self, sub: &str, sup: &str) -> Certainty {
        // A11: a decisive but catalog-backed verdict is `Unknown` on a minor skew, so the
        // arm is kept in both polarities (FP-safe).
        match self.cx.deletion_is_a(sub, sup) {
            IsA::Yes => Certainty::Yes,
            IsA::No => Certainty::No,
            IsA::Unknown => Certainty::Maybe,
        }
    }

    fn is_final(&self, fqn: &str) -> bool {
        // Only an in-project `final` class or enum is provably closed; a builtin
        // (finality untracked) stays open — the positive branch keeps its arm.
        self.cx.find_class(fqn).is_some_and(|(_, cd)| cd.is_final || cd.is_enum)
    }
}

/// [`ProjectIsa`] as a **failed** class guard deletes arms (issue #1167): a guard class
/// whose name reaches a project class only through `class_alias`
/// ([`Cx::class_name_only_aliased`]) may not exist when the guard runs, and then the
/// test fails on the alias target's own instances. A `Yes` toward such a name is
/// `Maybe`, so the arm survives; a `No` stands, since an absent alias holds no value.
pub(crate) struct FailedGuardIsa<'c, 'a> {
    pub(crate) cx: &'c Cx<'a>,
}

impl normalize::IsaOracle for FailedGuardIsa<'_, '_> {
    fn is_a(&self, sub: &str, sup: &str) -> Certainty {
        let verdict = ProjectIsa { cx: self.cx }.is_a(sub, sup);
        match verdict {
            Certainty::Yes if self.cx.class_name_only_aliased(sup) => Certainty::Maybe,
            verdict => verdict,
        }
    }

    fn is_final(&self, fqn: &str) -> bool {
        ProjectIsa { cx: self.cx }.is_final(fqn)
    }
}

/// Contract acceptance (ADR-0030): does the proven value `v` inhabit the phpdoc
/// type `ty`? Class names in `ty` resolve in the callee file `cfile` at `coff`.
pub(crate) fn accepts(cx: &Cx, cfile: usize, coff: u32, ty: &PType, v: &CVal) -> Tri {
    match &ty.kind {
        PKind::Identifier(name) => accepts_identifier(cx, cfile, coff, name, v),
        // `$this` is intentionally undecided here.
        PKind::This => Tri::Maybe,
        PKind::Nullable(inner) => match v {
            CVal::Scalar(ArgValue::Null) => Tri::Yes,
            _ => accepts(cx, cfile, coff, inner, v),
        },
        // Union: `Yes` if any member accepts, `No` only if all definitely reject.
        //
        // An `unset` member is skipped, not folded (ADR-0087 §5): it states nothing
        // about a value, so its `Maybe` would swallow every sibling's `No` and
        // delete the finding `@param \DateTime $d` reports on the same argument.
        // The member is inert in this position — the value arms of `\DateTime|unset`
        // are `\DateTime`'s, which is §2.1 — and a union of nothing else keeps the
        // bare-`unset` floor below.
        PKind::Union { types, .. } => {
            let (mut any_yes, mut any_maybe) = (false, false);
            let value_arms: Vec<&PType> = types.iter().filter(|t| !is_unset_atom(t)).collect();
            if value_arms.is_empty() {
                return Tri::Maybe;
            }
            for t in value_arms {
                match accepts(cx, cfile, coff, t, v) {
                    Tri::Yes => any_yes = true,
                    Tri::Maybe => any_maybe = true,
                    Tri::No => {}
                }
            }
            if any_yes {
                Tri::Yes
            } else if any_maybe {
                Tri::Maybe
            } else {
                Tri::No
            }
        }
        PKind::Intersection(_) => Tri::Maybe, // class intersections — silent
        // `T[]` — an array (any keys) whose values inhabit `T`.
        PKind::Array(inner) => match v {
            CVal::Array(entries) => {
                let mut r = Tri::Yes;
                for (_, cv) in entries {
                    r = combine(r, accepts(cx, cfile, coff, inner, cv));
                    if r == Tri::No {
                        return Tri::No;
                    }
                }
                r
            }
            _ => Tri::No,
        },
        PKind::Generic { base, args } => accepts_generic(cx, cfile, coff, base, args, v),
        PKind::ArrayShape(shape) => accepts_shape(cx, cfile, coff, shape, v),
        PKind::Const(c) => accepts_const(c, v),
        // Callables, offset-access, conditionals, object-shapes → silent.
        PKind::Callable(_) | PKind::OffsetAccess { .. } | PKind::Conditional(_)
        | PKind::ObjectShape(_) | PKind::TemplateDeclaration { .. } | PKind::Unsupported(_) => {
            Tri::Maybe
        }
    }
}

/// Whether a phpdoc union member is the `unset` pseudo-type (ADR-0087 §2). Read
/// through `lower_identifier` rather than by spelling, so the case-blindness and
/// the leading-backslash handling are the one table's, not a second one's.
fn is_unset_atom(ty: &PType) -> bool {
    matches!(&ty.kind, PKind::Identifier(name) if steins_contract::lower_identifier(name).is_unset())
}

/// Acceptance for a bare identifier type.
///
/// **One identifier table** (ADR-0030's no-second-relation discipline, ADR-0062 §5
/// — the same convergence [`accepts_shape`] performs for shapes). The keyword
/// vocabulary is *not* restated here: the name is lowered by
/// [`steins_contract::lower_identifier`] — the table the abstract-fact lane in
/// [`check_phpdoc_param`] already lowers through — and the lowered contract is
/// judged against the proven value by [`steins_contract::admits_val`].
///
/// This converges a formerly hand-maintained sibling match on the raw phpdoc AST
/// that had drifted: `non-positive-int`, `numeric`, `int-range<…>`, and the
/// `boolean`/`integer`/`double` synonyms were enforced against an abstract fact
/// but silent against a *proven* value.
///
/// Two judgments stay lane-local — the value domain has no inhabitant for them
/// (ADR-0035/0038 — there is no `Val::Object`):
///
/// * a **class name** — which the one table reports as its `Class` catch-all —
///   rides this crate's trinary is-a oracle and its `is_known_class` gate;
/// * a value the domain cannot express (an **object**, or an array holding one) is
///   judged by [`unrepresentable_verdict`], which reads the *lowered* contract, not
///   the keyword — so it is a leaf judge, not a second table.
///
/// [`check_phpdoc_param`]: crate::generics::check_phpdoc_param
fn accepts_identifier(cx: &Cx, cfile: usize, coff: u32, name: &str, v: &CVal) -> Tri {
    let cty = steins_contract::lower_identifier(name);
    // Not a keyword → a class name, whose judgment this crate owns.
    if matches!(cty, steins_contract::ContractTy::Class(_)) {
        return accepts_class_name(cx, cfile, coff, name, v);
    }
    // Pseudo-type/class precedence (PHPStan's `tryResolvePseudoTypeClassType`): a
    // keyword PHP does not *reserve* — `integer`, `boolean`, `double`, `number`,
    // `closure`, … — is a legal class name, and a class of that name in scope wins
    // over the keyword. `steins-contract` answers the vocabulary half; the
    // registry half is necessarily ours, hence the delegation instead of a
    // straight table replacement.
    //
    // The gate is **in-project declaration**, not `is_known_class` — deliberately
    // narrower than PHPStan's rule: the seeded catalog carries global class-likes
    // colliding with pseudo-types (`number` implements `Stringable`), and letting
    // those shadow would silently turn `@param number` (int|float) into a class
    // contract in every non-namespaced file, an FP from a collision the author
    // never saw. A project declaring its own `class Integer` and writing
    // `@param Integer` means that class — the case the rule exists for. Same
    // in-project/catalog cut as `ProjectIsa::is_final` (ADR-0043 A11).
    if steins_contract::is_shadowable_pseudo_type(name)
        && cx.find_class(&cx.resolve_pclass(cfile, coff, name)).is_some()
    {
        return accepts_class_name(cx, cfile, coff, name, v);
    }
    match cval_as_val(v) {
        Some(val) => steins_contract::admits_val(&cty, &val),
        None => unrepresentable_verdict(&cty, v),
    }
}

/// The conversion seam from the contract lane's proven value into the domain's
/// [`Val`], so the shared acceptance relation can judge it. `None` for a value the
/// domain has no inhabitant for: an object, or an array holding one (ADR-0035/0038
/// — the value lattice is object-free).
fn cval_as_val(v: &CVal) -> Option<Val> {
    match v {
        // The array minor-version question is already settled: a `CVal`'s keys are
        // normalized (`NormKey`), so no next-int guess is needed here.
        CVal::Scalar(s) => val_of(s),
        CVal::Array(entries) => entries
            .iter()
            .map(|(k, cv)| cval_as_val(cv).map(|val| (domain_key(k), val)))
            .collect::<Option<Vec<_>>>()
            .map(Val::Array),
        CVal::Object(..) | CVal::Resource { .. } => None,
    }
}

/// The lane-local leaf judge for a value the domain cannot represent — an **object**
/// (ADR-0043's world, which the object-free value lattice has no inhabitant for) or
/// an array holding one.
///
/// Reads the **lowered** contract rather than the keyword, so it states only what
/// is true of *every* object, or of an array whose members are unknown — no keyword
/// knowledge duplicated here. `steins-contract` cannot host this: doing so would
/// mean giving the value domain an object inhabitant.
fn unrepresentable_verdict(cty: &steins_contract::ContractTy, v: &CVal) -> Tri {
    use steins_contract::ContractTy as C;
    use steins_contract::MixedCut;
    // An intersection holds what every member holds, so each member answers for
    // itself and the conjunction decides (issue #1191: `callable-array`'s pair
    // shape beside its callable half). Read whole, it fell to the catch-all `No`
    // below and convicted `[new Greeter(), 'greet']`.
    if let C::Inter(members) = cty {
        return members.iter().fold(Tri::Yes, |acc, m| acc.and(unrepresentable_verdict(m, v)));
    }
    match v {
        CVal::Object(class, _) => match cty {
            C::Mixed | C::ObjectAny => Tri::Yes,
            // Both cuts of `mixed` keep every object: not null, and every object
            // truthy since PHP 7 — the arm that keeps `f(new stdClass())` against
            // `@param non-empty-mixed` from being a manufactured `No`.
            C::MixedMinus(_) => Tri::Yes,
            // An object may be `Traversable`, may have `__invoke` — none of it
            // provable from the class name alone.
            C::Opaque | C::IterableOf { .. } | C::CallableTy { .. } | C::StrOpaque => Tri::Maybe,
            // `@param resource $ch` handed an object. ADR-0056 §8.5 refused this
            // verdict outright to protect a real channel: PHP 8 has migrated a
            // family of handles into objects per release and left a decade of
            // `@param resource` on parameters that now receive a `CurlHandle` —
            // rot the caller inherited, and convicting it would call the
            // programmer a liar. ADR-0097 §2.6 makes the channel finite. The
            // migrated table is the extension of "a class PHP migrated a
            // resource into" — every class the pinned engine declares where
            // functionMap still says `resource`, derived at `mine-function-map
            // --migrated`, never hand-listed — and an object of one of those
            // classes stays `Maybe`: the docblock is the suspect. An object of
            // any other class is a genuine docblock violation: no migration ever
            // produced a `stdClass`, and `No` here is the verdict every other
            // analyzer on the conformance page reaches. The comparison is the
            // whole FQN, so a project `App\CurlHandle` is not the migrated one.
            // The other direction — a proven RESOURCE against a native class
            // parameter — convicts regardless (`resource_is_type_error`): there
            // the value is proven, not the doc.
            C::Resource { .. } => {
                if steins_catalog::is_migrated_resource_class(class) { Tri::Maybe } else { Tri::No }
            }
            // Every other lowered form denotes scalars, null, or arrays, of which no
            // object is a member (pure set membership, no coercion — ADR-0030).
            _ => Tri::No,
        },
        // An array with an unrepresentable member: its array-ness is decided, its
        // contents are not, so only the contract's own array-ness answers.
        CVal::Array(entries) => match cty {
            C::Mixed | C::ArrayAny { non_empty: false } => Tri::Yes,
            // An array's falsiness is its emptiness alone, decided here however
            // unrepresentable its members are — no reference to contents needed.
            C::MixedMinus(MixedCut::Null) => Tri::Yes,
            C::MixedMinus(MixedCut::Falsy) => {
                if entries.is_empty() { Tri::No } else { Tri::Yes }
            }
            C::ArrayAny { .. }
            | C::ListOf { .. }
            | C::MapOf { .. }
            | C::IterableOf { .. }
            | C::Shape { .. }
            | C::CallableTy { .. }
            | C::Opaque => Tri::Maybe,
            _ => Tri::No,
        },
        // A resource (ADR-0056 §8). Exact almost everywhere — a leaf with no
        // hierarchy, so only two `Maybe`s and the object arm (FP channel) need care.
        CVal::Resource { state: proven } => match cty {
            C::Mixed => Tri::Yes,
            // The state (ADR-0097 §2.3). `resource` takes every handle, open or
            // closed (`gettype()` still says `resource (closed)`). A proven
            // state decides the other two spellings exactly — the two sets are
            // disjoint — and the unknown state is `Maybe` against both.
            C::Resource { state: declared } => match (declared, proven) {
                (ResourceState::Any, _) => Tri::Yes,
                (ResourceState::Open, HandleState::Open)
                | (ResourceState::Closed, HandleState::Closed) => Tri::Yes,
                (ResourceState::Open, HandleState::Closed)
                | (ResourceState::Closed, HandleState::Open) => Tri::No,
                (ResourceState::Open | ResourceState::Closed, HandleState::Unknown) => Tri::Maybe,
            },
            // Both cuts keep every resource: none is null, and every resource is
            // truthy — a CLOSED one included (`fclose($h); (bool) $h === true` at
            // 8.5.9).
            C::MixedMinus(_) => Tri::Yes,
            // `object` and a named class are where PHP 8's migration left its
            // wreckage. A resource is *not* an object, so `No` would be honest,
            // but the code this fires on is overwhelmingly a stale
            // `@param resource $ch` / `@return CurlHandle` pair straddling the
            // migration. `Maybe` (ADR-0056 §8's named FP channel).
            C::ObjectAny | C::Class(_) => Tri::Maybe,
            // `Opaque` is unknown by definition; `callable` admits a resource in
            // no PHP (`is_callable($h) === false`) — the first stays `Maybe`, the
            // second decides.
            C::Opaque => Tri::Maybe,
            // Every other lowered form denotes scalars, null, arrays or callables,
            // and no resource is a member. PHP rejects a resource at any scalar
            // boundary in both modes (probed at 8.5.9).
            _ => Tri::No,
        },
        // Unreachable in practice: `resolve_cval` yields only literal scalars here.
        // The honest floor, not a verdict.
        CVal::Scalar(_) => Tri::Maybe,
    }
}

/// A class-name type (ADR-0043 stage 4) — the identifier judgment the one table
/// cannot host. Rides the trinary is-a oracle for a proven object value
/// (`Yes`→Yes, `No`→No, `Unknown`→Maybe) and rejects a proven scalar against a
/// *known* class — phpdoc acceptance is pure set membership (ADR-0030 registry 1,
/// no coercion). The `is_known_class` gate is the safety valve: an unresolved bare
/// identifier may be a `@template`/`@phpstan-type` alias denoting a scalar, so it
/// stays silent.
fn accepts_class_name(cx: &Cx, cfile: usize, coff: u32, name: &str, v: &CVal) -> Tri {
    let target = cx.resolve_pclass(cfile, coff, name);
    match v {
        CVal::Object(obj, _) => match cx.is_a(obj, &target) {
            IsA::Yes => Tri::Yes,
            // A definite `No` requires a *known* target: an unresolved name may
            // be a `@template`/`@phpstan-type` alias the object *does* satisfy.
            IsA::No if cx.is_known_class(&target) => Tri::No,
            IsA::No | IsA::Unknown => Tri::Maybe,
        },
        // A resource is a non-instance for the same reason a scalar is, gated the
        // same way (ADR-0056 §8.5). Without this arm the contract layer would be
        // quieter than the proof layer about the same pairing
        // (`resource_is_type_error` convicts on a native `\CurlHandle` param).
        CVal::Scalar(_) | CVal::Resource { .. } if cx.is_known_class(&target) => Tri::No,
        // An array is likewise never a class instance, but it is left
        // intentionally undecided here (out of the stage-4 scope).
        _ => Tri::Maybe,
    }
}

/// Acceptance for a literal constant type (`'foo'`, `123`, `1.5`, `true`, …) by
/// value equality; a const-fetch (`Foo::BAR`) is unresolved → silent.
fn accepts_const(c: &ConstExpr, v: &CVal) -> Tri {
    // A const-fetch type (`Foo::BAR`, `self::CONST`, `Suit::Hearts`) is unresolved
    // here, so it must stay silent for *every* value (ADR-0043 stage 4): a
    // returned/passed value that *is* that very constant must never be
    // manufactured into a `No` — guards against firing on
    // `@return self::CONST { return self::CONST; }` tautologies.
    if matches!(c, ConstExpr::Fetch { .. }) {
        return Tri::Maybe;
    }
    let scalar = match v {
        CVal::Scalar(s) => s,
        _ => return Tri::No,
    };
    let yes_no = |b: bool| if b { Tri::Yes } else { Tri::No };
    match c {
        // A literal Steins cannot read as a number (one past `i64`) says nothing
        // about the value: `Maybe`, never the `No` that "unequal" would be.
        ConstExpr::Int(s) => match (steins_contract::int_literal_value(s), scalar) {
            (Some(n), ArgValue::Int(i)) => yes_no(*i == n),
            (None, _) => Tri::Maybe,
            _ => Tri::No,
        },
        ConstExpr::Float(s) => match (s.replace('_', "").parse::<f64>().ok(), scalar) {
            (Some(n), ArgValue::Float(f)) => yes_no(*f == n),
            (None, _) => Tri::Maybe,
            _ => Tri::No,
        },
        ConstExpr::Str(lit) => match scalar {
            ArgValue::Str(s) => yes_no(s == string_lit_value(lit)),
            _ => Tri::No,
        },
        ConstExpr::True => yes_no(matches!(scalar, ArgValue::Bool(true))),
        ConstExpr::False => yes_no(matches!(scalar, ArgValue::Bool(false))),
        ConstExpr::Null => yes_no(matches!(scalar, ArgValue::Null)),
        ConstExpr::Fetch { .. } => Tri::Maybe,
    }
}

fn string_lit_value(lit: &StringLit) -> &str {
    match lit {
        StringLit::Single(s) | StringLit::Double(s) => s,
    }
}

/// Resolve a `key-of<Foo::MAP>` / `value-of<Foo::MAP>` operand — a class constant
/// holding an array literal — to the sealed [`ContractTy::Shape`] the shared
/// projection reads (census bucket vi, const tier).
///
/// This is an **operand resolver, not a second projection**: it answers only "what
/// array does this reference denote", handing the answer to the same
/// `project_key_of`/`project_value_of` the inline tier uses. Lives here (not in
/// `steins-contract`) because it needs the project index.
///
/// `None` — the honest floor, turned into silence by the caller — whenever any
/// step is unproven: a non-const-fetch operand, an unresolvable class, a constant
/// with no *literal* initializer, a non-array constant, version-dependent runtime
/// keys, or a non-scalar-literal element.
///
/// Not this resolver's: a backed **enum** operand (`value-of<Suit>`). The const
/// resolver returns an enum case as an *object* by design (ADR-0043 §2), so the
/// backing scalars are read off the declaration instead, by [`enum_value_of`].
fn const_operand_shape(cx: &Cx, cfile: usize, coff: u32, ty: &PType) -> Option<ContractTy> {
    let PKind::Const(ConstExpr::Fetch { class, name }) = &ty.kind else { return None };
    let fqn = cx.resolve_pclass(cfile, coff, class);
    let ArgValue::Array(items) = cx.resolve_const_literal(&fqn, name)? else { return None };
    let normalized = normalize_array(&items)?;
    let mut fields = Vec::with_capacity(normalized.len());
    for (k, v) in normalized {
        fields.push((k, literal_contract(&v)?));
    }
    Some(sealed_shape(fields))
}

/// `value-of<E>` for an **enum** operand `E` (issue #1191): the union of its
/// cases' backing values, as PHPStan's `ValueOfType::getResult` reads an enum —
/// `'h'|'s'` for `enum Suit: string { case Hearts = 'h'; case Spades = 's'; }`.
/// The type holds the scalars, never the case objects.
///
/// A **pure** enum backs no value, so the union is empty: `never`, as upstream
/// (`count($valueTypes) === 0` → `NeverType`), which accepts nothing.
///
/// `None` — silence, the caller's floor — unless every step is read off a
/// declaration: an operand that names no class (a template name has already
/// become an opaque node), a class Steins cannot find, a class that is not an
/// enum, and a case whose backing value is not a representable literal.
fn enum_value_of(cx: &Cx, cfile: usize, coff: u32, ty: &PType) -> Option<ContractTy> {
    let PKind::Identifier(name) = &ty.kind else { return None };
    let (_, cd) = cx.find_class(&cx.resolve_pclass(cfile, coff, name))?;
    if !cd.is_enum {
        return None;
    }
    if cd.enum_backing.is_none() {
        return Some(ContractTy::Never);
    }
    let mut arms = Vec::with_capacity(cd.enum_cases.len());
    for case in &cd.enum_cases {
        arms.push(literal_contract(case.value.as_ref()?)?);
    }
    Some(match arms.len() {
        0 => ContractTy::Never,
        1 => arms.pop().expect("one arm"),
        _ => ContractTy::Union(arms),
    })
}

/// The sealed [`ContractTy::Shape`] of an array whose every entry is known — the
/// one construction both operand resolvers feeding `project_key_of` /
/// `project_value_of` share: [`const_operand_shape`] over a constant's literal, and
/// [`proven_array_shape`] over an argument's proven value.
fn sealed_shape(entries: Vec<(NormKey, ContractTy)>) -> ContractTy {
    let fields: Vec<steins_contract::CField> = entries
        .into_iter()
        .map(|(k, ty)| {
            let key = match k {
                NormKey::Int(i) => steins_contract::CKey::Int(i),
                NormKey::Str(s) => steins_contract::CKey::Str(s),
            };
            steins_contract::CField { key, optional: false, ty }
        })
        .collect();
    let non_empty = !fields.is_empty();
    ContractTy::Shape { list: false, fields, sealed: true, non_empty, unsealed: None }
}

/// The sealed shape a **proven** array value denotes, for a `key-of` / `value-of`
/// operand bound at a call site (ADR-0032's 2026-09-14 amendment). A proven
/// [`CVal::Array`] is the whole array — every key it has is listed and no other
/// can exist — which is exactly what sealing states.
///
/// `values` says whether the entries' value types are read at all. `key-of`
/// projects the keys alone, so an entry whose value the contract lane cannot state
/// (an object, a resource) is a field of unknown type and costs nothing; `value-of`
/// needs every one, and a single unstatable value declines the whole operand
/// rather than projecting a partial union. A nested proven array reads as its own
/// sealed shape.
pub(crate) fn proven_array_shape(entries: &[(NormKey, CVal)], values: bool) -> Option<ContractTy> {
    let mut fields = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        let ty = match v {
            CVal::Scalar(s) => literal_contract(s),
            CVal::Array(inner) => proven_array_shape(inner, values),
            CVal::Object(..) | CVal::Resource { .. } => None,
        };
        let ty = match ty {
            Some(ty) => ty,
            None if !values => ContractTy::Opaque,
            None => return None,
        };
        fields.push((k.clone(), ty));
    }
    Some(sealed_shape(fields))
}

/// The flags an `int-mask<…>` / `int-mask-of<…>` operand names, class constants
/// resolved — the operand resolver for [`steins_contract::int_mask`], as
/// [`const_operand_shape`] is for `key-of`. `int-mask` reads every argument,
/// `int-mask-of` its one; each may be an int literal, a class constant
/// (`Foo::READ`), a wildcard over them (`Foo::FLAG_*`), or a union of those.
///
/// `None` on the first thing that is not one of those, and on any constant set
/// [`class_const_flags`] cannot prove complete: a mask built from part of the
/// flags is narrower than the declared one, which is a false `No` for every
/// combination the missing flags make.
fn mask_operand_flags(
    cx: &Cx,
    cfile: usize,
    coff: u32,
    base_lc: &str,
    args: &[steins_phpdoc::ast::GenericArg],
) -> Option<Vec<i64>> {
    fn collect(cx: &Cx, cfile: usize, coff: u32, ty: &PType, out: &mut Vec<i64>) -> Option<()> {
        match &ty.kind {
            PKind::Union { types, .. } => {
                types.iter().try_for_each(|t| collect(cx, cfile, coff, t, out))
            }
            PKind::Const(ConstExpr::Fetch { class, name }) if !class.is_empty() => {
                class_const_flags(cx, &cx.resolve_pclass(cfile, coff, class), name, out)
            }
            _ => match steins_contract::lower(ty) {
                ContractTy::LitInt(i) => {
                    out.push(i);
                    Some(())
                }
                _ => None,
            },
        }
    }
    let operands = match (base_lc, args) {
        ("int-mask", [_, ..]) => args,
        ("int-mask-of", [_]) => args,
        _ => return None,
    };
    let mut flags = Vec::new();
    operands.iter().try_for_each(|a| collect(cx, cfile, coff, &a.ty, &mut flags))?;
    Some(flags)
}

/// Every int a class constant pattern names on `fqn` — `READ` names one constant,
/// `FLAG_*` every constant it matches (`*` is any run, case-sensitively, as
/// PHPStan's pattern is) — pushed onto `out`.
///
/// **Complete or nothing.** The whole class-like closure is walked — parent
/// chain, interfaces and the interfaces those extend — and every constant
/// *declared* with a matching name must have an int literal initializer, since
/// `ClassDecl::consts` omits the rest. An ancestor the index does not hold, a
/// trait (whose constants live elsewhere), an enum, a non-int or non-literal
/// match, or no match at all declines.
///
/// A constant redeclared down the chain contributes both values, and a private
/// one on an ancestor contributes although `Child::*` does not see it. Both only
/// widen the mask, which is the direction that cannot convict a valid argument.
fn class_const_flags(cx: &Cx, fqn: &str, pattern: &str, out: &mut Vec<i64>) -> Option<()> {
    let mut pending = vec![fqn.trim_start_matches('\\').to_owned()];
    let mut seen: HashSet<String> = HashSet::new();
    let mut matched = false;
    while let Some(cur) = pending.pop() {
        if !seen.insert(cur.to_ascii_lowercase()) {
            continue;
        }
        let (file, cd) = cx.find_class(&cur)?;
        if cd.is_enum || cd.uses_traits {
            return None;
        }
        for (name, _) in &cd.const_visibility {
            if !const_pattern_matches(pattern, name) {
                continue;
            }
            matched = true;
            match cd.consts.iter().find(|(n, _)| n == name) {
                Some((_, ArgValue::Int(i))) => out.push(*i),
                _ => return None,
            }
        }
        let tree = &cx.units[file].tree;
        pending.extend(cd.parent.iter().chain(&cd.implements).map(|r| tree.resolve_class_fqn(r)));
    }
    matched.then_some(())
}

/// Whether a constant name matches a phpdoc constant pattern, where each `*` is
/// any (possibly empty) run of characters and everything else is literal.
fn const_pattern_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else { return rest.is_empty() };
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Whether a generic's base is a range spelling — `int<lo, hi>`
/// (`lower_generic`'s `"int" | "int-range"` arm) or `float<lo, hi>` — whose
/// arguments may be the bound words `min`/`max` rather than types.
fn is_range_base(base: &str) -> bool {
    matches!(
        base.trim_start_matches('\\').to_ascii_lowercase().as_str(),
        "int" | "int-range" | "float"
    )
}

/// Whether a range argument is the bound word `min` or `max` — the spelling
/// `lower_int_range` reads as a bound, and so the one `qualify_class_names` must
/// not turn into a class name.
fn is_range_bound(ty: &PType) -> bool {
    matches!(&ty.kind, PKind::Identifier(id) if id.eq_ignore_ascii_case("min") || id.eq_ignore_ascii_case("max"))
}

/// The literal contract one *proven* array element denotes. `None` for anything
/// that is not a scalar literal (a nested array, an object, an unresolved
/// reference) — which drops the whole operand to silence rather than projecting a
/// partial key/value set.
pub(crate) fn literal_contract(v: &ArgValue) -> Option<ContractTy> {
    Some(match v {
        ArgValue::Int(i) => ContractTy::LitInt(*i),
        ArgValue::Float(f) => ContractTy::LitFloat(*f),
        ArgValue::Str(s) => ContractTy::LitStr(s.clone()),
        ArgValue::Bool(b) => ContractTy::LitBool(*b),
        ArgValue::Null => ContractTy::Null,
        _ => return None,
    })
}

/// Acceptance for a generic type: `array<…>`/`list<…>`/`non-empty-*<…>` (per the
/// phpstan#14939 list semantics), simple `int<lo, hi>` ranges; everything else
/// (`Collection<…>`, `iterable<…>`, template generics) is silent.
fn accepts_generic(
    cx: &Cx,
    cfile: usize,
    coff: u32,
    base: &str,
    args: &[steins_phpdoc::ast::GenericArg],
    v: &CVal,
) -> Tri {
    let base_lc = base.to_ascii_lowercase();
    match base_lc.as_str() {
        // `array`/`non-empty-array`/`list`/`non-empty-list`, per phpstan#14939's
        // list semantics.
        //
        // NOT converged onto `lower_generic` + `admits_val` (unlike the
        // `associative-array`/`int`/`key-of` arms below): that convergence
        // regressed `nested_generic_fires_on_inner_mismatch`
        // (`steins-infer/tests/it/generics_carry.rs`) — `list<Box<int>>` with a
        // `Box<string>` element must still fire `No`, but a `Box` element is an
        // **object**, which `cval_as_val` cannot represent, so the array collapses
        // to `Maybe`, losing inner-mismatch detection. This leg is reached for
        // arrays of PROJECT OBJECTS, so `check_arraylike`'s per-element recursion
        // through `accepts()` (dispatching to `accepts_class_generic`/
        // `accepts_class_name`) is load-bearing — one relation only where the
        // value domain can host it (ADR-0062 §5).
        "array" | "non-empty-array" | "list" | "non-empty-list" => {
            let CVal::Array(entries) = v else { return Tri::No };
            let non_empty = base_lc.starts_with("non-empty");
            let require_list = base_lc.ends_with("list");
            // list<V> / non-empty-list<V>: 1 arg (value). array<V>: 1 arg (value);
            // array<K, V>: 2 args (key, value).
            let (key_ty, val_ty) = match (require_list, args) {
                (_, [v1]) => (None, &v1.ty),
                (false, [k, v2]) => (Some(&k.ty), &v2.ty),
                (true, [_, v2]) => (None, &v2.ty), // list<int, V> is unusual; ignore key
                _ => return Tri::Maybe,
            };
            check_arraylike(cx, cfile, coff, entries, key_ty, val_ty, require_list, non_empty)
        }
        // `int<lo, hi>` and Phan's `int-range<lo, hi>` — the same bounded range
        // under two base names — and PHPStan's `float<lo, hi>`. The one generic
        // table lowers it and the shared relation judges it, exactly as the
        // identifier path does (ADR-0062 §5).
        "int" | "int-range" | "float" if args.len() == 2 => match cval_as_val(v) {
            Some(val) => {
                steins_contract::admits_val(&steins_contract::lower_generic(base, args), &val)
            }
            None => Tri::Maybe,
        },
        // Phan's `associative-array<K, V>` / `non-empty-associative-array<K, V>`
        // (census bucket ix): unlike the plain-array arm above, `lower_generic`
        // already carries the not-a-list refusal (`MapOf.not_list`), so the
        // shared relation judges it directly.
        "associative-array" | "non-empty-associative-array" if matches!(args.len(), 1 | 2) => {
            match cval_as_val(v) {
                Some(val) => {
                    steins_contract::admits_val(&steins_contract::lower_generic(base, args), &val)
                }
                None => Tri::Maybe,
            }
        }
        // `key-of<T>` / `value-of<T>` (census bucket vi, inline tier): the one
        // generic table projects the key/value set out of the lowered operand and
        // the shared relation judges the result. An operand the projection cannot
        // read lowers to `Opaque`, `Maybe` for every value.
        "key-of" | "value-of" if args.len() == 1 => {
            let Some(val) = cval_as_val(v) else { return Tri::Maybe };
            // An enum operand is the third resolver, `value-of` only: upstream's
            // `key-of<Suit>` asks an enum object for its iterable keys, an
            // `ErrorType` that accepts everything, which `Opaque` already is.
            if base_lc == "value-of"
                && let Some(ty) = enum_value_of(cx, cfile, coff, &args[0].ty)
            {
                return steins_contract::admits_val(&ty, &val);
            }
            // Two resolvers, one projection rule (ADR-0030): `lower_generic`
            // resolves context-free operands (inline shape, `array<K, V>`,
            // `list<T>`); the const-fetch resolver below supplies the one operand
            // only this lane can see — a class constant holding an array.
            let projected = const_operand_shape(cx, cfile, coff, &args[0].ty).map(|shape| {
                if base_lc == "key-of" {
                    steins_contract::project_key_of(&shape)
                } else {
                    steins_contract::project_value_of(&shape)
                }
            });
            match projected {
                Some(ty) => steins_contract::admits_val(&ty, &val),
                None => {
                    steins_contract::admits_val(&steins_contract::lower_generic(base, args), &val)
                }
            }
        }
        // `int-mask<…>` / `int-mask-of<…>`: the same two resolvers as `key-of`,
        // one expansion. The index-backed resolver supplies class constants; a
        // literal-only operand it declines still lowers context-free.
        "int-mask" | "int-mask-of" => {
            let Some(val) = cval_as_val(v) else { return Tri::Maybe };
            let ty = mask_operand_flags(cx, cfile, coff, &base_lc, args)
                .and_then(|flags| steins_contract::int_mask(&flags))
                .unwrap_or_else(|| steins_contract::lower_generic(base, args));
            steins_contract::admits_val(&ty, &val)
        }
        // A class-level generic `Class<A, …>` (ADR-0032 tier 3, issue #10).
        _ => accepts_class_generic(cx, cfile, coff, base, args, v),
    }
}

/// Acceptance of a value against a class-level generic contract `Class<A, …>`
/// (ADR-0032 tier 3, issue #10; inheritance edges via issue #294). The class half
/// rides the trinary is-a oracle exactly as the bare-class identifier path; the
/// argument half judges ONLY through the carried edge whose **owner is the class
/// the contract names** — the object's own class when it declares the templates,
/// an ancestor when `@extends Box<int>` does.
///
/// Honesty bounds (zero-FP):
/// - A **non-object** value is silent (`Maybe`): the bare-class identifier path
///   owns scalar-vs-class `No`.
/// - The class half only **gates**: a `No`/`Unknown` is-a answers `Maybe`, never a
///   manufactured `No` — the sole `No` here comes from a provable **argument-half**
///   violation on an object that **is** the required class.
/// - **No matching edge** or an **arity mismatch** answers `Maybe`.
/// - A **non-invariant** template position answers `Maybe` regardless of its
///   argument — Steins models neither variance direction, and reading a
///   `@template-covariant` position invariantly would convict correct code. See
///   [`template_variances`].
pub(crate) fn accepts_class_generic(
    cx: &Cx,
    cfile: usize,
    coff: u32,
    base: &str,
    args: &[steins_phpdoc::ast::GenericArg],
    v: &CVal,
) -> Tri {
    let CVal::Object(obj_class, carries) = v else { return Tri::Maybe };
    let target = cx.resolve_pclass(cfile, coff, base);
    // Class half: proceed only on a proven is-a; otherwise stay silent.
    if cx.is_a(obj_class, &target) != IsA::Yes {
        return Tri::Maybe;
    }
    // Argument half: the edge that speaks about THIS class's templates, if any.
    let Some(carry) = carry_for_owner(carries, &target) else {
        return Tri::Maybe;
    };
    if carry.args.len() != args.len() {
        return Tri::Maybe;
    }
    let variances = template_variances(cx, &carry.owner);
    let mut r = Tri::Yes;
    for (i, (declared, actual)) in args.iter().zip(carry.args.iter()).enumerate() {
        // Variance gates before the comparison, not after it.
        if variances.get(i).copied().unwrap_or_default() != Variance::Invariant {
            r = combine(r, Tri::Maybe);
            continue;
        }
        let one = match actual {
            CArg::Val(cv) => accepts(cx, cfile, coff, &declared.ty, cv),
            CArg::Ty(cty) => accepts_carried_ty(cx, carry.site_index(cx), &declared.ty, cty),
        };
        r = combine(r, one);
        if r == Tri::No {
            return Tri::No;
        }
    }
    r
}

/// The class and **declared** carries an argument denotes where it is bound to a
/// NON-exact heap object — a declared parameter's seed above all (ADR-0032's
/// 2026-08-16 amendment, issue #388).
///
/// [`Cx::resolve_cval`] declines such an object deliberately: its `CVal::Object`
/// licenses the No-side `is_a` conclusion the bare-class acceptance path draws, and
/// a lower bound would make that unsound (audit G1). That left the two readers which
/// only ever index a carry **positionally** — declared-argument acceptance
/// ([`accepts_class_generic`]) and the call-site template binder
/// ([`bind_call_templates`]) — with nothing to read on a declared parameter, though
/// neither needs the licence `resolve_cval` is withholding. Both read through here
/// instead, and the class half stays silent.
///
/// `None` for an exact object (`resolve_cval` already speaks for it), for anything
/// that is not a heap-bound variable, for a poisoned scope, and for an object
/// carrying nothing declared — there being no position a reader could then index.
///
/// [`bind_call_templates`]: crate::bind_call_templates
pub(crate) fn declared_carrier(
    value: &ArgValue,
    store: &Store,
    poisoned: bool,
) -> Option<(String, Vec<GenericCarry>)> {
    if poisoned {
        return None;
    }
    let ArgValue::Var(name) = value else { return None };
    let obj = store.obj_of(name)?;
    if obj.class_exact {
        return None;
    }
    let carries = obj.declared_targs();
    if carries.is_empty() {
        return None;
    }
    Some((obj.class.clone(), carries))
}

/// The FQN comparison key for a class name: case-insensitive (PHP class names are),
/// leading `\` insignificant.
pub(crate) fn class_key(fqn: &str) -> String {
    fqn.trim_start_matches('\\').to_ascii_lowercase()
}

#[cfg(test)]
mod oracle_tests {
    //! Unit tests for the ADR-0043 §3 trinary is-a oracle ([`Cx::is_a`]): the
    //! parent chain, the transitive `implements` closure, interface-extends, the
    //! builtin exception tree, the enum interface roots, the closed-set `No`, and
    //! every `Unknown` condition. The oracle is exercised directly against a
    //! one-file project so its verdicts are asserted without routing through
    //! instanceof branch analysis (integration tests cover that path separately).
    use super::*;
    use crate::FileUnit;
    use crate::project::{Index, LazyTree};
    use steins_syntax::SourceTree;
    use crate::contract::IsA;

    fn is_a(src: &str, sub: &str, sup: &str) -> IsA {
        let tree = LazyTree::ready(SourceTree::parse(src));
        let units = [FileUnit { path: "t.php", tree: &tree }];
        let index = Index::from_units(&units);
        Cx::new(&units, &index, 0, Some(steins_catalog::PINNED_PHP)).is_a(sub, sup)
    }

    #[test]
    fn reflexive_and_parent_chain() {
        let src = "<?php class A {} class B extends A {} class C extends B {}";
        assert_eq!(is_a(src, "c", "c"), IsA::Yes, "reflexive");
        assert_eq!(is_a(src, "c", "a"), IsA::Yes, "grandparent via chain");
        assert_eq!(is_a(src, "b", "a"), IsA::Yes);
        // Fully enumerated, unrelated direction → No.
        assert_eq!(is_a(src, "a", "c"), IsA::No, "a is not a c (closed set)");
    }

    #[test]
    fn transitive_implements_and_interface_extends() {
        let src = "<?php
interface I {}
interface J extends I {}
class Base implements J {}
class Foo extends Base {}";
        assert_eq!(is_a(src, "foo", "j"), IsA::Yes, "class implements via parent");
        assert_eq!(is_a(src, "foo", "i"), IsA::Yes, "transitive interface-extends");
        assert_eq!(is_a(src, "base", "i"), IsA::Yes);
        assert_eq!(is_a(src, "j", "i"), IsA::Yes, "interface extends interface");
        // A class with no relation to K, fully enumerated → No.
        let src2 = "<?php interface I {} interface K {} class Foo implements I {}";
        assert_eq!(is_a(src2, "foo", "k"), IsA::No);
    }

    #[test]
    fn builtin_exception_tree_closed() {
        let src = "<?php class MyEx extends \\RuntimeException {}";
        // Chain leaves the project into the catalogued exception tree — enumerated.
        assert_eq!(is_a(src, "myex", "runtimeexception"), IsA::Yes);
        assert_eq!(is_a(src, "myex", "exception"), IsA::Yes);
        assert_eq!(is_a(src, "myex", "throwable"), IsA::Yes);
        // A catalogued exception is provably NOT a LogicException (both under the
        // fully-known SPL tree).
        assert_eq!(is_a(src, "myex", "logicexception"), IsA::No);
        // PHP 8.0+: `Throwable extends Stringable`, so every Throwable IS-A
        // Stringable (verified against PHP 8.5). A `No` here would be unsound.
        assert_eq!(is_a(src, "myex", "stringable"), IsA::Yes);
    }

    #[test]
    fn enum_is_a_its_interfaces_and_roots() {
        let src = "<?php
interface HasLabel {}
enum Suit: string implements HasLabel { case H = 'h'; }
enum Dir { case Up; }";
        // A backed enum is-a UnitEnum, BackedEnum, and its explicit interface.
        assert_eq!(is_a(src, "suit", "unitenum"), IsA::Yes);
        assert_eq!(is_a(src, "suit", "backedenum"), IsA::Yes);
        assert_eq!(is_a(src, "suit", "haslabel"), IsA::Yes);
        // A pure enum is-a UnitEnum but NOT BackedEnum (closed enumeration).
        assert_eq!(is_a(src, "dir", "unitenum"), IsA::Yes);
        assert_eq!(is_a(src, "dir", "backedenum"), IsA::No);
        assert_eq!(is_a(src, "dir", "haslabel"), IsA::No);
    }

    #[test]
    fn unknown_when_chain_leaves_project() {
        // Parent is an uncatalogued external → enumeration incomplete → Unknown.
        let src = "<?php class Foo extends \\Vendor\\Base {}";
        assert_eq!(is_a(src, "foo", "vendor\\base"), IsA::Yes, "the named parent is still Yes");
        assert_eq!(is_a(src, "foo", "somethingelse"), IsA::Unknown, "beyond the unknown parent");
    }

    #[test]
    fn unknown_when_sub_or_super_unknown() {
        let src = "<?php class A {}";
        // Sub is an unknown external → Unknown (unless reflexively equal).
        assert_eq!(is_a(src, "ghost", "a"), IsA::Unknown);
        assert_eq!(is_a(src, "ghost", "ghost"), IsA::Yes, "reflexive even when unknown");
        // Sub known+enumerated, super an unknown name absent from the closed set → No.
        assert_eq!(is_a(src, "a", "ghost"), IsA::No);
    }

    #[test]
    fn ambiguous_sub_is_unknown() {
        // Two definitions of the same FQN → ambiguous → not Unique → Unknown.
        let src = "<?php class Dup {} class Dup {}";
        assert_eq!(is_a(src, "dup", "whatever"), IsA::Unknown);
    }

    #[test]
    fn trait_use_does_not_force_unknown() {
        // A `use`d trait adds no type; the class is still fully enumerated (its real
        // parent/interfaces), so a `No` verdict stands.
        let src = "<?php trait T {} class A {} class Foo extends A { use T; }";
        assert_eq!(is_a(src, "foo", "a"), IsA::Yes);
        assert_eq!(is_a(src, "foo", "unrelated"), IsA::No, "trait use keeps closure complete");
    }

    fn walk(src: &str, sub: &str, sup: &str) -> SupertypeWalk {
        let tree = LazyTree::ready(SourceTree::parse(src));
        let units = [FileUnit { path: "t.php", tree: &tree }];
        let index = Index::from_units(&units);
        Cx::new(&units, &index, 0, Some(steins_catalog::PINNED_PHP)).supertype_walk(sub, sup)
    }

    #[test]
    fn an_unresolved_interface_leaves_the_class_chain_closed() {
        // `is_a` keeps ADR-0043 §3's full-closure rule: an unknown interface makes
        // every miss `Unknown`. The walk also reports that only an interface was
        // left unresolved, which the throw lane reads (issue #852).
        let src = "<?php
interface Mine extends \\Vendor\\Base {}
class Foo extends \\RuntimeException implements \\Vendor\\Marker, Mine {}";
        let w = walk(src, "foo", "logicexception");
        assert_eq!(w.verdict, IsA::Unknown);
        assert!(w.chain_closed, "only interfaces were unresolved");
        // An interface's own `extends` is an interface edge too.
        assert!(walk(src, "mine", "logicexception").chain_closed);
        // An unknown parent class, or an unknown subject, opens the chain itself.
        let parent = "<?php class Foo extends \\Vendor\\Base implements \\Countable {}";
        assert!(!walk(parent, "foo", "logicexception").chain_closed);
        assert!(!walk(parent, "ghost", "logicexception").chain_closed);
        // A catalog interface's supertypes stay interfaces: `Throwable` resolves.
        let engine = "<?php class Foo extends \\Exception implements \\Vendor\\Marker {}";
        assert_eq!(walk(engine, "foo", "stringable").verdict, IsA::Yes);
    }
}

#[cfg(test)]
mod template_type_rewrite_tests {
    //! Unit tests for [`Cx::resolve_template_types`] (issue #361) at the level the
    //! rewrite actually operates on: the phpdoc AST, before any lowering.
    //!
    //! The integration tests pin what the resolved envelopes *judge*; these pin
    //! what the node *becomes*, which is a distinct claim in two places the
    //! judgement cannot see. A declined node must be `Unsupported` and still read
    //! back as what was written; a node whose subject is a template name must be
    //! left byte-identical, because the carry readers (#362/#363) intercept exactly
    //! that spelling and a rewrite would erase it.
    use super::*;
    use crate::project::{FileUnit, Index, LazyTree};
    use steins_syntax::SourceTree;
    use steins_phpdoc::parse_type;

    /// `passes` applications of the rewrite to `spelling`, read in file `file` at
    /// offset `off` of a project made of `srcs`.
    fn rewritten_n(srcs: &[&str], file: usize, off: u32, spelling: &str, passes: usize) -> PType {
        let trees: Vec<LazyTree<'_>> =
            srcs.iter().map(|s| LazyTree::ready(SourceTree::parse(s))).collect();
        let paths: Vec<String> = (0..srcs.len()).map(|i| format!("t{i}.php")).collect();
        let units: Vec<FileUnit> = trees
            .iter()
            .zip(&paths)
            .map(|(tree, path)| FileUnit { path: path.as_str(), tree })
            .collect();
        let index = Index::from_units(&units);
        let cx = Cx::new(&units, &index, file, Some(steins_catalog::PINNED_PHP));
        let mut ty = parse_type(spelling).expect("the spelling parses").ty;
        for _ in 0..passes {
            cx.resolve_template_types(&mut ty, file, off);
        }
        ty
    }

    /// The rewrite of `spelling`, read in file `file` at offset `off`.
    fn rewritten_in(srcs: &[&str], file: usize, off: u32, spelling: &str) -> PType {
        rewritten_n(srcs, file, off, spelling, 1)
    }

    /// The rewrite of `spelling` against a single global-namespace file.
    fn rewritten(src: &str, spelling: &str) -> PType {
        rewritten_in(&[src], 0, 0, spelling)
    }

    /// The `@return` envelope of the **last** function declared in `src`, built the
    /// way every consumer builds one — [`Cx::envelopes_of`], so the declaration's
    /// own `@template` shadow has run before the rewrite, exactly as in production.
    fn envelope_return(src: &str) -> PType {
        let tree = LazyTree::ready(SourceTree::parse(src));
        let units = [FileUnit { path: "t.php", tree: &tree }];
        let index = Index::from_units(&units);
        let cx = Cx::new(&units, &index, 0, Some(steins_catalog::PINNED_PHP));
        let f = tree.functions().last().expect("a function is declared");
        cx.envelopes_of(f.docblock.as_deref(), 0, f.span.start)
            .expect("the docblock carries envelopes")
            .ret
            .expect("the docblock carries a @return")
    }

    const BOX: &str = "<?php\n/** @template T */\nclass Box {}\n";

    #[test]
    fn a_spelled_parameterization_becomes_the_argument_itself() {
        let ty = rewritten(BOX, "template-type<Box<int>, Box, 'T'>");
        assert!(matches!(&ty.kind, PKind::Identifier(n) if n == "int"), "{ty}");
        // Inside-out: the outer `list` survives, the inner node resolves.
        let nested = rewritten(BOX, "list<template-type<Box<int>, Box, 'T'>>");
        assert_eq!(nested.to_string(), "list<int>");
    }

    #[test]
    fn a_template_subject_is_left_exactly_as_written() {
        // The orchestrating rule for the follow-ups: a subject that names a
        // template is not this slice's to decide, and it must survive the rewrite
        // as the node the carry readers will match on. `Opaque` either way today
        // (issue #360), so nothing observable changes — which is the point.
        // Both spellings that reach the rewrite as a bare identifier: a template
        // name, and any other name no class answers to.
        for spelling in ["template-type<T, Box, 'T'>", "template-type<Unresolvable, Box, 'T'>"] {
            let ty = rewritten(BOX, spelling);
            let PKind::Generic { base, args } = &ty.kind else {
                panic!("{spelling} was rewritten to {ty}");
            };
            assert_eq!(base, "template-type");
            assert_eq!(args.len(), 3);
            assert_eq!(steins_contract::lower(&ty), steins_contract::ContractTy::Opaque);
        }
    }

    #[test]
    fn the_shadowed_spelling_of_a_template_subject_survives_too() {
        // The path production actually takes. `parse_envelopes` applies the
        // declaration's own `@template` shadow *before* the rewrite, so a
        // function-level `T` subject is no longer an identifier by the time the
        // projection sees it — it is an `Unsupported` node, and the previous test's
        // identifier arm never covers it. Declining here would rewrite the node and
        // erase the spelling #363 intercepts.
        let src = "<?php\n/** @template T */\nclass Box {}\n\
                   /**\n * @template T\n * @param Box<T> $b\n\
                   \x20* @return template-type<T, Box, 'T'>\n */\n\
                   function f(Box $b) {}\n";
        let ret = envelope_return(src);
        let PKind::Generic { base, args } = &ret.kind else { panic!("rewritten to {ret}") };
        assert_eq!(base, "template-type");
        assert_eq!(args.len(), 3);
        assert!(
            matches!(&args[0].ty.kind, PKind::Unsupported(_)),
            "the shadow left {}, not an opaque node",
            args[0].ty,
        );
        assert_eq!(steins_contract::lower(&ret), steins_contract::ContractTy::Opaque);

        // Its sibling through case (a): the owner parameterized by the same
        // shadowed template resolves, and what it resolves *to* is that node — so
        // the envelope reads as `@return T` reads, which is the acceptance
        // criterion. One spelling defers, the other projects; neither invents.
        let spelled = src.replace("template-type<T, Box, 'T'>", "template-type<Box<T>, Box, 'T'>");
        let resolved = envelope_return(&spelled);
        assert!(matches!(&resolved.kind, PKind::Unsupported(_)), "{resolved}");
        assert_eq!(steins_contract::lower(&resolved), steins_contract::ContractTy::Opaque);
    }

    #[test]
    fn a_decline_becomes_an_opaque_node_that_still_says_what_it_was() {
        // `Box` is the owner itself, unparameterized — nothing to project.
        let ty = rewritten(BOX, "template-type<Box, Box, 'T'>");
        assert!(
            matches!(&ty.kind, PKind::Unsupported(raw) if raw == "template-type<Box, Box, 'T'>"),
            "{ty}",
        );
        assert_eq!(steins_contract::lower(&ty), steins_contract::ContractTy::Opaque);
    }

    #[test]
    fn the_rewrite_is_idempotent() {
        // Load-bearing: the member sites apply a second shadow stage after
        // `envelopes_of` has run, and every stage over an envelope is written to be
        // safe to re-apply.
        for spelling in [
            "template-type<Box<int>, Box, 'T'>",
            "template-type<Box, Box, 'T'>",
            "template-type<T, Box, 'T'>",
        ] {
            assert_eq!(
                rewritten_n(&[BOX], 0, 0, spelling, 1),
                rewritten_n(&[BOX], 0, 0, spelling, 2),
                "{spelling}",
            );
        }
    }

    #[test]
    fn an_edge_argument_keeps_naming_the_class_it_named_where_it_was_written() {
        // The projection lifts `@extends Box<Dog>` out of `App`'s file into a
        // declaration written in `Other`, where a bare `Dog` would name a
        // different class. It arrives fully qualified instead.
        let app = "<?php\nnamespace App;\n/** @template T */\nclass Box {}\nclass Dog {}\n\
                   /** @extends Box<Dog> */\nfinal class DogBox extends Box {}\n";
        let other = "<?php\nnamespace Other;\nclass Dog {}\n";
        let off = other.len() as u32;
        let ty = rewritten_in(
            &[app, other],
            1,
            off,
            "template-type<\\App\\DogBox, \\App\\Box, 'T'>",
        );
        assert_eq!(ty.to_string(), "\\App\\Dog");
    }
}

#[cfg(test)]
mod phpdoc_walk_tests {
    //! Unit tests for the one traversal every phpdoc-type walk in this crate goes
    //! through ([`for_each_child_type`] and its mutable twin, issue #374), pinned
    //! through the walk whose reach is observable node by node: the `@template`
    //! shadow ([`neutralize_templates`]).
    //!
    //! One test per node kind, and every one reads the position out of the AST **by
    //! hand**. A test that recursed the way the subject recurses would agree with it
    //! about a position neither reaches, and so would pass vacuously on exactly the
    //! drift it exists to catch — which is how `\Closure(): T` stayed unshadowed
    //! through four issues.
    use super::*;
    use crate::contract::{neutralize_templates, template_names_of};
    use crate::return_arms::mentioned_templates;
    use steins_phpdoc::ast::ConditionalSubject;
    use steins_phpdoc::parse_type;
    use crate::contract::parse_envelopes;
    use crate::contract::type_has_unsupported;

    /// `spelling` after the shadow of a lone `@template T` has run over it.
    fn shadowed(spelling: &str) -> PType {
        let shadow = template_names_of(Some("/** @template T */"));
        let mut ty = parse_type(spelling).expect("the spelling parses").ty;
        neutralize_templates(&mut ty, &shadow);
        ty
    }

    /// Whether the shadow reached this position: the template name has become the
    /// opaque node that lowers to `Opaque` and judges nothing, keeping its spelling.
    fn neutral(ty: &PType) -> bool {
        matches!(&ty.kind, PKind::Unsupported(raw) if raw == "T")
    }

    #[test]
    fn a_callables_parameters_and_return_are_shadowed() {
        // The leak this walk was unified to close: `T` here lowered as a class
        // named `T`, so a project declaring one judged closure arguments against it.
        let ty = shadowed("callable(T, int): T");
        let PKind::Callable(c) = &ty.kind else { panic!("parsed as {ty}") };
        assert!(neutral(&c.params[0].ty), "parameter: {}", c.params[0].ty);
        assert!(neutral(&c.return_type), "return: {}", c.return_type);
        // What the contract lane makes of it: the signature survives, and the two
        // shadowed positions lower to the silent arm rather than to a class named
        // `T`. The untouched `int` parameter is the control.
        let lowered = steins_contract::lower(&ty);
        let steins_contract::ContractTy::CallableTy { sig: Some(sig), .. } = lowered else {
            panic!("lowered to {lowered:?}");
        };
        assert_eq!(sig.params[0].ty, steins_contract::ContractTy::Opaque);
        assert_eq!(sig.ret, steins_contract::ContractTy::Opaque);
        assert_ne!(sig.params[1].ty, steins_contract::ContractTy::Opaque, "int is untouched");
    }

    #[test]
    fn a_conditionals_subject_target_and_branches_are_shadowed() {
        let ty = shadowed("(T is T ? T : T)");
        let PKind::Conditional(c) = &ty.kind else { panic!("parsed as {ty}") };
        let ConditionalSubject::Type(subject) = &c.subject else { panic!("parsed as {ty}") };
        assert!(neutral(subject), "subject: {subject}");
        assert!(neutral(&c.target), "target: {}", c.target);
        assert!(neutral(&c.if_type), "if branch: {}", c.if_type);
        assert!(neutral(&c.else_type), "else branch: {}", c.else_type);
    }

    #[test]
    fn an_offset_accesss_base_and_offset_are_shadowed() {
        let ty = shadowed("T[T]");
        let PKind::OffsetAccess { base, offset } = &ty.kind else { panic!("parsed as {ty}") };
        assert!(neutral(base), "base: {base}");
        assert!(neutral(offset), "offset: {offset}");
    }

    #[test]
    fn a_shape_value_and_its_unsealed_tail_are_shadowed() {
        let ty = shadowed("array{a: T, ...<T, T>}");
        let PKind::ArrayShape(s) = &ty.kind else { panic!("parsed as {ty}") };
        assert!(neutral(&s.items[0].value), "value: {}", s.items[0].value);
        let tail = s.unsealed.as_ref().expect("the tail parsed");
        assert!(neutral(&tail.value), "tail value: {}", tail.value);
        assert!(neutral(tail.key.as_ref().expect("the tail key parsed")), "tail key");
        // The object-shape twin of the value position.
        let obj = shadowed("object{a: T}");
        let PKind::ObjectShape(items) = &obj.kind else { panic!("parsed as {obj}") };
        assert!(neutral(&items[0].value), "object value: {}", items[0].value);
    }

    #[test]
    fn the_positions_that_were_never_in_doubt_still_are_shadowed() {
        // The composites the hand-rolled walk already covered, kept under the pin so
        // the unification is measurably behaviour-preserving where it should be.
        let ty = shadowed("?list<T>");
        let PKind::Nullable(inner) = &ty.kind else { panic!("parsed as {ty}") };
        let PKind::Generic { args, .. } = &inner.kind else { panic!("parsed as {ty}") };
        assert!(neutral(&args[0].ty), "generic argument: {}", args[0].ty);
        let arr = shadowed("(T|int)[]");
        let PKind::Array(elem) = &arr.kind else { panic!("parsed as {arr}") };
        let PKind::Union { types, .. } = &elem.kind else { panic!("parsed as {arr}") };
        assert!(neutral(&types[0]), "union member: {}", types[0]);
    }

    #[test]
    fn the_names_a_node_carries_are_each_walks_own_business() {
        // A `\`-qualified reference opts out of the template namespace (issue #5's
        // own rule), and a generic *base* is a string no rewrite touches — the
        // mention scan is what reads it, and it still does.
        let ty = shadowed("list<\\T>");
        let PKind::Generic { args, .. } = &ty.kind else { panic!("parsed as {ty}") };
        assert!(matches!(&args[0].ty.kind, PKind::Identifier(n) if n == "\\T"), "{ty}");
        let base = shadowed("T<int>");
        assert!(matches!(&base.kind, PKind::Generic { base, .. } if base == "T"), "{base}");
        let shadow = template_names_of(Some("/** @template T */"));
        let mut names = Vec::new();
        mentioned_templates(&base, &shadow, &mut names);
        assert_eq!(names, vec!["T".to_owned()], "the base is a mention the read cannot index");
    }

    #[test]
    fn the_shadow_runs_after_the_opaque_test_and_the_envelope_survives() {
        // The order inside `parse_envelopes` is load-bearing now that the shadow
        // reaches inside a signature. `parse_tag_type` refuses a type carrying an
        // opaque node; the shadow plants one. Were the two the other way round,
        // every `\Closure(): T` envelope would vanish instead of merely going quiet
        // about the class named `T`.
        let env = parse_envelopes(Some("/** @template T\n * @param \\Closure(): T $f */"))
            .expect("the docblock carries an envelope");
        let ty = env.param("f").expect("the @param survived the shadow");
        let PKind::Callable(c) = &ty.kind else { panic!("parsed as {ty}") };
        assert!(neutral(&c.return_type), "return: {}", c.return_type);
        assert!(type_has_unsupported(ty), "the opaque test reaches inside a signature too");
    }
}

#[cfg(test)]
mod alias_memo_tests {
    use super::{AliasBody, type_aliases_of};
    use std::rc::Rc;

    /// Issue #1192's review: a docblock's declarations are parsed once and
    /// shared by every site that reads them, each read keeping its own site.
    #[test]
    fn a_docblocks_alias_table_is_parsed_once_and_read_at_each_site() {
        let text = "/**\n * @phpstan-type Row array{id: int}\n * @phpstan-type Box<T> list<T>\n */".to_owned();
        let first = type_aliases_of(Some(&text), 0, 10);
        let second = type_aliases_of(Some(&text), 3, 40);
        assert!(Rc::ptr_eq(&first.decls, &second.decls));
        assert_eq!((first.site, second.site), ((0, 10), (3, 40)));
        // The same text at another address parses afresh, to the same answer.
        let copy = text.clone();
        let third = type_aliases_of(Some(&copy), 0, 10);
        let mut names: Vec<&String> = third.entries().keys().collect();
        names.sort();
        assert_eq!(names, vec!["Box", "Row"]);
        assert!(matches!(third.entries()["Box"], AliasBody::Local { ref params, .. } if params.len() == 1));
        // A docblock that spells no alias tag shares the empty table.
        let none = type_aliases_of(Some("/** @param int $x */"), 0, 0);
        assert!(none.is_empty());
    }
}
