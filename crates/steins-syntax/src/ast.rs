//! The public, Mago-free syntax representation (ADR-0003): the owned plain-data
//! structs and enums one parsed PHP file lowers to, re-exported unchanged from the
//! crate root as `steins_syntax::*`. Pure data plus the array-key normalization
//! helpers that operate on it; no Mago type appears here.

use std::collections::HashMap;

use steins_domain::{NextInt, PhpStr};

// ---------------------------------------------------------------------------
// Public, Mago-free representation.
// ---------------------------------------------------------------------------

/// A byte-offset span into the source file. `end` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// A 1-based line/column position, resolved from a byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

/// How a name was written at a *reference* site, driving PHP name resolution
/// (namespace fallback, `use` imports, builtin catalog — resolved in `steins-infer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum RefKind {
    /// `\Foo\bar` — absolute, leading `\` stripped from `raw`.
    FullyQualified,
    /// `Sub\bar` — relative to the current namespace, first segment subject to `use`.
    Qualified,
    /// `bar` — subject to imports, then namespace/global fallback.
    Unqualified,
    /// `namespace\bar` (ADR-0049 A8): resolves against the **enclosing namespace
    /// only** — no `use`/global fallback (undefined `Ns\bar` is fatal); `raw` has
    /// the prefix stripped. Distinct kind avoids pre-A8 doubled-prefix mis-resolution.
    Relative,
}

/// A reference to a function/class name at a use site: raw spelling (leading
/// `\` stripped, case preserved), [`RefKind`], and byte `offset` (selects the
/// namespace via [`SourceTree::ctx_at`]); `offset` excluded from equality/hashing.
///
/// [`SourceTree::ctx_at`]: crate::SourceTree::ctx_at
#[derive(Debug, Clone)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct NameRef {
    pub raw: String,
    pub kind: RefKind,
    pub offset: u32,
}

impl PartialEq for NameRef {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw && self.kind == other.kind
    }
}
impl Eq for NameRef {}
impl std::hash::Hash for NameRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
        self.kind.hash(state);
    }
}

impl NameRef {
    /// Last (unqualified) segment of the raw name — for diagnostics/same-file legacy paths.
    #[must_use]
    pub fn simple(&self) -> &str {
        match self.raw.rfind('\\') {
            Some(pos) => &self.raw[pos + 1..],
            None => &self.raw,
        }
    }
}

/// A file-region namespace context: enclosing namespace plus `use` imports in
/// scope. Names/targets **case-preserved**; import-map keys lowercased (PHP lookup is case-insensitive).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct NsCtx {
    /// The namespace path (`App\Models`), or empty for the global namespace.
    pub namespace: String,
    /// Class/namespace imports: lowercased alias → case-preserved target FQN.
    pub class_imports: HashMap<String, String>,
    /// `use function` imports: lowercased alias → case-preserved target FQN.
    pub fn_imports: HashMap<String, String>,
    /// `use const` imports (issue #198): **exact-case** alias → case-preserved
    /// target FQN (constant names are case-sensitive in PHP, floor 8.1, ADR-0011).
    pub const_imports: HashMap<String, String>,
}

impl NsCtx {
    pub(crate) fn global() -> Self {
        Self {
            namespace: String::new(),
            class_imports: HashMap::new(),
            fn_imports: HashMap::new(),
            const_imports: HashMap::new(),
        }
    }
}

impl std::hash::Hash for NsCtx {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Order-independent: hash the namespace plus the sizes, so `NsCtx` can sit
        // inside the `Hash`-deriving [`SourceTree`] despite holding hash maps.
        self.namespace.hash(state);
        self.class_imports.len().hash(state);
        self.fn_imports.len().hash(state);
        self.const_imports.len().hash(state);
    }
}

/// The supported scalar native types (PHP 8.1+; ADR-0011).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ScalarType {
    Int,
    Float,
    String,
    Bool,
}

impl ScalarType {
    /// The PHP keyword spelling, for diagnostic messages.
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            ScalarType::Int => "int",
            ScalarType::Float => "float",
            ScalarType::String => "string",
            ScalarType::Bool => "bool",
        }
    }
}

/// One member of a native union type: a scalar, a `false`/`true` bool-literal
/// pseudo-member, or a class/interface/enum **object** type (ADR-0043).
/// [`TypeMember::Instance`] carries the FQN twice: lowercase matching key + source-cased display. Not [`Copy`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum TypeMember {
    /// A full scalar type (`int`, `float`, `string`, `bool`).
    Scalar(ScalarType),
    /// A `false`/`true` literal type — accepts **only** the exact matching bool
    /// value (verified PHP 8.5: `0`/`""`/`true` into a `false`-only type all `TypeError`).
    BoolLiteral(bool),
    /// An object type: class/interface/enum name (ADR-0043), consumed by the is-a
    /// oracle; scalar-value acceptance stays silent unless incompatibility is definite.
    Instance {
        /// Namespace-resolved, **lowercase-normalized** FQN (matches
        /// [`ClassDecl::fqn`]) — every consumer keys on this, never `display`.
        fqn: String,
        /// Resolved FQN with source-declared casing preserved — diagnostics only.
        display: String,
    },
    /// A native **intersection** of object types (`A&B&…`, ADR-0043) — satisfied
    /// only when is-a **every** listed class; kept as one member so DNF types (`(A&B)|C`) stay a single union.
    InstanceInter(Vec<ClassRef>),
}

/// One class/interface membership in a native object type — FQN carried twice as
/// in [`TypeMember::Instance`]; the element of [`TypeMember::InstanceInter`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ClassRef {
    /// The namespace-resolved, **lowercase-normalized** FQN — the matching / is-a key.
    pub fqn: String,
    /// The resolved FQN with source-declared casing preserved. Diagnostic rendering only.
    pub display: String,
}

impl TypeMember {
    /// Render for a diagnostic: PHP keyword for a scalar/bool-literal, source-cased FQN for an object.
    #[must_use]
    pub fn render_member(&self) -> String {
        match self {
            TypeMember::Scalar(s) => s.keyword().to_owned(),
            TypeMember::BoolLiteral(false) => "false".to_owned(),
            TypeMember::BoolLiteral(true) => "true".to_owned(),
            TypeMember::Instance { display, .. } => display.clone(),
            TypeMember::InstanceInter(cs) => {
                cs.iter().map(|c| c.display.as_str()).collect::<Vec<_>>().join("&")
            }
        }
    }
}

/// A native parameter/return type: scalar/object members, intersections,
/// nullable, unions. Unsupported members (`array`, `mixed`, `iterable`, etc.)
/// lower the **whole** type to `None` so the checker stays silent (ADR-0002).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeType {
    /// The union members, in source order. Always non-empty — a hint that would
    /// lower to zero members (e.g. standalone `null`) lowers to `None` instead.
    pub members: Vec<TypeMember>,
    /// `true` when `?T`, or a `null` union member, makes `null` acceptable.
    pub nullable: bool,
}

impl NativeType {
    /// Render the type for a diagnostic: `int`, `?int`, `int|string`, `int|string|null`.
    #[must_use]
    pub fn render(&self) -> String {
        let mut parts: Vec<String> = self.members.iter().map(TypeMember::render_member).collect();
        if self.nullable {
            if parts.len() == 1 {
                return format!("?{}", parts[0]);
            }
            parts.push("null".to_owned());
        }
        parts.join("|")
    }

    /// `true` when any member is an object type — scalar-value consumers treat it as unknown.
    #[must_use]
    pub fn has_instance(&self) -> bool {
        self.members
            .iter()
            .any(|m| matches!(m, TypeMember::Instance { .. } | TypeMember::InstanceInter(_)))
    }
}

/// A single declared parameter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Param {
    /// Parameter name without the leading `$`.
    pub name: String,
    /// Native scalar/union type, or `None` when untyped / non-scalar / complex.
    pub ty: Option<NativeType>,
    /// The non-scalar top the hint names when [`Self::ty`] could not lower it:
    /// `array`, `object`, `iterable` or `callable`, optionally widened by `null`
    /// (ADR-0043's 2026-10-11 amendment, issues #951 and #941). `None` for every
    /// other hint, a union of a top with anything but `null` included. Never set
    /// together with [`Self::ty`].
    pub top: Option<ParamTop>,
    // untyped surface (ADR-0078, issue #200)
    /// **File byte span of the native type hint**, `None` if none declared —
    /// [`Self::ty`] also lowers unsupported-but-valid hints to `None`; slice with [`SourceTree::source_slice`] for spelling.
    ///
    /// [`SourceTree::source_slice`]: crate::SourceTree::source_slice
    pub hint_span: Option<Span>,
    // end untyped surface (ADR-0078, issue #200)
    /// `...$x` — the checker skips this and every later position.
    pub variadic: bool,
    /// `&$x` — by-reference; the checker skips it.
    pub by_ref: bool,
    /// `$x = null` default makes the param **implicitly nullable** in PHP; used to
    /// accept `null` against a non-nullable `@param` (`string $x = null` idiom).
    pub has_null_default: bool,
    /// `true` when the parameter declares a default (`= …`) of any form — PHP
    /// requires any native type to admit it, or rejects at compile time.
    pub has_default: bool,
    /// Lowered default when representable (literal/array); non-representable
    /// (constant, `self::X`, expression) is `None` even if [`Self::has_default`].
    pub default: Option<ArgValue>,
    pub span: Span,
}

/// A parameter hint whose whole envelope is one non-scalar top PHP enforces at the
/// call boundary (ADR-0043's 2026-10-11 amendment): `array`, `object`, `iterable`
/// or `callable`, bare or widened by `null` (`?array`, `array|null`).
///
/// The parameter-side twin of [`EnforcedTop`], kept beside [`NativeType`] for the
/// reason that one is: the union's members are what the value domain decides a
/// value against, and these only bound it. Only the argument check reads it; a
/// union of a top with a scalar or a class (`array|string`, `iterable|K`) lowers to
/// no top at all, so it stays silent as it did before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ParamTop {
    pub kind: ParamTopKind,
    /// `true` for `?T` or a `null` union member: `null` passes.
    pub nullable: bool,
}

/// Which top a [`ParamTop`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ParamTopKind {
    /// `array` — every array, and nothing else.
    Array,
    /// `object` — every object, closures and enum cases included.
    Object,
    /// `iterable` — exactly `array|Traversable`.
    Iterable,
    /// `callable` — a closure, an invokable object, or a string or array naming a
    /// function or method PHP can call from the calling scope.
    Callable,
}

impl ParamTop {
    /// The PHP spelling, for a diagnostic: `array`, `?callable`.
    #[must_use]
    pub fn render(self) -> String {
        let kw = match self.kind {
            ParamTopKind::Array => "array",
            ParamTopKind::Object => "object",
            ParamTopKind::Iterable => "iterable",
            ParamTopKind::Callable => "callable",
        };
        if self.nullable { format!("?{kw}") } else { kw.to_owned() }
    }
}

/// [`EffectOrigin`] is a structural effect-origin candidate from a CST scan of
/// a function body (ADR-0005): reports only *where* an effect could arise, not
/// whether it's proven; skips nested function/closure/class bodies, structural
/// not reachability-aware. Classifies each call argument's **lvalue root** for
/// by-ref out-parameter coloring (ADR-0063 §2.3): which state a by-reference
/// write lands in, so the call site can name it (ADR-0107 S3).
///
/// The codec carries a variant by index. A site list lives only in the trace
/// payload, which is decoded past the analyzer gate, so reordering the variants
/// takes no `SCHEMA_VERSION` bump.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum RefTarget {
    /// A binding **private to the calling frame**: a plain `$v` that is not a by-ref
    /// param, in a frame with no aliasing construct, written whole; or a temporary no
    /// binding holds. The write rebinds the frame's own slot, so it carries no label.
    /// An offset or append path (`$v['k']`, `$v[]`) is never this unless its root is a
    /// temporary shown to hold no object: the root may be an `ArrayAccess` object or hold
    /// reference elements, either of which carries the write out of the frame.
    Local,
    /// A superglobal root (`$_SESSION`, `$GLOBALS['k']`, …) — interpreter-global
    /// surface (ADR-0055 amendment) → `writes-global`.
    Superglobal,
    /// `$this`'s own state: a property of `$this` (`$this->p`, `$this->p['k']`), or
    /// `$this` itself under an offset or append (`$this['k']`, `$this[]`, which run its
    /// `ArrayAccess` methods) → `writes-this`.
    This,
    /// A by-reference parameter of the enclosing function, written whole or through an
    /// offset: the caller's binding → `writes-args`. Carries the parameter's index in the
    /// frame's parameter list (issue #1275).
    ByRefParam(u16),
    /// A static property (`self::$p`, `static::$p`, `Foo::$p`): state every later
    /// call shares → `writes-global`.
    Static,
    /// A name the frame binds to shared state with `global $v;` or `static $v;`, in a
    /// frame whose only aliasing constructs are such statements of plain names and the
    /// reference bindings write placement reads (ADR-0108 §10) → `writes-global`. A write
    /// the statement follows lands in the local the name still was, so the label
    /// over-approximates it.
    Global,
    /// Anything the scan cannot place: a variable of a frame with another aliasing
    /// construct, an offset or append path on a by-value parameter or a frame local, a
    /// property of an object other than `$this` or a [`Self::ParamObject`], `$$v`, a call
    /// result. No label; the call site records the gap `unplaced-write`.
    Unplaced,
    /// A property of the object a by-value parameter holds, where no statement of the
    /// frame writes the parameter and the frame has no aliasing construct: the caller
    /// handed that object in, so the write is the caller's → `writes-args`. Carries the
    /// parameter's index. A site records it before callee resolution, which still rules it
    /// out where a call of the frame may take the parameter by reference. An argument's
    /// [`ArgPlace::object`] and a receiver's place answer it (issue #1275), and so does
    /// a by-reference write to `$p->q` or a path under it (U2, ADR-0108); appended last so
    /// no persisted variant index moves.
    ParamObject(u16),
    /// The object a `new` expression made (ADR-0108 §4): the receiver of `(new C)->m()`,
    /// the constructor edge of `new C(...)`, a `new` operand of a cast or a magic method,
    /// and a property of a `new` argument. Nothing held the object before the
    /// expression, so a write that replaces or rearranges one of its properties whole
    /// lands nowhere a caller sees; what the constructor stored in a property may be the
    /// caller's reference or object, so a write below a property is unplaced. Only the
    /// call edge reads the depth that tells the two apart: a builtin's own write through
    /// it is unplaced. Appended last so no persisted variant index moves.
    Fresh,
}

/// How far below its root a write reaches (issue #1275, ADR-0108 §2): the root itself
/// (`sort($a)`), through an offset or an append (`$a['k']`, `$a[]`, an element a by-ref
/// `foreach` binds), a property of the object the root holds written whole
/// (`$o->items`, `$this->items`), or anything below a property, or a property under an
/// offset (`$o->items[0]`, `$o->inner->items`, `$a['k']->p`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Depth {
    Whole,
    Path,
    Object,
    Deep,
}

/// Where a write through one argument expression lands in the calling frame, at each
/// depth the callee may write it (issue #1275): the [`RefTarget`] classifier asked about
/// the expression as written, through one more offset, and through a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ArgPlace {
    pub whole: RefTarget,
    pub path: RefTarget,
    pub object: RefTarget,
}

/// One argument of a call-like site, placed ([`CallPlaces::args`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct PlacedArg {
    /// The parameter name of a named argument (`f(s: $x)`), without the `$`.
    pub name: Option<String>,
    /// How far below its root the expression itself reaches: [`Depth::Whole`] for `$a`,
    /// [`Depth::Path`] for `$a['k']` or `$a[]`, [`Depth::Object`] for `$o->p`, and
    /// [`Depth::Deep`] for `$o->p['k']`, `$o->p->q` or `$a['k']->p`. A write the callee
    /// makes to the whole argument lands at this depth of the root's binding.
    pub depth: Depth,
    pub place: ArgPlace,
}

/// Where a call-like site put its receiver and each argument (issue #1275), for the call
/// edge to place a callee's writes in the calling frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct CallPlaces {
    /// The place of the object the callee runs on, as a write to its `$this` lands in
    /// the calling frame: [`RefTarget::This`] for `$this->m()`, `self::`, `parent::`,
    /// `Foo::m()` and a closure defined in the frame; [`RefTarget::Fresh`] for a `new` and
    /// `(new C)->m()`; [`RefTarget::ParamObject`] for a never-written by-value parameter;
    /// [`RefTarget::Unplaced`] for anything else, a function call included.
    pub recv: RefTarget,
    /// Each argument in source order, `None` when a spread hides which parameter an
    /// argument binds.
    pub args: Option<Vec<PlacedArg>>,
}

pub const SUPERGLOBALS: &[&str] = &[
    "GLOBALS", "_SERVER", "_GET", "_POST", "_FILES", "_COOKIE", "_SESSION", "_REQUEST", "_ENV",
];

/// Which structural state construct an [`EffectOrigin::State`] is (ADR-0055
/// and its 2026-07-24 amendment). Each is a place a body reads or writes
/// state that outlives the call, and none has its label inferred yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum StateConstruct {
    /// A `global $x;` import: the local is the interpreter-global cell.
    Global,
    /// A `static $x` declaration: the local outlives the call.
    StaticVar,
    /// A read or write of one of the [`SUPERGLOBALS`].
    Superglobal,
    /// A read or write of a static property: `self::$p`, `static::$p`,
    /// `Foo::$p`, `$class::$p`.
    StaticProperty,
    /// A write to an instance property: assignment, compound assignment,
    /// `++`/`--`, `unset`, a `foreach` target, a write through an offset
    /// (`$o->p[] = …`), or a `&` binding that lets a later write reach it
    /// (`$r = &$o->p`, `foreach ($o->p as &$v)`). A `__construct` body's
    /// writes to `$this`'s own properties are exempt — ADR-0055's
    /// constructor-creation exemption (#313), for exhaustiveness only.
    PropertyWrite,
}

/// Which output construct an [`EffectOrigin::Output`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum OutputKeyword {
    /// `echo`, and the short echo tag `<?=`.
    Echo,
    /// `print`.
    Print,
    /// Non-blank inline HTML between `?>` and `<?php`.
    InlineHtml,
}

impl OutputKeyword {
    /// The construct as findings and diagnostics spell it.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Echo => "echo",
            Self::Print => "print",
            Self::InlineHtml => "inline HTML",
        }
    }
}

/// Which exit construct an [`EffectOrigin::Exit`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ExitKeyword {
    /// `exit`.
    Exit,
    /// `die`.
    Die,
}

impl ExitKeyword {
    /// The construct as findings and diagnostics spell it.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Exit => "exit",
            Self::Die => "die",
        }
    }
}

/// Which file-inclusion construct an [`EffectOrigin::Include`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum IncludeKeyword {
    /// `include`.
    Include,
    /// `include_once`.
    IncludeOnce,
    /// `require`.
    Require,
    /// `require_once`.
    RequireOnce,
}

impl IncludeKeyword {
    /// The construct as findings and diagnostics spell it.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::IncludeOnce => "include_once",
            Self::Require => "require",
            Self::RequireOnce => "require_once",
        }
    }
}

/// One effect-relevant construct of a body, as the effect lane used to scan for it:
/// now a **derived view** of the body's [`SiteOrigin`]s
/// ([`derive_effect_origins`](crate::derive_effect_origins)), kept for the tests
/// that read site shapes through it. A body persists its sites, not this list, so
/// no variant order here is a stored fact.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum EffectOrigin {
    /// A call to a statically-named function at `span`. `name` resolves
    /// project-wide (builtin/user function/ambiguous → taints exhaustiveness);
    /// dynamic/method calls aren't recorded here. `arg_targets` classifies each
    /// positional argument's lvalue root (ADR-0063 §2.3); `None` for named/spread.
    /// `const_args` carries the first two args in proven-constant form (issue #318, ADR-0064).
    /// `arg_shapes` says what each positional argument can be shown to hold
    /// ([`ArgShape`], issue #856), `None` exactly where `arg_targets` is.
    Call {
        name: NameRef,
        span: Span,
        arg_targets: Option<Vec<RefTarget>>,
        const_args: ConstArgs,
        arg_shapes: Option<Vec<ArgShape>>,
    },
    /// An `echo`/`print`/short-echo, or non-blank inline HTML between `?>` and
    /// `<?php`, at `span` — `io.output.buffer` effect (ADR-0083, OB-capturable).
    Output { keyword: OutputKeyword, span: Span },
    /// An `exit` / `die` construct at `span` — the `exit` effect (ADR-0019 rule
    /// 4: `Pure` forbids exit). `keyword` says which, and spells it for
    /// diagnostics.
    Exit { keyword: ExitKeyword, span: Span },
    /// A method/static call whose *receiver* resolves without a flow env
    /// (`$this->`, `self::`, `parent::`, `Foo::`, `new Foo()->`) — propagates
    /// `#[\Steins\Pure]` edges, and a *declared* receiver (ADR-0067) carries an
    /// interface envelope. Other forms unrecorded.
    ///
    /// `arg_shapes` is set for a `$this->`, `self::`, `parent::` or `Foo::`
    /// call with positional arguments, the receivers the effects pass resolves
    /// well enough to read whether a parameter is by reference ([`ArgShape`],
    /// issue #856), and `None` otherwise.
    MethodCall {
        receiver: EffectRecv,
        method: String,
        span: Span,
        arg_shapes: Option<Vec<ArgShape>>,
    },
    /// A call the scan can't classify: dynamic or unresolvable receiver/selector.
    /// No proven effect, but marks the body **non-exhaustive** (`…?` marker);
    /// ignored by the envelope check.
    Opaque { span: Span },
    /// A call passing a **resolvable callback argument** (closure, first-class
    /// callable, string-literal name; ADR-0033), instead of [`Self::Call`].
    /// Consults `steins_catalog::invocation_shape` for the callback param, else
    /// falls back to normal resolution. `arg_targets`/`const_args`/`arg_shapes`
    /// mirror [`Self::Call`]'s (higher-order invokers write out-params too, and a
    /// string literal is a callback candidate, so `str_replace('a', 'b', $s)`
    /// lands here).
    HigherOrder {
        callee: NameRef,
        callbacks: Vec<(usize, CallbackRef)>,
        arg_count: usize,
        arg_targets: Vec<RefTarget>,
        const_args: ConstArgs,
        span: Span,
        arg_shapes: Vec<ArgShape>,
    },
    /// A direct `$fn()` call resolved (body-local single-assignment) to a known
    /// callback (ADR-0033); its effects join the caller's. Unresolvable stays [`Self::Opaque`].
    Callback { cbref: CallbackRef, span: Span },
    /// An `eval(...)` construct at `span` — the `eval` effect (ADR-0046
    /// amendment), and, since the payload is code the scan never sees, also
    /// **non-exhaustive** like [`Self::Opaque`].
    Eval { span: Span },
    /// An `include`/`include_once`/`require`/`require_once` at `span` — a
    /// proven `io.files.read` whatever the file holds (ADR-0046 amendment), and
    /// non-exhaustive for the same reason as [`Self::Eval`]: the included
    /// file's top-level code runs in this frame, unseen. `keyword` says
    /// which, and spells it for diagnostics.
    Include { keyword: IncludeKeyword, span: Span },
    /// A structural state construct at `span` ([`StateConstruct`]): the
    /// ADR-0055 origins whose labels (`global.*`, `mutate.*`) are not inferred
    /// yet. Until they are, one marks the body **non-exhaustive** exactly as
    /// [`Self::Opaque`] does (ADR-0055 amendment, 2026-09-26), so `{}` is never
    /// read as proven-pure over it.
    State { construct: StateConstruct, span: Span },
    /// A `new` expression at `span` whose class the scan can name (issue
    /// #804): an effect edge to that class's constructor, inherited ones
    /// included, resolved by the effects pass like a method call's callee.
    /// `class` is spelled as a static call's class is: an explicit name,
    /// `self`, `static` (late-bound, so only a constructor no subclass can
    /// replace resolves), or `parent`. A dynamic `new $cls()` is an
    /// [`Self::Opaque`] instead, and so is an anonymous class that may declare
    /// a constructor; one that cannot, but extends a class, records that
    /// parent here.
    ///
    /// `arg_shapes` mirrors [`Self::MethodCall`]'s, for the constructor the
    /// effects pass resolves; an anonymous class's `new` carries none.
    New { class: StaticClass, span: Span, arg_shapes: Option<Vec<ArgShape>> },
    /// A write through a by-reference parameter's name at `span`
    /// ([`ConstructKind::ParamWrite`], ADR-0108 S4).
    ParamWrite { form: ParamWriteForm, place: RefTarget, depth: Depth, span: Span },
}

impl EffectOrigin {
    /// The source span of the construct this origin records, whatever its shape.
    #[must_use]
    pub const fn span(&self) -> Span {
        match self {
            Self::Call { span, .. }
            | Self::Output { span, .. }
            | Self::Exit { span, .. }
            | Self::MethodCall { span, .. }
            | Self::Opaque { span, .. }
            | Self::HigherOrder { span, .. }
            | Self::Callback { span, .. }
            | Self::Eval { span }
            | Self::Include { span, .. }
            | Self::State { span, .. }
            | Self::New { span, .. }
            | Self::ParamWrite { span, .. } => *span,
        }
    }
}

/// One call argument in the form a **structural** scan can prove constant
/// (issue #318). Anything requiring dataflow (variable, concatenation,
/// interpolation, class constant, array element) is simply absent from
/// [`ConstArgs`]; the consumer keeps its argument-blind default.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CallTarget {
    /// A quoted string literal with **no interpolation** (decoded value); an
    /// interpolated `"…{$x}…"` is a composite string, never this.
    Literal(String),
    /// A bare global-constant fetch by spelling, leading `\` stripped (`STDOUT`,
    /// `\STDERR`); namespaced fetches excluded, unqualified kept (PHP global fallback).
    ConstFetch(String),
    /// A bare `true` / `false` keyword, case-insensitively as PHP spells it
    /// (issue #352). Not a stream target — the return-mode flag of
    /// `print_r`/`var_export` is the argument this reads, and
    /// [`Self::ConstFetch`] cannot carry it because the parser lexes the
    /// keyword as a literal rather than a constant fetch. Appended
    /// **after** the existing variants so no persisted variant index moves.
    Bool(bool),
}

/// The **proven-constant leading arguments** of a named call (issue #318):
/// positions 0/1, `None` unless [`CallTarget`] could read it — matching what
/// stream rows need (a target + mode/second target) and what the output rows
/// need (a return-mode flag at position 1, issue #352). Named/spread empties both.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstArgs {
    /// Positional argument 0.
    pub first: Option<CallTarget>,
    /// Positional argument 1.
    pub second: Option<CallTarget>,
    /// For a call to a `ctype_*` predicate the position 0 too (its text); otherwise the
    /// positions 1 to 3 whose argument is a [`ConstInt`], as `(position,
    /// expression)` in position order: a flags argument the catalog can read
    /// (`json_encode($v, JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR)`, ADR-0099
    /// §3.3). An argument that is anything else is simply absent. Appended
    /// **after** the fields above so no persisted field index moves.
    pub ints: Vec<(u8, ConstInt)>,
    /// The positions 2 to 4 whose argument is a literal `true` or `false`, as
    /// `(position, value)` in position order: a strict flag the catalog can read
    /// (`in_array($v, $h, true)`, ADR-0021's call-site refinements) and a
    /// case-insensitivity switch (`substr_compare($a, $b, 0, null, true)`, ADR-0101
    /// §3.9). Position 1 is [`Self::second`]'s [`CallTarget::Bool`]. Appended
    /// **after** the fields above so no persisted field index moves.
    pub bools: Vec<(u8, bool)>,
    /// For a call to `sprintf` or `printf` only (by the spelling's last segment): what the
    /// scan shows of each argument from position 1 on, as `(position, evidence)`, for the
    /// engine to decide whether a `%s` renders a float (ADR-0101 §3.8: a float renders through
    /// the `precision` ini). An argument the scan can say nothing about is simply absent.
    /// Appended after [`Self::bools`].
    pub float_evidence: Vec<(u8, FloatEvidence)>,
    /// For a call to a `ctype_*` predicate only: whether its first argument is shown to be
    /// neither a string nor an integer, which is when the predicate returns `false` before it
    /// consults the locale (ADR-0101 §3.9). Absent where the scan shows nothing. Appended after
    /// [`Self::float_evidence`].
    pub not_text: Vec<(u8, NotText)>,
    /// For a call to a `preg_*` function only: the patterns of an **array literal** at position
    /// 0 when every one is a string literal, decoded and in source order (the values of
    /// `preg_replace`'s array, the keys of `preg_replace_callback_array`'s map); `None` for any
    /// other argument, and for a literal with a spread, a computed element or a key that is
    /// not a string (ADR-0101 §3.10). A single literal pattern is [`Self::first`]. Appended
    /// after [`Self::not_text`].
    pub patterns: Option<Vec<String>>,
    /// For a call to a builtin whose spelling starts `mb_`, `iconv`, `html` or `get_html` (the
    /// names that take an `$encoding` or read the encoding cell), or that is one of the time
    /// family whose timestamp decides the clock read (`date`, `idate`, `gmdate`, `gmmktime`,
    /// `strtotime`, `getdate`, `localtime`, `strftime`, `gmstrftime`; ADR-0101 §3.14), or that
    /// builds a date (`date_create*`, and a `DateTime` constructor or `createFromFormat`, §3.17):
    /// the positions 0 to 5 whose argument is a string, integer, `null`, boolean, float or array
    /// literal, as `(position, literal)` in position order (ADR-0101 §3.13). An argument that is
    /// anything else is simply absent, and so is every one of a named or spread argument list.
    /// Appended after [`Self::patterns`].
    pub literals: Vec<(u8, ArgLiteral)>,
    /// For a call to one of the time-family names [`Self::literals`] covers, to a residue
    /// function whose `$scale` decides its read, or to a `DateTime` constructor or its function
    /// spelling (ADR-0101 §3.14, §3.16, §3.17): what the scan shows of whether the argument at
    /// each position 0 to 5 is **non-null**, as `(position, evidence)` in position order. A
    /// timestamp that is shown non-null is supplied, and the call does not read the clock for it;
    /// a zone object shown non-null is passed, and the call does not read the default zone. An
    /// argument the scan shows nothing of is absent, and so is every one of a named or spread
    /// argument list. Appended after [`Self::literals`].
    pub timestamps: Vec<(u8, NullEvidence)>,
    /// For a call to a function that renders a value through the `precision` or
    /// `serialize_precision` ini (`strval`, `implode`, `join`, `print_r`, `var_export`,
    /// `json_encode`, `serialize`, `var_dump`, `debug_zval_dump`, `settype`; ADR-0101 §3.15): what
    /// the scan shows of whether each positional argument is a float or holds one, as `(position,
    /// evidence)` in position order. An array literal is [`FloatEvidence::Members`], so the
    /// engine can read it at the depth the function renders. An argument the scan shows nothing of
    /// is absent, and so is every one of a named or spread argument list. Appended after
    /// [`Self::timestamps`].
    pub rendered: Vec<(u8, FloatEvidence)>,
}

/// What a structural scan shows of whether one argument is `null` ([`ConstArgs::timestamps`]):
/// the engine reads the declared type a shape names, as it does for [`FloatEvidence`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum NullEvidence {
    /// A form that is no `null` whatever its operands hold: a non-`null` literal, a magic
    /// constant, an interpolated string, an array literal, a cast but `(unset)` and `(void)`,
    /// arithmetic, bitwise, string, comparison and logical operators, `!`, `isset`, `empty`, and
    /// a `new` expression.
    NonNull,
    /// A `null` literal.
    MayNull,
    /// A by-value parameter the frame never writes, `$this->name`, or a call, for the engine to
    /// read the declared type of ([`ArgShape::Param`], [`ArgShape::ThisProperty`],
    /// [`ArgShape::Call`], [`ArgShape::MethodCall`]).
    Shape(ArgShape),
    /// A conditional: the value is one of these.
    OneOf(Vec<NullEvidence>),
}

/// One call argument the scan reads as a literal ([`ConstArgs::literals`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ArgLiteral {
    /// A quoted string literal with no interpolation, decoded.
    Str(String),
    /// An integer literal, or a negated one.
    Int(i64),
    /// A `null` literal, in any spelling of the keyword.
    Null,
    /// A boolean, float or array literal: a value that is none of the above.
    Other,
}

/// What shows a call argument is neither a string nor an integer ([`ConstArgs::not_text`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum NotText {
    /// A `null`, `true`, `false`, float or array literal, or a `new` expression.
    Literal,
    /// A bare `$name` naming a by-value parameter the frame never writes: its declared type is
    /// the engine's to read, as a variable shape's is.
    Param(String),
}

/// What a structural scan shows of whether one printf value is a float (issue #1000,
/// ADR-0101 §3.8): the evidence the engine reads a `%s` conversion against. The scan names
/// the form or the declaration; the engine, which holds the catalog and the project, says
/// what the declaration admits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum FloatEvidence {
    /// A form that is no float whatever its operands hold: a string, integer, boolean or
    /// `null` literal, a magic constant, an interpolated string, a concatenation, a
    /// comparison or logical connective, `!`, `isset`, `empty`, a cast to `int`, `bool`,
    /// `string` or `array`, an array literal. Arithmetic is not one (integers overflow into
    /// a float).
    NoFloat,
    /// A form that is a float: a float literal or an integer literal wider than `int`, a
    /// cast to `float`, and a negation of one.
    Float,
    /// A bare variable, `$this->name` or a call, for the engine to read the declared type of.
    /// A variable appears only while no write of the frame may leave a float in it that the
    /// scan cannot name: `unwritten` says the frame never writes it at all, and `writes`
    /// lists the evidence of every write that is not itself a [`Self::NoFloat`] form, so a
    /// local assigned from calls is judged by what they return.
    Shape { shape: ArgShape, unwritten: bool, writes: Vec<FloatEvidence> },
    /// A global constant fetch (`PHP_EOL`, `\M_PI`), by the reference as written: the
    /// engine resolves it as PHP does (the namespace, then the global fallback) and reads its
    /// value from the catalog or the project.
    GlobalConst(NameRef),
    /// A class constant `Foo::BAR`, `self::BAR`, `parent::BAR`: the project states its
    /// literal value.
    ClassConst { class: StaticClass, name: String },
    /// A static property `self::$p`, `Foo::$p`: the declared type of the property decides.
    StaticProperty { class: StaticClass, name: String },
    /// A conditional (`c ? a : b`, `a ?: b`, `a ?? b`): the value is one of these.
    OneOf(Vec<FloatEvidence>),
    /// An array literal (or a `(array)` cast) whose elements have this evidence, one per element
    /// in source order; empty for `[]`. It is no float itself. A renderer that walks the array
    /// reads the evidence of the elements it reaches (ADR-0101 §3.15); one that renders the array
    /// as a whole (`strval`) reads nothing of them. Appended **after** the variants above so no
    /// persisted variant index moves.
    Members(Vec<FloatEvidence>),
}

/// A constant integer expression a **structural** scan can evaluate: an integer
/// literal, a bare global-constant fetch, and a `|` of such terms (ADR-0099
/// §3.3). Whatever needs dataflow (a variable, a class constant, arithmetic
/// other than `|`) is not one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ConstInt {
    /// An integer literal that fits `int`.
    Int(i64),
    /// A constant spelled bare, `NAME`: in a namespaced file PHP reads `Ns\NAME` first and the
    /// global one second, which only the engine, holding the project, can tell apart. Namespaced
    /// fetches are excluded (the same rule as [`CallTarget::ConstFetch`]).
    Const(String),
    /// A bitwise or of at least two terms, flattened (`A | B | C` is one node).
    Or(Vec<ConstInt>),
    /// A constant spelled fully qualified, `\NAME`: the global one whatever the namespace
    /// declares. Appended after [`Self::Or`] so no persisted variant index moves.
    Global(String),
}

/// What a **structural** scan can show one positional argument of a named call
/// holds (issue #856): enough for the effects pass to rule out the user code a
/// builtin reaches by converting, comparing or counting an object it was handed
/// (`__toString`, `Countable::count`, `JsonSerializable`). No flow environment
/// is consulted, so a local variable is always [`Self::Unknown`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ArgShape {
    /// Holds no object at any depth. A scalar literal or magic constant; an
    /// array literal whose every key and value is such, with no spread and no
    /// `&`; or an expression PHP evaluates to a scalar whatever its operands
    /// are: a concatenation or interpolated string, a comparison, `<=>`, a
    /// logical connective, `!`, `instanceof`, `isset`, `empty`, or a cast to
    /// `int`, `float`, `bool` or `string`. A ternary or `??` qualifies when both
    /// of its results do. An operand's own `__toString` (`'a' . $o`) runs in
    /// the operator, before the call, and is not the callee's to answer for.
    ObjectFree,
    /// An array, though not one shown to hold no object: an array literal
    /// with some other element, or an `(array)` cast.
    Array,
    /// A bare `$name` naming a by-value, non-variadic parameter of the calling
    /// frame. Its declared type holds on entry, and every write the frame
    /// makes to it stores what `stores` says, so the meet of the two holds at
    /// every read. Whether a named call the frame makes takes it by reference
    /// is the effects pass's to decide, since only it resolves callees.
    Param { name: String, stores: Stored },
    /// A bare `$name` naming any other variable of a frame that makes its
    /// every binding: neither a parameter nor captured from a parent frame,
    /// so it starts unset (`null`). Every write stores what `stores` says;
    /// the by-reference question is the effects pass's, as for a parameter.
    Local { name: String, stores: Stored },
    /// `$this->name`: the property's declared type decides. A typed property
    /// holds a value of its type on every read, the value a `__get` returns
    /// for an unset one included, which the engine checks against the type.
    ThisProperty(String),
    /// Anything else: a call the two variants below do not name, a property of
    /// another object, a constant, a variable some write of the frame stores an
    /// unknown value into, or one a frame imports or aliases.
    Unknown,
    /// The result of a plain call `f(...)` by a name the scan can spell (issue
    /// #877). The syntax crate cannot consult the catalog or the project, so the
    /// shape names the callee and the engine reads what its declared return holds
    /// (a builtin's mined row, a project function's native hint). Appended
    /// **after** [`Self::Unknown`] so no persisted variant index moves.
    Call(NameRef),
    /// The result of a method or static call `$r->m(...)`, `Foo::m(...)`,
    /// `(new Foo)->m(...)` whose receiver the scan names as a method-call site's is
    /// ([`EffectRecv`]), read like [`Self::Call`] off the declared return of the
    /// method that receiver reaches. A `?->` call is [`Self::Unknown`], as it
    /// records no site receiver. Appended after [`Self::Call`].
    MethodCall { receiver: EffectRecv, method: String },
    /// A bare global constant fetch (`PHP_EOL`, `\JSON_ERROR_NONE`, `LIMIT`), by the reference as
    /// written (issue #868): the engine resolves it as PHP does and reads its value from the
    /// catalog or the project, so a constant with a scalar value holds no object. Appended after
    /// [`Self::MethodCall`].
    GlobalConst(NameRef),
    /// A class constant or enum case fetch (`self::NAME`, `Foo::BAR`, `Suit::Hearts`) by a class
    /// the scan can name, though not `Foo::class`, which is a string (an object-free form). A
    /// class constant is no object but through a constant it names (`const X = GO;` over a global
    /// `const GO = new S;` is legal), or an enum case, which cannot declare `__toString`: the
    /// engine follows the initializers ([`ConstInit`]) and, where every one ends in a scalar or
    /// an enum case, the ToString family reads no conversion. Every other family reads it as an
    /// operand nothing is known of (an enum may implement `ArrayAccess` or `Countable`).
    /// Appended after [`Self::GlobalConst`].
    ClassConst { class: StaticClass, name: String },
}

/// What every write a frame makes to a variable is shown to store (an
/// [`ArgShape::Param`] or [`ArgShape::Local`]): the meet over assignments,
/// element writes, increments and `unset`, which are the only writes the scan
/// accepts. A `foreach` or `catch` binding, a write through a reference or an
/// argument a callee may take by reference makes the variable
/// [`ArgShape::Unknown`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Stored {
    /// No object at any depth ([`ArgShape::ObjectFree`]); a variable no write
    /// touches stores nothing, and so stores this.
    ObjectFree,
    /// An array, or a value no write made an object, though an element may be
    /// one ([`ArgShape::Array`]).
    Array,
}

/// A resolvable callback argument (ADR-0033): an inline closure/arrow scope (by
/// definition offset) or a named free function; joins into the caller's effects/throws.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CallbackRef {
    /// An inline closure/arrow whose body scope is at this definition offset.
    Closure(u32),
    /// A named free function passed as a callback (`'strtolower'`, `strtolower(...)`).
    Named(NameRef),
}

/// The receiver of an [`EffectOrigin::MethodCall`], restricted to the forms the
/// effects pass can resolve to a same-file target without a flow environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum EffectRecv {
    /// `$this->m()` — resolved against the enclosing class chain under the
    /// final/private guard (a non-final public method may be overridden).
    This,
    /// `self::m()` — same guard as `$this` (early-bound in PHP, but guard is only ever stricter).
    SelfKw,
    /// `parent::m()` — resolved on the parent chain, exact (parent is fixed).
    Parent,
    /// `Foo::m()` or `new Foo()->m()` — resolved on the referenced class's chain,
    /// exact. Carries the full [`NameRef`] so the class resolves project-wide.
    ClassName(NameRef),
    /// `$r->m()` where `$r` is a name this frame **never writes** (ADR-0067) —
    /// contributes the *declared* envelope of a project interface method; taints like [`EffectOrigin::Opaque`] otherwise.
    Var(String),
    /// `$this->repo->m()` where `repo` is a never-written property — the
    /// property-read twin of [`Self::Var`], same declared-lane rules.
    PropRead(String),
    /// A value of this class or of a subclass: a class named by a parameter's
    /// native hint, which [`ClassName`](Self::ClassName) (exactly this class) is
    /// not. Only the drop sites carry it (ADR-0100 §7); appended last so no
    /// persisted variant index moves.
    Bound(NameRef),
    /// `static::` in a drop site's static-property holder: the late-bound class, a
    /// subclass of the enclosing class that may be the one declaring the property.
    /// Appended after [`Self::Bound`] for the same reason.
    StaticKw,
}

/// One `catch` clause's caught types + bound variable, for the throw damming
/// walk (ADR-0040); an unnameable caught type sets `has_unresolvable` → `Maybe`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct CatchClause {
    /// Statically-named caught classes (resolved to FQNs project-wide). Empty
    /// with `has_unresolvable` set means "caught, but we cannot name what".
    pub classes: Vec<NameRef>,
    /// The `$e` variable this clause binds (no `$`), for rethrow precision.
    pub var: Option<String>,
    /// A caught-type member the lowering could not name (→ absorption `Maybe`).
    pub has_unresolvable: bool,
}

/// What a [`ThrowOrigin`] contributes to a body's throw set (ADR-0040) — the
/// thrown class (explicit-throw) or a propagation edge (call variants), re-filtered
/// by this origin's guards. A derived view of the body's [`SiteOrigin`]s, like
/// [`EffectOrigin`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ThrowKind {
    /// `throw new X(...)` — `X` is the class as written.
    New(NameRef),
    /// `throw $e` where `$e` is an enclosing catch's parameter — re-emits that
    /// catch's absorbed set (ADR-0040 rethrow precision).
    Rethrow { caught: Vec<NameRef>, has_unresolvable: bool },
    /// A statically-named function call whose throws propagate.
    Call(NameRef),
    /// A method/static call with a resolvable receiver — class-world propagation edge, like [`EffectOrigin::MethodCall`].
    MethodCall { receiver: EffectRecv, method: String },
    /// An unresolvable throw (`throw $x` non-catch var, `throw <expr>`) or
    /// dynamic/unresolved call — no reportable throw but **taints throw-exhaustiveness**.
    Taint,
    /// A call passing resolvable callback argument(s) — throw analogue of
    /// [`EffectOrigin::HigherOrder`] (ADR-0033): callee's + callback's throws propagate, re-filtered by guards.
    HigherOrder { callee: NameRef, callbacks: Vec<(usize, CallbackRef)>, arg_count: usize },
    /// A direct `$fn()` call resolved to a known callback — throw analogue of [`EffectOrigin::Callback`] (ADR-0033).
    Callback { cbref: CallbackRef },
    /// A `new` expression whose class the scan can name (issue #849): a
    /// propagation edge to the constructor it runs, resolved exactly as
    /// [`EffectOrigin::New`]'s is, so the two lanes agree on which constructor
    /// that is. `class` is spelled as a static call's class is. A computed
    /// class is a [`Self::Taint`] instead, and so is an anonymous class that
    /// may declare a constructor; one that cannot, but extends a class, records
    /// that parent here. Not [`Self::New`], the class a `throw new X` throws:
    /// that `new` records both.
    Construct { class: StaticClass },
}

/// One throw-relevant construct in a function/method body, with ordered
/// `try`/`catch` guards that may dam it (ADR-0040); computed for *all*
/// functions/methods. A derived view of the body's [`SiteOrigin`]s, like
/// [`EffectOrigin`] ([`derive_throw_origins`](crate::derive_throw_origins)).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ThrowOrigin {
    pub kind: ThrowKind,
    /// The span of the throwing/calling construct (diagnostic position).
    pub span: Span,
    /// Enclosing `try` catch-guards, **innermost first**. `finally` bodies and a
    /// try's own catch bodies do **not** carry that try's own guard (omitted).
    pub guards: Vec<Vec<CatchClause>>,
}

/// What a [`SiteKind::Dynamic`] site could not name: the callee or class of a
/// construct whose target is computed, or an anonymous class that may bring a
/// constructor the scan never sees. Every such site is an [`EffectOrigin::Opaque`]
/// to the effect lane and a [`ThrowKind::Taint`] to the throw lane; the throw
/// lane's taint also comes from a [`ThrownKind::Unresolved`] and from a declared
/// receiver ([`EffectRecv::Var`], [`EffectRecv::PropRead`]) it cannot resolve.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum DynamicSite {
    /// A `$f()` or `($cb)()` call whose callee is not a body-local callback.
    ///
    /// `var` is the callee's name (no `$`) when it is a bare variable naming a
    /// by-value, non-variadic parameter of the frame that no statement of the
    /// frame writes: the one case whose value is exactly what the caller bound,
    /// which is what a declared contract on the parameter (`pure-callable`,
    /// `@pure-unless-callable-is-impure`) speaks about. `None` for every other
    /// callee, a rebound parameter and a local alike.
    Call { var: Option<String> },
    /// A `$o->m()` call whose receiver or selector is not resolvable.
    MethodCall,
    /// A `$c::m()`, `static::m()` or `Foo::$m()` call.
    StaticCall,
    /// A `new $c()`.
    New,
    /// A `new class {...}` whose constructor may be its own or a trait's.
    AnonymousClass,
}

/// What a [`SiteKind::Throw`] site throws, as [`ThrowKind`]'s throw arms say it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ThrownKind {
    /// `throw new X(...)` — `X` is the class as written.
    New(NameRef),
    /// `throw $e` of an enclosing catch's parameter: re-emits what that catch absorbed.
    Rethrow { caught: Vec<NameRef>, has_unresolvable: bool },
    /// Any other `throw <expr>`.
    Unresolved,
}

/// A language construct a [`SiteKind::Construct`] site is: one the scan records
/// for its own sake rather than for a callee it resolves.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ConstructKind {
    /// An `echo`, `print`, short echo or non-blank inline HTML ([`EffectOrigin::Output`]).
    Output(OutputKeyword),
    /// An `exit` or `die` ([`EffectOrigin::Exit`]).
    Exit(ExitKeyword),
    /// An `eval(...)` ([`EffectOrigin::Eval`]).
    Eval,
    /// An `include` or `require`, once or not ([`EffectOrigin::Include`]).
    Include(IncludeKeyword),
    /// A structural state construct ([`EffectOrigin::State`]).
    State(StateConstruct),
    /// A `match` with no `default` arm, which can raise `\UnhandledMatchError`.
    MatchNoDefault,
    /// A write through the name of one of the frame's by-reference parameters (ADR-0108
    /// §10, issue #1278): `$a = v`, `$a .= v`, `$a++`, `$a[] = v`, a destructuring,
    /// `foreach` or `catch` target, `unset($a['k'])`. `place` is where the write lands, as a
    /// by-reference builtin argument's is read ([`RefTarget::ByRefParam`] or
    /// [`RefTarget::Unplaced`]), `depth` how far below the parameter it reaches
    /// ([`Depth::Whole`] or [`Depth::Path`]). Appended last so no persisted variant index
    /// moves.
    ParamWrite { form: ParamWriteForm, place: RefTarget, depth: Depth },
}

/// The syntactic form of a [`ConstructKind::ParamWrite`], for how a finding names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ParamWriteForm {
    /// `$a = v`, `$a['k'] = v`, `$a[] = v`.
    Assign,
    /// `$a .= v`, `$a += v`, `$a ??= v` and the other compound operators.
    CompoundAssign,
    /// `$a++`, `++$a`.
    Increment,
    /// `$a--`, `--$a`.
    Decrement,
    /// A target of `[..] = v` or `list(..) = v`.
    Destructure,
    /// The key or value target of a by-value `foreach`.
    Foreach,
    /// `unset($a['k'])`.
    Unset,
    /// The variable of a `catch` clause.
    Catch,
    /// A closure's `use (&$a)` whose body writes `$a`: the write runs whenever the
    /// closure does, so the frame that captured the name holds its gap.
    Capture,
}

impl ParamWriteForm {
    /// The form as a finding's origin names it.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Assign => "assignment",
            Self::CompoundAssign => "compound assignment",
            Self::Increment => "increment",
            Self::Decrement => "decrement",
            Self::Destructure => "destructuring",
            Self::Foreach => "foreach",
            Self::Unset => "unset",
            Self::Catch => "catch",
            Self::Capture => "use (&...)",
        }
    }
}

/// The implicit-call family an operator site belongs to (ADR-0099 §4.3): which
/// engine-run user method the operator may reach through an operand. The
/// `__call`/`__callStatic` family is not here: it is a resolution of a
/// [`SiteKind::MethodCall`], not a syntactic site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum OperatorFamily {
    /// An operand converted to a string: `__toString`.
    ToString,
    /// A property fetch or store on an operand: `__get`, `__set`, `__isset`,
    /// `__unset` and property hooks.
    MagicProp,
    /// An offset access on an operand: `ArrayAccess::offset*`.
    ArrayAccess,
    /// An operand iterated: `Iterator` and `IteratorAggregate` methods.
    Iterate,
    /// An operand cloned: `__clone`.
    Clone,
    /// A value dropped: `__destruct`, and whatever a dropped value holds that
    /// has one (ADR-0100 §7). No drop is an edge; the family only ever records
    /// its gap ([`OperatorConstruct::DropUnset`] and the forms after it).
    Drop,
}

/// The syntactic form an [`OperatorFamily`] site is. The property and offset
/// access forms (`Read` to `Destructure`) are shared by [`OperatorFamily::MagicProp`]
/// and [`OperatorFamily::ArrayAccess`]; the family says which. A form belongs to
/// one family except those two ([`OperatorConstruct::family_hint`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum OperatorConstruct {
    /// `.` ([`OperatorFamily::ToString`]).
    Concat,
    /// `.=`.
    ConcatAssign,
    /// A double-quoted string, or a backtick one, with an interpolated expression.
    Interpolation,
    /// A heredoc with an interpolated expression.
    Heredoc,
    /// A `(string)` or `(binary)` cast.
    Cast,
    /// An `echo` or short echo tag; every value is one operand.
    Echo,
    /// A `print`.
    Print,
    /// `==`, `!=` or `<>`.
    LooseCompare,
    /// `<`, `<=`, `>`, `>=` or `<=>`.
    OrderCompare,
    /// A `switch`, which compares its subject loosely with every `case`; the
    /// subject is the first operand and the case values follow.
    Switch,
    /// A fetch in value position (`$o->p`, `$a[k]`).
    Read,
    /// An assignment target (`$o->p = …`, `$a[k] = …`, `$a[] = …`, a
    /// destructuring target, a `foreach` target).
    Write,
    /// A target the engine reads and then writes: a compound assignment other
    /// than `??=`, and `++`/`--`.
    ReadWrite,
    /// The final operand of an `isset` (`isset($o->p)`, `isset($o[k])`): the engine asks
    /// `__isset` or `offsetExists` and no more. An intermediate fetch is [`Self::IssetFetch`].
    Isset,
    /// `empty($o->p)`.
    Empty,
    /// `unset($o->p)`, `unset($a[k])`.
    Unset,
    /// The left side of `??`.
    Coalesce,
    /// The left side of `??=`.
    CoalesceAssign,
    /// `&$o->p`, `&$a[k]`.
    Reference,
    /// A list or `[…]` destructuring of an operand: one site per pattern, the
    /// operand is the value destructured ([`OperatorFamily::ArrayAccess`]).
    Destructure,
    /// A `foreach` subject ([`OperatorFamily::Iterate`]).
    Foreach,
    /// A `yield from` operand.
    YieldFrom,
    /// A spread into a call's arguments or an array literal (`...$x`).
    Spread,
    /// A `clone` ([`OperatorFamily::Clone`]).
    Clone,
    /// PHP 8.5's `clone($o, [...])` with a property list: it also sets properties
    /// on the clone, so `__set` may run. The parser reads it as a call of a
    /// function named `clone`; the lowering recognises that spelling.
    CloneWith,
    /// A name the engine converts to a string: a dynamic property name
    /// (`$o->$n`, `$o->{$e}`), a variable-variable name (`$$n`, `${$e}`) and a
    /// static property's name (`P::$$n`). One operand, the name expression
    /// ([`OperatorFamily::ToString`]).
    Name,
    /// The value an offset write stores (`$c[k] = v`, and a destructuring or
    /// `foreach` target `$c[k]`), which a string container converts to a string
    /// ([`OperatorFamily::ToString`]). Two operands: the value, and the
    /// container. The container's shape is [`ArgShape::Param`] or
    /// [`ArgShape::Local`] with [`Stored::Array`], or `$this->p`
    /// ([`ArgShape::ThisProperty`]), only for a variable or property shown no
    /// string (a parameter whose declared type admits none, a local every write
    /// of which is an array, a number, a boolean, `null` or an object); the
    /// resolver rules the site out for such a container, whose offset write
    /// stores an element or calls `offsetSet` and converts nothing. Any other
    /// container is [`ArgShape::Unknown`]. An append (`$c[] = v`) is never one:
    /// on a string it is a fatal error, not a conversion.
    OffsetValue,
    /// `unset($v)` of a variable that holds a value this frame may drop
    /// ([`OperatorFamily::Drop`]). One operand per class the variable may hold;
    /// a receiver of `None` is a class the lowering already knows runs user code.
    DropUnset,
    /// An assignment `$v = …` over a variable that may hold a value to drop.
    DropReassign,
    /// The end of the frame's body, for each variable that may still hold a value.
    DropScopeExit,
    /// A `new C` whose value nothing keeps: a statement, a method call's
    /// receiver, a call's argument, or an operand a form consumes (`clone`, a
    /// property fetch, `echo`, a condition, `instanceof`).
    DropTemporary,
    /// A plain write `$this->p = …`, `self::$p = …`, `static::$p = …`, `parent::$p = …` or
    /// `C::$p = …` over a property that may hold a value to drop. One receiver names the
    /// class that holds the property and [`SiteKind::Operator::member`] the property;
    /// the resolver reads the property's declared hint.
    DropPropWrite,
    /// The first write to `$this->p` in a constructor body, before anything that could
    /// have initialized it: it drops nothing when the property is declared in this class,
    /// is uninitialized or null, and is not promoted. The resolver decides that; any
    /// other property reads as [`Self::DropPropWrite`].
    DropPropInit,
    /// `unset($this->p)` of a property that may hold a value to drop.
    DropPropUnset,
    /// The value of a `return <expr>` in a function-like whose declared return type admits
    /// `string` ([`OperatorFamily::ToString`], ADR-0099 §4.3's Coerce row, issue #868). One
    /// operand, the returned expression; [`SiteKind::Operator::member`] is the return type as
    /// written (`?string`, `string|int`), which the resolver reads against the operand's class.
    Return,
    /// The value of a write `$this->p = <expr>` in a constructor, which a typed property whose
    /// declared type admits `string` converts ([`OperatorFamily::ToString`], the Coerce row).
    /// One operand, the value; [`SiteKind::Operator::member`] is the property's name, and the
    /// resolver reads its declared type off the class chain.
    PropertyValue,
    /// An intermediate fetch of an `isset`, `empty`, `??` or `??=` chain (`$a` in
    /// `isset($a->b->c)`): `__isset` then `__get`, `offsetExists` then `offsetGet`.
    IssetFetch,
}

impl OperatorFamily {
    /// Every family, in declaration order, which is the order the payload codec numbers them by.
    pub const ALL: [Self; 6] =
        [Self::ToString, Self::MagicProp, Self::ArrayAccess, Self::Iterate, Self::Clone, Self::Drop];
}

impl OperatorConstruct {
    /// Every form, in declaration order, which is the order the payload codec numbers them by.
    pub const ALL: [Self; 37] = [
        Self::Concat,
        Self::ConcatAssign,
        Self::Interpolation,
        Self::Heredoc,
        Self::Cast,
        Self::Echo,
        Self::Print,
        Self::LooseCompare,
        Self::OrderCompare,
        Self::Switch,
        Self::Read,
        Self::Write,
        Self::ReadWrite,
        Self::Isset,
        Self::Empty,
        Self::Unset,
        Self::Coalesce,
        Self::CoalesceAssign,
        Self::Reference,
        Self::Destructure,
        Self::Foreach,
        Self::YieldFrom,
        Self::Spread,
        Self::Clone,
        Self::CloneWith,
        Self::Name,
        Self::OffsetValue,
        Self::DropUnset,
        Self::DropReassign,
        Self::DropScopeExit,
        Self::DropTemporary,
        Self::DropPropWrite,
        Self::DropPropInit,
        Self::DropPropUnset,
        Self::Return,
        Self::PropertyValue,
        Self::IssetFetch,
    ];

    /// The family a form belongs to, or `None` for the forms
    /// [`OperatorFamily::MagicProp`] and [`OperatorFamily::ArrayAccess`] share.
    #[must_use]
    pub const fn family_hint(self) -> Option<OperatorFamily> {
        match self {
            Self::Concat
            | Self::ConcatAssign
            | Self::Interpolation
            | Self::Heredoc
            | Self::Cast
            | Self::Echo
            | Self::Print
            | Self::LooseCompare
            | Self::OrderCompare
            | Self::Switch
            | Self::Name
            | Self::OffsetValue
            | Self::Return
            | Self::PropertyValue => Some(OperatorFamily::ToString),
            Self::Destructure => Some(OperatorFamily::ArrayAccess),
            Self::Foreach | Self::YieldFrom | Self::Spread => Some(OperatorFamily::Iterate),
            Self::Clone | Self::CloneWith => Some(OperatorFamily::Clone),
            Self::DropUnset
            | Self::DropReassign
            | Self::DropScopeExit
            | Self::DropTemporary
            | Self::DropPropWrite
            | Self::DropPropInit
            | Self::DropPropUnset => Some(OperatorFamily::Drop),
            Self::Read
            | Self::Write
            | Self::ReadWrite
            | Self::Isset
            | Self::IssetFetch
            | Self::Empty
            | Self::Unset
            | Self::Coalesce
            | Self::CoalesceAssign
            | Self::Reference => None,
        }
    }
}

/// What a [`SiteOrigin`] is. One variant per kind of call-like or
/// construct-like site the effect and throw scans record between them; each
/// lane's origin is derived from it ([`crate::derive_effect_origins`],
/// [`crate::derive_throw_origins`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum SiteKind {
    /// A call to a statically-named function. `callbacks` is empty for a plain
    /// call ([`EffectOrigin::Call`], [`ThrowKind::Call`]) and lists the
    /// resolvable callback arguments of a higher-order call
    /// ([`EffectOrigin::HigherOrder`], [`ThrowKind::HigherOrder`]).
    Call { name: NameRef, callbacks: Vec<(usize, CallbackRef)> },
    /// A method or static call with a resolvable receiver. The receiver is the
    /// **declared** vocabulary ([`EffectRecv::Var`], [`EffectRecv::PropRead`]
    /// included); the throw lane reads those two forms as a taint.
    MethodCall { receiver: EffectRecv, method: String },
    /// A `new` of a class the scan can name, or of an anonymous class that
    /// extends one and brings no constructor of its own.
    New { class: StaticClass },
    /// A `$fn()` call resolved to a body-local single-assignment callback.
    Callback { cbref: CallbackRef },
    /// A call or `new` the scan cannot resolve ([`DynamicSite`]).
    Dynamic(DynamicSite),
    /// A `throw` statement ([`ThrownKind`]).
    Throw(ThrownKind),
    /// An output, exit, `eval`, `include`, state or `match` construct ([`ConstructKind`]).
    Construct(ConstructKind),
    /// An operator that may run user code through an operand's class (ADR-0099
    /// §4.3). The site's `operands` hold one [`ArgShape`] per operand that can
    /// be an object, in the order [`OperatorConstruct`] names; `receivers` is
    /// parallel to them.
    ///
    /// Neither lane's origin list has a view of it: they read it through the
    /// resolver only.
    Operator {
        family: OperatorFamily,
        construct: OperatorConstruct,
        /// What names each operand's class without a flow environment, as a
        /// method call's receiver does ([`EffectRecv::This`] for `$this`,
        /// [`EffectRecv::ClassName`] for `new Foo`, [`EffectRecv::Var`] and
        /// [`EffectRecv::PropRead`] for a never-written variable or `$this`
        /// property); `None` where nothing does. One per operand.
        receivers: Vec<Option<EffectRecv>>,
        /// The property name of a [`OperatorFamily::MagicProp`] site when it is
        /// written as an identifier (`$o->name`); `None` for `$o->$n` and for
        /// every other family.
        member: Option<String>,
    },
}

/// [`SiteTag`] and the methods that map a [`SiteKind`] onto it, generated from
/// one list of the variant names, as the catalog's `refused_rows!` generates its list and
/// lookup from one table. A
/// variant added to [`SiteKind`] and not to the list fails to compile, since
/// `tag()`'s match is exhaustive, so [`SiteKind::ALL`] cannot leave one out; the
/// steins-db persistence tests pin the list's order to the order serde numbers
/// the variants by.
macro_rules! site_kinds {
    ($($variant:ident),+ $(,)?) => {
        impl SiteKind {
            /// Every kind, in [`SiteKind`]'s variant order, which is the order
            /// the payload codec numbers its variants by.
            pub const ALL: [SiteTag; [$(stringify!($variant)),+].len()] = SiteTag::ALL;

            /// Which variant this kind is, fields dropped.
            #[must_use]
            pub const fn tag(&self) -> SiteTag {
                match self {
                    $(Self::$variant { .. } => SiteTag::$variant,)+
                }
            }
        }

        /// A [`SiteKind`]'s variant with its fields dropped ([`SiteKind::tag`]):
        /// what a test names a site by without building one.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum SiteTag {
            $(#[doc = concat!("[`SiteKind::", stringify!($variant), "`].")] $variant,)+
        }

        impl SiteTag {
            /// Every tag, in [`SiteKind`]'s variant order.
            pub const ALL: [Self; [$(stringify!($variant)),+].len()] = [$(Self::$variant),+];

            /// The variant's name as [`SiteKind`] spells it (`"MethodCall"`).
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }
        }
    };
}

// Every `SiteKind` variant, in declaration order.
site_kinds!(Call, MethodCall, New, Callback, Dynamic, Throw, Construct, Operator);

/// One call-like or construct-like site in a function-like body, lowered once
/// for both the effect lane and the throw lane. [`EffectOrigin`]s and
/// [`ThrowOrigin`]s are views of it.
///
/// Each field is what the legacy origins recorded, so the views are exact:
/// `span` is the span the legacy origin carried (a plain [`SiteKind::Call`]'s is
/// the callee name's, a higher-order call's the whole call's); `guards` is
/// [`ThrowOrigin::guards`], innermost first, whatever the kind; and the three
/// argument fields are set only where the legacy effect origin set them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct SiteOrigin {
    pub span: Span,
    pub kind: SiteKind,
    /// Enclosing `try` catch-guards, innermost first ([`ThrowOrigin::guards`]).
    pub guards: Vec<Vec<CatchClause>>,
    /// What each positional argument can be shown to hold ([`ArgShape`]), `None`
    /// where the legacy effect origin carried none: a named or spread argument; a
    /// `?->` call; a method or static call whose receiver is not `$this`, `self`,
    /// `parent` or a class name (`$r->m($o)`, `$this->repo->m()`, `(new Foo)->m()`);
    /// an anonymous class's `new`; and every [`SiteKind::Callback`],
    /// [`SiteKind::Dynamic`], [`SiteKind::Throw`] and [`SiteKind::Construct`] site.
    /// A [`SiteKind::Operator`] site always carries `Some`: one shape per operand
    /// that can be an object.
    pub operands: Option<Vec<ArgShape>>,
    /// The lvalue root of each positional argument of a named-function call
    /// ([`EffectOrigin::Call`]'s `arg_targets`); `None` for every other kind.
    pub ref_targets: Option<Vec<RefTarget>>,
    /// The proven-constant leading arguments of a named-function call. A `new DateTime(...)` or
    /// `new DateTimeImmutable(...)` and a static `__construct` or `createFromFormat` call carry
    /// their [`ConstArgs::literals`] and [`ConstArgs::timestamps`] (ADR-0101 §3.17); every other
    /// kind carries none.
    pub const_args: ConstArgs,
    /// What each argument of a call, method call or `new` is, in source order, for the
    /// coercion the callee's parameter types run on it (ADR-0099 §4.3's Coerce row, issue
    /// #868): the shape, what names the class, the name of a named argument, a spread. Empty
    /// when no argument can hold an object (every one is a positional [`ArgShape::ObjectFree`]
    /// or [`ArgShape::Array`] expression) and for every other kind of site. Appended after
    /// [`Self::const_args`].
    pub args: Vec<CallArg>,
    /// Where the receiver and each argument of a named call, method or static call, `new`
    /// or `$f(...)` over a body-local callback are placed ([`CallPlaces`], issue #1275);
    /// `None` for every other kind of site. Appended after [`Self::args`].
    pub places: Option<CallPlaces>,
}

/// One argument of a call-like site ([`SiteOrigin::args`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct CallArg {
    /// The parameter name of a named argument (`f(s: $x)`), without the `$`.
    pub name: Option<String>,
    /// `...$x`: the argument unpacks into every position from here on.
    pub spread: bool,
    /// What the expression is shown to hold, as an operand's.
    pub shape: ArgShape,
    /// What names the expression's class without a flow environment (`new Foo`, `$this`, a
    /// never-written variable or property), as an operator operand's.
    pub receiver: Option<EffectRecv>,
}

/// A recognized effect-envelope declaration (ADR-0005/0006/0018): the upper
/// bound of effects a function/method promises not to exceed. `labels` are
/// hierarchical dot-path labels (ADR-0018); empty = tightest bound
/// (`#[\Steins\Pure]`), non-empty from `#[\Steins\Effect(...)]`. Both present →
/// `Pure` wins, no contradiction fires.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct EffectEnvelope {
    /// The declared effect labels (ADR-0018 dot-paths). Empty = `Pure`.
    pub labels: Vec<String>,
    /// Span of the recognized attribute (diagnostic position, e.g. `effect.unknown-label`).
    pub span: Span,
}

/// A user-defined function declaration (top-level or namespaced); `name` is the simple name as written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct FunctionDecl {
    pub name: String,
    /// Fully-qualified, lowercase-normalized name (PHP names case-insensitive); project index keys on this.
    pub fqn: String,
    pub params: Vec<Param>,
    /// Native scalar/union return type, `None` if untyped/non-scalar/`void`/`never` (return check skips, zero-FP).
    pub ret: Option<NativeType>,
    /// The enforced top a bare `: array`/`: object`/`: iterable` declares (issue #603),
    /// beside [`Self::ret`] and never both — the keyword has no [`NativeType`] member.
    pub ret_top: Option<EnforcedTop>,
    // untyped surface (ADR-0078, issue #200)
    /// File byte span of the native **return** type hint as written, `None` if
    /// none written — return-side twin of [`Param::hint_span`] (`void`, `never`,
    /// `array` etc. are real declarations [`Self::ret`] models as `None`).
    pub ret_span: Option<Span>,
    // end untyped surface (ADR-0078, issue #200)
    pub span: Span,
    /// File byte span of the function's **body block**, braces included —
    /// [`Self::span`] is only the *name* span. Exists for the ADR-0032
    /// argument-pass carry gate (issue #295): PHP locals are **lexical**; any
    /// non-lexical escape (`$$v`, `extract`/`compact`, `eval`, `include`,
    /// `global`, by-ref `use`) sets [`Scope::poisoned`] — a token scan over
    /// this span is a sound "callee cannot reach it" oracle.
    pub body_span: Span,
    /// Recognized `#[\Steins\Pure]`/`#[\Steins\Effect(...)]` envelope, if present
    /// (ADR-0005/0006/0018). `Some` opts into always-on checking (conservative recognition).
    pub effect_envelope: Option<EffectEnvelope>,
    /// Whether the function carries PHP's own `#[\NoDiscard]` (PHP 8.5): an attribute
    /// whose name resolves, through the enclosing namespace and its imports, to the
    /// global `NoDiscard` (issue #1185). A call whose result is unused warns. A `: void`
    /// or `: never` declaration with it does not compile, and reads `false`.
    pub no_discard: bool,
    /// Every call-like and construct-like site of the body in body order, lowered once ([`SiteOrigin`]) and read by both
    /// the effect lane and the throw lane. Computed for *all* functions — effects propagate to `Pure` callers regardless of
    /// annotations. [`derive_effect_origins`](crate::derive_effect_origins) and
    /// [`derive_throw_origins`](crate::derive_throw_origins) render it as each lane's origin list.
    pub sites: Vec<SiteOrigin>,
    /// Raw `/** … */` docblock immediately preceding this declaration (ADR-0029 adjacency); phpdoc bridge parses `@param`/`@return`.
    pub docblock: Option<String>,
    /// File byte span of the docblock, when adopted — `docblock` text is the
    /// exact substring; used by the transform engine (ADR-0034) to delete a
    /// promoted `@param` line.
    pub docblock_span: Option<Span>,
    /// `true` when declared inside a conditional/nested context (function
    /// analogue of [`ClassDecl::conditional`], ADR-0049 A2i) — the arity check
    /// re-dams until the whole-universe dam is clear.
    pub conditional: bool,
}

/// A method's declared visibility; absent modifiers default to `Public` (PHP semantics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Visibility {
    Public,
    Protected,
    Private,
}

/// The late-static-binding return keyword a method declares in return position
/// (bare `self`/`static`/`parent`, ADR-0043 amendment). `lower_method` has no
/// class context yet, so only kind + nullability are recorded; FQN-stamping resolves the bound later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum RetBoundKind {
    /// `: self` — bound is the enclosing class directly (not late-bound).
    SelfKw,
    /// `: static` — enclosing class as the *minimum* late-bound class (every
    /// late-bound `T` is-a the enclosing class, so it's a necessary bound).
    Static,
    /// `: parent` — bound is the resolved `extends` parent.
    Parent,
}

/// Recorded return-position LSB keyword shape (kind + nullability), before the
/// enclosing-class context resolves it to a bound (ADR-0043 amendment §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct RetBoundKeyword {
    pub kind: RetBoundKind,
    /// `true` when the hint was `?self`/`?static`/`?parent` (nullable bound also accepts `null`).
    pub nullable: bool,
}

/// A user-defined method declaration — class-world analogue of [`FunctionDecl`],
/// carrying the same data plus dispatch modifiers (ADR-0001).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct MethodDecl {
    /// Simple method name as written (case preserved; matching is case-insensitive).
    pub name: String,
    pub params: Vec<Param>,
    /// Native scalar/union return type, `None` if untyped/non-scalar/`void`/
    /// `never` (zero-FP); bare/nullable `self`/`static`/`parent` synthesized in the FQN-stamping pass (ADR-0043).
    pub ret: Option<NativeType>,
    /// The enforced top a bare `: array`/`: object`/`: iterable` declares (issue #603) —
    /// method-world twin of [`FunctionDecl::ret_top`].
    pub ret_top: Option<EnforcedTop>,
    /// Recorded LSB return-keyword shape (`self`/`static`/`parent`, nullable-aware),
    /// consumed by the FQN-stamping pass to synthesize [`Self::ret`]; `None` otherwise.
    pub ret_bound_keyword: Option<RetBoundKeyword>,
    // untyped surface (ADR-0078, issue #200)
    /// File byte span of the native return type hint, `None` if none written —
    /// method-world twin of [`FunctionDecl::ret_span`].
    pub ret_span: Option<Span>,
    // end untyped surface (ADR-0078, issue #200)
    /// The span of the method name identifier (for diagnostic positions).
    pub span: Span,
    /// File byte span of the method's **body block**, braces included — the
    /// method-world twin of [`FunctionDecl::body_span`], and `None` exactly where
    /// there is no body to span (an `abstract` method, an interface method).
    ///
    /// Exists for the same reason: a token scan over the body's source text is a
    /// sound over-approximating oracle where the linear trace is not, because the
    /// trace drops nested sub-expressions. Its heap-world reader is ADR-0086 §4's
    /// stale-default gate — a literal property default only survives into a `new`
    /// allocation when the constructor's own text never spells `$this->{prop}`.
    pub body_span: Option<Span>,
    /// The recognized effect envelope, if declared (see [`FunctionDecl`]).
    pub effect_envelope: Option<EffectEnvelope>,
    /// Whether the method carries PHP's own `#[\NoDiscard]` (see
    /// [`FunctionDecl::no_discard`]). PHP does not inherit it: an override without the
    /// attribute does not warn (issue #1185).
    pub no_discard: bool,
    /// Every call-like and construct-like site of the body ([`SiteOrigin`], see [`FunctionDecl::sites`]); empty for abstract methods.
    pub sites: Vec<SiteOrigin>,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_final: bool,
    pub is_abstract: bool,
    /// `true` iff the method name is `__construct` (case-insensitive).
    pub is_constructor: bool,
    /// Whether the method carries PHP's own `#[\Override]` (PHP 8.3): an attribute
    /// whose name resolves, through the enclosing namespace and its imports, to the
    /// global `Override` (issue #1184).
    pub override_attr: bool,
    /// Raw `/** … */` docblock immediately preceding this method (same adjacency as [`FunctionDecl::docblock`]).
    pub docblock: Option<String>,
    /// **File byte span** of the docblock — method-world analogue of
    /// [`FunctionDecl::docblock_span`]; retained for the transform engine (ADR-0034/0043 §6).
    pub docblock_span: Option<Span>,
    /// The whole declaration: from its adopted docblock, else its first token (attributes and
    /// modifiers included), through the closing brace or the `;` of a bodyless method. See
    /// [`ClassDecl::extent`].
    pub extent: Span,
}

/// A class property declaration (ADR-0036 object state): plain `public int $x
/// = 0;` members and **promoted constructor parameters** alike.
///
/// Static properties are lowered for a complete class surface but **never
/// tracked in the heap** (global state, ADR-0036).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct PropertyDecl {
    /// Property name without the leading `$`.
    pub name: String,
    /// Native scalar/union type, `None` if untyped/non-scalar/complex (mismatch check skips `None`-typed props).
    pub ty: Option<NativeType>,
    // untyped surface (ADR-0078, issue #200)
    /// File byte span of the native property type hint, `None` if none written —
    /// property-world twin of [`Param::hint_span`] (promoted param's own hint span).
    pub hint_span: Option<Span>,
    // end untyped surface (ADR-0078, issue #200)
    /// The classes the native hint names, as written, by every member of a union, an
    /// intersection or a nullable whatever else the hint holds (`array|D` names `D`;
    /// `self` and `parent` excluded, see [`Self::hint_self`]): what [`Self::ty`] loses
    /// for a hint it cannot lower. The drop sites read it (ADR-0100 §7).
    pub hint_classes: Vec<NameRef>,
    /// Whether a member of the hint is `self`, the class that declares the property.
    pub hint_self: bool,
    /// Whether a member of the hint is `parent`, the declaring class's parent.
    pub hint_parent: bool,
    /// The whole native hint as a composition compares it (ADR-0078, issue #545), `None` if
    /// none is written: what [`Self::ty`] says and also what it cannot lower (`array`,
    /// `object`, `iterable`, `mixed`, `self`).
    pub hint_shape: Option<HintShape>,
    /// `true` when declared `readonly` (or promoted `readonly` ctor param); once established, sweep-immune (ADR-0036).
    pub readonly: bool,
    /// `true` for a `static` property — lowered but never heap-tracked.
    pub is_static: bool,
    pub visibility: Visibility,
    /// `true` when PHP 8.4's asymmetric visibility narrows the write side:
    /// `private(set)` or `protected(set)`. `visibility` is the read side.
    pub set_restricted: bool,
    /// `true` when the declaration (or promoted param) carries a default value (`= …`).
    pub has_default: bool,
    /// Lowered default value when representable (literal/array/…); non-representable defaults are `None` (starts unknown).
    pub default: Option<ArgValue>,
    /// `true` for a promoted constructor parameter — checked as ctor arguments,
    /// so property-assign check skips it to avoid a double-report (ADR-0036).
    pub promoted: bool,
    /// `true` for a PHP 8.4 property hook (`get`/`set`), promoted or class-body
    /// (FP class 16). A hook is arbitrary user code, so a hooked property
    /// **binds no value fact ever** — excluded from every value/mismatch check.
    /// Class-body hooked properties are dropped entirely at lowering; this flag
    /// only ever carries the promoted-param case.
    pub hooked: bool,
    /// Whether the declaration (or the promoted parameter) carries PHP's own
    /// `#[\Override]`, which targets a property from PHP 8.5 (issue #1184). Shared by
    /// every item of a multi-item declaration, as PHP applies it to each.
    pub override_attr: bool,
    /// Raw `/** … */` docblock preceding a plain property (`@var` extraction);
    /// `None` for promoted params, which carry `@param` on the ctor instead.
    pub docblock: Option<String>,
    pub span: Span,
}

/// A property's native hint split the way PHP's engine stores it: a set of built-in types
/// and a union of class members (ADR-0078, issue #545). `bool` is `false|true`, `iterable`
/// is `Traversable|array`, `?T` is `T|null`, whatever the spelling and the order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct HintShape {
    /// The built-in members, as the `HintShape::*` bits.
    pub builtins: u16,
    /// The class members of the union, each an intersection (`[A]` for `A`, `[A, B]` for
    /// `A&B`), in source order.
    pub classes: Vec<Vec<HintClass>>,
    /// The hint holds a type no property may have (`callable`, `static`, `void`, `never`):
    /// the declaration is a compile error of its own.
    pub refused: bool,
}

impl HintShape {
    pub const NULL: u16 = 1;
    pub const FALSE: u16 = 1 << 1;
    pub const TRUE: u16 = 1 << 2;
    pub const INT: u16 = 1 << 3;
    pub const FLOAT: u16 = 1 << 4;
    pub const STRING: u16 = 1 << 5;
    pub const ARRAY: u16 = 1 << 6;
    pub const OBJECT: u16 = 1 << 7;
    /// `mixed`, which no union of the other members equals (it holds resources too).
    pub const MIXED: u16 = 1 << 8;
}

/// One class name of a [`HintShape`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum HintClass {
    Named(NameRef),
    /// `self` or `parent`, whose class depends on where the hint is read.
    Relative,
}

/// One case of a lowered `enum` (ADR-0043): case name plus backed value **when
/// representable literal** (`case A = 1;`); unit cases/non-literal initializers
/// carry `value: None`. Not a heap-tracked property — a class constant holding
/// an object of the enum class — so it lives here, off the property path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct EnumCaseDecl {
    /// The case name as written (e.g. `Hearts`).
    pub name: String,
    /// Backed value when a representable literal; `None` for unit cases or non-literal initializers.
    pub value: Option<ArgValue>,
    pub span: Span,
    /// Whether the case carries PHP's own `#[\Override]`, which targets an enum case
    /// from PHP 8.6 (issues #1154, #1184).
    pub override_attr: bool,
}

// untyped surface (ADR-0078, issue #200)
/// One class constant's **declaration shape** — facts neither [`ClassDecl::consts`]
/// (values) nor [`ClassDecl::const_visibility`] (visibility) carries. Records
/// every declared constant regardless of initializer; enum cases live in
/// [`ClassDecl::enum_cases`], not here.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ClassConstDecl {
    /// The constant name as written (constant names are case-sensitive).
    pub name: String,
    /// File byte span of the PHP 8.3 native constant type hint (`const string FOO = 'x';`), `None` if none written.
    pub hint_span: Option<Span>,
    /// Raw `/** … */` docblock preceding the `const` (read for `@var`), shared by
    /// every item of a multi-item `const A = 1, B = 2;` declaration.
    pub docblock: Option<String>,
    /// The span of the constant name identifier (for diagnostic positions).
    pub span: Span,
    /// What the initializer can be, for the question whether the constant may hold an object
    /// (issue #868). Appended after [`Self::span`].
    pub init: ConstInit,
    /// Whether the declaration carries PHP's own `#[\Override]`, which targets a class
    /// constant from PHP 8.6 (issues #1154, #1184). Shared by every item of a
    /// multi-item declaration, as PHP applies it to each.
    pub override_attr: bool,
}
// end untyped surface (ADR-0078, issue #200)

/// What a class constant's initializer can evaluate to, as far as a structural scan shows: an
/// object only through a constant it names, since a class constant cannot be `new Foo` (an enum
/// case is an object, but one that cannot declare `__toString`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstInit {
    /// A part of the initializer is not a literal form or a constant fetch (a call, a
    /// computed class): nothing is shown of the value.
    pub opaque: bool,
    /// The constants the initializer takes its value from, whatever else it is made of.
    pub refs: Vec<ConstRef>,
    /// The constant the whole initializer is, when it is exactly one constant fetch
    /// (`const B = self::A;`, `const D = DEFAULTS;`; issue #1154): the constant is an alias of
    /// it. `None` for any other initializer, and for an opaque one. Appended after
    /// [`Self::refs`].
    pub alias: Option<ConstRef>,
}

/// A constant an initializer takes a value from ([`ConstInit::refs`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ConstRef {
    /// `Foo::BAR`, `self::BAR`, `parent::BAR`, or an enum case.
    Class { class: StaticClass, name: String },
    /// A global constant, by the reference as written.
    Global(NameRef),
}

/// A user-defined class, **interface**, or **enum** declaration (top-level or
/// namespaced). Interfaces are lowered (ADR-0033 Liskov, [`Self::is_interface`]);
/// enums are lowered (ADR-0043) with [`Self::enum_cases`] + [`Self::enum_backing`],
/// method bodies unanalyzed ([`Self::methods`] empty, still class-indexed).
/// A class *using* a trait sets [`ClassDecl::uses_traits`] so resolution gives up.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ClassDecl {
    /// Simple (unqualified) class name as written at the declaration site (used for diagnostics).
    pub name: String,
    /// Fully-qualified, lowercase-normalized name; project index keys on this.
    pub fqn: String,
    /// Resolved FQN with source-declared casing preserved (no leading `\`) —
    /// diagnostics/dump only, mirrors [`TypeMember::Instance`]'s `display`.
    pub display: String,
    pub is_final: bool,
    /// `true` for an `abstract class` — `new AbstractC()` raises `Error` before
    /// ctor `ArgumentCountError`, so the arity family (ADR-0049 §6) silences ctor claims.
    pub is_abstract: bool,
    /// `true` for a `readonly class` (PHP 8.2): every property of it is readonly, which
    /// [`PropertyDecl::readonly`] does not say (it records the modifier on the property).
    pub is_readonly: bool,
    /// `true` for an `interface` (not a `class`). Interface methods are
    /// abstract; they carry envelopes/`@throws` but no bodies.
    pub is_interface: bool,
    /// `true` for an `enum` (ADR-0043, implicitly `final`); cases/backing in
    /// [`Self::enum_cases`]/[`Self::enum_backing`]; implicitly implements `UnitEnum`/`BackedEnum`.
    pub is_enum: bool,
    /// `true` for a `trait` (ADR-0049 §5): enters the class-*like* index — sharing an
    /// FQN with a class makes both `Ambiguous` — and its members are lowered, which a
    /// class that imports it holds through the trait composition (ADR-0105).
    pub is_trait: bool,
    /// `true` when nested under anything but namespace/program (ADR-0049 A2i);
    /// runtime load order decides which binds, so a chain with one **re-dams**.
    pub conditional: bool,
    /// A backed enum's backing scalar (`enum E: int`/`string`), or `None` for a pure (unit) enum.
    pub enum_backing: Option<ScalarType>,
    /// The enum's cases (empty for non-enums). See [`EnumCaseDecl`].
    pub enum_cases: Vec<EnumCaseDecl>,
    /// The `extends` parent as written, resolved to an FQN and walked; undefined
    /// leaves the chain incomplete (unknown→silent). Interface: first extended (rest in `implements`).
    pub parent: Option<NameRef>,
    /// Interfaces this class `implements` (ADR-0033 Liskov carriers); for an
    /// interface, those it `extends` beyond the first. Resolved to FQN at use time.
    pub implements: Vec<NameRef>,
    pub methods: Vec<MethodDecl>,
    /// The class's properties (plain members + promoted constructor params;
    /// ADR-0036). Static properties are included but never heap-tracked.
    pub properties: Vec<PropertyDecl>,
    /// Class constants with a **literal** initializer, `(name, value)` pairs
    /// (ADR-0043 §2) — non-literal omitted (absence ≠ "no such constant"); case-sensitive.
    pub consts: Vec<(String, ArgValue)>,
    // inaccessible members (ADR-0078, issue #185)
    /// **Declared visibility** of every class constant, `(name, visibility)` —
    /// separate from [`Self::consts`] since non-literal constants are recorded here but not there.
    pub const_visibility: Vec<(String, Visibility)>,
    // untyped surface (ADR-0078, issue #200)
    /// Every declared class constant's declaration shape (see [`ClassConstDecl`]),
    /// in source order. Populated for classes, interfaces and enums alike.
    pub const_decls: Vec<ClassConstDecl>,
    // end untyped surface (ADR-0078, issue #200)
    /// Names of class-body **hooked** properties this drops — a hooked `$p`
    /// binds no value, yet **overrides an inherited plain property** (PHP 8.5.9).
    pub hooked_properties: Vec<String>,
    // end inaccessible members (ADR-0078, issue #185)
    /// The property names an **interface** declares (PHP 8.4 hooked interface
    /// properties, `public int $x { get; }`), which a class implementing it satisfies
    /// with a property of its own; empty for every other kind. Read where an ancestry
    /// must know every property a parent side declares (issue #1184), and kept apart
    /// from [`Self::hooked_properties`], whose readers take a hook as code that runs.
    pub interface_properties: Vec<String>,
    // member absence (ADR-0078, issue #197)
    /// `true` when the declaration carries `#[AllowDynamicProperties]` — PHP 8.2
    /// deprecated undeclared-property writes, but this re-opens the property set;
    /// `property.undefined` treats it as an obstacle anywhere in the chain, like `__get`.
    pub allows_dynamic_properties: bool,
    // end member absence (ADR-0078, issue #197)
    /// `true` if a class or enum `use`s any trait. What the traits bring in is read
    /// through the trait composition (ADR-0105), which a consumer asks in place of
    /// treating the class as unresolvable; `false` for a trait.
    pub uses_traits: bool,
    /// The traits the body imports, as written, from every `use` statement: a class's,
    /// an enum's and a trait's own (ADR-0100 §7, issue #882; ADR-0105). This is what
    /// the trait composition and the destructor gate resolve.
    pub used_traits: Vec<NameRef>,
    /// Whether a `use` statement of the body carries an adaptation block with an
    /// `insteadof` or `as` rule. The trait composition declines such a class-like
    /// (ADR-0105, v1).
    pub trait_adapted: bool,
    /// The names those rules give, in source order (ADR-0109 §2.1).
    pub trait_aliases: Vec<TraitAlias>,
    /// Whether the body declares a `__destruct` method, or aliases an imported
    /// trait's method `as __destruct` (`use T { bye as __destruct; }`, which runs
    /// `bye` at a drop). Read by name off the member list, the reading the drop
    /// gate's shard tables are built from.
    pub declares_destructor: bool,
    /// Whether the body declares a `__set` method, or aliases an imported trait's
    /// method `as __set` — read by name like [`Self::declares_destructor`]. A typed
    /// property write on a chain holding one may reach `__set` instead of the slot (the
    /// #1060 review).
    pub declares_magic_set: bool,
    /// A **trait** only: the classes its non-static properties, and its constructor's
    /// promoted parameters, are hinted with, as written, by every member of a hint
    /// (`self` and `parent` excluded: they name the importing class and its parent,
    /// which are asked anyway). The typed-property hop reads the importing class's
    /// traits through this list (ADR-0100 §7), which predates the lowered trait
    /// members of ADR-0105. Empty for every other class-like.
    pub held_classes: Vec<NameRef>,
    /// A **trait** only: whether a non-static property or promoted parameter of it is
    /// hinted `self`, which names the class that imports the trait.
    pub holds_self: bool,
    /// A **trait** only: the same for `parent`, the importing class's parent.
    pub holds_parent: bool,
    /// A **trait** only: each property, and each promoted constructor parameter, by name and
    /// declared hint, which the property drops (ADR-0100 §7) read the one a class imports
    /// from; a trait's [`Self::properties`] carry the lowered declarations (ADR-0105). Empty
    /// for every other class-like.
    pub trait_props: Vec<TraitProp>,
    /// Raw `/** … */` docblock preceding the class-like, if any — read for
    /// class-level `@template` names shadowing same-named classes (issue #5), and for the
    /// magic-member tags of ADR-0049 A14, a trait's and an enum's included.
    pub docblock: Option<String>,
    /// **File byte span** of that docblock — class-world analogue of
    /// [`FunctionDecl::docblock_span`], used by the transform engine's interop envelope write.
    pub docblock_span: Option<Span>,
    /// The span of the class name identifier.
    pub span: Span,
    /// The whole declaration: from its adopted docblock, else its first token (attributes and
    /// modifiers included), through the closing brace. Extents nest; read by the policy
    /// `where` matchers (ADR-0023, issue #15), by no inference.
    pub extent: Span,
}

/// One property a trait declares, read off its member list by name and native hint. See
/// [`ClassDecl::trait_props`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct TraitProp {
    /// The property name without the leading `$`.
    pub name: String,
    /// The classes the hint names, as written; `self` and `parent` apart, as
    /// [`PropertyDecl::hint_classes`] reads them (here they name the importing class and
    /// its parent).
    pub hint_classes: Vec<NameRef>,
    pub hint_self: bool,
    pub hint_parent: bool,
    pub is_static: bool,
    pub readonly: bool,
    /// A property with a hook, or a promoted parameter with one.
    pub hooked: bool,
    /// Declared `private`: a class that imports the trait owns it, and no subclass sees it.
    pub private: bool,
}

/// A representable call argument or assignment right-hand side. The first five
/// variants are *literals* — concrete, self-evident values.
/// [`ArgValue::Var`]/[`ArgValue::Call`]/[`ArgValue::MethodCall`] are
/// value-propagation carriers (ADR-0001), not proven on their own — resolved
/// against a per-scope linear trace. Everything else lowers to
/// [`ArgValue::Other`].
///
/// What a **call** in value position still lowers to `Other` (issue #386, the
/// list `docs/type-specification/not-implemented.md` states for users), each
/// because this vocabulary has no way to say it: a dynamic receiver or method
/// name ([`Callee::Dynamic`] — `$o->$m()`, `$obj[0]->m()`, `$var::m()`), a
/// receiver deeper than one property hop (depth 1 is a [`Receiver::Prop`],
/// carried here and declined as a dispatch target by ADR-0052 §7), an argument
/// list carrying a **general spread** (its positional prefix is not the call),
/// and a method **first-class callable** (`$o->m(...)` is a value, not a call —
/// see [`ClosureRef::FunctionName`], which carries the free-function form only).
///
/// "General" is the whole of the spread reservation since issue #616: a spread
/// of an **array literal** names the arguments it contributes — cardinality,
/// order and values are all written in the source — so it flattens into the
/// positional list at its written position and the call keeps its `Call` /
/// `MethodCall` form. Reading the flattened list is reading the call that was
/// written, which is what the reservation was protecting. See
/// [`flatten_spread_operand`] for the rule and its `PINNED_PHP` measurements.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ArgValue {
    Int(i64),
    // Persisted as IEEE bits (`u64`), not a JSON number: JSON has no spelling
    // for the non-finite floats a literal like `1e999` lowers to (serde_json
    // would write `null` and the round-trip would refuse itself), and bits are
    // exact for every value including them.
    Float(#[cfg_attr(feature = "persist", serde(with = "crate::persist::f64_bits"))] f64),
    /// A PHP string literal's value — a byte string, not a Rust `String` (ADR-0080).
    Str(PhpStr),
    Bool(bool),
    Null,
    /// A bare local variable reference `$name` (name stored without the `$`).
    Var(String),
    /// A call `name(args...)` to a statically-named function. `name` is the
    /// **last segment** (no namespace survives). Zero-arg calls resolve through
    /// the constant-function lane, calls with arguments through the T0
    /// binding-descent summary (issue #60); a foldable builtin's own-call
    /// argument resolves the same way (issue #127: `strtoupper(g(1))` folds).
    Call(String, Vec<ArgValue>),
    /// A **method or static** call in value position (issue #386): `$b->m(…)`,
    /// `$b?->m(…)`, `Foo::m(…)`, `(new C(1))->m(…)`. Carries the statement
    /// vocabulary verbatim — the same [`Callee`] the trace's [`CallExpr`] holds,
    /// so the value lane and the statement lane resolve one target through one
    /// `resolve_call_target` and walk one body once (ADR-0075 §3 as amended).
    ///
    /// [`Callee::Function`] never appears here — a free function stays
    /// [`ArgValue::Call`], which carries a simple name and resolves by a rule of
    /// its own. `named` holds the named arguments; the binding descent is
    /// positional-only and declines on them, exactly as `f(x: 1)` is declined.
    ///
    /// The **constant-expression** lowerings (a parameter default, a property
    /// default, a class-constant or enum-case initializer) keep whatever
    /// the value-lane lowering returns that is not [`Self::Other`], and are given no
    /// guard against this variant: PHP forbids a method call in a constant
    /// expression outright, so only unparseable-as-PHP source could put one there,
    /// and every consumer of those slots (`is_literal`, the domain conversion, the
    /// literal resolution) declines it anyway. A guard would refuse what cannot
    /// arrive.
    MethodCall { callee: Callee, args: Vec<ArgValue>, named: Vec<NamedArg> },
    /// `new ClassName(args...)` — construction rvalue. [`NameRef`] resolves to
    /// an FQN at use time, so `$x = new Foo(...)` records `$x`'s exact class.
    /// Third field is the ctor's **named** args (promoted-property seeding binds by name too).
    New(NameRef, Vec<ArgValue>, Vec<NamedArg>),
    /// An array literal `[...]`/`array(...)` whose keys are all literal-or-absent
    /// and whose elements recursively lower (ADR-0001). A spread, unrepresentable
    /// element, or non-literal key lowers the **whole** array to [`ArgValue::Other`].
    /// Keys carry PHP key-normalization; `Auto` keys resolve during
    /// [`normalize_array`] (last-wins on duplicates).
    Array(Vec<(ArrayKey, ArgValue)>),
    /// A ternary `$c ? A : B` in rvalue position, a **conditional value**
    /// (ADR-0031): evaluates `cond`, resolves to the chosen arm when decided,
    /// else joins both. Short-ternary `?:`/`??` aren't lowered here. Arm
    /// spans record the unevaluated one dead (ADR-0052 §6); excluded from [`Hash`].
    Ternary {
        cond: Box<CondExpr>,
        then_val: Box<ArgValue>,
        then_span: Span,
        else_val: Box<ArgValue>,
        else_span: Span,
    },
    /// A closure value (ADR-0033): `function (...) use (...) {...}`/arrow
    /// `fn(...) => …` lowered to its own [`Scope`], or a first-class callable
    /// naming a function target — lets `$f(...)` resolve by binding descent.
    Closure(ClosureRef),
    /// A property read `$var->prop` in rvalue position (ADR-0036). Only a
    /// **simple variable receiver** is represented (`$this->p` → `var = "this"`);
    /// a chain/dynamic name lowers to [`ArgValue::Other`]. Resolved against the heap.
    PropFetch { var: String, prop: String },
    /// `clone $var` (ADR-0036): shallow copy, minting a new allocation id with a
    /// copy of the source's props — post-clone writes don't cross. Bare-variable
    /// operand only; `clone <expr>` lowers to [`ArgValue::Other`].
    Clone(String),
    /// A class-constant/enum-case access `Class::NAME` (ADR-0043): class portion
    /// plus constant/case name — syntactically identical to an enum-case;
    /// **unproven** until inference resolves it (→ [`ArgValue::EnumCase`] or a literal constant).
    ClassConst(StaticClass, String),
    /// An enum-case object `Enum::Case` (ADR-0043): resolved lowercase FQN +
    /// case name, produced when [`ArgValue::ClassConst`] resolves against an enum. Not a scalar.
    EnumCase(String, String),
    /// A null-coalescing rvalue `$a ?? $b` (ADR-0052 §6): `$a` when
    /// set-and-non-null, else `$b`, as `clear_null(fact($a)) join fact($b)`.
    /// Reached only when both operands lower to a representable value — an
    /// unspellable operand (e.g. `$arr['k']`) yields no fact; `?:` still widens
    /// to `Other`. Third field is the RIGHT operand's extent: a proven left
    /// means PHP never evaluates it, recorded dead. Excluded from [`Hash`].
    Coalesce(Box<ArgValue>, Box<ArgValue>, Span),
    /// An array/offset read `$base[$key]` in **rvalue** position (ADR-0049 §7/S3).
    /// Never proven: resolves `base` to a `Fact` and `key` to a value, judging
    /// `offset.missing`/`offset.on-unsupported` **only in whitelisted read
    /// contexts** (assignment-RHS, return operands); elsewhere a silence carrier.
    OffsetRead { base: Box<ArgValue>, key: Box<ArgValue> },
    /// A string concatenation `$a . $b` (issue #59). Lowered **structurally**,
    /// not folded — operands commonly include a [`Self::Var`] whose value only
    /// the walk knows. Left-nested (`a . b . c` is `Concat(Concat(a, b), c)`),
    /// matching PHP associativity. Not itself proven — the LITERAL seam resolves
    /// it only when both operands' string cast is *total and
    /// environment-independent* (see `concat_cast`; `float` excluded). Since
    /// issue #627 the FACT seam (`eval_concat_fact`) answers the rest: a
    /// predicate set over `StrPreds`, or the `string` floor the operator
    /// guarantees. A compound `.=` lowers to [`Self::Other`].
    ///
    /// **An interpolated string is this node too** (issue #627): `"a $v"` is
    /// desugared concatenation and lowers to the same chain, seeded with `''` so
    /// that `"$v"` keeps the string cast `$v` alone would not have. A heredoc and
    /// a backtick string are not — see `lower_interpolation`.
    Concat(Box<ArgValue>, Box<ArgValue>),
    /// A bare **global-constant fetch** (`PREG_SET_ORDER`, `SOME_CONST`) in value
    /// position (issue #168), **unproven** like [`ArgValue::ClassConst`] — PHP
    /// resolves unqualified constants namespace-first; only the issue #29 shadow discipline may read it.
    GlobalConst(NameRef),
    /// A binary-operator expression in **value** position (issue #260), lowered
    /// structurally like [`Self::Concat`]/[`Self::Coalesce`] — not itself proven.
    /// Only [`ValueOp`]-representable operators reach here; others lower to [`Self::Other`].
    Binary { op: ValueOp, lhs: Box<ArgValue>, rhs: Box<ArgValue> },
    /// `isset(<operand>, …)` in **value** position (issue #579): `$b =
    /// isset($a['k']);`, `return isset($x);`, `f(isset($x))`.
    ///
    /// The condition side of this construct has had a representation since ADR-0062
    /// S4 ([`CondExpr::Isset`]) and issue #414 ([`CondExpr::IssetVar`]); the value
    /// side had none, so every read of an `isset` answered nothing — not even the
    /// `bool` PHP guarantees. `isset` is a construct, not a call, so no call seam
    /// could be asked for it either.
    ///
    /// **Total by construction, and that is the whole design.** `isset` evaluates
    /// to a `bool` whatever it tests, so an operand this vocabulary cannot spell
    /// must still arrive here as [`IssetOperand::Unmodelled`] rather than widen the
    /// expression to [`Self::Other`] — widening is exactly the defect. The
    /// operands are PHP's own conjunction (`isset($a, $b)` is `isset($a) &&
    /// isset($b)`), and the fact seam answers them as one.
    ///
    /// `empty(…)` is deliberately NOT lowered here: its verdict wants a truthiness
    /// reading of the operand's value stacked on the presence one, which is a
    /// question this carrier does not ask.
    Isset(Vec<IssetOperand>),
    /// A logical connective `&& || and or xor` in **value** position (issue #625):
    /// `$b = $x && $y;`, `return $a xor $b;`, `f($p || $q)`.
    ///
    /// **Total by construction, like [`Self::Isset`] and unlike [`Self::Binary`]'s
    /// `|`.** PHP has no operator overloading for the logical connectives — no
    /// extension can make `$a && $b` return anything but a `bool`, which is
    /// exactly why `bcmath-number.php` asserts `bool` for `Number || Number`
    /// while it asserts `BcMath\Number` for `Number + Number`. So an operand this
    /// vocabulary cannot spell arrives here as [`Self::Other`] rather than
    /// widening the expression: widening is the defect, since `Other` answers
    /// `unknown` for a value PHP guarantees.
    ///
    /// # Why this is its own variant rather than a `ValueOp`
    ///
    /// [`Self::Binary`] carries no spans because a comparison and a bitwise `|`
    /// evaluate **both** operands, always. `&&` and `||` do not: a decided left
    /// operand proves the right one never runs (ADR-0052 §6), and recording that
    /// needs the right operand's own extent — which is precisely why
    /// [`Self::Coalesce`] carries one. Reusing `Binary` would have meant either a
    /// span on every comparison that has no use for one, or a live false-positive
    /// class: before this variant, `$y = $x === 2 && f("bad");` reported inside a
    /// call PHP never makes, while the `if (…)` spelling of the same test was
    /// already silent. Excluded from [`Hash`] for the span, as `Coalesce` is.
    ///
    /// `&&`/`and` and `||`/`or` differ in precedence, not semantics, so they share
    /// a [`LogicalOp`]; the parser has already applied the precedence by the time
    /// the tree is shaped.
    ///
    /// `cond` is the same connective lowered as the `if` would lower it (operand spans
    /// included), the way [`Self::Ternary`] carries its guard: the value seam evaluates
    /// it as a condition, so the left operand narrows the right one and an existence
    /// guard in either folds (issue #1098). `lhs`/`rhs` stay the value-side reading.
    Logical {
        op: LogicalOp,
        lhs: Box<ArgValue>,
        rhs: Box<ArgValue>,
        rhs_span: Span,
        cond: Box<CondExpr>,
    },
    /// A logical negation `!<operand>` in **value** position (issue #625).
    ///
    /// Total for [`Self::Logical`]'s reason — `!` is a `bool` whatever it negates —
    /// so the operand may be [`Self::Other`] and the expression still answers.
    ///
    /// A dedicated variant rather than a general `Unary { op, operand }` sibling,
    /// because there is no unary family waiting to join it: `-`/`+` over a numeric
    /// literal already fold into [`Self::Int`]/[`Self::Float`] at lowering time,
    /// and `~` is arithmetic, which stays [`Self::Other`] under ADR-0028 §3. A
    /// carrier generalized over one member would claim a roster this vocabulary
    /// does not have — the discipline [`ValueOp::BitOr`] records from the other
    /// side.
    Not(Box<ArgValue>),
    /// A **value-position cast** `(int) $x`, `(string) f()`, `(array) [1]`
    /// (issue #626): the target the cast names, plus the expression it converts.
    ///
    /// **Total by construction, like [`Self::Isset`] and [`Self::Not`].** Every
    /// target this variant can carry is a conversion PHP performs for *any*
    /// operand it does not throw on, so an operand this vocabulary cannot spell
    /// arrives here as [`Self::Other`] rather than widening the whole expression
    /// — widening is the defect, since `Other` answers `unknown` for a value
    /// whose base PHP guarantees.
    ///
    /// # Which cast spellings reach here
    ///
    /// Mago lexes thirteen cast tokens; the mapping is the value lowering's and
    /// is **not** the one [`CastTarget`]'s `settype` spelling set gives — the two
    /// readers share the enum, not the vocabulary.
    /// `(int)`/`(integer)`, `(float)`/`(double)`, `(bool)`/`(boolean)`,
    /// `(string)`/`(binary)` and `(array)` carry a target; `(object)`,
    /// `(real)`, `(unset)` and `(void)` lower to [`Self::Other`] with the
    /// reasons recorded at the lowering.
    ///
    /// [`CastTarget::Null`] can never appear here: PHP has no `(null)` cast (it
    /// is a parse error at `PINNED_PHP` 8.5.9), and the `(unset)` cast that once
    /// meant it is refused outright. The variant exists for `settype($v,
    /// 'null')`, which this carrier shares an enum with and not a spelling set.
    Cast { target: CastTarget, operand: Box<ArgValue> },
    Other,
    /// `Class::CASE->value` / `->name` written directly on a class-constant fetch
    /// (issue #631); `prop` is one of those two spellings. Whether `class` is an
    /// enum declaring `CASE`, and what it backs, is the inference layer's question.
    EnumCaseProp { class: StaticClass, case: String, prop: String },
}

/// The **target of a cast**, whichever syntax named it — the column header of
/// the probed conversion grid (`php_cast_fact` in `steins-infer`).
///
/// Two readers construct it and they do not accept the same words. The
/// `settype($v, $t)` reader takes a **type string**: the spellings php-src
/// converts under are exactly `'int'`/`'integer'`, `'float'`/`'double'`,
/// `'string'`, `'bool'`/`'boolean'`, `'array'`, `'null'` and `'object'`,
/// matched case-insensitively, and nothing else writes anything at all
/// (`'real'`, `'binary'`, `' int'`, `'int '` and `''` each raise `ValueError:
/// settype(): Argument #2 ($type) must be a valid type`). The **cast-expression**
/// reader takes a token, and its set differs in both directions: `(binary)` is a
/// working string cast where `'binary'` is a `ValueError`, and there is no
/// `(null)` cast where `'null'` is a converting type string.
///
/// One converting `settype` spelling is deliberately **not** a variant here:
/// `'object'` writes a `stdClass`, which the four-layer value domain has no
/// member for (its object stratum lives in the heap store). It leaves the
/// caller's invalidation standing, exactly as the refused spellings do — and the
/// `(object)` cast lowers to [`ArgValue::Other`] for the same reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CastTarget {
    /// `(int)` / `(integer)`, or `settype`'s `'int'` / `'integer'`.
    Int,
    /// `(float)` / `(double)`, or `settype`'s `'float'` / `'double'`.
    Float,
    /// `(string)` / `(binary)`, or `settype`'s `'string'`.
    String,
    /// `(bool)` / `(boolean)`, or `settype`'s `'bool'` / `'boolean'`.
    Bool,
    /// `(array)`, or `settype`'s `'array'`.
    Array,
    /// `settype`'s `'null'` **only** — PHP has no `(null)` cast.
    Null,
}

impl CastTarget {
    /// The cast as written, for a rendered value expression. The canonical
    /// spelling stands for both where PHP has two, and [`Self::Null`] renders
    /// the `settype` type string it is only ever built from.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            CastTarget::Int => "(int)",
            CastTarget::Float => "(float)",
            CastTarget::String => "(string)",
            CastTarget::Bool => "(bool)",
            CastTarget::Array => "(array)",
            CastTarget::Null => "(null)",
        }
    }
}

/// The connective half of an [`ArgValue::Logical`] (issue #625).
///
/// Three members, not five: `&&` and `and` are one operator at two precedences,
/// as are `||` and `or`, and the parser resolves the precedence before this
/// lowering ever sees the tree. `xor` has only the low-precedence spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum LogicalOp {
    /// `&&` / `and` — short-circuits on a falsy left operand.
    And,
    /// `||` / `or` — short-circuits on a truthy left operand.
    Or,
    /// `xor` — never short-circuits; both operands are always evaluated.
    Xor,
}

impl LogicalOp {
    /// The operator as written, for a rendered value expression. The
    /// high-precedence spelling stands for both where PHP has two.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            LogicalOp::And => "&&",
            LogicalOp::Or => "||",
            LogicalOp::Xor => "xor",
        }
    }
}

/// One operand of a value-position [`ArgValue::Isset`] (issue #579).
///
/// Not [`CondExpr`] under another name, though the guard side spells the same two
/// shapes: this vocabulary is **total** over what `isset` may be written with,
/// because the value seam must answer every `isset` and the guard seam may
/// decline one. `CondExpr::Opaque`'s read set has no counterpart here for the
/// reason issue #414 gave [`CondExpr::IssetVar`] its own variant — `isset` is a
/// construct and cannot write what it tests, so there is nothing to forget.
#[derive(Debug, Clone, PartialEq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum IssetOperand {
    /// `isset($var)` — the question about a **binding** rather than a key.
    Var(String),
    /// `isset($var[<key>])` — depth exactly one, over a bare-variable base.
    ///
    /// The key is whatever the value IR spells it as, NOT the concrete literal the
    /// guard form requires: [`CondExpr::Isset`]'s literal-key restriction is
    /// ADR-0062 A-G4's tag-discrimination scope, while this operand is read
    /// through the offset family's own key resolution, which resolves a proven
    /// variable key and declines an unproven one.
    Offset { var: String, key: Box<ArgValue> },
    /// An operand this vocabulary does not spell — a property (`$o->p`), a static
    /// property, a deeper path (`$a['x']['y']`), a dynamic name. It contributes
    /// `Maybe` to the conjunction, which is what keeps the whole expression at the
    /// `bool` floor instead of `unknown`.
    Unmodelled,
}

impl IssetOperand {
    /// Render the operand as it appears in a diagnostic message.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            IssetOperand::Var(v) => format!("${v}"),
            IssetOperand::Offset { var, key } => format!("${var}[{}]", key.render()),
            IssetOperand::Unmodelled => "<expr>".to_owned(),
        }
    }
}

/// Identifies the target of an [`ArgValue::Closure`] (ADR-0033): an anonymous
/// closure/arrow's own [`Scope`] (by definition offset), or a named free
/// function. `captures` lists only names — snapshots taken at closure-creation time (PHP's by-value capture).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ClosureRef {
    /// A closure/arrow with its own scope at `def_offset` (matches
    /// [`ScopeOwner::Closure`]); `captures` are by-value captured names.
    Anonymous { def_offset: u32, captures: Vec<String> },
    /// A first-class callable of a named free function: `strtolower(...)`.
    FunctionName(NameRef),
    /// A **partial application** of a named free function (PHP 8.6, issue #1154):
    /// `f(1, ?, n: ?, ...)`. Only a function name lowers to one; a method, a static,
    /// a closure-variable or a string callee, and a spread argument, stay
    /// [`ArgValue::Other`], as does `f(...)` alone ([`Self::FunctionName`]).
    ///
    /// `slots` are the positional arguments in written order and `named` the named ones
    /// in written order, each a bound argument or a hole; `rest` is a trailing `...`.
    /// A shape PHP rejects at compile time (a positional after a named argument, a
    /// `...` that is not last) does not lower. [`NameRef::offset`] of `callee` is the
    /// callee's own position, so it names the creation site.
    Partial {
        callee: NameRef,
        slots: Vec<PartialSlot>,
        named: Vec<(String, PartialSlot)>,
        rest: bool,
    },
    /// A first-class callable of a method, `$o->m(...)`, or of a static one, `C::m(...)`
    /// (issue #1178): the [`Callee::Method`] or [`Callee::Static`] of the call written the
    /// same way. A receiver that is no variable, and a dynamic class or method name, stay
    /// [`ArgValue::Other`].
    Method(Box<Callee>),
}

/// One argument of a [`ClosureRef::Partial`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum PartialSlot {
    /// A hole, `?` or `name: ?`: the closure takes this argument in the call's place.
    Hole,
    /// A bound argument, evaluated once when the closure is created. The span is the
    /// value's.
    Bound(Arg),
}

/// A lowered array-literal key. `Auto` is an absent key, resolved to its next
/// integer position by [`normalize_array`]; `Int`/`Str` are already-normalized.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ArrayKey {
    /// An absent key — normalized to the next integer position.
    Auto,
    /// An integer key (already PHP-normalized: integer-like string keys, floats,
    /// and bools all fold to this).
    Int(i64),
    /// A string key that is not integer-like. A byte string (ADR-0080).
    Str(PhpStr),
    /// **A key the source does not spell as a literal** (issue #336): `[$k =>
    /// $v]`, `[f() => $v]`, `[FOO => $v]`. Previously such a key demoted the
    /// **whole** literal to [`ArgValue::Other`]; now the key expression is kept.
    /// Never normalized — [`normalize_array`] declines a literal containing one
    /// (an unknown key may be an integer, shifting every following `Auto`).
    Expr(Box<ArgValue>),
}

/// A fully PHP-normalized array key (no `Auto`): the runtime key an entry occupies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NormKey {
    Int(i64),
    Str(PhpStr),
}

impl NormKey {
    /// Render the key for a compact array message (`5`, `'foo'`).
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            NormKey::Int(i) => i.to_string(),
            NormKey::Str(s) => s.to_php_literal(),
        }
    }
}

/// Resolve array entries in order: next-int assignment for `Auto` keys,
/// **last-wins** for duplicates (PHP semantics, insertion-ordered). Stops at the
/// first key the source does not spell, since every entry after it has an
/// unknown position; [`normalize_array`] declines such a literal outright, and
/// only the cosmetic `render_array` reads the prefix.
///
/// `None` when an omitted key follows a `PHP_INT_MAX` key: PHP throws there
/// instead of appending, so the literal builds no array to resolve.
#[must_use]
fn normalize_entries(items: &[(ArrayKey, ArgValue)]) -> Option<Vec<(NormKey, ArgValue)>> {
    let entries = normalize_entry_refs(items)?;
    Some(entries.into_iter().map(|(k, v)| (k, v.clone())).collect())
}

/// [`normalize_entries`] borrowing each surviving value from `items`.
fn normalize_entry_refs(items: &[(ArrayKey, ArgValue)]) -> Option<Vec<(NormKey, &ArgValue)>> {
    let mut out: Vec<(NormKey, &ArgValue)> = Vec::with_capacity(items.len());
    // A literal's next key (ADR-0049 A22): one past the largest integer key seen
    // so far, explicit or auto (verified: `[5=>'a',5=>'b','c']` → 5, 6).
    let mut next_int = NextInt::new();
    for (k, v) in items {
        let key = match k {
            ArrayKey::Auto => {
                let i = next_int.next()?;
                next_int.observe(i);
                NormKey::Int(i)
            }
            ArrayKey::Expr(_) => return Some(out),
            ArrayKey::Int(i) => {
                next_int.observe(*i);
                NormKey::Int(*i)
            }
            ArrayKey::Str(s) => NormKey::Str(s.clone()),
        };
        // Last-wins: update in place if the key already occupies a slot.
        if let Some(slot) = out.iter_mut().find(|(ek, _)| *ek == key) {
            slot.1 = v;
        } else {
            out.push((key, v));
        }
    }
    Some(out)
}

/// Resolve an array literal's raw `(ArrayKey, value)` entries to their PHP
/// runtime key→value map. The answer is the same on every supported PHP minor
/// (ADR-0049 A22), so no version is asked for. Returns `None` for a key the
/// source does not spell (issue #336) and for an omitted key past a
/// `PHP_INT_MAX` key (PHP throws, so there is no array).
#[must_use]
pub fn normalize_array(items: &[(ArrayKey, ArgValue)]) -> Option<Vec<(NormKey, ArgValue)>> {
    // A key the source did not spell as a literal is unresolvable (issue #336):
    // it may be an integer or collide with a written key.
    if items.iter().any(|(k, _)| matches!(k, ArrayKey::Expr(_))) {
        return None;
    }
    normalize_entries(items)
}

/// [`normalize_array`] borrowing each surviving value from `items` rather than
/// copying it: the same keys, in the same order, the last-wins value of each.
/// A reader that walks a nested literal level by level copies no subtree, and
/// each value it reads is the one written in the tree.
#[must_use]
pub fn normalize_array_refs(items: &[(ArrayKey, ArgValue)]) -> Option<Vec<(NormKey, &ArgValue)>> {
    if items.iter().any(|(k, _)| matches!(k, ArrayKey::Expr(_))) {
        return None;
    }
    normalize_entry_refs(items)
}

/// The positional arguments a **spread operand** contributes, or `None` when the
/// operand does not name them (issue #616).
///
/// `...[1, 2, 3]` has provably three elements in a written order, so the spread
/// **is** the arguments it flattens to and a caller may read them positionally.
/// `...$args` does not: its cardinality is runtime-decided, and a rule that read
/// the written prefix as the whole list would answer about a different call.
/// Only [`ArgValue::Array`] — the array-literal lowering, whose keys are all
/// literal-or-absent and whose elements all lower (ADR-0001) — can answer; every
/// other operand declines.
///
/// # Unpacking semantics, measured at `PINNED_PHP` (8.5.9, `php -r`)
///
/// - **Integer keys are discarded**; the values become positional arguments in
///   *iteration* order, contiguous or not, ascending or not:
///   `f(...[2 => 'a', 0 => 'b'])` → `['a', 'b']`, `f(...[1 => 'a', 2 => 'b'])` →
///   `['a', 'b']`. So the flattened list is the normalized array's **values**,
///   and the keys matter only for the last-wins fold that decides which values
///   survive and in what order.
/// - **String keys are named arguments** (legal since PHP 8.1):
///   `named(...['y' => 2])` binds `$y`, leaving `$x` at its default. This
///   function therefore **declines** a literal carrying one — [`ArgValue::Call`]
///   has no named-argument slot at all, so flattening it positionally would bind
///   the wrong parameters. Named arguments keep their existing refusal.
/// - A positional entry **after** a string-keyed one inside one spread is a
///   runtime `Error` ("Cannot use positional argument after named argument
///   during unpacking"); declining on any string key covers that too.
/// - Key normalization is PHP's own, so `...[true => 1]` and `...["1" => 1]`
///   both spread positionally — [`ArrayKey`] already folds them to `Int`.
///
/// Shaped for reuse at the **array-literal** seam (`[1, 2, ...[3, 4, 5], 6]`),
/// which flattens the same operand into an enclosing literal's entries rather
/// than into an argument list; that seam is a separate slice and is not wired up
/// here.
#[must_use]
pub fn flatten_spread_operand(operand: &ArgValue) -> Option<Vec<ArgValue>> {
    let ArgValue::Array(items) = operand else { return None };
    let normalized = normalize_array(items)?;
    if normalized.iter().any(|(k, _)| matches!(k, NormKey::Str(_))) {
        return None;
    }
    Some(normalized.into_iter().map(|(_, v)| v).collect())
}

// ---------------------------------------------------------------------------
// `array.duplicate-key` (ADR-0078, issue #187): duplicate literal array keys.
// Purely syntactic — no inference, no value evaluation — so [`ArrayLiteralSite`]
// is collected file-wide (like [`ForeachSite`]) rather than riding the
// [`ArgValue::Array`] lowering, which bails the WHOLE literal to `Other` on one
// bad value. Keys alone matter: `[1 => 'a', 1 => $x]` still has a provable duplicate.
// ---------------------------------------------------------------------------

/// One element of a literal array expression, reduced to what
/// [`duplicate_array_keys`] needs (issue #187): resolved key + own span.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ArrayLiteralElement {
    /// `Some(ArrayKey::Auto)` for a bare `value` element; `Some(Int/Str)` for an
    /// explicit key the fold gate resolves (PHP's own coercion: `1`/`'1'`/`1.7`/
    /// `true` → `Int(1)`, `null` → `Str("")`); `None` for an unpinnable key
    /// (variable, call, nested expr), a `...$spread`, or a `list()` hole.
    pub key: Option<ArrayKey>,
    /// The element's own span (`key => value`, or the bare value) — where a
    /// duplicate-key finding naming this element is positioned.
    pub span: Span,
}

/// One literal array expression (`[...]`/`array(...)`), elements in source
/// order — the evidence `array.duplicate-key` needs (issue #187).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ArrayLiteralSite {
    pub elements: Vec<ArrayLiteralElement>,
}

/// One shadowed-then-overwritten pair `array.duplicate-key` reports (issue
/// #187): `shadowed_span`/`winner_span` are the earlier/later element, `key` the shared [`NormKey`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DuplicateArrayKey {
    pub key: NormKey,
    pub winner_span: Span,
    pub shadowed_span: Span,
}

/// Scan one [`ArrayLiteralSite`]'s elements for PHP-key-equal duplicates
/// (issue #187, `array.duplicate-key`), reusing [`normalize_array`]'s key
/// coercion. Pairing is **adjacent** (each later occurrence reported against
/// the nearest earlier one, matching PHP's in-place overwrite). An unpinnable
/// key (variable, call, spread, destructuring hole) skips itself and every
/// `Auto` element after it — silence, not a guess. So does an `Auto` element
/// past a `PHP_INT_MAX` key: PHP throws there rather than overwrite, so it
/// shadows nothing. Keys compare as **byte strings** (ADR-0080): four distinct
/// invalid-UTF-8 bytes are four distinct keys, unlike pre-[`PhpStr`].
#[must_use]
pub fn duplicate_array_keys(site: &ArrayLiteralSite) -> Vec<DuplicateArrayKey> {
    let mut next_int = NextInt::new();
    let mut poisoned = false;
    let mut last_seen: HashMap<NormKey, Span> = HashMap::new();
    let mut out = Vec::new();

    for el in &site.elements {
        let resolved = match &el.key {
            // A missing key (`list()` hole) and an UNKNOWN key (issue #336)
            // poison the auto chain the same way — neither resolves a position.
            None | Some(ArrayKey::Expr(_)) => {
                poisoned = true;
                None
            }
            Some(ArrayKey::Int(i)) => {
                next_int.observe(*i);
                Some(NormKey::Int(*i))
            }
            Some(ArrayKey::Str(s)) => Some(NormKey::Str(s.clone())),
            Some(ArrayKey::Auto) if poisoned => None,
            Some(ArrayKey::Auto) => {
                let key = next_int.next();
                match key {
                    Some(i) => next_int.observe(i),
                    // PHP throws past `PHP_INT_MAX`, which leaves no later
                    // `Auto` a position either.
                    None => poisoned = true,
                }
                key.map(NormKey::Int)
            }
        };
        let Some(key) = resolved else { continue };
        if let Some(shadowed_span) = last_seen.insert(key.clone(), el.span) {
            out.push(DuplicateArrayKey { key, winner_span: el.span, shadowed_span });
        }
    }
    out
}

impl Eq for ArgValue {}

impl std::hash::Hash for ArgValue {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        core::mem::discriminant(self).hash(state);
        match self {
            ArgValue::Int(v) => v.hash(state),
            ArgValue::Float(v) => v.to_bits().hash(state),
            ArgValue::Str(v) => v.hash(state),
            ArgValue::Bool(v) => v.hash(state),
            ArgValue::Var(v) => v.hash(state),
            ArgValue::Call(name, args) => {
                name.hash(state);
                args.hash(state);
            }
            // The receiver, method and arguments all denote; the spans a nested
            // `Ternary`/`Coalesce` argument carries do not, and the arm below
            // excludes them by delegating to this very impl (issue #386).
            ArgValue::MethodCall { callee, args, named } => {
                callee.hash(state);
                args.hash(state);
                named.hash(state);
            }
            ArgValue::New(name, args, named) => {
                name.hash(state);
                args.hash(state);
                named.hash(state);
            }
            ArgValue::Array(items) => items.hash(state),
            // The arm spans are position, not denotation — excluded (a narrower
            // hash than `PartialEq` is always sound).
            ArgValue::Ternary { cond, then_val, else_val, .. } => {
                cond.hash(state);
                then_val.hash(state);
                else_val.hash(state);
            }
            ArgValue::Closure(r) => r.hash(state),
            ArgValue::PropFetch { var, prop } => {
                var.hash(state);
                prop.hash(state);
            }
            ArgValue::Clone(v) => v.hash(state),
            ArgValue::Coalesce(l, r, _) => {
                l.hash(state);
                r.hash(state);
            }
            ArgValue::OffsetRead { base, key } => {
                base.hash(state);
                key.hash(state);
            }
            ArgValue::Concat(l, r) => {
                l.hash(state);
                r.hash(state);
            }
            ArgValue::Binary { op, lhs, rhs } => {
                op.hash(state);
                lhs.hash(state);
                rhs.hash(state);
            }
            ArgValue::ClassConst(class, name) => {
                class.hash(state);
                name.hash(state);
            }
            ArgValue::EnumCase(class, case) => {
                class.hash(state);
                case.hash(state);
            }
            ArgValue::GlobalConst(r) => r.hash(state),
            ArgValue::EnumCaseProp { class, case, prop } => {
                class.hash(state);
                case.hash(state);
                prop.hash(state);
            }
            ArgValue::Isset(ops) => ops.hash(state),
            // The right operand's extent is excluded, as `Coalesce`'s is: it
            // records where a short-circuited operand sits, not what the value is.
            ArgValue::Logical { op, lhs, rhs, rhs_span: _, cond } => {
                op.hash(state);
                lhs.hash(state);
                rhs.hash(state);
                cond.hash(state);
            }
            ArgValue::Not(v) => v.hash(state),
            ArgValue::Cast { target, operand } => {
                target.hash(state);
                operand.hash(state);
            }
            ArgValue::Null | ArgValue::Other => {}
        }
    }
}

impl ArgValue {
    /// Whether this is a concrete literal (`Int`/`Float`/`Str`/`Bool`/`Null`) —
    /// i.e. a self-evident, already-proven value.
    #[must_use]
    pub const fn is_literal(&self) -> bool {
        matches!(
            self,
            ArgValue::Int(_)
                | ArgValue::Float(_)
                | ArgValue::Str(_)
                | ArgValue::Bool(_)
                | ArgValue::Null
        )
    }

    /// Whether this is a **self-evident value**: a scalar literal, or an array
    /// literal whose every element is itself self-evident (recursively) —
    /// extends [`Self::is_literal`] for guard narrowing ([`CondOperand::Literal`])
    /// and the fold seam (ADR-0028). A `Var`/call/offset-read element anywhere
    /// widens the whole array rather than folding it (issue #39, ADR-0002 zero-FP).
    #[must_use]
    pub fn is_concrete_value(&self) -> bool {
        match self {
            ArgValue::Array(items) => items.iter().all(|(_, v)| v.is_concrete_value()),
            v => v.is_literal(),
        }
    }

    /// Render the value as it should appear in a diagnostic message.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            ArgValue::Int(v) => v.to_string(),
            // PHP's own spelling, one renderer for every surface: `5.0`, `1.0E+17`,
            // `1.7976931348623157E+308`, `INF` (ADR-0094 §3.1 carries those values).
            ArgValue::Float(v) => steins_domain::php_float_repr(*v),
            ArgValue::Str(v) => v.render_with('"'),
            ArgValue::Bool(v) => v.to_string(),
            ArgValue::Null => "null".to_owned(),
            ArgValue::Var(v) => format!("${v}"),
            ArgValue::Call(name, _) => format!("{name}()"),
            // `$b->m()` / `$b?->m()` / `(new C())->m()` / `Foo::m()` / `$f()`. A callable
            // written in place has no short spelling.
            ArgValue::MethodCall { callee, .. } => match callee {
                Callee::Method { receiver, method, nullsafe } => {
                    let arrow = if *nullsafe { "?->" } else { "->" };
                    format!("{}{arrow}{method}()", receiver.render())
                }
                Callee::Static { class, method } => format!("{}::{method}()", class.render()),
                Callee::DynamicVar(v) => format!("${v}()"),
                _ => "<expr>".to_owned(),
            },
            ArgValue::New(name, _, _) => format!("new {}()", name.simple()),
            ArgValue::Array(items) => render_array(items),
            ArgValue::Ternary { then_val, else_val, .. } => {
                format!("(… ? {} : {})", then_val.render(), else_val.render())
            }
            ArgValue::Closure(ClosureRef::FunctionName(n)) => format!("{}(...)", n.simple()),
            ArgValue::Closure(ClosureRef::Anonymous { .. }) => "Closure".to_owned(),
            // Rendered as the `Other` they lowered to before issues #1154 and #1178.
            ArgValue::Closure(ClosureRef::Partial { .. } | ClosureRef::Method(_)) => {
                "<expr>".to_owned()
            }
            ArgValue::PropFetch { var, prop } => format!("${var}->{prop}"),
            ArgValue::Clone(v) => format!("clone ${v}"),
            ArgValue::Coalesce(l, r, _) => format!("({} ?? {})", l.render(), r.render()),
            ArgValue::Concat(l, r) => format!("({} . {})", l.render(), r.render()),
            ArgValue::Binary { op, lhs, rhs } => {
                format!("({} {} {})", lhs.render(), op.symbol(), rhs.render())
            }
            ArgValue::Logical { op, lhs, rhs, .. } => {
                format!("({} {} {})", lhs.render(), op.symbol(), rhs.render())
            }
            ArgValue::Not(v) => format!("!{}", v.render()),
            ArgValue::Cast { target, operand } => {
                format!("{} {}", target.symbol(), operand.render())
            }
            ArgValue::OffsetRead { base, key } => format!("{}[{}]", base.render(), key.render()),
            ArgValue::ClassConst(class, name) => format!("{}::{name}", class.render()),
            ArgValue::EnumCase(class, case) => format!("{class}::{case}"),
            ArgValue::EnumCaseProp { class, case, prop } => {
                format!("{}::{case}->{prop}", class.render())
            }
            ArgValue::GlobalConst(r) => r.raw.clone(),
            ArgValue::Isset(ops) => {
                let parts: Vec<String> = ops.iter().map(IssetOperand::render).collect();
                format!("isset({})", parts.join(", "))
            }
            ArgValue::Other => "<expr>".to_owned(),
        }
    }
}

/// Render an array literal compactly for a diagnostic message: `['a', 'b']`,
/// `['k' => 1]`, list-shaped arrays without keys, truncating with `…` after the
/// first five entries.
fn render_array(items: &[(ArrayKey, ArgValue)]) -> String {
    let Some(normalized) = normalize_entries(items) else {
        // An omitted key past `PHP_INT_MAX` makes PHP throw, so the literal
        // builds no array to normalize; it renders as written.
        return join_array_parts(items.iter().map(|(k, v)| match k {
            ArrayKey::Auto => render_array_value(v),
            ArrayKey::Int(i) => format!("{i} => {}", render_array_value(v)),
            ArrayKey::Str(s) => format!("{} => {}", s.to_php_literal(), render_array_value(v)),
            ArrayKey::Expr(e) => format!("{} => {}", render_array_value(e), render_array_value(v)),
        }));
    };
    // A pure list (keys exactly 0..n-1) renders without keys.
    let is_list = normalized
        .iter()
        .enumerate()
        .all(|(i, (k, _))| matches!(k, NormKey::Int(n) if *n == i as i64));
    join_array_parts(normalized.iter().map(|(k, v)| {
        if is_list {
            render_array_value(v)
        } else {
            format!("{} => {}", k.render(), render_array_value(v))
        }
    }))
}

/// `[a, b]` over already-rendered entries, truncating with `…` after the first five.
fn join_array_parts(parts: impl ExactSizeIterator<Item = String>) -> String {
    let more = parts.len() > 5;
    let mut shown: Vec<String> = parts.take(5).collect();
    if more {
        shown.push("…".to_owned());
    }
    format!("[{}]", shown.join(", "))
}

/// Render an array element in PHP-literal style (single-quoted strings, so a
/// rendered array reads like source); non-strings defer to [`ArgValue::render`].
fn render_array_value(v: &ArgValue) -> String {
    match v {
        ArgValue::Str(s) => s.to_php_literal(),
        other => other.render(),
    }
}

/// A single positional call argument.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Arg {
    pub value: ArgValue,
    pub span: Span,
}

/// A **named argument** (`name: <expr>`) at a call site (ADR-0049 §6 arity).
/// The arity check needs only the bound parameter *name* (case-sensitive match);
/// the phpdoc declared-contract lane also binds the argument's **value**. Makes
/// the call non-[`CallExpr::positional_only`]; positional args stay in [`CallExpr::args`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct NamedArg {
    /// Parameter name bound, without the leading `$` (e.g. `b` in `f(b: 2)`).
    /// PHP compares **case-sensitively** here (`f(A: 1)` on `function f($a)` is fatal).
    pub name: String,
    /// Lowered value bound to the parameter (`2` in `f(b: 2)`) — the
    /// declared-contract lane judges it against the target's `@param` envelope.
    pub value: ArgValue,
    pub span: Span,
}

/// What a [`CallExpr`] is called *on* — the receiver dimension class-world
/// resolution dispatches on (ADR-0001); resolvability depends on receiver exactness (`steins-infer`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Callee {
    /// `f(args...)` — a statically-named function (the last, unqualified name).
    Function(String),
    /// `$recv->m(args...)` / `$recv?->m(args...)` — instance-method call.
    /// `nullsafe` is `true` for `?->` (call on `null` short-circuits), so
    /// `call.on-null` must never fire on it.
    Method { receiver: Receiver, method: String, nullsafe: bool },
    /// `Class::m(args...)` — a static (scope-resolution `::`) call.
    Static { class: StaticClass, method: String },
    /// `new Class(args...)` — a constructor call (`args` are the ctor args).
    /// `class` is the class reference as written (resolved to an FQN at use).
    Construct { class: NameRef },
    /// `$fn(args...)` — call through a bare local variable (ADR-0033). Variable
    /// name retained (no `$`) so the propagation walk can resolve it against the
    /// env (closure fact descends into scope, `Singleton(Str)` resolves as a
    /// function name); unresolved stays honestly opaque.
    DynamicVar(String),
    /// A receiver or method name the lowering cannot represent (dynamic method
    /// name, `$obj[...]->m()`, `$var::m()`, `$arr['x']()`, …). Never resolves.
    Dynamic,
    /// A callable written where it is called, in value position (issue #633):
    /// `takes((fn () => 1)())`, `takes([$o, 'm']())`. In [`ArgValue::MethodCall`] alone; a
    /// [`CallExpr`] is [`Self::Dynamic`] there and holds it in [`CallExpr::dynamic_callee`].
    InPlace(Box<ArgValue>),
}

/// Object an instance-method call dispatches on, restricted to forms resolution can reason about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Receiver {
    /// `$this->m()` — inside a class body.
    This,
    /// `$var->m()` — resolvable only when the environment knows `$var`'s exact
    /// class (`$var = new Foo();`).
    Var(String),
    /// `(new Foo(...))->m()` — an exact-class receiver (runtime class is the
    /// referenced class, resolved to an FQN project-wide), carrying the
    /// constructor's own positional and named arguments (issue #386): the
    /// receiver object is minted here, so the constructor summary and the
    /// generic carry the arguments prove are readable at this call — the half
    /// issue #374 measured missing and ADR-0057 C7 deferred to the value IR.
    New { class: NameRef, args: Vec<ArgValue>, named: Vec<NamedArg> },
    /// `$var->prop->m()` — a **depth-1** property-fetch receiver (ADR-0052 §7).
    /// Receiver object is whatever the heap says `$var->prop` holds; only a bare
    /// variable object and static property identifier are represented (a deeper
    /// chain or dynamic name lowers to [`Callee::Dynamic`]). Method target is
    /// **not** resolved from it — every resolution path treats it like `Dynamic`,
    /// while `call.on-null` reads the heap property fact.
    Prop { var: String, prop: String },
}

impl Receiver {
    /// Render the receiver for a diagnostic message — the source spelling as far
    /// as the vocabulary keeps it (a `new`'s arguments are not re-rendered).
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Receiver::This => "$this".to_owned(),
            Receiver::Var(v) => format!("${v}"),
            Receiver::New { class, .. } => format!("(new {}())", class.simple()),
            Receiver::Prop { var, prop } => format!("${var}->{prop}"),
        }
    }
}

/// The class portion of a static `Class::m()` call, as written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum StaticClass {
    /// Explicit class reference (`Foo::m()`/`Sub\Foo::m()`) — exact, FQN-resolved.
    Named(NameRef),
    /// `self::m()` — the lexical class, resolved under the final/private guard.
    SelfKw,
    /// `static::m()` — late static binding, always unknown (LSB).
    Static,
    /// `parent::m()` — the parent chain, exact.
    Parent,
}

impl StaticClass {
    /// Render the class portion for a diagnostic (simple name for an explicit reference, else the keyword).
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            StaticClass::Named(r) => r.simple().to_owned(),
            StaticClass::SelfKw => "self".to_owned(),
            StaticClass::Static => "static".to_owned(),
            StaticClass::Parent => "parent".to_owned(),
        }
    }
}

/// A function-call (or method / static / constructor call) expression.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct CallExpr {
    /// Simple callee name, if statically-known **function** identifier; `None`
    /// for dynamic/method/static/constructor calls. Full receiver is [`Self::receiver`].
    pub callee: Option<String>,
    /// Full function reference (raw + qualification) when callee is a
    /// statically-known function, for project-wide resolution; `None` otherwise.
    pub callee_ref: Option<NameRef>,
    /// The receiver dimension (function/method/static/constructor). For a plain
    /// function call, [`Callee::Function`] with the same name as [`Self::callee`].
    pub receiver: Callee,
    /// **Positional** arguments in source order (a general spread `...$x`
    /// excluded — see [`Self::has_spread`]; a **literal** spread `...[1, 2]`
    /// flattened in at its written position, issue #616, each element carrying
    /// the operand's span). Full list when [`Self::positional_only`]; else the
    /// positional prefix of a mixed call (`f(1, b: 2)` → `args=[1]`, `named_args=[b]`).
    pub args: Vec<Arg>,
    /// **Named** arguments (`name: <expr>`) in source order (ADR-0049 §6 arity);
    /// empty for a purely positional call, populated so arity can bind named args regardless.
    pub named_args: Vec<NamedArg>,
    /// `true` when the call carries argument unpacking **whose cardinality is
    /// not proven** (`...$args`, `...f()`) — a runtime count, so arity stays
    /// silent. Also set for **non-canonical** order (a positional after a named
    /// or unpacked argument — a compile error).
    ///
    /// Sharpened by issue #616 rather than redefined: a spread of an array
    /// literal ([`flatten_spread_operand`]) leaves a provably complete positional
    /// list in [`Self::args`] and so does **not** raise this flag, which is
    /// exactly what every reader already asks it — "may I trust this argument
    /// count?". A general spread still raises it.
    pub has_spread: bool,
    /// `false` if the call used a named or spread argument; existing checks
    /// skip such calls — equivalent to `named_args.is_empty() && !has_spread`,
    /// except the **first-class-callable** shape (`f(...)`), arg-less
    /// non-positional and never a call for arity purposes.
    pub positional_only: bool,
    pub span: Span,
    /// **Guard reading of each positional argument**, index-parallel with
    /// [`Self::args`] — `Some` only where the argument is a condition the
    /// [`CondExpr`] vocabulary models (`isset(…)`, `empty(…)`, `!`/`&&`/`||`
    /// compositions, a constant-key comparison, a named call). [`ArgValue`]
    /// can't express `isset($d['a'])` as a value, but a userland assertion
    /// helper called on it is a guard the ADR-0058 tag lane consumes the same
    /// way — populated purely syntactically. Empty in the common case
    /// (allocates nothing); index via [`Self::arg_cond`] (short vector = all-`None`).
    pub arg_conds: Vec<Option<CondExpr>>,
    /// The callee of a [`Callee::Dynamic`] call when it is itself a callable value written in
    /// place: a closure, `add(...)(1)` or `$o->m(...)(1)` ([`ArgValue::Closure`]), a string
    /// `'add'(1)` ([`ArgValue::Str`]) or an array `[$o, 'm'](1)` ([`ArgValue::Array`]). `None`
    /// for every other call and every other dynamic callee. The receiver stays
    /// [`Callee::Dynamic`], so each reader that treats it as opaque still does.
    pub dynamic_callee: Option<ArgValue>,
    /// The receiver of a member call [`Self::receiver`] leaves [`Callee::Dynamic`] because
    /// it is itself a call (ADR-0109 §5, issue #945). Filled on the calls of
    /// [`Scope::method_calls`] and on the call a pipe is ([`ReadSet::calls`]), nowhere else;
    /// the effect, purity and throw lanes do not read it.
    pub receiver_call: Option<Box<ReceiverCall>>,
}

impl CallExpr {
    /// Guard reading of the positional argument at `pos` (see [`Self::arg_conds`]).
    /// `None` if not a modelled condition, out of range, or the call has no guard readings.
    #[must_use]
    pub fn arg_cond(&self, pos: usize) -> Option<&CondExpr> {
        self.arg_conds.get(pos)?.as_ref()
    }
}

/// The reserved local [`ReceiverCall::bind`] assigns. A NUL never appears in a variable name
/// the source spells, so it collides with none.
pub const RECEIVER_SLOT: &str = "\0receiver";

/// `e` in `e->m(…)` where `e` is a call: the assignment that would bind it, and what `m` is
/// called with (ADR-0109 §5). Which calls have one is tabled on `lower_receiver`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReceiverCall {
    /// The span of `e`, the call.
    pub span: Span,
    /// Where `e` is `d->n(…)` with `d` a call too, the span of `d`: the assignment then calls
    /// `n` on [`RECEIVER_SLOT`], which must hold `d` first (the record of the call at `span`).
    pub under: Option<Span>,
    pub method: String,
    /// The `?->` form.
    pub nullsafe: bool,
    /// Whether the statement runs code before `e` is entered, in what it writes left of `e` or
    /// in `e`'s arguments (past [`Self::under`], where there is one): code that may have
    /// written what `e` reads.
    pub after_code: bool,
    /// What `$slot = e;` holds beside the call, which the scope or the tree already keeps:
    /// the fields of [`Stmt`] of the same names.
    pub(crate) extent: Span,
    pub(crate) value: ArgValue,
    pub(crate) invalidated: Vec<InvalidatedVar>,
    pub(crate) runs: Runs,
    pub(crate) uses: Option<Box<LocalUses>>,
    pub(crate) unspelled: Option<Vec<String>>,
    pub(crate) writes_through: Option<Vec<String>>,
    pub(crate) has_terminator: bool,
    pub(crate) inner_exit: bool,
    pub(crate) suspends: bool,
}

impl ReceiverCall {
    /// `$slot = e;`, a [`StmtKind::Assign`]. `call` is `e`: the lowered call at
    /// [`Self::span`], made on the slot where there is a [`Self::under`].
    #[must_use]
    pub fn bind(&self, call: CallExpr) -> Stmt {
        let kind = StmtKind::Assign {
            var: RECEIVER_SLOT.to_owned(),
            value: self.value.clone(),
            span: self.span,
            call: Some(call),
        };
        Stmt {
            span: self.extent,
            runs: self.runs.clone(),
            uses: self.uses.clone(),
            unspelled: self.unspelled.clone().map(Box::new),
            writes_through: self.writes_through.clone().map(Box::new),
            has_terminator: self.has_terminator,
            inner_exit: self.inner_exit,
            suspends: self.suspends,
            ..Stmt::lowered(kind, self.invalidated.clone())
        }
    }
}

/// A comparison operator in a lowered [`CondExpr`] (ADR-0031).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CmpOp {
    /// `===` — strict identity.
    Identical,
    /// `!==` — strict non-identity.
    NotIdentical,
    /// `==` — loose equality (empirically-tabled coercion).
    Loose,
    /// `!=` / `<>` — loose inequality.
    NotLoose,
    /// `<` — less-than (ordering); used for int-range guard refinement
    /// (ADR-0031), decided only for concrete numeric operands, else `Maybe`.
    Lt,
    /// `<=` — less-than-or-equal.
    Le,
    /// `>` — greater-than.
    Gt,
    /// `>=` — greater-than-or-equal.
    Ge,
}

impl CmpOp {
    /// The operator as written, for a rendered value expression.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            CmpOp::Identical => "===",
            CmpOp::NotIdentical => "!==",
            CmpOp::Loose => "==",
            CmpOp::NotLoose => "!=",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
        }
    }
}

/// The operator half of an [`ArgValue::Binary`] — a binary operator carried in
/// **value** position (issue #260), same operator as [`CondExpr::Cmp`]'s guard
/// form (`$b = $x > 3;` vs `if ($x > 3)`); unrepresentable operators stay [`ArgValue::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ValueOp {
    /// A comparison `=== !== == != < <= > >=`. Its value is a `bool`.
    Cmp(CmpOp),
    /// A bitwise or `|` (issue #615): a **flag combination**, `FILTER_A |
    /// FILTER_B`. Carried structurally like the rest of this enum, and — unlike
    /// [`Self::Cmp`] — it reaches **no** fact seam of its own.
    ///
    /// That asymmetry is deliberate, and it is why this variant exists rather
    /// than a total `|` evaluator. `eval_binary_fact` is total for a comparison:
    /// every caller binds its answer unconditionally, because a comparison is a
    /// `bool` whatever its operands are. A bitwise `|` has no such floor —
    /// `int|int` is an `int`, `string|string` is a `string`, and PHP's own GMP
    /// extension overloads the operator to return a **GMP object**, so even
    /// `int|string` would be an unsound claim. So the comparison seam keeps its
    /// totality (its callers match [`Self::Cmp`] and take a [`CmpOp`]), and this
    /// variant is read only where a rule can say what the combination means:
    /// `filter_var`'s flags roster, which resolves by constant NAME and never
    /// needs a value at all.
    BitOr,
    /// A three-way comparison `<=>` (issue #625). Its value is always `-1`, `0`
    /// or `1` — for **every** operand pairing, arrays and objects included, as
    /// `PINNED_PHP` 8.5.9 measures: `[1,2] <=> [1,3]` is `-1`, `new stdClass <=>
    /// new stdClass` is `0`, `[1,2] <=> [1,2,3]` is `-1`. So it has a total floor
    /// the way [`Self::Cmp`] does, one layer up from `bool`.
    ///
    /// It is a [`ValueOp`] rather than a variant of its own because a `<=>`
    /// evaluates both operands unconditionally, exactly as a comparison does —
    /// the property that let [`ArgValue::Binary`] stay span-free (see
    /// [`ArgValue::Logical`] for the other side of that line).
    ///
    /// **It is never decided by subtracting its operands.** The spaceship's answer
    /// is pinned to `-1|0|1` without arithmetic, and reaching for `$a - $b` would
    /// walk straight into ADR-0028 §3's engine-int-width trap, which is issue
    /// #260's sidecar-operator arm and not this one.
    Spaceship,
}

impl ValueOp {
    /// The operator as written, for a rendered value expression.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            ValueOp::Cmp(op) => op.symbol(),
            ValueOp::BitOr => "|",
            ValueOp::Spaceship => "<=>",
        }
    }
}

/// A lowered operand of a [`CondExpr`] comparison (ADR-0031): a bare local
/// variable, a concrete literal value, or anything the lowering can't represent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CondOperand {
    /// `$name` — a bare local variable (name without the `$`).
    Var(String),
    /// A literal value (`5`, `null`, `"x"`, `true`); non-literal exprs lower to [`Self::Other`].
    Literal(ArgValue),
    /// `$var[<literal>]` — constant-key projection, depth one (ADR-0062 A-G4).
    /// Lets a tagged-union guard subtract array arms by `admits`; only shape-narrowing reads it.
    Offset { var: String, key: Box<ArgValue> },
    /// A bare global-constant fetch (`PHP_VERSION_ID`, `SOME_CONST`), carried as written
    /// (issue #29) so the version-guard fold can resolve it against the target range.
    Const(NameRef),
    /// A class-constant / enum-case fetch `Class::NAME` (issue #429), carried as
    /// written — the [`Self::Const`] shape one scope in. **Unproven**, exactly as
    /// [`ArgValue::ClassConst`] is: inference resolves it against the class index,
    /// and only the enum-case resolution is consumed today (identity narrowing over
    /// the finite case domain). Nothing folds it to a verdict, so a comparison
    /// against one still evaluates `Maybe`.
    ClassConst(StaticClass, String),
    /// Anything else (call, property fetch, arithmetic sub-expression, …) — unrepresentable
    /// for the verdict but never opaque about its effects: under-modeling once let a stale
    /// `$m = []` survive `preg_match($re,$s,$m)===1` as a false `list{}` (issue #158).
    Other {
        /// The call this operand **is**, when statically-resolvable (same recognition as
        /// [`CondExpr::Call`]). `None` for a dynamic callee or one that merely contains a
        /// call (`f($x) + 1`) — that case's invalidation lands through `invalidates`.
        call: Option<Box<CallExpr>>,
        /// Variables a write inside this operand may have rebound (the invalidation set) —
        /// empty unless the subtree contains a writer. `$o->p === $s` writes nothing;
        /// `f($o->p) === $s` may write both.
        invalidates: Vec<String>,
        /// ADR-0070 by-value evidence for `invalidates`, in [`Stmt::invalidated`]'s shape —
        /// a fact the callee provably can't reach survives the comparison. Empty for a
        /// non-call writer (`OperandWriters::Any`), so `f($y)+($y=1)` keeps the blanket drop.
        sites: Vec<InvalidatedVar>,
        /// Variables an assignment or an increment inside this operand **rebinds** —
        /// the targets as written, a subset of `invalidates` (issue #654). `($x = f())
        /// !== null` writes `$x`; `f($x) !== null` writes nothing here, whatever `f`
        /// declares. A later conjunct's write is what makes an earlier conjunct's
        /// refinement stale, and `invalidates` alone cannot say which of its names a
        /// write reached and which were only read.
        writes: Vec<String>,
        /// Every bare variable the operand reads (`get_debug_type($x)`, `$x ?? 1`,
        /// `$x?->p`) — what a test of it is a test of, so a branch the walk cannot
        /// decide over a proven `$x` forgets `$x` (ADR-0043's 2026-10-11 amendment).
        reads: Vec<String>,
        /// The property this operand **is**, `(var, name)`, when it is a read
        /// `$var->name` that [`ArgValue::PropFetch`] represents (issue #1159), so a
        /// guard over a property the walk holds a proven value for is decided as a
        /// guard over a variable is. `None` for every other operand. A read, not a
        /// writer: the invalidation fields above stay empty for it.
        prop: Option<(String, String)>,
    },
}

/// The source extent of a `&&`/`||` right operand, carried on [`CondExpr::And`] and
/// [`CondExpr::Or`] so a proven short-circuit can record exactly the region PHP never
/// evaluates as dead, whatever it holds (a call, a class reference, a constant fetch)
/// — a [`CondExpr`] is a lowered form, not a CST node, and has no extent of its own.
///
/// Position, not denotation: excluded from [`Hash`], as the arm spans of
/// [`ArgValue::Ternary`] are (a narrower hash than `PartialEq` is always sound).
/// [`Self::NONE`] — the empty extent, which contains no byte — is what a connective
/// the lowering synthesizes (a multi-argument `isset`, an `empty()` desugaring) carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct OperandSpan(pub Span);

impl OperandSpan {
    /// The empty extent: nothing is recorded dead for it.
    pub const NONE: Self = Self(Span { start: 0, end: 0 });

    /// Whether this is the empty extent ([`Self::NONE`] or any other zero-width one).
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0.start >= self.0.end
    }
}

impl std::hash::Hash for OperandSpan {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

/// A small lowered condition language (ADR-0031); the trace evaluator walks it against the
/// env to a `Certainty` (yes/no/maybe). Unrecognized conditions become [`CondExpr::Opaque`],
/// carrying the read variables so the walk can forget them on the excluded path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CondExpr {
    /// `lhs <op> rhs` — a comparison (`===`/`!==`/`==`/`!=`).
    Cmp { op: CmpOp, lhs: CondOperand, rhs: CondOperand },
    /// A bare truthiness test (`if ($x)`, `if (foo())`).
    Truthy(CondOperand),
    /// `operand instanceof Class` — `class_ref` is the class as written (resolved
    /// project-wide at evaluation time).
    Instanceof { operand: CondOperand, class_ref: NameRef },
    /// `!cond`.
    Not(Box<CondExpr>),
    /// `a && b` / `a and b`. The [`OperandSpan`] is the right operand's source extent,
    /// the region PHP never evaluates when `a` is false.
    And(Box<CondExpr>, Box<CondExpr>, OperandSpan),
    /// `a || b` / `a or b`. The [`OperandSpan`] is the right operand's extent, as for
    /// [`Self::And`]: the region PHP never evaluates when `a` is true.
    Or(Box<CondExpr>, Box<CondExpr>, OperandSpan),
    /// A resolvable call in guard position (`if (isFoo($x))`). Retained (not opaqued) so
    /// inference can consume `@phpstan-assert-if-true`/`-if-false` (ADR-0052 §5, `Asserted`
    /// stratum) and fold existence predicates (`method_exists`/etc, ADR-0049 §4/N3) to a real
    /// verdict; other guard calls evaluate `Maybe`, and `reads` invalidates their variables.
    /// `writes` is the subset an assignment or an increment in the arguments rebinds
    /// (`f($x = g())` writes `$x`) — [`CondOperand::Other`]'s field of the same name.
    Call { call: Box<CallExpr>, reads: Vec<String>, writes: Vec<String> },
    /// `isset($var[<literal>])` — a key-presence guard, depth exactly one (ADR-0062 S4).
    /// True branch promotes presence and strips `null` (PHP's own `isset` semantics); only
    /// this exact form lowers here — bare `isset($x)` is [`Self::IssetVar`] (issue #414)
    /// and property/dynamic keys go to [`Self::Opaque`]. `empty($x[<literal>])` lowers to `!isset(…) || !…`; multi-arg
    /// `isset($a['x'],$b['y'])` lowers to an [`Self::And`] chain only when every operand fits.
    Isset { var: String, key: Box<ArgValue> },
    /// `operand instanceof <dynamic class>` — the class is an expression rather
    /// than a written name (issue #571). `$v instanceof $class` is the common
    /// spelling; `$v instanceof $this->cls` and kin land here too.
    ///
    /// It exists for the same reason [`Self::IssetVar`] does: `instanceof` is an
    /// **operator** and cannot write either side, so sending this shape to
    /// [`Self::Opaque`] charged the subject the by-reference conservatism an
    /// unmodellable condition owes, and the guard destroyed the very fact it was
    /// written to refine.
    ///
    /// `class` is carried rather than discarded so a later reader can ask what
    /// the operand's own type says — a `class-string<T>` value proves `T` here
    /// exactly as a written name does (issue #573). Nothing asks yet: this form
    /// evaluates `Maybe` and refines nothing.
    ///
    /// `reads` is **not** an invalidation set — this condition invalidates
    /// nothing. It is the over-inclusive variable mention set
    /// `guard_chain_subject` reads, carried verbatim from what [`Self::Opaque`]
    /// recorded for this shape so that subject selection is byte-identical
    /// across the change. The two questions shared one field before, which is
    /// why the cheap fix (an empty `Opaque` read set) was not available.
    InstanceofDyn { operand: CondOperand, class: CondOperand, reads: Vec<String> },
    /// `isset($var)` over a bare variable — a presence test with no offset (issue #414).
    ///
    /// It exists to keep this shape OUT of [`Self::Opaque`]. `isset` is a language
    /// construct, not a call: it cannot mutate its operand, so charging its read set
    /// the by-reference conservatism [`Self::Opaque`] owes an unmodellable condition
    /// discarded every fact the variable had — inside the branch and after it. What
    /// the variant claims is only that: nothing to forget. In guard position it
    /// evaluates to `Maybe` except over a proven value, and on its true side it
    /// refines the variable to not-null (ADR-0106 §2.4), so a caller that wants the
    /// presence proof itself (ADR-0087 §4's `|unset` read inside its own guard) has
    /// a place to put it.
    IssetVar { var: String },
    /// A condition the lowering cannot model. `reads` lists every bare variable it mentions,
    /// so the excluded path still invalidates them (ADR-0027 read-set rule). `writes` is
    /// the subset an assignment or an increment in it rebinds (`($x = f())` writes `$x`,
    /// `$o->p` writes nothing) — [`CondOperand::Other`]'s field of the same name.
    Opaque { reads: Vec<String>, writes: Vec<String> },
}

/// One arm of a structured [`StmtKind::Match`] (ADR-0031 Part B). `conditions` are the
/// arm's comparison operands (may list several: `1, 2 => …` / stacked `case`s); taken when
/// the subject equals any of them (`===` for match, loose `==` for switch). `trace` is the
/// arm body, lowered like any sub-trace; a switch arm's terminating `break` is stripped.
/// `lands` is set when a jump inside the arm lands on the construct's successor
/// (ADR-0103): a `match` arm never has one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct MatchArmT {
    pub conditions: Vec<CondOperand>,
    /// The arm's conditions (a `switch` arm's labels), evaluated only when no earlier arm
    /// matched.
    pub head: Header,
    pub trace: Vec<Stmt>,
    pub lands: Option<ArmLanding>,
}

/// A `switch` arm with a jump in it that lands on the switch's successor (ADR-0103,
/// issue #904): a `break N` or `continue N` written `N - 1` loops or `switch`es deep
/// in the case body, a level PHP refuses to compile, or any `goto`.
///
/// The walk of the arm's trace stops at that jump (it is a [`StmtKind::LoopJump`]
/// that ends its block, or a `goto`'s barrier), so the arm's own `Flow` does not say
/// that the successor is reached. The landing does: a walker adds one more
/// fall-through edge, the arm's entry env with the case body's sets forgotten by
/// the rule a loop body's entry uses — `writes` dropped, the objects `reads` names
/// swept, everything cleared when `clears` is set — and cleared as well where the
/// top-level rebind rule fires on `runs`. The sets are the whole case body's, so a
/// `finally` that runs on the way out is forgotten too. A landing of `goto`s alone
/// (`by_level` unset) carries no env: it only keeps the successor reachable.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ArmLanding {
    /// Every name the case body assigns or hands to a call.
    pub writes: Vec<String>,
    /// Every other name the case body mentions.
    pub reads: Vec<String>,
    /// Whether the edge carries nothing at all: the case body holds a construct on
    /// the ADR-0001 give-up list.
    pub clears: bool,
    /// Whether a `break` or `continue` lands, so that the edge carries the env above.
    /// `false` when only `goto`s land: every path from one to the successor passes
    /// its label, which lowers as a barrier, so the edge carries no env and a walker
    /// adds a cleared one only when nothing else reaches the successor.
    pub by_level: bool,
    /// What the case body evaluates, for the top-level rebind rule (issue #762).
    pub runs: Runs,
}

/// One `catch` clause of a structured [`StmtKind::Try`] (the ADR-0027 `try`
/// amendment, issue #943): the caught classes and variable exactly as the throw
/// system reads them ([`CatchClause`], ADR-0040), and the clause body as a sub-trace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct CatchArm {
    pub clause: CatchClause,
    pub trace: Vec<Stmt>,
}

/// One entry of a scope's linear trace IR (ADR-0001). A scope's body lowers to an ordered
/// list of these; anything unrecognized becomes [`StmtKind::Barrier`] (sound over-lowering).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum StmtKind {
    /// `$var = <value>;` — a plain assignment to a bare local. `span` is the left-hand
    /// `$var`. `call` carries the full [`CallExpr`] when the RHS is a statically-named call
    /// (`$x = f($s);`), so propagation can check/descend — `ArgValue::Call` alone loses arg spans.
    Assign { var: String, value: ArgValue, span: Span, call: Option<CallExpr> },
    /// `$var->prop = <rvalue>;` — a property assignment (ADR-0036). `target_var` is the
    /// receiver (`"this"` for `$this`); `value` is the lowered rvalue (compound `+=`/`.=`
    /// lowers to [`ArgValue::Other`]); `value_call` carries the full call when statically-named.
    /// A dynamic property or chained lvalue (`$a->b->c=…`) stays [`StmtKind::Barrier`].
    PropAssign {
        target_var: String,
        prop: String,
        value: ArgValue,
        value_call: Option<CallExpr>,
        span: Span,
    },
    /// `CONST->prop = <rvalue>;` / `Class::CONST->prop = <rvalue>;` — a const-receiver write
    /// (issue #1154): a property assignment whose receiver is a constant fetch, valid
    /// from PHP 8.1 where a `const` may hold an object. Spelled like [`Self::PropAssign`]
    /// (`value` is [`ArgValue::Other`] for a compound operator; `value_call` the full
    /// call when statically named), but the walk reads it as a [`Self::Barrier`] and it
    /// spells no [`StmtKind::own_calls`], so a call in `value` stays a read position.
    /// A dynamic property name or a chained lvalue stays [`Self::Barrier`].
    ConstPropAssign {
        recv: ConstRef,
        prop: String,
        value: ArgValue,
        value_call: Option<CallExpr>,
        span: Span,
    },
    /// A statement-level function call `f(args);`.
    Call(CallExpr),
    /// `return <value>;` ([`ArgValue::Other`] for bare `return;`). `call` carries the full
    /// call when statically-named, reaching interprocedural descent. `span` points at the
    /// value (or `return` itself), for the return-type check's diagnostic.
    Return { value: ArgValue, call: Option<CallExpr>, span: Span },
    /// `echo e1, e2, …;` — carries the statically-named calls among its operands so
    /// propagation checks/descends them. Echo assigns nothing, so it leaves the env alone.
    /// With no calls it is also the no-op entry for a pure expression statement or a
    /// literal match arm (`1;`, `1 => 10`; `lower_pure`, issue #946).
    Echo(Vec<CallExpr>),
    /// A structured `if`/`elseif`/`else` (ADR-0031): models control flow instead of erasing
    /// it. `then_trace` is the primary branch; `elseifs` are `(condition, branch)` pairs in
    /// order; `else_trace` is the `else` branch when present. Sub-traces lower by the same
    /// rules (nested ifs recurse; unlowerable constructs appear as `Opaque` inside). Only the
    /// statement form of `if` lowers here; everything else stays [`StmtKind::Opaque`] (ADR-0027).
    ///
    /// `heads` holds one [`Header`] per condition, in chain order: `cond` first, then each
    /// `elseif`'s (for a `switch (true)` or `match (true)` chain, each case's labels or each
    /// arm's conditions).
    If {
        cond: CondExpr,
        then_trace: Vec<Stmt>,
        elseifs: Vec<(CondExpr, Vec<Stmt>)>,
        else_trace: Option<Vec<Stmt>>,
        heads: Vec<Header>,
    },
    /// A structured statement-position `match` or `switch` (ADR-0031 Part B): the trace
    /// models arm control flow. `subject` is the scrutinee; `arms` are the conditional arms
    /// in source order; `default` is the default arm when present. `loose` distinguishes
    /// `match` (`false`: strict `===`, first-match, missing default throws
    /// `\UnhandledMatchError`) from `switch` (`true`: loose `==`, falls through).
    ///
    /// Only fully-modelable constructs reach here — subject and every arm condition must
    /// lower to a bare variable or literal, and (for `switch`) every non-empty case but
    /// the last one may run into the next: each ends in its own `break`, a `goto`, or
    /// on no path at all (ADR-0103: the last may run off its end, which leaves the
    /// switch). Any failure stays [`StmtKind::Opaque`] wholesale — an unrepresentable
    /// arm opaques the whole construct. A jump that lands on the successor is carried
    /// on its arm ([`MatchArmT::lands`]), or in `default_lands` for the `default` body.
    ///
    /// `head` is a `switch`'s subject; a `match` subject is an operand of the statement
    /// that evaluates the `match`, read with that statement's own positions.
    Match {
        subject: CondOperand,
        head: Header,
        arms: Vec<MatchArmT>,
        default: Option<Vec<Stmt>>,
        default_lands: Option<ArmLanding>,
        loose: bool,
    },
    /// `assert(<expr>);` (ADR-0052 §5). `cond` is the lowered guard; the walk applies its
    /// `then_refinements` unconditionally at the `Verified` stratum (2026-07-25 ruling:
    /// `assert()` reads as a throw-guard, never consulting `zend.assertions`). Only a
    /// bare `assert($expr)` (with optional `$description`) reaches here; else plain `Call`.
    Assert { cond: CondExpr },
    /// `throw <expr>;` — a trace terminator; `span` points at the `throw`. The thrown
    /// expression is not modeled, only the terminating control effect.
    Throw { span: Span },
    /// `break;` / `continue;`, with or without a level — a **sub-trace terminator**
    /// (issue #649). `span` points at the statement.
    ///
    /// Both leave the block they are written in, so the statements after one are
    /// unreachable and the branch containing one contributes nothing to its `if`'s
    /// join — exactly what [`Self::Return`] and [`Self::Throw`] mean to a walker,
    /// and the reason this is not [`Self::Barrier`]. A `Barrier` *falls through*
    /// with a cleared env, so a guarded `break` used to hand an empty env to the
    /// join and erase what the rest of the body knew. That cost nothing while loop
    /// bodies were unwalked; it is the first thing a real body hits now that they
    /// are.
    ///
    /// Where the jump lands is not carried here, and does not need to be: a walker
    /// only asks whether the code after it in THIS block is reachable, and the answer
    /// is no for every level. The construct it lands on answers for the edge — a
    /// loop through `break_free`, a `switch` arm through [`MatchArmT::lands`]
    /// (ADR-0103) — and the statement after a loop stays reachable either way, since
    /// the loop can also end by its own condition.
    LoopJump { span: Span },
    /// `exit;` / `die;` (as an expression-statement) — a trace terminator; `span` points at it.
    Exit { span: Span },
    /// A structured `while` (ADR-0027 amendment, issue #649): everything
    /// [`Self::Opaque`] is, plus the two things that make a loop body analyzable —
    /// the header condition and the body as a sub-trace.
    ///
    /// The sets carry the same over-approximation and the same meaning they do for
    /// [`Self::Opaque`]; a walker applies them exactly as it would there. What it
    /// gains is a `body` to walk afterwards, from that same forgotten env narrowed
    /// by `cond`. That entry env needs no fixpoint: every name the body can touch
    /// is already forgotten, and `cond` was evaluated true immediately before every
    /// entry to the body, the first included — so the narrowing holds under any
    /// iteration count, including a body that reassigns the subject it was narrowed
    /// on. What the body computes stays inside it: the construct's own fall-through
    /// is whatever the sets alone leave standing.
    ///
    /// The other three loop forms join it in issue #650, each with the one
    /// difference its own semantics forces: [`Self::For`], [`Self::Foreach`] and
    /// [`Self::DoWhile`].
    ///
    /// `break_free` is the **exit** half (issue #651): a loop is left in exactly two
    /// ways, its condition going false or a jump leaving the body, so a body no jump
    /// can leave is a loop whose condition is false at the statement after it. It is
    /// `true` when the body contains no `break` targeting THIS loop (a `break` of a
    /// nested loop or `switch` is that construct's), no `continue` targeting a level
    /// outside it, and no `goto` at all. A syntactic property of the body, computed
    /// where the body is still a CST; what a walker does with it is its own rule.
    ///
    /// `head` is the condition's [`Header`], judged in the env the body is entered with
    /// before the condition narrows it.
    While {
        cond: CondExpr,
        head: Header,
        body: Vec<Stmt>,
        break_free: bool,
        writes: Vec<String>,
        reads: Vec<String>,
        poisons: bool,
        may_return: bool,
    },
    /// A structured `for` (issue #650) — [`Self::While`] plus the two clauses a
    /// `for` header has that a `while` header does not.
    ///
    /// * `init` — the initialization expressions, lowered as the statements they
    ///   are. They run **once**, before the condition is ever evaluated, in the env
    ///   as it stands at the construct, so a walker walks them there rather than
    ///   forgetting them: their findings are as good as a top-level statement's.
    /// * `carried` — the names `init` writes that the loop *proper* (condition,
    ///   increments, body) never writes. Nothing after `init` can change one, so its
    ///   binding is the same on iteration 40 as on iteration 1 and the body entry
    ///   keeps it — which is the whole of what "`init`'s writes are visible to the
    ///   condition" means. Every other name in `writes` is forgotten at the entry as
    ///   a `while`'s is, the increments' targets included: an increment runs after
    ///   every iteration, so its write is exactly the loop-carried kind.
    ///
    /// The increments themselves are not carried. They run in the body's *exit* env,
    /// which this construct discards, so there is nothing for a walker to walk them
    /// against; their write and read sets are in the construct's own, which is what
    /// makes forgetting them at the entry sound.
    ///
    /// `cond` is the **last** condition expression — the one PHP tests. A `for` with
    /// no condition at all (`for (;;)`) carries the literal `true`, which is what PHP
    /// evaluates there: its body walks as an unguarded one, it negates to nothing at
    /// the exit, and with no jump to leave by it never falls through (issue #651).
    ///
    /// `break_free` means what it means on [`Self::While`], read off this body.
    ///
    /// `head` holds every condition expression, the earlier ones included, and `step` the
    /// increments, which run only after an iteration completes.
    For {
        init: Vec<Stmt>,
        cond: CondExpr,
        head: Header,
        step: Header,
        body: Vec<Stmt>,
        carried: Vec<String>,
        break_free: bool,
        writes: Vec<String>,
        reads: Vec<String>,
        poisons: bool,
        may_return: bool,
    },
    /// A structured `foreach` (issue #650) — [`Self::While`] with no header
    /// condition to narrow by, because a `foreach` header is not a test: it binds.
    ///
    /// The key and value targets are ordinary members of `writes` (the same
    /// `collect_assign_writes` row that has always counted a `foreach` binding), so
    /// the entry forgetting drops them — and the header is carried here so a walker
    /// can put them back typed from the subject's own element type (issue #652).
    ///
    /// * `subject` — the iterated expression when it is a plain `$var`; `None` for
    ///   every other subject (a call, a property, an offset read, …), which names
    ///   nothing the env can be asked about.
    /// * `key_var` / `value_var` — the bound targets when each is a plain `$var`.
    ///   `value_var` is `None` for a destructuring target (`as [$a, $b]` /
    ///   `as list($a, $b)`) and for a property/offset target (`as $this->x`): those
    ///   bind names this variant does not resolve, and stay writes alone.
    /// * `by_ref` — `true` for `as &$v`. The loop writes *through* the subject, and
    ///   the trace models neither that write nor the aliasing it installs
    ///   (issue #677), so a reader may not type `$v` from the subject's element
    ///   type: the element it names is the one the previous iteration may have
    ///   overwritten.
    ///
    /// This is header **spelling**, exactly as [`ForeachSite`] carries it — what the
    /// subject's type is, and therefore what its elements are, stays the walker's
    /// question.
    ///
    /// `head` is the iterated expression's [`Header`], evaluated once, at the construct.
    Foreach {
        subject: Option<String>,
        head: Header,
        key_var: Option<String>,
        value_var: Option<String>,
        by_ref: bool,
        body: Vec<Stmt>,
        writes: Vec<String>,
        reads: Vec<String>,
        poisons: bool,
        may_return: bool,
    },
    /// A structured `do`-`while` (issue #650, amended by #651) — [`Self::While`]
    /// with the **entry** narrowing withheld.
    ///
    /// The body's first iteration runs before the condition is ever evaluated, so a
    /// fact read off the condition does not hold at the entry to that iteration.
    /// Taking the `while` rule there would be unsound in both directions at once: it
    /// would narrow the first iteration by a test that has not happened, and it
    /// would skip the body of a `do { … } while (false)` — a loop whose body always
    /// runs exactly once.
    ///
    /// The **exit** is the opposite case, and it is why `cond` is carried after all
    /// (issue #651): the condition is evaluated immediately before the fall-through,
    /// exactly as a `while`'s is, so a break-free `do`-`while` leaves its negation
    /// standing there on the same terms. One reading, spelled out — a reader that
    /// consults this field at the body's entry is wrong for the paragraph above.
    ///
    /// A walker still gets everything else a `while` gives it: the same sets, the
    /// same entry forgetting, `break_free`, and a body to walk.
    ///
    /// `continue_free` is the one fact a `while` has no use for (issue #679, relaxed
    /// by #904 step 3). The body runs at least once, so a body that terminates on every
    /// path decides the construct's successor, provided none of those paths is a jump
    /// that comes back to it (a `break` of this loop lands on the successor, a
    /// `continue` of it on the condition). `break_free && continue_free` says so: no
    /// `break` or `goto` leaves the body, and no `continue` targets this loop. Jumps
    /// are credited by level (ADR-0103), so a jump aimed at a nested loop or `switch`
    /// counts for nothing, `break 2` out of an inner loop's own inner loop included.
    /// `continue_free` alone is `true` of a body whose only jumps leave for an outer
    /// loop, which `break_free` refuses.
    ///
    /// `head` is the condition's [`Header`], which runs only after an iteration completes.
    DoWhile {
        cond: CondExpr,
        head: Header,
        body: Vec<Stmt>,
        break_free: bool,
        continue_free: bool,
        writes: Vec<String>,
        reads: Vec<String>,
        poisons: bool,
        may_return: bool,
    },
    /// A recognized control-flow construct (an unstructurable `switch`, a
    /// nested block) whose data-flow isn't modeled, but whose write/read sets are
    /// (ADR-0027 ratchet: forgets only touched/branched variables, not all known values).
    ///
    /// * `writes` — over-approximated names the subtree may assign (any lvalue, compound/
    ///   inc-dec, `foreach`/`catch`/`list()` bindings, `unset` targets) plus everything
    ///   handed to any call (by-ref conservatism); nested function/closure bodies don't
    ///   count.
    /// * `reads` — every other mentioned variable not in `writes`; a construct that reads
    ///   and branches may early-return, so the fall-through path excludes the known value
    ///   (`if ($x == null) { return; }` filters `null` from the tail). Same scope exclusion.
    /// * `poisons` — `true` if the subtree has an ADR-0001 poison marker (reference/`global`/
    ///   `static`/var-variable/`extract`/`include`/by-ref `use`); clears env like `Barrier`.
    /// * `may_return` — `true` if the subtree has a `return` not visible as a top-level
    ///   [`StmtKind::Return`] (e.g. in `foreach`/`try`). ADR-0057 T0 return-fact floors
    ///   prevent a visible sibling `return null` becoming a false Singleton (ADR-0075 / issue #126).
    ///
    /// Limitation: can't prove fall-through dead when every branch returns early, without
    /// reachability analysis.
    Opaque { writes: Vec<String>, reads: Vec<String>, poisons: bool, may_return: bool },
    /// `$var[<key>] = <rvalue>;` — offset write (ADR-0062 A-G8). A
    /// [`Self::Barrier`] plus one fact: after forgetting env/store, only the base binding's
    /// array shape re-establishes with the key promoted. `keys` has one or two entries
    /// (depth 1, plus autovivification). The **outermost** key need not be a literal
    /// (issue #636) — `$x[$i] = v` lowers here and the walk takes ADR-0062 Amendment J's
    /// weakest sound row; the inner key of a depth-two path still must be. `+=`/`.=` stay
    /// plain `Barrier`.
    OffsetWrite { base: String, keys: Vec<ArgValue>, value: ArgValue },
    /// `$var[] = <rvalue>;` — the auto-index append (ADR-0062 Amendment K, issue #636).
    /// A [`Self::Barrier`] plus one fact, like [`Self::OffsetWrite`], but with **no key
    /// node to carry**: PHP picks the index itself, one past the largest integer key the
    /// array has ever held. A separate variant rather than an optional entry in
    /// `OffsetWrite::keys`, so the key path stays a path and the append's own algebra
    /// stays out of the key loop. An append through anything but a plain local
    /// (`$o->p[] = v`, `$a['k'][] = v`) stays a plain `Barrier`.
    OffsetAppend { base: String, value: ArgValue },
    /// `unset($var[<lit>]);` — constant-key offset unset (A-G8), same containment as
    /// [`Self::OffsetWrite`] plus a `mark_absent` on the shape. Multi-target unset, dynamic
    /// keys, and `unset($var)` itself all stay plain `Barrier`.
    OffsetUnset { base: String, key: ArgValue },
    /// `[$a, $b] = <source>;` / `list(...) = <source>;` — array destructuring (issue #288).
    /// A [`Self::Barrier`] plus one fact: the reads the source undergoes. Each target reads
    /// `<source>[k]` once (assignment-RHS-like); PHP warns `Undefined array key k` for a
    /// missing key. Targets are writes and aren't modeled — env/store still fully forgotten.
    ///
    /// `reads` holds one key path per target, outermost first, in source order: `[$a, $b]`
    /// is `[[0],[1]]`, `['a'=>$x]` is `[["a"]]`, nested `[[$a], $b]` recurses to
    /// `[[0],[0,0],[1]]` (outer read happens too, and warns first). A skipped hole (`[, $b]`)
    /// consumes its index without reading. `call` carries the full [`CallExpr`] when the
    /// source is a statically-named call, so the read judgment reaches its declared return.
    ///
    /// A pattern the lowering can't read faithfully stays plain [`Self::Barrier`]: a
    /// by-reference target (`[&$a]=$m` aliases `$m[0]` into existence, not a read), a
    /// spread, or a non-literal key.
    Destructure { source: ArgValue, call: Option<CallExpr>, reads: Vec<Vec<ArgValue>>, span: Span },
    /// Any construct the trace can't model *and* can't bound the write set of (`goto`,
    /// labels, `declare`, `__halt_compiler`, unsure cases). Erases all known values — the sound floor.
    Barrier,
    /// A structured `try`/`catch`/`finally` (the ADR-0027 `try` amendment, issue
    /// #943): everything [`Self::Opaque`] is, plus the three parts as sub-traces and
    /// the two entry sets a walker forgets before a handler.
    ///
    /// `writes`, `reads`, `poisons` and `may_return` are the whole construct's, with
    /// the meaning they have on [`Self::Opaque`]. `may_return` pushes the hidden-exit
    /// floor in every case; a walker's successor applies the sets as it would there
    /// only when `has_goto` is set, and is otherwise the join of the envs at the
    /// normal exits carried through `finally` (S1b of #1033).
    /// `body` runs straight-line from the construct's entry.
    /// `body_writes`/`body_reads` are the sets of the body alone, and
    /// `catch_writes`/`catch_reads` those of every catch body together: a `catch` is
    /// entered from any point of the body, so its entry is the construct's entry with
    /// the body's sets forgotten, and `finally` is entered from any point of the body
    /// or of one catch, so its entry forgets both.
    ///
    /// `catches_live` is `false` when every body statement provably cannot throw
    /// (`try_body_cannot_throw`): no `catch` can then be entered, and the clauses
    /// are dead. `has_goto` is `true` when a `goto` or a label stands anywhere in the
    /// construct, whose edges this variant does not bound.
    ///
    /// # Where control leaves each part (witnessed on PHP 8.5.11)
    ///
    /// | part ends by            | then                                                         |
    /// | ----------------------- | ------------------------------------------------------------ |
    /// | body falls              | `finally` runs, then the successor                           |
    /// | body `return`/`break`/`continue` | `finally` runs, then the pending exit proceeds      |
    /// | body throws             | a matching `catch` runs; with none, `finally` runs and the throw proceeds |
    /// | body `exit`             | nothing else runs                                            |
    /// | `catch` falls           | `finally` runs, then the successor                           |
    /// | `catch` exits or jumps  | `finally` runs, then that exit proceeds                      |
    /// | `finally` falls         | the pending exit (or the successor) proceeds                 |
    /// | `finally` returns/throws | it replaces whatever was pending, a throw included          |
    /// | `finally` jumps out     | a compile error ("jump out of a finally block is disallowed") |
    ///
    /// So the successor is reachable exactly when `finally` (if any) can fall
    /// through **and** the body or some live `catch` falls through. A `finally` that
    /// falls through never rescues a body that terminates; one that terminates
    /// terminates the construct whatever the other parts do.
    Try {
        body: Vec<Stmt>,
        catches: Vec<CatchArm>,
        finally: Option<Vec<Stmt>>,
        catches_live: bool,
        has_goto: bool,
        body_writes: Vec<String>,
        body_reads: Vec<String>,
        catch_writes: Vec<String>,
        catch_reads: Vec<String>,
        writes: Vec<String>,
        reads: Vec<String>,
        poisons: bool,
        may_return: bool,
    },
    /// A `goto` label (ADR-0103). A walker treats it as [`Self::Barrier`]: control
    /// may arrive from any `goto` naming it, with anything bound. It is a variant of
    /// its own so that the statement that holds it ([`Stmt::holds_label`]) can resume
    /// a walk a terminator ended — a `goto` lowers as a [`Self::LoopJump`] that ends
    /// its list, and the code after it is dead only up to the next label.
    Label { span: Span },
}

// reachability foundation (ADR-0078, issue #199)

/// Where a statement — or a whole statement list — leaves control (ADR-0078, issue #199):
/// the terminality judgment the reachability foundation is built from, computed at lowering
/// time from the CST so every consumer reads one answer instead of re-deriving control flow.
///
/// Over the syntactic control-flow graph, not path feasibility (branches are
/// non-deterministic); models precisely a construct with no exit edge at all
/// (`return`/`throw`/`exit`, unhandled `match`, `while (true)` with no `break`).
///
/// # The safe-side asymmetry
///
/// [`Self::Unknown`] is honest when exit edges aren't bounded (`goto`, an
/// unstructurable `switch`) — but its safe side differs by consumer:
/// * `type.return-missing` accuses "runs off its end"; only [`Self::FallsThrough`] may be
///   accused, so `Unknown` is silence ([`Self::provably_falls_through`]).
/// * a dead-code consumer accuses "the next statement never runs"; only [`Self::Terminates`]
///   may be accused, so `Unknown` is silence ([`Self::provably_terminates`]).
///
/// Both predicates exist so neither consumer writes `!= Terminates` / `!= FallsThrough` —
/// exactly the mistake that would invert the other's safe side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum BodyEnd {
    /// Control provably never reaches the end: `return`/`throw`/`exit`, a branch whose every
    /// arm terminates, or a loop with no exit edge.
    Terminates,
    /// Control provably can reach the end — a terminator-free syntactic path exists (an `if`
    /// with no `else`, a loop whose condition can be false, a plain statement).
    FallsThrough,
    /// Undecided: exit edges aren't bounded (`goto`/labels, a `try` holding one, an
    /// unstructurable `switch`). Every consumer must name which way it reads this (see above).
    Unknown,
}

impl BodyEnd {
    /// `true` only for [`Self::FallsThrough`]. `Unknown` answers `false`: never accuse a
    /// body of running off its end without proof.
    #[must_use]
    pub const fn provably_falls_through(self) -> bool {
        matches!(self, Self::FallsThrough)
    }

    /// `true` only for [`Self::Terminates`]. `Unknown` answers `false`: never call a
    /// statement unreachable without proof its predecessor terminates.
    #[must_use]
    pub const fn provably_terminates(self) -> bool {
        matches!(self, Self::Terminates)
    }

    /// Join the ends of a branch construct's alternative arms (`if`/`match`/`switch`,
    /// including the implicit no-match arm): every arm `Terminates` ⇒ terminates; any arm
    /// `FallsThrough` ⇒ falls through; otherwise (only `Terminates`/`Unknown`) ⇒ `Unknown`.
    ///
    /// Empty list ⇒ `Terminates` (identity). Callers supply the implicit arm: `if` with no
    /// `else` joins `FallsThrough`; `match` with no `default` joins `Terminates` (PHP throws).
    #[must_use]
    pub fn join_arms(arms: impl IntoIterator<Item = Self>) -> Self {
        let mut acc = Self::Terminates;
        for arm in arms {
            acc = match (acc, arm) {
                (Self::FallsThrough, _) | (_, Self::FallsThrough) => Self::FallsThrough,
                (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
                (Self::Terminates, Self::Terminates) => Self::Terminates,
            };
        }
        acc
    }
}

/// The terminality of an ordered statement list (ADR-0078, issue #199): reads each entry's
/// [`Stmt::end`]. Not "the last statement decides": the first [`BodyEnd::Terminates`] wins
/// outright (everything after is unreachable, so `[switch{…}, return 1;]` answers
/// `Terminates`, not the `switch`'s `Unknown`); an [`BodyEnd::Unknown`] entry is remembered but
/// not stopped on; an empty list answers [`BodyEnd::FallsThrough`] (the identity). A
/// terminator followed by a statement that holds a label ([`Stmt::holds_label`]) is
/// `Unknown`: a `goto` may land there and run on (ADR-0103, the CST fold's rule).
#[must_use]
pub fn body_end(stmts: &[Stmt]) -> BodyEnd {
    let mut undecided = false;
    for (i, stmt) in stmts.iter().enumerate() {
        match stmt.end {
            BodyEnd::Terminates if stmts[i + 1..].iter().any(|s| s.holds_label) => {
                return BodyEnd::Unknown;
            }
            BodyEnd::Terminates => return BodyEnd::Terminates,
            BodyEnd::Unknown => undecided = true,
            BodyEnd::FallsThrough => {}
        }
    }
    if undecided { BodyEnd::Unknown } else { BodyEnd::FallsThrough }
}

/// Whether a statement list contains a **function exit** anywhere at all (`return`/`throw`/
/// `exit`/`die`), however deeply nested, whether or not it is on a path [`body_end`] can see.
///
/// Separate from [`body_end`] ("does control reach the end" vs "does the body exit
/// anywhere"): together they split a falling-through body into the populations the zero-FP
/// policy floors differently (ADR-0078 §1.3, the `maybe-` convention):
///
/// * **no exit anywhere** — a stub, empty body, or pure side effects: every execution runs
///   off the end, so the consequence is unconditional.
/// * **an exit somewhere, but not every path** — e.g. a no-`default` `switch` whose every
///   case returns, or an `if` with no `else`: the fall-through edge exists but may be taken
///   only for inputs the program never sees — exactly the definite/possibly boundary.
///
/// Reads [`Stmt::has_terminator`], computed over the **whole CST subtree**, so a `return`
/// inside a `foreach`/`try`/`switch` counts even though the trace IR erased those into an
/// opaque node with nothing inside.
#[must_use]
pub fn body_has_terminator(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| s.has_terminator)
}

// end reachability foundation (ADR-0078, issue #199)

/// A trace entry plus the local variables it feeds into a call.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Stmt {
    pub kind: StmtKind,
    /// The whole statement's source span (set by `lower_stmt` from the CST node; nested
    /// constructs' inner statements carry their own). Used to record proven-dead regions.
    pub span: Span,
    /// Variables this statement passes as an argument to any call, one entry per name,
    /// carrying the evidence ADR-0070's by-value gate consults. The checker marks each name
    /// unknown after the statement (sound floor: a by-ref param could mutate it), unless
    /// every occurrence is a provable by-value site. A name an embedded assignment or
    /// increment writes (`$x = ($s = 1)`, `f($s++)`) is here too, opaque (issue #694).
    pub invalidated: Vec<InvalidatedVar>,
    /// Every place this statement puts a value into PHP's string context (ADR-0078, issue
    /// #193) — `echo`/`print` operands, interpolated-string expressions, `(string)` casts,
    /// both operands of `.`. Collected by `lower_stmt`, judged against the statement's ENTRY env.
    pub string_contexts: Vec<StringContextSite>,
    /// Where this statement leaves control (ADR-0078, issue #199) — the per-statement half
    /// of the reachability foundation [`body_end`] reads.
    ///
    /// Computed from the CST, not [`Self::kind`]: the trace IR erases an unstructurable
    /// `switch` into an undifferentiated [`StmtKind::Opaque`], so only the CST can tell a no-exit
    /// `while (true)` from an always-exits `foreach`. Independent of `kind` by design: a
    /// `break;` (`Barrier`) and `while (true) {}` (`Opaque`) can both have `end: Terminates`.
    pub end: BodyEnd,
    /// Whether this statement's whole CST subtree contains a function exit (`return`/
    /// `throw`/`exit`, ADR-0078 §5, issue #199); nested function-likes aren't counted.
    /// Orthogonal to [`Self::end`] by design (`end`: does control reach past this statement;
    /// this: does the subtree exit anywhere) — splits a falling-through body into the
    /// unconditional/conditional classes (see [`body_has_terminator`]).
    pub has_terminator: bool,
    /// Whether an operand of this statement may leave the function before the statement does
    /// what it is for (ADR-0109 §2.1): any exit an expression statement or an `echo` holds,
    /// and the ones a `return`, `throw` or `exit` holds besides itself. `false` for a
    /// construct whose nested statements carry their own.
    pub inner_exit: bool,
    /// Whether this statement is a **hoisted value-position expression** rather
    /// than a statement the author wrote (issue #320): the body of a `match` arm,
    /// which PHP evaluates for its value, and a `set => expr` hook body, whose value
    /// PHP stores. `lower_expr_position` and the hook lowering are the two places
    /// that mint these, and the only consumer is the discarded-call family —
    /// `width($v)` as an arm of `echo match (…)` is a `StmtKind::Call` whose
    /// result the `echo` consumes, so judging it as a statement would be a false
    /// claim about the program. Every other reader is indifferent: an arm body's
    /// findings, dead-branch marking and terminality are unchanged.
    pub value_position: bool,
    /// What this statement's own evaluation may hand control to (issue #762) —
    /// see [`Runs`]. Read off the CST by `lower_stmt`'s central fill; the
    /// entries that bypass it (a hoisted `match` arm, an arrow or hook body)
    /// carry the empty record, and the statement that consumes a hoisted arm
    /// carries its calls instead.
    pub runs: Runs,
    /// The ternaries and short-circuit expressions this statement's own expressions carry
    /// (issue #928) — see [`GuardRegion`]. Read off the CST by `lower_stmt`'s central fill,
    /// for the four statement kinds [`Self::string_contexts`] reads and no other.
    pub guards: Vec<GuardRegion>,
    /// Whether a `goto` from outside this statement can land in it (ADR-0103): it is
    /// a [`StmtKind::Label`], or a structured `if` or `try` one of whose sub-traces
    /// holds one. PHP refuses a `goto` into a loop or a `switch`, so a label inside
    /// one is reached only from within it and does not count here. A walker that a
    /// terminator stopped resumes at the next statement that holds a label, with
    /// nothing known, instead of calling the rest of the list dead.
    pub holds_label: bool,
    /// Every variable this statement's own expression mentions, when some value in
    /// [`Self::kind`] lowered to [`ArgValue::Other`] (issue #1048); `None` otherwise.
    /// A value the lowering could not spell — a `match`, an `(object)` cast, an array
    /// with a computed key, a call chain — may still hand an object it names on to a
    /// name the walk cannot follow, and these are the names it may have handed on.
    /// Over-collected on purpose (nested function bodies included): a name listed
    /// here only escapes its object. Boxed so the common empty case costs one word
    /// per statement; read it through [`Self::unspelled_reads`].
    pub unspelled: Option<Box<Vec<String>>>,
    /// Whether this statement's own expressions `yield` (issue #1048): the generator
    /// suspends there and its consumer runs any code before the statement resumes —
    /// a write through the yielded handle among it. A `yield` inside a nested
    /// function-like body does not count. Read with [`Scope::yields_by_ref`], which
    /// says whether the consumer can also reach a local by reference.
    pub suspends: bool,
    /// The receivers this statement's own expressions write a property through in a
    /// position its [`Self::kind`] does not spell (issue #1048): `$y = $q->p = 1`,
    /// `echo $o->r = 2`, `if ($q->p = f())`, `++$q->n`. The leftmost variable of each
    /// written property chain, or `""` where the chain starts at no variable
    /// (`f()->p = 1`). A statement-level `$q->p = …` is spelled as
    /// [`StmtKind::PropAssign`] and is not listed. `None` when there is none.
    pub writes_through: Option<Box<Vec<String>>>,
    /// Every call, offset read, property read and class-constant read this statement's own
    /// expressions write, each at its own span and with the construct that carries it
    /// (ADR-0104, issue #1050); `None` when there is none. Read off the CST for the four
    /// statement kinds [`Self::string_contexts`] reads, plus a `static` initializer, and for
    /// the entries that bypass `lower_stmt` (an arrow body, a `get` hook, a hoisted `match`
    /// arm). Boxed so the common empty case costs one word per statement; read it through
    /// [`Self::read_positions`] and [`Self::read_calls`].
    pub read_positions: Option<Box<ReadSet>>,
    /// What this statement's own evaluation does to the frame's locals (ADR-0110) — see
    /// [`LocalUses`]; `None` when it writes none in an expression, hands none to a call and
    /// runs no call. A structured construct's headers carry theirs ([`Header::eval`]), so
    /// it has one only where it was hoisted out of a statement: that statement's record.
    pub uses: Option<Box<LocalUses>>,
    /// What a statement or header that evaluates a pipe `|>` is judged by (issue #1178),
    /// boxed because almost none does. Every other field is what it is where the pipe is
    /// not read.
    pub piped: Option<Box<Piped>>,
}

/// What evaluating a statement does to the frame's locals, as the fact-liveness gate reads
/// it (ADR-0110): the syntax layer records positions and spellings, and the walk asks each
/// callee whether it takes the argument by reference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct LocalUses {
    /// The locals an embedded expression writes, a call is handed, or an `unset` drops, in
    /// first-occurrence order. A local the statement only reads is not here.
    pub names: Vec<LocalUse>,
    /// How many calls the evaluation makes: every function, method and static call, `new`,
    /// pipe, `include` and `eval`, whatever its spelling.
    pub calls: u32,
    /// Whether it calls `get_defined_vars()`, whose result shares the cell of every local
    /// that is a reference.
    pub takes_frame: bool,
    /// Every write into a place that is not a local, and the locals the statement itself
    /// assigns: a slot of an object or an array may share its cell with a local of this frame.
    pub slots: Vec<SlotWrite>,
}

/// One write of a [`LocalUses`] record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct SlotWrite {
    pub to: SlotTo,
    /// Whether it is the statement's own write, which lands after everything the statement
    /// reads; `false` for one inside an expression.
    pub last: bool,
}

/// Where a [`SlotWrite`] lands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum SlotTo {
    /// A property, a static property, an element of `$GLOBALS`, or anything under one or
    /// under a call result.
    Held,
    /// An element of the array or object the local `base` holds (`$a['k'] = e`); `append`
    /// for `$a[] = e`, which makes a fresh slot, and `nested` for a longer chain, whose
    /// inner values may be objects of their own.
    Element { base: String, append: bool, nested: bool },
    /// A place that is not a plain local, handed to a call (`settype($o->p, 'int')`).
    Handed(Handed),
    /// A local the statement assigns as its target. An embedded write of a local is
    /// [`LocalUse::written`].
    Local(String),
}

/// One local of a [`LocalUses`] record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct LocalUse {
    /// The variable's name, without the leading `$`.
    pub name: String,
    /// How often the evaluation mentions it: every read, every write in an expression, every
    /// capture by a closure. The target of a statement-level `$v = …` is not counted, since
    /// it is written once everything else has run.
    pub mentions: u32,
    /// Whether an embedded assignment, increment or destructuring writes it.
    pub written: bool,
    /// Whether the statement is itself an `unset` of the variable. One inside an unwalked
    /// construct may not run and is recorded as a write.
    pub unset: bool,
    /// Every call argument it is handed as, itself or as the root of an offset chain.
    pub handed: Vec<Handed>,
}

/// One argument position a local is handed at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Handed {
    pub to: HandedTo,
    pub slot: HandedSlot,
}

/// The callee of a [`Handed`] argument.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum HandedTo {
    /// A statically named function.
    Function(NameRef),
    /// The constructor of a named class.
    New(NameRef),
    /// The instance or static call at this span ([`Scope::method_call_at`]).
    Method(Span),
    /// The constructor the anonymous class at this span does not write itself: a trait's
    /// or its parent's ([`AnonClassEdge`]).
    Anonymous(Span),
    /// A call through a value, a constructor nothing names, a partial application.
    Unknown,
    /// A call of the value a variable holds (`$f($v)`).
    Value(String),
    /// The operand of a `yield`, which a generator returning by reference hands its
    /// consumer as a reference.
    Yield,
}

/// Which parameter a [`Handed`] argument fills.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum HandedSlot {
    /// The 0-based positional index.
    Position(u32),
    /// The named parameter.
    Named(String),
    /// An unpacked argument, or one after it: any of them.
    Unknown,
}

/// The functions the analyzer folds as **existence guards** (ADR-0049 §4 / N3, issues #198
/// and #928): a call of one of these, naming a literal symbol, decides to `Yes`/`No` against
/// the boot surface and the project index, so a [`GuardRegion`] testing one is worth
/// carrying in the trace. The analyzer's own vocabulary is this list — it reads it, so the
/// two cannot drift — and the member guards that only *vouch* (`is_callable`,
/// `property_exists`) are not in it, since they fold to nothing.
pub const EXISTENCE_PREDICATES: &[&str] = &[
    "method_exists",
    "function_exists",
    "class_exists",
    "interface_exists",
    "trait_exists",
    "enum_exists",
    "defined",
    "extension_loaded",
];

/// One expression a statement evaluates conditionally (issue #928): a ternary, a short
/// ternary, or a `&&`/`||` expression, with the source extents PHP leaves unevaluated
/// once `cond` is decided.
///
/// `cond` is the test: a ternary's condition, or — for a logical expression — the whole
/// expression lowered as a condition, so that evaluating it records the right operand of
/// every connective in it that its left operand decides ([`CondExpr::And`] carries that
/// operand's extent), and the two `dead_if_*` fields stay empty.
///
/// A region is judged with no environment at all (the walk's sweep) and only decides
/// where it can without one — a guard on a function, class, constant or extension, a
/// version comparison. Anything that names a variable is not carried.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct GuardRegion {
    pub cond: CondExpr,
    /// The extent that is dead when `cond` is proven true: a ternary's `else` arm.
    pub dead_if_true: Option<Span>,
    /// The extent that is dead when `cond` is proven false: a ternary's `then` arm.
    pub dead_if_false: Option<Span>,
}

/// The calls a statement's own evaluation makes, as the **top-level rebind
/// rule** needs them (issue #762): in the top-level frame every local is a
/// global, so any userland body that runs can rebind one through `global $x`
/// or `$GLOBALS['x']` while the statement mentions nothing, and the walk asks
/// of each call whether it can be such a body.
///
/// Read off the CST rather than off [`StmtKind`], because the trace IR drops
/// what it cannot model: a call nested in an [`ArgValue::Other`], the body of a
/// `try`, an `echo $o->m()` operand. The syntax layer knows no signatures, so
/// it records spellings and decides nothing.
///
/// Which subtree counts as "own evaluation": an `if` contributes its
/// conditions only, since its branches are sub-traces whose statements carry
/// their own records; a structured `switch` contributes nothing, since its
/// subject and every case condition are a variable or a literal. Every other
/// statement contributes its whole subtree — a loop's header and body alike,
/// because the body's calls run before the header's next evaluation and before
/// every later iteration. Nested function-likes and class-likes are their own
/// scopes and are not descended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Runs {
    /// Every call of a **statically named function** (`f(…)`, `\f(…)`,
    /// `Ns\f(…)`), in source order. Empty whenever [`Self::other`] is set,
    /// since the answer is decided without them.
    pub functions: Vec<RunCall>,
    /// The class of every `new` that names one (`new Foo(…)`, `new \Ns\Foo`),
    /// in source order — the walk asks whether it is an engine class, whose
    /// constructor runs no userland. Empty whenever [`Self::other`] is set.
    pub constructs: Vec<NameRef>,
    /// Whether the evaluation runs anything a name cannot describe: a method or
    /// static call, a `new` of `self`/`static`/`parent`, a variable or an
    /// anonymous class, a call through a variable or an expression, a pipe
    /// (`|>` calls its right-hand side), or `include`/`require`/`eval`. A magic
    /// method an operator runs (`__clone` under `clone`, `__toString` under a
    /// conversion) is not a call here.
    pub other: bool,
}

/// One statically named function call in a [`Runs`] record: the reference and
/// what the walk needs to tell whether a callback argument hands control to
/// userland.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct RunCall {
    /// The function reference as written, for project-wide resolution.
    pub callee: NameRef,
    /// The positional arguments before the first named or spread one.
    pub args: Vec<RunArg>,
    /// `false` when the call has a named or spread argument, so a position in
    /// [`Self::args`] no longer names every argument the callee receives.
    pub positional_only: bool,
}

/// One positional argument of a [`RunCall`], only as finely as a callback
/// position needs it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum RunArg {
    /// The literal `null` — no callee.
    Null,
    /// A string literal spelled like a function name (`'intval'`,
    /// `'\App\f'`), which PHP resolves as a fully qualified name.
    Name(String),
    /// Anything else.
    Other,
}

impl StmtKind {
    /// The statically-named calls this kind spells itself: a `Call`, an `Assign`'s,
    /// `Return`'s, `Destructure`'s or `PropAssign`'s call, an `Echo`'s operand calls. A
    /// call nested anywhere else is a [`Stmt::read_positions`] entry.
    #[must_use]
    pub fn own_calls(&self) -> Vec<&CallExpr> {
        match self {
            Self::Call(c) => vec![c],
            Self::Return { call: Some(c), .. }
            | Self::Assign { call: Some(c), .. }
            | Self::Destructure { call: Some(c), .. }
            | Self::PropAssign { value_call: Some(c), .. } => vec![c],
            Self::Echo(cs) => cs.iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the walk enters this statement's sub-traces, each statement of which carries
    /// its own records; the construct itself evaluates only its [`Self::headers`].
    #[must_use]
    pub fn is_structured(&self) -> bool {
        matches!(
            self,
            Self::If { .. }
                | Self::Match { .. }
                | Self::While { .. }
                | Self::For { .. }
                | Self::Foreach { .. }
                | Self::DoWhile { .. }
                | Self::Try { .. }
        )
    }

    /// Every header a structured statement evaluates itself, in source order.
    #[must_use]
    pub fn headers(&self) -> Vec<&Header> {
        match self {
            Self::If { heads, .. } => heads.iter().collect(),
            Self::Match { head, arms, .. } => {
                std::iter::once(head).chain(arms.iter().map(|a| &a.head)).collect()
            }
            Self::For { head, step, .. } => vec![head, step],
            Self::While { head, .. } | Self::DoWhile { head, .. } | Self::Foreach { head, .. } => {
                vec![head]
            }
            _ => Vec::new(),
        }
    }

    /// Every sub-trace this statement carries, in source order: an `if`'s branches,
    /// a `match`'s arms, a loop's `init` and body, a `try`'s block, catch bodies
    /// and `finally`. Empty for a leaf statement.
    ///
    /// For a visitor that must see every statement the walk can reach, whatever
    /// construct holds it — a new structured kind then reaches it through here
    /// rather than through each visitor's own `match` (issue #943).
    #[must_use]
    pub fn sub_traces(&self) -> Vec<&[Stmt]> {
        match self {
            Self::If { then_trace, elseifs, else_trace, .. } => {
                let mut out = vec![then_trace.as_slice()];
                out.extend(elseifs.iter().map(|(_, t)| t.as_slice()));
                out.extend(else_trace.as_deref());
                out
            }
            Self::Match { arms, default, .. } => {
                let mut out: Vec<&[Stmt]> = arms.iter().map(|a| a.trace.as_slice()).collect();
                out.extend(default.as_deref());
                out
            }
            Self::For { init, body, .. } => vec![init.as_slice(), body.as_slice()],
            Self::While { body, .. } | Self::Foreach { body, .. } | Self::DoWhile { body, .. } => {
                vec![body.as_slice()]
            }
            Self::Try { body, catches, finally, .. } => {
                let mut out = vec![body.as_slice()];
                out.extend(catches.iter().map(|c| c.trace.as_slice()));
                out.extend(finally.as_deref());
                out
            }
            _ => Vec::new(),
        }
    }
}

impl Stmt {
    /// A statement under construction: `kind` and by-ref evidence set; span, string-context
    /// sites, and terminality left for `lower_stmt` to fill centrally (`span` is
    /// [`ZERO_SPAN`] until then). `end` starts `FallsThrough` (correct for straight-line
    /// code); the two paths that bypass `lower_stmt` (`lower_arm_body`, arrow-function body)
    /// set it themselves.
    pub(crate) fn lowered(kind: StmtKind, invalidated: Vec<InvalidatedVar>) -> Stmt {
        Stmt {
            kind,
            span: ZERO_SPAN,
            invalidated,
            value_position: false,
            string_contexts: Vec::new(),
            end: BodyEnd::FallsThrough,
            has_terminator: false,
            inner_exit: false,
            runs: Runs::default(),
            guards: Vec::new(),
            holds_label: false,
            unspelled: None,
            suspends: false,
            writes_through: None,
            read_positions: None,
            uses: None,
            piped: None,
        }
    }

    /// A statement of `kind` at `span` that carries nothing beside them, for a walk that
    /// judges a statement the source does not write.
    #[must_use]
    pub fn of_kind(kind: StmtKind, span: Span) -> Stmt {
        Stmt { span, ..Stmt::lowered(kind, Vec::new()) }
    }

    /// The positions in [`Self::read_positions`], empty where there are none.
    #[must_use]
    pub fn read_positions(&self) -> &[ReadPosition] {
        self.read_positions.as_deref().map_or(&[], |r| r.positions.as_slice())
    }

    /// The lowered `new` and function first-class-callable calls of the call positions in
    /// [`Self::read_positions`], each found by its [`CallExpr::span`] (the span of the
    /// position); the other calls are found through the tree and the scope (see
    /// [`ReadSet`]). Empty where there are none.
    #[must_use]
    pub fn read_calls(&self) -> &[CallExpr] {
        self.read_positions.as_deref().map_or(&[], |r| r.calls.as_slice())
    }

    /// The spans of the member calls this statement's kind would spell were their receiver
    /// not a call ([`ReadSet::own`]).
    #[must_use]
    pub fn own_member_calls(&self) -> &[Span] {
        self.read_positions.as_deref().map_or(&[], |r| r.own.as_slice())
    }

    /// The read sets of this statement and of the one beside it ([`Self::piped`]).
    pub(crate) fn read_sets_mut(&mut self) -> impl Iterator<Item = &mut ReadSet> {
        let beside = self.piped.as_mut().and_then(|p| p.read.read_positions.as_deref_mut());
        self.read_positions.as_deref_mut().into_iter().chain(beside)
    }

    /// The names in [`Self::writes_through`], empty where there are none.
    #[must_use]
    pub fn writes_through(&self) -> &[String] {
        self.writes_through.as_deref().map_or(&[], Vec::as_slice)
    }

    /// The names in [`Self::unspelled`], empty where every value was spelled.
    #[must_use]
    pub fn unspelled_reads(&self) -> &[String] {
        self.unspelled.as_deref().map_or(&[], Vec::as_slice)
    }
}

/// One value a statement hands to PHP's string conversion (ADR-0078, issue #193): the
/// lowered operand, its span, and which syntactic context it is. The syntax layer only
/// records where conversions are; legality (`int`/`null`/other scalars fine, array warns,
/// no-`__toString` object fatals) is the inference layer's judgement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct StringContextSite {
    /// The converted operand, lowered like a call argument. An operand the lowering can't
    /// spell arrives as [`ArgValue::Other`] — silence, never a manufactured finding.
    pub value: ArgValue,
    /// The span of the operand (not of the enclosing construct): the text to fix.
    pub span: Span,
    /// Which conversion this is, for the finding's own words.
    pub kind: StringContextKind,
}

/// One place a statement reads a call result, an offset, a property or a class constant
/// (ADR-0104, issue #1050): where it is written, what it reads and what carries it.
///
/// The syntax layer only records the position and classifies its carrier; whether a
/// finding about it is due is the inference layer's judgement, per family and carrier.
/// The record is kept small on purpose (ADR-0104 §2.5): a position that no consumer judges
/// (a write target, an offset or property under `isset`) is not recorded at all, and a
/// call is recorded by its span alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReadPosition {
    /// The span of the read itself, not of the statement or the enclosing expression: the
    /// text a finding points at (the owner's decision D1).
    pub span: Span,
    pub carrier: Carrier,
    pub kind: ReadKind,
}

/// A branch condition, a loop header or a `switch` subject, with the reads it evaluates
/// (ADR-0104 §2.4 and its S4 amendment, issue #1050).
///
/// A header is evaluated in an env the statement walk does not hold at the statement's
/// entry: an `elseif` after the earlier conditions failed, a `while` condition at every
/// iteration. The construct's walker judges it where it evaluates it, so the header is
/// lowered on its own rather than into the statement's [`Stmt::read_positions`].
///
/// `eval` is the header lowered as the expression statement `expr;` would be, minus what
/// such a statement does to the env: a no-op kind ([`StmtKind::Echo`] with no calls)
/// carrying the header's read positions, its guard regions, the names it may rebind and
/// the calls it runs, which are exactly what the read-position consumers read off a
/// statement, [`Stmt::uses`] and [`Stmt::has_terminator`]. `None` when the header records
/// neither a read position nor a use of a local, and holds no exit.
/// `span` is the header's own extent (from its first expression to its last), always set:
/// a header after a condition decided true is marked dead by it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Header {
    pub span: Span,
    pub eval: Option<Box<Stmt>>,
}

impl Header {
    /// A header that records nothing: a synthesized condition, or one the lowering reads
    /// elsewhere.
    #[must_use]
    pub fn none(span: Span) -> Header {
        Header { span, eval: None }
    }

    /// Whether evaluating the header may leave the function: `if ($ok ?? throw $e)`.
    #[must_use]
    pub fn may_exit(&self) -> bool {
        self.eval.as_deref().is_some_and(|s| s.has_terminator)
    }
}

/// What [`Stmt::read_positions`] holds: the positions and the calls no other list holds
/// (ADR-0104 §2.5, amended by slice S2).
///
/// A [`ReadKind::Call`] position is its span alone; a consumer that judges the call needs
/// the lowered [`CallExpr`], and the statement's own kind spells only the one call it is
/// about. Every function call is in [`crate::SourceTree::calls`] and every method and
/// static call, and method or static first-class callable, in [`Scope::method_calls`]
/// (found by span: [`crate::SourceTree::call_at`], [`Scope::method_call_at`]), so `calls`
/// holds only what neither does: a `new` with a statically named class and a function
/// first-class callable. A call the lowering cannot resolve (a dynamic callee, an
/// anonymous class) has a position and no entry anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReadSet {
    pub positions: Vec<ReadPosition>,
    pub calls: Vec<CallExpr>,
    /// The positions that would be the kind's own call ([`StmtKind::own_calls`]) were their
    /// receiver not a call ([`CallExpr::receiver_call`]): `f()->m();`, `$x = f()->m();`,
    /// `return f()->m();`, an `echo` operand.
    pub own: Vec<Span>,
}

/// A statement or header that evaluates a pipe `|>`, read the second time: each pipe as the
/// call it is ([`Stmt::piped`], issue #1178). The walk judges the calls of `read` and takes
/// the value a plain `$x = …` binds from it. It takes nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Piped {
    /// The statement with the `kind` and the read positions it has when the pipes are read.
    pub read: Stmt,
    /// The pipe expressions the statement evaluates.
    pub spans: Vec<Span>,
}

/// What a [`ReadPosition`] reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ReadKind {
    /// A call, a method call, a static call or a `new`, identified by [`ReadPosition::span`]
    /// alone: the position carries no copy of the lowered call, and a consumer resolves the
    /// span to a call it lowers itself. Every call is recorded, so a [`Carrier::Argument`]
    /// can name its call by index.
    Call,
    /// A first-class callable, `f(...)`, `$o->m(...)`, `C::m(...)`: PHP throws at creation
    /// when the callee is missing, but evaluates no call, so arity, types and effects do not
    /// apply. Its carrier is folded like any read's (`$f && missing(...)` is
    /// [`Carrier::Conditional`]).
    CallRef,
    /// A partial application of a named function, `f(1, ?)` (PHP 8.6, issue #1154): PHP
    /// throws at creation when the callee is missing or the arguments cannot bind, but
    /// evaluates no call. Carries the lowered [`ClosureRef::Partial`], and only that.
    /// It records no [`ReadSet::calls`] entry. Folded like any read's.
    CallPartial(Box<ClosureRef>),
    /// `$base[$key]`, every level of a chain a position of its own.
    Offset(Box<(Place, Key)>),
    /// `$var->prop` with a bare-variable receiver and a statically named property; a deeper
    /// chain `$a->b->c` is the position `$a->b` and nothing for the outer access. A
    /// `?->` fetch is not a position.
    Prop(Box<(String, String)>),
    /// `Class::NAME` with a statically named class and constant. `Class::class` is not one.
    ClassConst(Box<(StaticClass, String)>),
    /// A member or variable name computed at run time: `$o->{$n}()`, `$o->$n`, `C::{$n}()`,
    /// `$$n` (issue #1190). The position's span is the name's own, and its carrier says when
    /// the name is evaluated, whatever is made of the member: a written or `isset` one
    /// converts its name too ([`NameNeeds`]). Not recorded for a name the lowering cannot
    /// spell, nor for the names of a class constant and a static property.
    DynName(Box<DynName>),
}

/// The computed name of a [`ReadKind::DynName`] position.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct DynName {
    /// The name expression. An assignment (`{$n = e}`) is not looked through: its value is
    /// the target's, and a reference to a typed property converts it.
    pub name: ArgValue,
    pub position: NamePosition,
    pub needs: NameNeeds,
}

/// What a computed name names, which decides what PHP does with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum NamePosition {
    /// A method, called or taken as a first-class callable: anything but a string is an
    /// `Error`.
    Method,
    /// An instance property, in any access mode: converted to string.
    Property,
    /// A variable-variable: converted to string.
    Variable,
}

/// What must hold of the operand to the left for PHP to look at a computed name at all.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum NameNeeds {
    /// Nothing: `null->{$n}` and `null->{$n}()` fail on the name.
    Nothing,
    /// A receiver that is not `null`: `$o?->{$n}` and `$o?->{$n}()`.
    NonNull(ArgValue),
    /// A receiver that is an object: under `isset`, `empty`, `??`, `??=` and `unset`, a
    /// property of anything else is unset without a look at its name.
    Object(ArgValue),
    /// A class that exists: PHP resolves `C` in `C::{$n}()` first. `None` for a class
    /// computed at run time.
    Class(Option<StaticClass>),
}

/// The base of an offset read, as far as a place can be named without a lowered value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Place {
    /// A bare local variable (name without the `$`).
    Var(String),
    /// An offset of a place, its key a [`Key`]: the base of `$a['n']['k']` is `Index($a, 'n')`.
    Index(Box<(Place, Key)>),
    /// Anything else.
    Other,
}

/// The key of an offset read when it is a literal or a bare variable.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Key {
    Int(i64),
    Str(PhpStr),
    /// A bare local variable (name without the `$`): the consumer resolves it against the
    /// env it judges the read in, as the offset family does for `$x = $a[$k]`.
    Var(String),
    /// Any other key.
    Other,
}

/// The construct that carries a [`ReadPosition`]: what PHP does with the read, which decides
/// whether a missing key, property or function is a diagnostic there (ADR-0104).
///
/// A read can sit under several constructs at once (`@f($a['k'] && $b['j'])`). The lowering
/// keeps the **weakest claim** any of them makes, in this order: write (not recorded, see
/// below), [`Self::IssetLike`], [`Self::Conditional`], [`Self::Suppressed`],
/// [`Self::CompoundRead`], [`Self::Argument`], then [`Self::Plain`]. For a call
/// [`Self::Suppressed`] comes before [`Self::Conditional`], which claims that the callee
/// exists. It is the order a
/// consumer that declines on doubt wants: each variant before [`Self::Plain`] is a reason
/// for a value-dependent family to decline or fall silent. An environment-free family (an
/// undefined function, an undeclared constant) judges in all of them except where a decided
/// guard makes the extent dead, which the guard regions and their spans say.
///
/// Two kinds of read are **not recorded**, because every family is silent on them: a read
/// in a write position (an assignment, `&` or destructuring target, whose key operands are
/// ordinary reads and are recorded), and an offset or property read under `isset`, `empty`,
/// `??` or `??=`. A class constant under those is recorded as [`Self::IssetLike`]: PHP
/// throws there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum Carrier {
    /// An operand PHP evaluates unconditionally and reads: an operand of an operator, a cast,
    /// an interpolation, `echo`, `return`, the right-hand side of `=`, an array element, the
    /// test of a ternary, the left of `&&`.
    Plain,
    /// An argument of a call. `call` is the index, in the same statement's
    /// [`Stmt::read_positions`], of the call position it is an argument of; `None` when that
    /// call is not a position (an anonymous class's constructor). `position` is the
    /// zero-based position among the written arguments, `None` for a named argument and for
    /// any argument at or after a spread, whose position the callee binds. A by-reference
    /// parameter creates the key or property instead of reading it.
    Argument { call: Option<u32>, position: Option<u32> },
    /// Evaluated only when something else holds: an arm of a ternary, the right operand of
    /// `&&`, `||`, `and`, `or`, `??` and `??=`. A `?:` left operand is [`Self::Plain`].
    Conditional,
    /// The operand of `isset` or `empty`, or the left of `??` and `??=`, for a class constant.
    IssetLike,
    /// Under `@`.
    Suppressed,
    /// The target of `++`, `--` and a compound assignment (`.=`, `+=`, ...): read, then
    /// written.
    CompoundRead,
}

/// The syntactic form of a [`StringContextSite`]. PHP converts identically in all of
/// them — the distinction exists only so a finding can name the construct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum StringContextKind {
    /// An expression embedded in a double-quoted string/heredoc (`"x $v"`, `"{$v}"`), or a
    /// backtick shell-exec string (same conversion).
    Interpolation,
    /// An `echo` operand, including the `<?= … ?>` short-tag form.
    Echo,
    /// A `print` operand.
    Print,
    /// A `(string)` cast.
    Cast,
    /// Either operand of `.`, and both sides of `.=` (reads its target in string context too).
    Concat,
    /// The computed name of a property, `$o->{$n}`. A [`ReadKind::DynName`] position, never
    /// a [`StringContextSite`].
    PropertyName,
    /// The computed name of a variable, `$$n`: as [`Self::PropertyName`].
    VariableName,
}

impl StringContextKind {
    /// How a finding names this context.
    #[must_use]
    pub fn render(self) -> &'static str {
        match self {
            StringContextKind::Interpolation => "string interpolation",
            StringContextKind::Echo => "`echo`",
            StringContextKind::Print => "`print`",
            StringContextKind::Cast => "a `(string)` cast",
            StringContextKind::Concat => "a `.` concatenation",
            StringContextKind::PropertyName => "a dynamic property name",
            StringContextKind::VariableName => "a variable-variable name",
        }
    }
}

/// One local variable a statement hands to a call — its name plus ADR-0070 evidence. The
/// syntax layer only guarantees completeness: `sites` lists EVERY occurrence in the
/// statement's call arguments, or `opaque` is set and `sites` is empty — no third state.
/// An occurrence is a bare `$v` argument or a pure offset chain rooted at one (`$v[0]`,
/// issue #609) — the root is the name recorded, since a by-ref write through the chain
/// lands in the root's binding.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct InvalidatedVar {
    /// The local variable's name, without the leading `$`.
    pub name: String,
    /// `true` if at least one occurrence is unprovable (method/static/dynamic callee, named
    /// or spread args, closure-body occurrence, embedded assignment or increment) — no site
    /// is protected.
    pub opaque: bool,
    /// The provable occurrences: callee reference + 0-based argument position (same
    /// [`NameRef`] a [`CallExpr`] carries, for project-wide resolution).
    pub sites: Vec<(NameRef, u32)>,
}

/// Placeholder span for [`Stmt`]s under construction — overwritten with the
/// real statement span by `lower_stmt` before the statement enters a trace.
const ZERO_SPAN: Span = Span { start: 0, end: 0 };

/// Who owns an analysis [`Scope`] — top-level script, free function, or class method. Method
/// scopes carry their declaring class so `$this->`/`self::`/`parent::` resolve (ADR-0001).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ScopeOwner {
    TopLevel,
    /// A free function, by the name it was written with and its namespaced identity. `fqn` is
    /// the case-preserved FQN (no leading `\`), as a [`ScopeOwner::Method`]'s `class` is:
    /// `name` alone is not unique in a file, since `namespace One { function f() {} }
    /// namespace Two { function f() {} }` declares two functions with one simple name, so a
    /// lookup of the declaration of a scope matches [`FunctionDecl::fqn`] case-insensitively
    /// against this. `name` is what a message spells.
    Function { name: String, fqn: String },
    Method { class: String, method: String },
    /// A closure/arrow-function body (ADR-0033), addressed by definition-site byte offset
    /// (the closure/`fn` keyword span start); an [`ArgValue::Closure`] naming this offset
    /// descends here. Params/effects/throws live on the [`Scope`] itself (no [`FunctionDecl`]).
    Closure { def_offset: u32 },
    /// A PHP 8.4 property hook body (issue #544), plain or constructor-promoted. `class`
    /// is the declaring class's case-preserved FQN, `property` the hooked name without
    /// its `$`; the triple is unique within a file, which is how [`Scope`] lookups
    /// address it.
    ///
    /// It runs in the declaring class's scope with `$this` bound, so it is a method body
    /// in every way the walk cares about — but it is not a method: no [`MethodDecl`]
    /// carries its signature, so, exactly as for a closure, the hook's parameters and
    /// its native return type ride on the [`Scope`] itself.
    PropertyHook { class: String, property: String, hook: HookKind },
    /// A trait's concrete method (ADR-0105). `class` is the trait's case-preserved FQN,
    /// which addresses the [`MethodDecl`] as a [`ScopeOwner::Method`]'s does; but the
    /// body runs in whichever class imports the trait, so `$this`, `self`, `static`
    /// and `parent` name no class this scope knows. The walk judges the body once with
    /// that receiver open, as it does a closure's.
    TraitMethod { class: String, method: String },
    /// A concrete method of an anonymous class (ADR-0105), addressed by the `new class`
    /// construct's byte offset and the method name, which together are unique within a
    /// file. No [`ClassDecl`] carries an anonymous class's members, so, as for a
    /// property hook, the parameters and the native return type ride on the [`Scope`]
    /// itself; and no class name binds `$this` or `self`, so the receiver is open.
    AnonMethod { def_offset: u32, method: String },
}

/// Which of a hooked property's two hooks a [`ScopeOwner::PropertyHook`] scope is.
///
/// The engine names them `$prop::get` / `$prop::set` (witnessed 8.5.9, in the
/// `TypeError` a hook raises), which is the spelling every diagnostic subject uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum HookKind {
    /// `get` — takes nothing, and must return the property's declared type
    /// (witnessed: falling off the end raises `C::$v::get(): Return value must be of
    /// type int, none returned`).
    Get,
    /// `set` — takes exactly one parameter and returns nothing. Written explicitly
    /// (`set(T $v)`) or left implicit, in which case the engine names it `$value` and
    /// types it as the property (witnessed by `ReflectionProperty::getHooks()`).
    Set,
}

impl HookKind {
    /// The hook name as PHP writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            HookKind::Get => "get",
            HookKind::Set => "set",
        }
    }
}

/// A construct on the ADR-0001 whole-scope give-up list: code the analyzer parses and then
/// declines to reason about (ADR-0046 §1 "scope havoc"). Each variant is a reason
/// [`Scope::poisoned`] is set; `scan_opaque` backs both the predicate and this inventory, so
/// `steins doctor`'s report can never drift from a hand-maintained parallel list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum OpaqueConstruct {
    /// `eval(<expr>)` — code as data (also a [`DynamismKind::Eval`] dam site).
    Eval,
    /// `include` / `include_once` / `require` / `require_once` — code pulled in at
    /// runtime, able to write any local of the including scope.
    Include,
    /// `extract(...)` — names minted into the scope from array keys.
    Extract,
    /// `compact(...)` — the scope's own names read as data.
    Compact,
    /// `$$name` / `${<expr>}` — a variable variable (read or write).
    VariableVariable,
    /// `$x = &$y` — reference assignment: two names, one cell.
    ReferenceAssign,
    /// A `&` binding written anywhere an assignment's right-hand side is not (issue
    /// #641): `['key' => &$a]`, `[&$a, 'normal', &$c]`, `foreach ($rows as &$row)`.
    /// Each ties a cell of one binding to another name exactly as [`Self::ReferenceAssign`]
    /// does — `php -r '$a = 1; $b = ["key" => &$a]; $b["key"] = 42; var_dump($a);'` prints
    /// `int(42)` at 8.5.10 — and a by-ref `foreach`'s alias outlives the loop, which is why
    /// PHP's own idiom is to `unset($row)` after one.
    ReferenceBinding,
    /// `global $x` — the local is an alias of a global cell.
    Global,
    /// `static $x` — the local outlives the call and other calls write it.
    StaticVar,
    /// `use (&$x)` — a closure captures a local by reference; poisons both the enclosing
    /// scope and the closure's own scope (ADR-0033).
    ByRefCapture,
}

impl OpaqueConstruct {
    /// Every variant, in `steins doctor`'s report order. Hand-maintained — adding a variant
    /// without extending it compiles but silently drops it, so a workspace test pins length/labels.
    pub const ALL: [Self; 10] = [
        Self::Eval,
        Self::Include,
        Self::Extract,
        Self::Compact,
        Self::VariableVariable,
        Self::ReferenceAssign,
        Self::ReferenceBinding,
        Self::Global,
        Self::StaticVar,
        Self::ByRefCapture,
    ];

    /// The construct's label as a posture report spells it — PHP's own spelling where one exists.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Eval => "eval",
            Self::Include => "include/require",
            Self::Extract => "extract",
            Self::Compact => "compact",
            Self::VariableVariable => "variable variable",
            Self::ReferenceAssign => "reference assignment",
            Self::ReferenceBinding => "reference binding",
            Self::Global => "global",
            Self::StaticVar => "static variable",
            Self::ByRefCapture => "by-ref capture",
        }
    }
}

/// One give-up-list construct, where it stands. Collected per scope (see [`Scope::opaque`]),
/// since "no local is known here" is a scope-level fact, not a file-wide one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct OpaqueSite {
    pub construct: OpaqueConstruct,
    /// The construct's source span (the outermost, when nested — the predicate stops there too).
    pub span: Span,
}

/// How a `return` hands back its value, as PHP's compiler tells the forms apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ReturnForm {
    /// `return;`
    Bare,
    /// `return <expr>;`, `return null;` included.
    Valued,
    /// The body expression of an arrow function (`fn(): T => <expr>`): a value, but
    /// PHP compiles it with no `: never` check (witnessed 8.5.11: `fn(): never => 5`).
    ArrowBody,
}

/// One `return` of a scope, where it stands (see [`Scope::returns`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReturnSite {
    pub form: ReturnForm,
    /// The `return` statement's span (an arrow function's body expression for
    /// [`ReturnForm::ArrowBody`]).
    pub span: Span,
}

/// A return hint the value domain cannot represent but PHP **enforces** at the call
/// boundary (ADR-0057 note, issue #603): the bare `array`, `object` and `iterable`
/// keywords. Each names a top the [`NativeType`] union has no member for, yet a call
/// that returns at all returns a value inside it — PHP raises a `TypeError` on the
/// callee's side otherwise — so the top is a **Verified** upper bound on the result.
///
/// Written beside [`NativeType`] rather than inside it. The union's members are the
/// types the value domain can *decide* about a value; these three only bound it, and
/// the one consumer that wants the bound is the return lane (the A2 drop oracle and
/// the declared-return arm floor). Folding them into [`NativeType`] would hand the same
/// three keywords to every parameter-side consumer, and to the declaration-only dispatch
/// path ADR-0049 A16 deliberately keeps silent.
///
/// Only the **bare** spelling, possibly parenthesized: `?array` and `array|null` stay
/// unrepresentable, as they were before #603.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum EnforcedTop {
    /// `array` — every PHP array, of any key and value type.
    Array,
    /// `object` — every object. The value domain holds no object (ADR-0035/0043), so
    /// this one reaches the contract-arm lane (`ContractTy::ObjectAny`) and nothing else.
    Object,
    /// `iterable` — exactly `array|Traversable`, which is how PHP defines the keyword.
    Iterable,
}

/// Classification of a written return type hint (`: T`), independent of whether Steins
/// lowers `T` to a [`NativeType`]. Only a fully untyped declaration (no hint) contributes
/// PHP's implicit `return null` to return-fact fallthrough (ADR-0075); `void`/`never`/other
/// don't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum RetHintKind {
    /// `: void`
    Void,
    /// `: never`
    Never,
    /// `: mixed` — the TOTAL envelope. Lowers to no [`NativeType`] like `: array` and
    /// `: object` do, but unlike them it admits every value, so the return summary reads
    /// it as no hint at all (ADR-0075 §2.4, issue #364). Everywhere else it is an ordinary
    /// written hint: a `: mixed` body that falls off its end is a runtime `TypeError`
    /// exactly as `: int` is.
    Mixed,
    /// `: array` / `: object` / `: iterable` — unrepresentable in [`NativeType`] but
    /// enforced at the boundary (issue #603). Unlike [`Self::Mixed`] the envelope is a
    /// real cut, so the return summary reads it as the hint it is and A2 drops the exits
    /// outside it; unlike [`Self::Other`] it does not refuse the summary for want of an
    /// oracle.
    Top(EnforcedTop),
    /// Any other hint — scalar, class, `?array`, union, …
    Other,
}

/// A written return type hint (`: T`) — its [`RetHintKind`] plus the source span of the
/// hint itself (the `T`, not the colon), so a diagnostic can quote the type exactly as
/// written ([`SourceTree::text_at`]): `: array`/`: mixed` lower to no [`NativeType`], so
/// `ret`/[`Scope::ret_ty`] can't name them, yet PHP's own `TypeError` does. Kind and span
/// travel together so they can't drift apart.
///
/// [`SourceTree::text_at`]: crate::SourceTree::text_at
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct RetHint {
    pub kind: RetHintKind,
    /// The hint's own file byte span; `SourceTree::text_at` maps it back to text.
    pub span: Span,
}

/// One analysis scope: top-level script, function body, or method body. Carries the linear
/// trace and a whole-scope `poisoned` flag (ADR-0001 give-up list).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Scope {
    /// `None` for the top-level script and method bodies; `Some(fqn)` for a free function
    /// body, the case-preserved FQN of [`ScopeOwner::Function`] — needed by function-world
    /// propagation paths that key on a free function. The FQN, not the simple name: two
    /// namespaces of one file may each declare a function of the same simple name.
    pub function_name: Option<String>,
    /// The precise owner of this scope (top-level / function / method).
    pub owner: ScopeOwner,
    /// The written return type hint, if any (kind + source span; see [`RetHint`]). `None`
    /// means untyped. Distinct from [`Self::ret_ty`], which collapses void/never/object/array to silence.
    pub ret_hint: Option<RetHint>,
    /// `true` when the body has `yield`/`yield from` — the call result is a `Generator`,
    /// not the trailing `return` value (ADR-0057 §5); return summaries refuse such scopes.
    pub is_generator: bool,
    /// Whether this scope is a generator declared to return by reference
    /// (`function &g()`), whose consumer can write the yielded local itself
    /// (issue #1048): a [`Stmt::suspends`] statement then forgets every local.
    pub yields_by_ref: bool,
    /// Whether the signature alone lets a by-reference parameter outlive the call
    /// (ADR-0110): the function returns by reference (`function &f(&$p)`), or it is a
    /// constructor promoting one (`private mixed &$p`).
    pub keeps_ref_params: bool,
    /// `true` if the scope has any construct defeating local value tracking (`extract`/
    /// `compact`, `global`, `static $x`, variable-variables, ref assignment, by-ref closure
    /// capture, `include`/`require`/`eval`) — no variable is ever known when poisoned.
    pub poisoned: bool,
    /// Every give-up-list construct found in this scope, in source order — the reasons
    /// [`Self::poisoned`] holds (`poisoned == !opaque.is_empty()` by construction, one
    /// `scan_opaque` walk backing both). Read by `steins doctor`'s coverage posture (ADR-0054 §9.2).
    pub opaque: Vec<OpaqueSite>,
    pub stmts: Vec<Stmt>,
    /// Every `return` of this scope's own body in source order, found on the syntax tree
    /// rather than the trace: PHP's compile-time return rules (`return.compile-fatal`)
    /// judge dead code and constructs the trace leaves opaque alike. Nested function-like
    /// bodies are their own scopes and are not descended. Empty when the scope writes no
    /// return hint, which is the only reader's premise.
    pub returns: Vec<ReturnSite>,
    /// Every instance/static method call in this scope's body, comprehensively (including
    /// calls nested in sub-expressions the trace drops to [`ArgValue::Other`]), not
    /// descending into nested scopes — the sound caller-enumeration surface the
    /// method-transform reverse sweep needs (ADR-0043 §6): a candidate method is safe to
    /// rewrite only when every reaching call is accounted for. `new` calls are omitted.
    pub method_calls: Vec<CallExpr>,
    /// Parameters of a closure/arrow scope ([`ScopeOwner::Closure`]) or a property-hook
    /// scope ([`ScopeOwner::PropertyHook`]) — no [`FunctionDecl`] to look them up on, so
    /// binding descent and native parameter seeding read them here. A `set` hook written
    /// without a parameter list carries the engine's implicit one (`$value`, typed as the
    /// property). Empty for function/method/top-level scopes (resolved via [`Self::owner`]).
    pub params: Vec<Param>,
    /// Declared native return type of a closure/arrow scope ([`ScopeOwner::Closure`]) or a
    /// `get` hook ([`ScopeOwner::PropertyHook`], where it is the property's own declared
    /// type) — no [`FunctionDecl`] carries it, so the callable-signature variance check
    /// (issue #11) reads the closure's `: R` here. `None` for no/unrepresentable hint, for
    /// a `set` hook (which returns nothing), or for any other scope.
    pub ret_ty: Option<NativeType>,
    /// Every call-like and construct-like site of a closure/arrow body ([`SiteOrigin`]), so a
    /// closure can be an effect and throw node in the fixpoints (ADR-0033 point 3); empty otherwise.
    pub sites: Vec<SiteOrigin>,
    /// Spans of `match (true)`/`match (false)` guard chains in this scope whose
    /// `default` arm is absent (ADR-0088 §5's note on issue #448) — every one is
    /// the same span [`ThrowKind::New`]'s synthetic `UnhandledMatchError` origin
    /// for the construct already carries (the `Node::Match`
    /// arm of the site scan), computed independently by `scan_guard_chain_no_default`.
    ///
    /// `lower_match_guard_chain` desugars such a chain to [`StmtKind::If`] with
    /// `else_trace: None` — deliberately (issue #431), so the guard vocabulary and
    /// the join stay the `if` path's — but that erases the one bit the coverage
    /// gate needs: whether a missing `else` is an ordinary fall-through or a
    /// `\UnhandledMatchError`. ADR-0031 keeps the trace IR itself free of
    /// syntactic-provenance bits, so the question is answered *here*, off the CST,
    /// independently of [`Self::stmts`], and consulted by the walk purely by span
    /// — the same discipline [`ForeachSite`]/[`OperandSite`] already use for a
    /// question the trace's own node shape cannot carry. Never an answer: whether
    /// a listed construct actually throws is an inference-time question (the
    /// subject's Verified domain) this pass cannot ask.
    pub guard_chain_no_default: Vec<Span>,
    /// `true` when a closure/arrow scope ([`ScopeOwner::Closure`]) was declared `static`
    /// (`static function () {}`, `static fn () => …`) — can never bind to an object or touch
    /// `$this`. A syntactic fact (ADR-0063 §2 decision 4), making `static-closure`'s binding
    /// obligation a mechanical check, not inference. Always `false` for non-closure scopes.
    pub is_static: bool,
    /// Adopted docblock of a closure/arrow scope ([`ScopeOwner::Closure`]) — no
    /// [`FunctionDecl`] exists to adopt one on, so `@return` phpdoc (issue #128) reads it
    /// here via the whitespace-gap discipline (ADR-0029, `adopt_closure_docblock`); `None`
    /// for functions/methods, which adopt on their decls.
    pub docblock: Option<String>,
    /// The by-value `use ($x)` captures of a `function (…) use (…) {…}` scope whose name
    /// the closure body never mentions (issue #186, `closure.unused-use`), computed at
    /// lowering. Three silences keep it safe: a by-ref `use (&$x)` is never listed (it's an
    /// out-channel, recorded as [`OpaqueConstruct::ByRefCapture`] instead); any `$x` mention
    /// anywhere in the body subtree (including nested closures) clears a capture, not just a
    /// read; and the whole list is empty when the body holds a name dam (`compact`/`extract`/
    /// `get_defined_vars`/`$$x`/`eval`/`include`). Empty for arrow functions and non-closures.
    pub unused_captures: Vec<UnusedCapture>,
    // undefined variables (ADR-0078, issue #194)
    /// Every read of a name this scope never binds — the firing set of `variable.undefined`
    /// (issue #194), computed at lowering like [`Self::unused_captures`]. Closed-world over
    /// the scope's own text and ordering-blind: a name bound anywhere (before, after, in a
    /// dead branch) counts as bound; a read preceding its only assignment is silence here —
    /// that's `variable.maybe-undefined`'s territory (issue #199).
    ///
    /// The list is empty — never merely shorter — where the closed world doesn't hold:
    /// * top-level script scopes, where `include` splices in the including scope's whole
    ///   symbol table, so no top-level name can ever be proven unbound from the file's text;
    /// * arrow-function scopes (`fn () => $x` auto-captures every free variable, so its reads
    ///   are the enclosing scope's question — witnessed silent: `$x = 3; fn () => $x + 1` on
    ///   8.5.9);
    /// * a scope carrying a name dam (`extract`/`compact`/`get_defined_vars`/`$$x`/`${…}`/
    ///   `eval`/`include`/`require` — the same dam [`Self::unused_captures`] uses), which can
    ///   mint or consume a binding invisibly;
    /// * reads of a superglobal, `$this`, or `$http_response_header` (engine-bound), filtered
    ///   at collection.
    ///
    /// `isset($x)`/`empty($x)`/`$x ?? d`/`unset($x)`/`@$x` reads are also excluded, since PHP
    /// legalizes them (witnessed silent at 8.5.9) — ADR-0078 §3 defers that reading entirely.
    ///
    /// One residue is left for the checker: a bare `$x` passed to a statically-named function
    /// may be an out-parameter, needing the cross-file index to know if the callee declares
    /// `&$p` (ADR-0077's by-value oracle) — collected here, subtracted in `steins-infer`.
    /// Every other call shape binds its bare-variable arguments outright.
    pub undefined_reads: Vec<UndefinedRead>,
    /// Reads of names some paths through this scope reach unbound (ADR-0081, issue #267) —
    /// the firing set of `variable.maybe-undefined`, disjoint from [`Self::undefined_reads`]
    /// by construction: a name bound nowhere is the definite id's, bound somewhere is this one's.
    ///
    /// Produced by the binding-presence pass: walks statements in program order over a
    /// three-valued lattice, subtracts a provably terminating branch arm, iterates loops to a
    /// fixpoint, consumes `isset`/`empty` guards with polarity. Inherits every silence
    /// [`Self::undefined_reads`] documents, plus one of its own: a `goto`/label anywhere dams
    /// the pass (unbounded jump target).
    ///
    /// Same [`Self::ref_arg_candidates`] residue, with one refinement: an out-parameter binds
    /// from its call site forward, so a candidate subtracts only the reads that follow it.
    pub maybe_undefined_reads: Vec<UndefinedRead>,
    /// Every bare-variable positional argument at a function call in this scope — the
    /// out-parameter candidates [`Self::undefined_reads`] can't settle alone, since whether
    /// `f($x)` writes `$x` needs the cross-file index.
    ///
    /// Recorded independently of [`Self::undefined_reads`]: an out-parameter is a binding
    /// form and must not depend on whether its argument was collected as a read — it isn't:
    /// `@proc_open($cmd, $spec, $pipes)` inside an error-control guard withholds `$pipes`
    /// from the read list while PHP still binds it (symfony/console's `Terminal.php`).
    ///
    /// Only plain function calls appear here — every other call shape has no callee name to
    /// resolve, so it binds bare-variable arguments outright at lowering. Empty whenever
    /// [`Self::undefined_reads`] is.
    pub ref_arg_candidates: Vec<UndefinedRead>,
    // end undefined variables (ADR-0078, issue #194)
}

impl Scope {
    /// The instance, static or first-class-callable method call of this scope's body at
    /// exactly `span`, as [`Self::method_calls`] lists it. `None` for any other span.
    #[must_use]
    pub fn method_call_at(&self, span: Span) -> Option<&CallExpr> {
        call_at_span(&self.method_calls, span)
    }
}

/// The call at exactly `span` in a list the lowering built in source order (parents before
/// the calls inside them): the list is non-decreasing in `span.start`, so the calls that
/// start where `span` does are contiguous and found by bisection.
pub(crate) fn call_at_span(calls: &[CallExpr], span: Span) -> Option<&CallExpr> {
    let from = calls.partition_point(|c| c.span.start < span.start);
    calls[from..].iter().take_while(|c| c.span.start == span.start).find(|c| c.span == span)
}

/// One by-value `use ($x)` capture a closure body never mentions — an entry of
/// [`Scope::unused_captures`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct UnusedCapture {
    /// The captured name without the leading `$`.
    pub name: String,
    /// The file byte span of the `$x` token in the `use (…)` clause.
    pub span: Span,
}

// undefined variables (ADR-0078, issue #194)

/// One read of a name its scope never binds — an entry of
/// [`Scope::undefined_reads`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct UndefinedRead {
    /// The read name without the leading `$`.
    pub name: String,
    /// The file byte span of the `$x` token at the read, also what `lower_argument_list`
    /// records for a bare-variable positional argument — the join the checker's
    /// out-parameter subtraction keys on.
    pub span: Span,
}

// end undefined variables (ADR-0078, issue #194)

// unset pseudo-type (ADR-0087 §4, issue #396)

/// One read of a name a top-level `/** @var T|unset $x */` may have declared
/// possibly-unbound — a **candidate** for `phpdoc.maybe-undefined`, an entry of
/// [`UnsetSeedFacts::reads`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct UnsetSeedRead {
    /// The read name without the leading `$`.
    pub name: String,
    /// The file byte span of the `$x` token at the read — the same key
    /// [`UndefinedRead::span`] carries, so the out-parameter subtraction joins.
    pub span: Span,
    /// Byte offset of the statement whose adopted docblock seeded the name, so the
    /// confirming reader can reach that docblock through [`SourceTree::stmt_docblock`].
    ///
    /// [`SourceTree::stmt_docblock`]: crate::SourceTree::stmt_docblock
    pub seed_stmt: u32,
}

/// What lowering can say alone about the `unset` pseudo-type idiom (ADR-0087 §4):
/// the reads a declared-possibly-unbound name reaches without a discharging guard,
/// over the top-level script scope.
///
/// **These are candidates, not findings**, and the split is forced rather than
/// chosen. Deciding that `@var \DateTime|unset $x` carries the pseudo-type means
/// lowering the tag, which is `steins-phpdoc`/`steins-contract` work this crate has
/// no edge to; and the CST does not outlive [`SourceTree::parse`], so a caller that
/// *can* lower it cannot hand back seeds afterwards. So the pass runs here over a
/// **syntactic superset** of the seeds — every `$name` token of an adjacent docblock
/// whose text contains the substring `unset`, which is the only spelling any
/// lowering can reach the `ContractTy::Unset` leaf from — and `steins-infer` confirms
/// each candidate by lowering the named tag before emitting. The superset can only
/// ever be too large; an unconfirmed candidate emits nothing.
///
/// Top-level scope only. ADR-0081 §6's silence over a script scope is deliberate —
/// an included file inherits the includer's symbol table, so the CST cannot claim
/// absence — and an explicit `|unset` is exactly the declaration that lifts it, for
/// the declared name and nothing else.
///
/// [`SourceTree::parse`]: crate::SourceTree::parse
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct UnsetSeedFacts {
    /// The candidate reads, in source order.
    pub reads: Vec<UnsetSeedRead>,
    /// The top-level out-parameter candidates, restricted to the seeded names — the
    /// same residue [`Scope::ref_arg_candidates`] leaves the checker, which the script
    /// scope never collects because it reports neither `variable.*` id.
    pub ref_arg_candidates: Vec<UndefinedRead>,
}

// end unset pseudo-type (ADR-0087 §4, issue #396)

/// A recovered parse error with its span (ADR-0003: error-tolerant).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

/// The lexical form of a source [`Comment`] — the trivia shapes the `@steins-ignore`
/// channel reads (ADR-0023); doc-blocks are exposed too, in case a directive sits in one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum CommentKind {
    /// `// …` single-line comment.
    Line,
    /// `# …` hash comment.
    Hash,
    /// `/* … */` block comment.
    Block,
    /// `/** … */` doc-block comment.
    DocBlock,
}

/// A comment trivium recovered from the parse (ADR-0023 inline-ignore channel). `text` is
/// the raw spelling including delimiters; the suppression layer scans it for `@steins-ignore`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct Comment {
    pub kind: CommentKind,
    pub span: Span,
    pub text: String,
}

/// A statically-judgeable form of an `include`/`require` path argument (ADR-0046 §2). Only
/// decidable shapes are represented; everything else is [`IncludePath::Unproven`] — sound,
/// since an unprovable path could pull in out-of-universe code (e.g. compiled template
/// caches) that calls any function with no visible call site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum IncludePath {
    /// A fully-proven literal path (`'inc/util.php'`, or literal-only concatenation
    /// `'a'.'b'`), resolved against the analyzed universe (relative → including file's dir).
    Literal(String),
    /// `__DIR__ . '<suffix>'` — directory-relative literal; the proven suffix resolves
    /// against the including file's own directory (the common project-relative include idiom).
    DirRelative(String),
    /// A path that is not statically proven (a variable, a call, a non-literal
    /// concatenation): a caller-enumeration obstacle.
    Unproven,
}

/// The kind of a dynamic-code construct that can invisibly reach code the
/// call-site sweep cannot see (ADR-0046 §2, "universe havoc").
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum DynamismKind {
    /// `eval(<expr>)` — code as data; can call any function with no CST call site.
    Eval,
    /// `include`/`include_once`/`require`/`require_once <path>` — pulls in code; carries
    /// the lowered path so provenness/in-universe resolution is judgeable.
    Include(IncludePath),
    /// A `class_alias(...)` call with a runtime-minted name argument (ADR-0046 §2, ADR-0049
    /// §2), unresolvable by the reference scan. A `class_alias` with both names known at
    /// compile time (literals or `X::class`, issue #36) contributes a [`ClassAliasEdge`]
    /// instead and isn't a dam site. The finding-breadth dam treats this as a dam site;
    /// transform obstacle detection does not (ADR-0049).
    ClassAlias,
    /// A `define(...)` call with a runtime-minted name argument (ADR-0078, issue #198) — a
    /// computed name mints a constant nobody can enumerate, the exact parallel to
    /// [`Self::ClassAlias`]. A `define()` with a literal name instead contributes a
    /// [`GlobalConstDecl`] and isn't a dam site. Damming is narrower than "any dynamism":
    /// read only by the `constant.undefined` ladder, since `define()` can't mint a function or class.
    DefineDynamic,
    /// A `dl(...)` call (issue #928): loads an extension at run time, so the set of loaded
    /// extensions — and every function, class and constant they bring — is no longer what
    /// the boot surface reports. Read by the `extension_loaded()` guard fold, which turns
    /// `Maybe` when any such site stands, and by the constant ladder (any site closes it).
    ExtensionLoad,
}

/// One dynamic-code construct in a file (ADR-0046 §2), collected file-wide (every scope,
/// including nested bodies) — distinct from the coarse per-scope [`Scope::poisoned`]
/// value-havoc flag: this records invisible callers/out-of-universe code, a different
/// soundness hole.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct DynamismSite {
    pub kind: DynamismKind,
    /// The construct's source span (its starting line is the vouching key).
    pub span: Span,
}

/// A reflection-driven invocation shape: code reaching a function/method through a value
/// rather than a call site, invisible to the call-site sweep (issue #30). Unlike
/// [`OpaqueConstruct`], this doesn't poison a scope or dam a claim — the list is a guess
/// until measured: shapes named by a cross-analyzer survey, recognized syntactically and so
/// both over- and under-inclusive, inventoried so the guess can be corrected against a corpus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ReflectionKind {
    /// `$r->invoke(...)` / `$r->invokeArgs(...)` — any `->invoke*()` method call
    /// (`ReflectionMethod`, `ReflectionFunction`, `Closure::__invoke`).
    Invoke,
    /// `$r->newInstance(...)` / `->newInstanceArgs(...)` /
    /// `->newInstanceWithoutConstructor()` — any `->newInstance*()` method call.
    NewInstance,
    /// `Closure::bind($fn, $obj, <computed>)` — a rebind whose scope argument isn't a
    /// literal class name (string literal or `X::class`), so the bound private/protected
    /// surface isn't statically known. Literal-scope binds and `$fn->bindTo(...)` aren't
    /// counted — the guess stays narrow.
    ClosureBindComputedScope,
    /// `func_get_args()` inside a declaration whose signature declares any type (param or
    /// return hint): the signature says one thing, the body reads another argument list entirely.
    FuncGetArgsInTypedSignature,
}

impl ReflectionKind {
    /// Every variant, in report order.
    pub const ALL: [Self; 4] =
        [Self::Invoke, Self::NewInstance, Self::ClosureBindComputedScope, Self::FuncGetArgsInTypedSignature];

    /// The kind's label as a posture report spells it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Invoke => "->invoke*()",
            Self::NewInstance => "->newInstance*()",
            Self::ClosureBindComputedScope => "Closure::bind (computed scope)",
            Self::FuncGetArgsInTypedSignature => "func_get_args() in a typed signature",
        }
    }
}

/// One reflection-driven invocation site, collected file-wide like [`DynamismSite`].
/// Consumed only by `steins doctor`'s coverage posture — no checker/dam/transform reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReflectionSite {
    pub kind: ReflectionKind,
    pub span: Span,
}

/// A compile-time `class_alias('Target', 'Alias')` edge (ADR-0049 §2 / A2iii): both
/// arguments name a class at compile time (literal, or `X::class` resolved via namespace
/// context, issue #36), so the alias resolves for existence purposes to the target's
/// declaration site. Folded into the project index sharing the duplicate-declaration
/// discipline: a collision with a textual decl, or two alias edges for one name, marks the
/// FQN `Ambiguous`. FQNs are lowercase-normalized, leading `\` stripped, like
/// [`ClassDecl::fqn`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ClassAliasEdge {
    /// The alias name being minted (`class_alias`'s 2nd arg), lowercase FQN.
    pub alias_fqn: String,
    /// The existing class the alias points at (`class_alias`'s 1st arg), lowercase FQN.
    pub target_fqn: String,
    /// The `class_alias(...)` call's source span.
    pub span: Span,
}

/// A global constant declaration (ADR-0078, issue #198): a `const FOO = …;` statement
/// outside any class-like (resolved against its namespace, like a function), or a
/// `define('FOO', …)` call with a literal name. Class constants are a different namespace
/// ([`ClassDecl::consts`], issue #197) and never appear here.
///
/// The two forms differ: `const` declares into the current namespace, while `define()`
/// always takes an absolute name — `define('FOO', 1)` inside `namespace App;` declares the
/// global `FOO`, not `App\FOO` (`php -r`-witnessed). A `define()` with a non-literal name
/// contributes a [`DynamismKind::DefineDynamic`] dam site instead (same split as
/// `class_alias`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct GlobalConstDecl {
    /// The declared name, normalized by [`normalize_const_fqn`]: leading `\`
    /// stripped, namespace segments lowercased, the final segment case-preserved.
    pub fqn: String,
    /// The declaration's source span.
    pub span: Span,
    /// **The declared value, when it is a literal** (ADR-0094 §4): the same-file
    /// reader binds it for reads in this file, from the declaration the walk has
    /// already parsed — no sidecar, no generation input.
    ///
    /// `None` for a non-literal initializer (`const A = B * 2;`, an array, a
    /// constant expression over other constants). Those decline rather than
    /// being folded here: the fold would need an evaluation order this lowering
    /// does not have, and a declaration whose value depends on another file's is
    /// the cross-file slice ADR-0094 §4 defers.
    pub value: Option<ArgValue>,
    /// Whether the declaration sits below anything but the program root and its
    /// namespace — an `if`, a loop, a function body (ADR-0049 A2i's own flag,
    /// which the class and function lowerings already carry).
    ///
    /// A conditional definition declines (ADR-0094 §4): `if (!defined('X'))
    /// define('X', 1);` states what the value is *when this branch runs*, and a
    /// reader that took it would report one arm of a fork as the answer.
    pub conditional: bool,
    /// **The declared value when it is a `new` of a statically named class** (PHP 8.1
    /// `const FOO = new Bar(1);`, issue #1154): the [`ArgValue::New`] a local assignment
    /// of the same expression lowers to, a spread argument dropped as there. Apart from
    /// [`Self::value`], which keeps literals only. Appended after [`Self::conditional`].
    pub init_new: Option<ArgValue>,
}

/// Normalize a global constant name into the index's matching key: leading `\` stripped,
/// namespace segments lowercased, final segment left exactly as written.
///
/// PHP's split, not a convenience: constant names are case-sensitive (`define('Foo',1)`
/// leaves `defined('FOO')` false) while the namespace prefix is case-insensitive — with
/// `namespace App; const LOCAL = 'l';`, both `defined('App\LOCAL')` and `defined('app\LOCAL')`
/// are true, `defined('App\local')` false (`php -r`-witnessed on 8.5.9). No version fork:
/// `define()`'s case-insensitive 3rd argument died in PHP 8.0, workspace floor is 8.1
/// (ADR-0011).
#[must_use]
pub fn normalize_const_fqn(name: &str) -> String {
    let name = name.trim_start_matches('\\');
    match name.rfind('\\') {
        Some(pos) => format!("{}{}", name[..=pos].to_ascii_lowercase(), &name[pos + 1..]),
        None => name.to_owned(),
    }
}

/// An anonymous class declaration's inheritance edges (ADR-0049 A4, descendant-closure
/// obstacle detection). Anonymous classes (`new class extends Report {...}`) carry no FQN
/// and never enter the class index, so a "completely enumerated" descendant set of a union
/// member could silently miss one. The declared-receiver lane (S6) reads these edge-only
/// lowerings (parent + implements, no members) to taint closure: any anon-class edge
/// resolving to — or `Unknown` against — a union member forces `Unknown`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct AnonClassEdge {
    /// The `extends` parent as written, if any.
    pub parent: Option<NameRef>,
    /// The interfaces the anonymous class `implements`.
    pub implements: Vec<NameRef>,
    /// Whether the body declares a `__destruct` method, or aliases an imported trait's
    /// method `as __destruct` (ADR-0100 §7): the destructor the class runs itself.
    pub declares_destructor: bool,
    /// The traits the body imports, as written (resolved by
    /// [`crate::SourceTree::resolve_class_fqn`]): what the body brings in that is not lowered.
    pub used_traits: Vec<NameRef>,
    /// The names its trait adaptations give ([`ClassDecl::trait_aliases`]).
    pub trait_aliases: Vec<TraitAlias>,
    /// The classes the body's non-static properties, and its constructor's promoted
    /// parameters, are hinted with, as written (`self` and `parent` excluded).
    pub held_classes: Vec<NameRef>,
    /// Whether one of those hints is `parent`, which names the class's own `extends` parent.
    pub holds_parent: bool,
    /// Each property and promoted constructor parameter of the body by name and hint, which
    /// the property drops read for a subclass of the enclosing class (ADR-0100 §7).
    pub props: Vec<TraitProp>,
    /// Whether the class is written `new readonly class`.
    pub is_readonly: bool,
    /// The body's own properties, lowered as a named class's are, when it imports a trait
    /// they are composed with (issue #545); empty for a body that imports none.
    pub properties: Vec<PropertyDecl>,
    /// Beside [`Self::properties`], the names of the body's hooked properties
    /// ([`ClassDecl::hooked_properties`]).
    pub hooked_properties: Vec<String>,
    /// The `new class` construct's source span.
    pub span: Span,
}

/// A name a trait adaptation gives a method: `use T { T::stop as halt; }`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct TraitAlias {
    /// The method renamed, without the trait it is written with.
    pub method: String,
    pub alias: String,
}

/// A docblock PHP's reflection reads for a declaration that no lowered declaration carries
/// (ADR-0109 §2.1): one the adoption rule (ADR-0029) does not take, or an anonymous class's.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ReflectedDoc {
    /// Where the declaration's name starts; a closure's or an anonymous class's keyword.
    pub at: u32,
    pub of: ReflectedOf,
    pub text: String,
}

/// What a [`ReflectedDoc`] stands on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum ReflectedOf {
    /// A function, a method, a class-like or a closure, whose own `docblock` is another or
    /// none.
    Declaration,
    AnonymousClass,
    /// A method of an anonymous class, by its name.
    AnonymousMethod(String),
}

/// A `new self`, `new static` or `new parent`, which lowers to no [`CallExpr`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct KeywordNew {
    pub class: StaticClass,
    /// The whole `new` expression.
    pub span: Span,
}

/// One `foreach` statement, lowered for the loop→`array_map` transform (ADR-0076). Every
/// `foreach` in a file produces one, so the transform's refusal distribution measures how
/// narrow v1 is instead of hiding it (ADR-0076 §4). Syntax reports shape only — purity,
/// `array`/`is_list` proof, and rewrite legality are inference questions answered elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ForeachSite {
    /// The whole `foreach (…) …` statement's span — what the rewrite replaces,
    /// together with [`Self::prev_stmt`]'s span.
    pub span: Span,
    /// The iterated expression when it is a plain `$var` (no `$`); `None` for
    /// every other subject (a call, a property, an offset read, …).
    pub subject: Option<String>,
    /// `true` for the `$k => $v` key form.
    pub key_binding: bool,
    /// `true` when the value target is bound by reference (`as &$v`).
    pub by_ref_binding: bool,
    /// The value target when it is a plain `$var`; `None` for a destructuring
    /// (`as [$a, $b]` / `as list($a, $b)`) or otherwise non-variable target.
    pub value_var: Option<String>,
    /// The body's lowered shape.
    pub body: ForeachBodyShape,
    /// The immediately preceding sibling statement, when `foreach` isn't its block's first statement.
    pub prev_stmt: Option<PrevStmt>,
    /// The end offset of the enclosing variable scope (function/method/closure body, else
    /// the file), so a consumer can scan the remainder for an outliving iteration variable (ADR-0076 §3).
    pub scope_end: u32,
}

/// The statement immediately preceding a [`ForeachSite`], reduced to what the adjacency
/// rule needs: its span (the rewrite consumes it) and whether it's an accumulator initializer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct PrevStmt {
    /// The preceding statement's own span.
    pub span: Span,
    /// The assignment target when the statement is `$name = <anything>;` with the
    /// plain `=` operator and a bare variable lvalue; `None` otherwise.
    pub assign_target: Option<String>,
    /// `true` when that assignment's right-hand side is an empty array literal (`[]` or `array()`).
    pub assigns_empty_array: bool,
}

/// A [`ForeachSite`] body's lowered shape.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct ForeachBodyShape {
    /// How many statements the body holds (`0` for `{}` / a bare `;`).
    pub stmt_count: usize,
    /// The append, when the body is exactly one `$acc[] = <expr>;` statement.
    pub append: Option<AppendStmt>,
    /// `true` when the body has a `break`/`continue`/`return`/`goto` outside any nested
    /// function-like body — the loop can end early, so no whole-array rewrite reproduces it.
    pub early_exit: bool,
}

/// The single `$acc[] = <expr>;` statement of an eligible loop body.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct AppendStmt {
    /// The accumulator variable's name (no `$`).
    pub acc: String,
    /// The appended expression's span — the arrow function's body, verbatim.
    pub value_span: Span,
    /// Every direct variable the appended expression mentions, first-seen order (nested
    /// function-likes included: an arrow body reads the enclosing scope by value).
    pub value_vars: Vec<String>,
    /// `true` when the appended expression writes a variable (embedded assignment, `++`,
    /// `--`) — `fn` captures by value, so such a write isn't equivalence-preserving under the rewrite.
    pub value_writes: bool,
    /// `true` when the appended expression carries a construct the effect scan doesn't
    /// model as a call: `new`/`clone`/`yield`/backtick shell-exec/an ADR-0001 poison
    /// construct, or a scope-sensitive builtin (`compact`/`get_defined_vars`/`func_get_args`/`func_num_args`).
    pub value_unmodelled: bool,
}

// invalid operands (ADR-0078, issue #191)

/// One operator application whose operand types PHP's own arithmetic table can refuse:
/// arithmetic/bitwise/shift binary operators, or unary `-`/`+`/`~` (issue #191). Both
/// operands lower to [`ArgValue`] — the value IR where a literal `[]` and a `$var` carrying
/// an env fact are spelled the same way — so `type.invalid-operand` reads one shape.
/// Purely syntactic, like [`ForeachSite`]: what the operands are is `steins-infer`'s question.
///
/// Three operator families are deliberately absent: `.` (array-in-concat warns, not fatal —
/// issue #193's territory); every comparison (`php -r`-witnessed legal on 8.5.9 for every
/// operand pair, arrays and objects included); `++`/`--` (fatal on an array, but a mutation
/// statement, not an operand expression — out of v1's reach).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub struct OperandSite {
    /// The whole operator application's span (`$a + $b`, `-$a`) — where the finding points.
    pub span: Span,
    /// The operator and its lowered operands.
    pub kind: OperandSiteKind,
    /// The span of the innermost enclosing function-like body (function, method, closure,
    /// arrow function, property hook), or `None` at file scope. Keeps a site inside a
    /// closure from being judged against the enclosing scope's env — `fn() => $s + 1`'s `$s`
    /// is the closure's own binding, so the consumer requires its judged statement to lie inside this body.
    pub enclosing_body: Option<Span>,
}

/// The operator half of an [`OperandSite`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum OperandSiteKind {
    /// A binary application `lhs <op> rhs`.
    Binary {
        /// The operator.
        op: BinaryOperandOp,
        /// The left operand, lowered.
        lhs: ArgValue,
        /// The right operand, lowered.
        rhs: ArgValue,
    },
    /// A unary prefix application `<op> operand`.
    Unary {
        /// The operator.
        op: UnaryOperandOp,
        /// The operand, lowered.
        operand: ArgValue,
    },
}

/// The binary operators whose operand types PHP's arithmetic table can refuse. `.`, `??`,
/// comparisons, and logical operators are excluded (see [`OperandSite`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum BinaryOperandOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Mod,
    /// `**`
    Pow,
    /// `&`
    BitAnd,
    /// `|`
    BitOr,
    /// `^`
    BitXor,
    /// `<<`
    ShiftLeft,
    /// `>>`
    ShiftRight,
}

impl BinaryOperandOp {
    /// The operator as written, for the diagnostic sentence.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOperandOp::Add => "+",
            BinaryOperandOp::Sub => "-",
            BinaryOperandOp::Mul => "*",
            BinaryOperandOp::Div => "/",
            BinaryOperandOp::Mod => "%",
            BinaryOperandOp::Pow => "**",
            BinaryOperandOp::BitAnd => "&",
            BinaryOperandOp::BitOr => "|",
            BinaryOperandOp::BitXor => "^",
            BinaryOperandOp::ShiftLeft => "<<",
            BinaryOperandOp::ShiftRight => ">>",
        }
    }
}

/// The unary prefix operators whose operand type PHP can refuse. `!` is not here — it's
/// total (`php -r`-witnessed legal on every operand kind, including arrays and objects).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "persist", derive(serde::Serialize, serde::Deserialize))]
pub enum UnaryOperandOp {
    /// `-`
    Minus,
    /// `+`
    Plus,
    /// `~`
    BitNot,
}

impl UnaryOperandOp {
    /// The operator as written, for the diagnostic sentence.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            UnaryOperandOp::Minus => "-",
            UnaryOperandOp::Plus => "+",
            UnaryOperandOp::BitNot => "~",
        }
    }
}

// end invalid operands (ADR-0078, issue #191)
