//! The project view: the files analyzed together and their symbol index —
//! [`FileUnit`], [`Index`], the magic-member obstacles (ADR-0046), the `Diagnostic` /
//! `Fix` records every pass emits, the vendor-path test, and the
//! `[effects.attribution]` keys that name nothing in the index.

use std::collections::{BTreeMap, HashMap, HashSet};

use steins_db::{
    AnonymousClass, DeclSite, EffectsPolicy, MergedTables, PackageShard, ProjectIndex, Resolve,
    ShardSite, SourceFile, fallback_package_key, merge_shards,
};
use steins_syntax::{NameRef, RefKind, SourceTree};

use crate::absence::magic_obstacles_in_reach;
use crate::cx::Cx;
use crate::suppress::Facet;

/// Whether a diagnostic path lies inside a `vendor/` directory (ADR-0015).
///
/// **The floor, not the rule.** This is the directory-name guess: a path with a
/// `vendor` component — a top-level `vendor/…` or any nested `…/vendor/…` — is
/// vendor. It is right for the common Composer install and wrong for a tree that
/// vendors elsewhere, so the answer a run actually uses comes from
/// [`ProjectLayout::is_vendor`], which reads the project's own `composer.json`
/// and falls back to this. Kept public for callers that have no project in hand.
///
/// Vendor code is fully indexed and inferred (shapes/values/effects flow through
/// it) either way; only its diagnostics are off by default.
///
/// [`ProjectLayout::is_vendor`]: steins_db::ProjectLayout::is_vendor
pub fn is_vendor_path(path: &str) -> bool {
    steins_db::fallback_is_vendor(path)
}

/// A proof-layer finding. Kept deliberately flat so the CLI can render text or
/// JSON without knowing anything about the analysis.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub id: &'static str,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
    /// The registry-declared facet this finding carries (ADR-0050 §4), or `None`
    /// for ids that declare no facet. v1: `Some(Facet::Origin(_))` on
    /// `throw.undeclared` only, computed at emit time from walk-local data (the
    /// measurement note's same-file-plus-own-origin rule). Additive — the
    /// `--format json` output shows it as an extra key only when present, and the
    /// value never participates in a check's inference behavior. It *does* take
    /// part in equality/hash, but harmlessly: two findings that were previously
    /// equal share an origin file+offset and so compute the same facet.
    pub facet: Option<Facet>,
    /// The fix-it this finding carries as a first-class payload (ADR-0010), or
    /// `None` for the many findings whose remedy is a judgment call. v1: only
    /// the explicit dump pair (`debug.type` / `debug.phpdoc-type`) ships one —
    /// delete the whole dump expression-statement, the remedy ADR-0053 itself
    /// names. Additive like `facet`: the `--format json` output shows it as an
    /// extra key only when present, `check --fix` applies it, and the value
    /// never participates in a check's inference behavior. Equality/hash
    /// participation is likewise harmless — equal findings compute equal fixes.
    pub fix: Option<Fix>,
}

/// The mechanical remedy a diagnostic carries (ADR-0010): byte-span edits
/// that, applied together, resolve the finding. The edit shape mirrors
/// steins-edit's `Edit` (path + `[start, end)` byte span + replacement), so
/// the CLI can pour a run's fixes into one atomic `EditPlan` — and a JSON
/// consumer can apply them with the same splice — without translation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fix {
    /// A short human label of the remedy ("remove the dump statement").
    pub title: &'static str,
    /// The non-overlapping edits, in file order.
    pub edits: Vec<FixEdit>,
}

/// One byte-span replacement of a [`Fix`]: splice `replacement` over the
/// `[start, end)` byte range of `path`'s current contents. Deletion is an
/// empty replacement; insertion is a zero-width span.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixEdit {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub replacement: String,
}

// ---------------------------------------------------------------------------
// The project view: the files analyzed together and their symbol index.
// ---------------------------------------------------------------------------

/// One file in the analyzed project: its diagnostic path and its lowered tree.
/// The tree owns everything else the analysis needs (functions, classes,
/// scopes, positions, namespace contexts).
///
/// The tree is a [`LazyTree`] rather than a [`SourceTree`] because issue #516's
/// whole point is that a warm run must not decode one per file. Every use site
/// reads it through `Deref`, so the analysis cannot tell the difference and
/// nothing about a walk changes; what changes is *when* the bytes are decoded,
/// and for a warm run the answer is "only where a walk actually reaches".
#[derive(Clone, Copy)]
pub struct FileUnit<'a> {
    pub path: &'a str,
    pub tree: &'a LazyTree<'a>,
}

/// A lowered tree that may not have been decoded yet (issue #516).
///
/// **Why this exists.** Before this seam, every entry point handed the project
/// checking core a fully decoded [`SourceTree`] per file, so a warm run
/// decoded the whole universe whatever the edit was — 40 ms of a 70 ms
/// no-change rebuild on a 341-file target, and O(universe) by construction.
/// The phases that forced that decode read only *summaries* of a tree (the
/// dam row, the never-returning names, the affected set's footprint, the
/// fixpoints' own rows), and those now persist per file. What is left needing
/// a real tree is a **walk** — the file's own, plus whatever its binding
/// descent and class-chain walks reach, which is not knowable in advance and
/// is why the answer is laziness rather than a pre-computed load list.
///
/// **Deref, deliberately.** A file's tree is read from some 228 places in this
/// crate, most of them `cx.units[file].tree.something()`. Making the load a
/// `Deref` keeps every one of those spellings and makes it impossible to
/// forget: there is no way to reach the tree that does not go through the
/// load. The cost is that a load cannot report failure — which is right, since
/// a payload that will not decode falls back to re-parsing the sealed text and
/// a re-parse *is* the payload (parsing is a pure function of bytes).
pub struct LazyTree<'a> {
    /// A tree the caller already holds and only lends — the salsa path, whose
    /// parses are owned by the database.
    borrowed: Option<&'a SourceTree>,
    /// A tree this handle owns: set up front by [`Self::ready`], or produced
    /// on first use by [`Self::load`].
    cell: std::sync::OnceLock<SourceTree>,
    /// How to produce the tree on first use — decode the artifact payload, or
    /// re-parse the sealed text if that fails. `None` for a tree already in
    /// hand either way.
    load: Option<Box<dyn Fn() -> SourceTree + Send + Sync + 'a>>,
}

impl<'a> LazyTree<'a> {
    /// A tree the caller owns and lends — the salsa path.
    #[must_use]
    pub fn borrowed(tree: &'a SourceTree) -> Self {
        Self { borrowed: Some(tree), cell: std::sync::OnceLock::new(), load: None }
    }

    /// A tree already in hand — the cold path, every test, every single-file
    /// entry point. Decoding never happens because there is nothing to decode.
    #[must_use]
    pub fn ready(tree: SourceTree) -> Self {
        let cell = std::sync::OnceLock::new();
        let _ = cell.set(tree);
        Self { borrowed: None, cell, load: None }
    }

    /// A tree that will be produced on first use. `load` must be
    /// deterministic and total: it is called at most once, and its answer is
    /// what the analysis sees.
    #[must_use]
    pub fn deferred(load: impl Fn() -> SourceTree + Send + Sync + 'a) -> Self {
        Self { borrowed: None, cell: std::sync::OnceLock::new(), load: Some(Box::new(load)) }
    }

    /// Whether this handle was deferred and has since been produced — the
    /// counter the no-change oracle reads ("a warm no-change run decodes zero
    /// trees"). `false` for a tree that was never deferred: nothing was
    /// decoded on its account either.
    #[must_use]
    pub fn was_loaded(&self) -> bool {
        self.load.is_some() && self.cell.get().is_some()
    }

    /// Whether this handle is deferred and still unproduced — a tree the run
    /// never needed.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.load.is_some() && self.cell.get().is_none()
    }
}

impl From<SourceTree> for LazyTree<'_> {
    fn from(tree: SourceTree) -> Self {
        Self::ready(tree)
    }
}

impl std::ops::Deref for LazyTree<'_> {
    type Target = SourceTree;

    fn deref(&self) -> &SourceTree {
        if let Some(tree) = self.borrowed {
            return tree;
        }
        self.cell.get_or_init(|| {
            self.load.as_ref().expect("a LazyTree is borrowed, ready or deferred")()
        })
    }
}

impl std::fmt::Debug for LazyTree<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.cell.get() {
            Some(tree) => f.debug_tuple("LazyTree").field(tree).finish(),
            None => f.write_str("LazyTree(<not yet loaded>)"),
        }
    }
}

/// A declaration's position within the project view: the file's index in the
/// [`FileUnit`] slice, and the declaration's index in that file's list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) file: usize,
    pub(crate) index: usize,
}

/// What declares a property, by name and static-ness (ADR-0100 §7, issue #1003): the
/// question "may a subclass declare it" is one lookup instead of a walk over every class.
/// Sorted and deduplicated, so the table is a function of the declarations and not of the
/// order they were read in.
#[derive(Debug, Default)]
pub(crate) struct PropertyDeclarers {
    /// `(property, is static)` to the class-likes (identities, a trait included) and the
    /// anonymous classes that declare it.
    pub(crate) declarers: HashMap<(String, bool), Vec<PropertyDeclarer>>,
    /// A trait's identity to the class-likes that import it directly.
    pub(crate) importers: HashMap<String, Vec<String>>,
    /// A class-like name declared more than once (lowercase) to every declaration, as a file
    /// slot and a class index: what the name may stand for.
    pub(crate) duplicates: HashMap<String, Vec<(usize, usize)>>,
}

/// One declaration of a property.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PropertyDeclarer {
    /// A class-like, by identity: a class, or a trait whose importers declare it.
    Named(String),
    /// A property of an anonymous class's body, or one it imports from a trait, its hint
    /// resolved: the `extends` parent and the classes the hint names.
    Anonymous { parent: Option<String>, classes: Vec<String>, parent_hint: bool },
}

/// The outcome of resolving an FQN against the in-memory project index.
#[derive(Clone, Copy)]
pub(crate) enum Res {
    Absent,
    Unique(Site),
    Ambiguous,
}

/// The A14 silence-obstacle record (ADR-0049 A14, issue #195). Defined beside
/// the package-shard builder since issue #486 — the obstacle table is one of
/// the per-package tables the generation merge recomputes — and re-exported
/// here unchanged, where its consumers live.
pub use steins_db::MagicObstacle;

/// A table built on first use from the rest of the index. It carries no fact of
/// its own, so two indexes are equal whatever either has built.
#[derive(Default)]
struct Lazy<T>(std::sync::OnceLock<T>);

impl<T> PartialEq for Lazy<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The project symbol index in the analysis's own `Site` terms (a file *index*,
/// not a salsa handle). Built either directly from the [`FileUnit`] slice
/// (single-file / test paths) or adapted from the salsa [`ProjectIndex`]
/// (the db-backed [`check_project`] path — so the tracked query is the authority
/// on incrementality, ADR-0009). Both routes stand on the package-shard builder
/// (ADR-0092 §3, issue #486): [`Index::from_units`] partitions the units into
/// [`PackageShard`]s and merges every global table from them, and the salsa
/// query delegates to the same builder on its side — one implementation under
/// what used to be two.
///
/// [`check_project`]: crate::check_project
#[derive(Default, PartialEq)]
pub(crate) struct Index {
    functions: HashMap<String, Site>,
    ambiguous_functions: HashSet<String>,
    classes: HashMap<String, Site>,
    ambiguous_classes: HashSet<String>,
    /// For each class name the `class_alias` fold left ambiguous, the sorted lowercase
    /// textual FQNs it may bind to ([`steins_db::fold_class_aliases`]); read by
    /// [`Self::alias_candidates`].
    alias_candidates: HashMap<String, Vec<String>>,
    fn_by_simple: HashMap<String, Vec<Site>>,
    /// The A14 obstacle records, keyed by the **declaration's own** lowercase FQN
    /// ([`ClassDecl::fqn`]) rather than by whatever name a lookup arrived on — a
    /// `class_alias` edge must never make a tag-carrying class read as tag-free.
    /// Empty for a project that spells none of the tags, which is the cheap path
    /// every consumer checks first.
    magic_obstacles: HashMap<String, Vec<MagicObstacle>>,
    // member absence (ADR-0078, issue #197)
    /// Every property name **written** anywhere in the project, and whether any
    /// write went through a computed name — the dynamic-property obstacle for
    /// [`PROPERTY_UNDEFINED_ID`]. See `SourceTree::property_write_names` for why
    /// the obstacle is keyed by name rather than by receiver.
    ///
    /// [`PROPERTY_UNDEFINED_ID`]: crate::PROPERTY_UNDEFINED_ID
    property_writes: (HashSet<String>, bool),
    // end member absence (ADR-0078, issue #197)
    /// The class-likes declaring a property magic method or hooking a property,
    /// by lowercase FQN: the table the operator resolver reads to rule out a
    /// subclass adding user code to a property access (ADR-0099 §4.4).
    magic_property_classes: HashSet<String>,
    /// The class-likes that run user code on a drop, by lowercase FQN: declaring
    /// `__destruct`, or importing a trait that does or cannot be read, resolved over
    /// the whole universe by the merge. The table the drop sites read to rule out a
    /// subclass that runs a destructor (ADR-0100 §7).
    destructor_classes: HashSet<String>,
    /// Every name that has a class of [`Self::destructor_classes`], or an anonymous
    /// class's parent, at or under it: built on the first drop site that asks
    /// ([`Self::destructor_ancestors`]).
    destructor_ancestors: Lazy<HashSet<String>>,
    /// Which class-likes declare each property, and which import each trait: built on the
    /// first property drop that asks ([`Self::property_declarers`]).
    property_declarers: Lazy<PropertyDeclarers>,
    /// Every `__clone` of the universe with what it reaches: built on the first
    /// readonly entry that asks ([`Self::clone_hooks`]).
    clone_hooks: Lazy<Vec<crate::clone_window::CloneHook>>,
    /// The classes and interfaces the universe's anonymous classes extend or
    /// implement, as resolved in their files (ADR-0099 §4.4).
    anonymous_subclass_parents: HashSet<String>,
    /// The anonymous classes that have a parent or interfaces, as the destructor gate
    /// reads them (ADR-0100 §7).
    anonymous_classes: Vec<AnonymousClass>,
    // global constants (ADR-0078, issue #198)
    /// Every global constant the universe declares, keyed by
    /// [`steins_syntax::normalize_const_fqn`] (namespace lowercased, final segment
    /// case-preserved).
    ///
    /// A **set**, not a `Site` map, and that is the whole design: this table exists
    /// for one absence proof, which asks "does anything define this name?" and
    /// nothing else. There is therefore no `Unique`/`Ambiguous` distinction to
    /// draw — two `define('X', …)` calls are a redefinition *warning* at run time
    /// and the first one wins, so the name is still defined either way, and a
    /// duplicate `const X` is a load-time fatal that is the declaration-fatal
    /// family's business, not this id's. Presence can only silence an absence
    /// claim, never raise one.
    ///
    /// Scanned off the [`FileUnit`] slice (via the shard merge) rather than
    /// carried on the salsa [`ProjectIndex`], the same route
    /// [`Self::magic_obstacles`] takes: the lowering (which salsa memoizes)
    /// already holds the records, and a set with no site identity needs none of
    /// the project index's collision machinery.
    constants: HashSet<String>,
    // end global constants (ADR-0078, issue #198)
    /// Every unit's diagnostic path → its index in the [`FileUnit`] slice — the
    /// per-run derivation of a units index from the stable file identity (issue
    /// #497). A value type that survives a walk names a file by path; a consumer
    /// that needs a `Cx` (or unit order) looks the index up here rather than
    /// embedding one.
    files: HashMap<String, usize>,
    /// The trait compositions asked so far (ADR-0105): computed per class-like on
    /// first ask, so a warm run decodes only the trees its queries reach.
    trait_memo: crate::trait_composition::TraitMemo,
}

/// A universe's class index, kept for readers outside the engine: the merged tables of
/// one run, over the [`FileUnit`] slice they were built from (issue #15, slice B).
///
/// Opaque. A warm run's orchestrator hands back the index it merged for the walk
/// ([`crate::GenerationOutcome::classes`]); a cold run builds one from its trees
/// ([`Self::from_units`]) — the same shard builder the salsa project index delegates to, so
/// the two arms hold one table. Slot `n` of the units a reader passes beside it is slot `n`
/// of the units it was built over.
#[derive(Default)]
pub struct ClassIndex(Index, std::sync::OnceLock<HashMap<(usize, usize), Vec<String>>>);

impl ClassIndex {
    /// The index of `units`, by the package-shard builder.
    #[must_use]
    pub fn from_units(units: &[FileUnit<'_>]) -> Self {
        Self::new(Index::from_units(units))
    }

    pub(crate) fn new(index: Index) -> Self {
        Self(index, std::sync::OnceLock::new())
    }

    /// Every name the declaration at `site` answers to: its own and each literal
    /// `class_alias` that points at it, lowercase and sorted. Built on first ask.
    pub(crate) fn names_at(&self, site: Site) -> &[String] {
        let table = self.1.get_or_init(|| {
            let mut by_site: HashMap<(usize, usize), Vec<String>> = HashMap::new();
            for (name, s) in &self.0.classes {
                by_site.entry((s.file, s.index)).or_default().push(name.clone());
            }
            by_site.values_mut().for_each(|names| names.sort());
            by_site
        });
        table.get(&(site.file, site.index)).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn index(&self) -> &Index {
        &self.0
    }
}

/// Partition the units by [`fallback_package_key`], build one [`PackageShard`]
/// per package, and recompute every global table from the shards (ADR-0092 §3,
/// issue #486). The merge is partition-invariant — the differential-oracle
/// tests pin that any grouping of the same units merges identically — so the
/// path heuristic decides shard boundaries and never a table's contents.
fn merged_tables(units: &[FileUnit]) -> MergedTables {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (slot, u) in units.iter().enumerate() {
        groups.entry(fallback_package_key(u.path)).or_default().push(slot);
    }
    let mut shards: Vec<PackageShard> = Vec::with_capacity(groups.len());
    for slots in groups.into_values() {
        let mut s = PackageShard::default();
        for slot in slots {
            s.add_file(slot, units[slot].path, units[slot].tree);
        }
        shards.push(s);
    }
    merge_shards(&shards)
}

impl Index {
    /// Build the index straight from the file units, via the package-shard
    /// builder (issue #486) — the same one implementation the salsa
    /// `project_index` delegates to on its side.
    pub(crate) fn from_units(units: &[FileUnit]) -> Self {
        Self::from_merged(merged_tables(units))
    }

    /// Every table of a merge, with universe slots read as unit-slice indices
    /// — on this path they are the same thing. `pub(crate)` for the generation
    /// orchestrator (issue #489), whose warm path merges loaded-or-rebuilt
    /// shards itself and hands the result here; the merge is
    /// partition-invariant, so this is the same index either grouping builds.
    pub(crate) fn from_merged(m: MergedTables) -> Self {
        let site = |s: ShardSite| Site { file: s.file, index: s.index };
        Index {
            functions: m.functions.into_iter().map(|(fqn, s)| (fqn, site(s))).collect(),
            ambiguous_functions: m.ambiguous_functions,
            classes: m.classes.into_iter().map(|(fqn, s)| (fqn, site(s))).collect(),
            ambiguous_classes: m.ambiguous_classes,
            alias_candidates: m.alias_candidates,
            fn_by_simple: m
                .fn_by_simple
                .into_iter()
                .map(|(simple, sites)| (simple, sites.into_iter().map(site).collect()))
                .collect(),
            magic_obstacles: m.magic_obstacles,
            property_writes: m.property_writes,
            magic_property_classes: m.magic_property_classes,
            destructor_classes: m.destructor_classes,
            destructor_ancestors: Lazy::default(),
            property_declarers: Lazy::default(),
            clone_hooks: Lazy::default(),
            anonymous_subclass_parents: m.anonymous_subclass_parents,
            anonymous_classes: m.anonymous_classes.into_iter().collect(),
            constants: m.constants,
            files: m.files,
            trait_memo: crate::trait_composition::TraitMemo::default(),
        }
    }

    /// Adapt the salsa [`ProjectIndex`] to `Site`s, using `pos` to map each
    /// [`SourceFile`] to its position in the (identically ordered) unit slice.
    /// The obstacle/write/constant/file tables come from the same shard merge
    /// as [`Index::from_units`]'s: they are facts of the lowered trees (which
    /// salsa already memoizes), not symbol-table facts the project index
    /// carries.
    pub(crate) fn from_db(
        db_index: &ProjectIndex,
        pos: &HashMap<SourceFile, usize>,
        units: &[FileUnit],
    ) -> Self {
        let site = |ds: &DeclSite| Site { file: pos[&ds.file], index: ds.index };
        let mut idx = Index::default();
        for (fqn, ds) in db_index.functions() {
            idx.functions.insert(fqn.clone(), site(ds));
        }
        for (fqn, ds) in db_index.classes() {
            idx.classes.insert(fqn.clone(), site(ds));
        }
        idx.ambiguous_functions = db_index.ambiguous_functions().clone();
        idx.ambiguous_classes = db_index.ambiguous_classes().clone();
        idx.alias_candidates = db_index.alias_candidates_table().clone();
        for (simple, sites) in db_index.fn_by_simple() {
            idx.fn_by_simple.insert(simple.clone(), sites.iter().map(site).collect());
        }
        let m = merged_tables(units);
        idx.magic_obstacles = m.magic_obstacles;
        idx.property_writes = m.property_writes;
        idx.magic_property_classes = m.magic_property_classes;
        idx.destructor_classes = m.destructor_classes;
        idx.anonymous_subclass_parents = m.anonymous_subclass_parents;
        idx.anonymous_classes = m.anonymous_classes.into_iter().collect();
        idx.constants = m.constants;
        idx.files = m.files;
        idx
    }

    /// The per-run units index of the file whose diagnostic path is `path`, or
    /// `None` when no unit of this run has that path (issue #497). This is where
    /// a stable file identity carried by a value type turns back into the index
    /// a [`Cx`] or the unit-order sorts need.
    ///
    /// [`Cx`]: crate::cx::Cx
    pub(crate) fn file_index_of(&self, path: &str) -> Option<usize> {
        self.files.get(path).copied()
    }

    // global constants (ADR-0078, issue #198)
    /// Whether **anything in the universe** declares the global constant `key`
    /// (already normalized by [`steins_syntax::normalize_const_fqn`]).
    pub(crate) fn declares_constant(&self, key: &str) -> bool {
        self.constants.contains(key)
    }
    // end global constants (ADR-0078, issue #198)

    /// The A14 records a single class-like **declares itself** (no chain walk).
    /// Empty for every class-like that spells none of the tags.
    pub(crate) fn magic_obstacles_of(&self, decl_fqn: &str) -> &[MagicObstacle] {
        if self.magic_obstacles.is_empty() {
            return &[];
        }
        self.magic_obstacles.get(&decl_fqn.to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// Whether the project spells any magic-member tag at all — the one-branch
    /// early-out that keeps a tag-free project paying nothing for this leg.
    pub(crate) fn has_magic_obstacles(&self) -> bool {
        !self.magic_obstacles.is_empty()
    }

    // member absence (ADR-0078, issue #197)
    /// Whether a property named `prop` could have been created dynamically
    /// somewhere in the project before this read (ADR-0078, issue #197): the
    /// project writes that exact name anywhere, or it writes some property under
    /// a computed name — which could be any name at all.
    pub(crate) fn property_write_obstacle(&self, prop: &str) -> bool {
        let (names, dynamic) = &self.property_writes;
        *dynamic || names.contains(prop)
    }

    /// The whole obstacle table, for the generation planner's whole-universe
    /// digest (issue #489 slice B). The ladders ask [`Self::property_write_obstacle`]
    /// one name at a time; the digest needs the table itself, because the
    /// pinned per-file footprint carries no property *reads* to intersect it
    /// with.
    pub(crate) fn property_write_table(&self) -> (&HashSet<String>, bool) {
        (&self.property_writes.0, self.property_writes.1)
    }
    // end member absence (ADR-0078, issue #197)

    /// The lowercase FQNs of the class-likes that declare `__get`, `__set`,
    /// `__isset` or `__unset`, or hook a property (ADR-0099 §4.4).
    pub(crate) fn magic_property_classes(&self) -> &HashSet<String> {
        &self.magic_property_classes
    }

    /// The lowercase FQNs of the class-likes that run user code on a drop: declare
    /// `__destruct`, or import a trait that may (ADR-0100 §7).
    pub(crate) fn destructor_classes(&self) -> &HashSet<String> {
        &self.destructor_classes
    }

    /// Every uniquely declared class-like's lowercase name (an alias's too).
    pub(crate) fn class_names(&self) -> impl Iterator<Item = &String> {
        self.classes.keys()
    }

    /// The lowercase names that are, or are an ancestor of, a class of
    /// [`Self::destructor_classes`], of a class that holds one in a property, or the
    /// parent of an anonymous class that reaches one: the question
    /// "may a subclass run a destructor" for a bound class is one lookup. The
    /// closure is a fact of the universe, so it is built once, by whichever
    /// caller asks first, with `build`.
    pub(crate) fn destructor_ancestors(
        &self,
        build: impl FnOnce() -> HashSet<String>,
    ) -> &HashSet<String> {
        self.destructor_ancestors.0.get_or_init(build)
    }

    /// The classes and interfaces some anonymous class extends or implements.
    pub(crate) fn anonymous_subclass_parents(&self) -> &HashSet<String> {
        &self.anonymous_subclass_parents
    }

    /// The property declarers of the universe: a fact of its declarations, built once, by
    /// whichever caller asks first, with `build`.
    pub(crate) fn property_declarers(
        &self,
        build: impl FnOnce() -> PropertyDeclarers,
    ) -> &PropertyDeclarers {
        self.property_declarers.0.get_or_init(build)
    }

    /// Every `__clone` of the universe with what it reaches (the readonly clone
    /// window): a fact of the universe's declarations, built once, by whichever
    /// caller asks first, with `build`.
    pub(crate) fn clone_hooks(
        &self,
        build: impl FnOnce() -> Vec<crate::clone_window::CloneHook>,
    ) -> &[crate::clone_window::CloneHook] {
        self.clone_hooks.0.get_or_init(build)
    }

    /// The per-universe trait-composition memo (ADR-0105).
    pub(crate) fn trait_memo(&self) -> &crate::trait_composition::TraitMemo {
        &self.trait_memo
    }

    /// The anonymous classes that have a parent or interfaces (ADR-0100 §7).
    pub(crate) fn anonymous_classes(&self) -> &[AnonymousClass] {
        &self.anonymous_classes
    }

    pub(crate) fn resolve_function(&self, fqn: &str) -> Res {
        let key = fqn.to_ascii_lowercase();
        if self.ambiguous_functions.contains(&key) {
            Res::Ambiguous
        } else {
            self.functions.get(&key).copied().map_or(Res::Absent, Res::Unique)
        }
    }

    pub(crate) fn resolve_class(&self, fqn: &str) -> Res {
        let key = fqn.to_ascii_lowercase();
        if self.ambiguous_classes.contains(&key) {
            Res::Ambiguous
        } else {
            self.classes.get(&key).copied().map_or(Res::Absent, Res::Unique)
        }
    }

    /// The textual classes an **ambiguous** class name the `class_alias` fold touched may
    /// bind to (sorted, lowercase); empty for every other name. A walk that enumerated
    /// one of them has enumerated a class the name may be (ADR-0043, class identity).
    pub(crate) fn alias_candidates(&self, key: &str) -> &[String] {
        self.alias_candidates.get(&key.to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn unique_fn_by_simple(&self, simple: &str) -> Option<Site> {
        match self.fn_by_simple.get(&simple.to_ascii_lowercase()) {
            Some(sites) if sites.len() == 1 => Some(sites[0]),
            _ => None,
        }
    }

    /// Every declaration of a function whose simple name is `simple`, in any namespace.
    pub(crate) fn functions_by_simple(&self, simple: &str) -> &[Site] {
        self.fn_by_simple.get(&simple.to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn has_simple_function(&self, simple: &str) -> bool {
        self.fn_by_simple.contains_key(&simple.to_ascii_lowercase())
    }
}

/// Every magic-member obstacle record the project declares (ADR-0049 A14), in
/// file then source order — the seam a posture/`doctor` surface aggregates
/// ("N absence claims silenced by `@method` tags on M classes") and the one a
/// plugin discharge channel (ADR-0039) will subtract from. The ladders read the
/// same records through the per-class index built from the same scan (the
/// shard builder's, since issue #486); nothing in this slice reports them.
#[must_use]
pub fn magic_obstacles(units: &[FileUnit<'_>]) -> Vec<MagicObstacle> {
    let mut recs: Vec<MagicObstacle> = Vec::new();
    for u in units {
        for cd in u.tree.classes() {
            steins_db::class_magic_obstacles(u.tree, cd, &mut recs);
        }
    }
    recs
}

/// The A14 records in one class-like's **resolved reach** — its own, its parents',
/// its interfaces', and those of its `@mixin` targets followed transitively. This
/// is the exact question the absence ladders ask (non-empty ⇒ not enumerable ⇒
/// silence); public so the reach, not merely the per-declaration scan, is
/// observable to a future posture surface and to tests.
#[must_use]
pub fn magic_obstacles_reaching(units: &[FileUnit<'_>], class_fqn: &str) -> Vec<MagicObstacle> {
    if units.is_empty() {
        return Vec::new();
    }
    let index = Index::from_units(units);
    // No layout and no engine: no floor is known. The reach reads project edges and
    // magic tags, never a catalog row's verdict.
    magic_obstacles_in_reach(&Cx::new(units, &index, 0, None), class_fqn)
}

/// Whether a function-call reference resolves to a **user** function defined in
/// the project (as opposed to a builtin, or an unresolved/ambiguous name),
/// applying PHP name resolution against the salsa [`ProjectIndex`]. Public so
/// tooling (`xtask freq`) can exclude userland cross-file calls from the
/// builtin-frequency ranking. A name is "userland" here if the project uniquely
/// defines it at any candidate FQN the reference could denote — the
/// builtin-shadow nuance the checker applies is irrelevant to this question.
#[must_use]
pub fn resolves_to_user_function(index: &ProjectIndex, tree: &SourceTree, r: &NameRef) -> bool {
    let unique = |fqn: &str| matches!(index.resolve_function(fqn), Resolve::Unique(_));
    match r.kind {
        RefKind::FullyQualified => unique(&r.raw.to_ascii_lowercase()),
        RefKind::Qualified => {
            let ctx = tree.ctx_at(r.offset);
            let first_len = r.raw.find('\\').unwrap_or(r.raw.len());
            let first = &r.raw[..first_len];
            let fqn = if let Some(t) = ctx.class_imports.get(&first.to_ascii_lowercase()) {
                format!("{t}{}", &r.raw[first_len..])
            } else if ctx.namespace.is_empty() {
                r.raw.clone()
            } else {
                format!("{}\\{}", ctx.namespace, r.raw)
            };
            unique(&fqn)
        }
        RefKind::Unqualified => {
            let ctx = tree.ctx_at(r.offset);
            let name = r.raw.to_ascii_lowercase();
            if let Some(t) = ctx.fn_imports.get(&name) {
                return unique(&t.to_ascii_lowercase());
            }
            if !ctx.namespace.is_empty() && unique(&format!("{}\\{}", ctx.namespace, name)) {
                return true;
            }
            unique(&name)
        }
        // ADR-0049 A8: `namespace\name` — the enclosing-namespace candidate only.
        RefKind::Relative => {
            let ctx = tree.ctx_at(r.offset);
            let fqn = if ctx.namespace.is_empty() {
                r.raw.clone()
            } else {
                format!("{}\\{}", ctx.namespace, r.raw)
            };
            unique(&fqn.to_ascii_lowercase())
        }
    }
}

/// The `[effects.attribution]` keys naming no symbol (ADR-0084 §5), one
/// config-hygiene notice each, `steins: `-less. Never a diagnostic: a key naming
/// an unvendored class is a stale config line.
///
/// A key is tried against all four symbol kinds. `defined` answers for the
/// project's own classes and functions, over whichever index the caller holds —
/// the salsa project's on the cold path, the generation run's merged one on the
/// gated path, which must not force a salsa parse just to print these. The
/// builtin catalog answers for the rest. For `Class::method` only the class
/// resolves.
pub fn attribution_notices(policy: &EffectsPolicy, defined: impl Fn(&str) -> bool) -> Vec<String> {
    let known = |name: &str| {
        defined(name)
            // Same test the checker uses to decide builtin vs. unresolved userland call.
            || steins_catalog::effect_labels(name).is_some()
            || steins_catalog::out_params(name).is_some()
            || steins_catalog::builtin_class_display(name).is_some()
    };
    policy
        .attribution_keys()
        .filter(|key| {
            let symbol = key.trim_start_matches('\\');
            let named = symbol.split("::").next().unwrap_or(symbol);
            !known(named) && !known(&named.to_ascii_lowercase())
        })
        .map(|key| {
            format!("steins.toml [effects.attribution]: \"{key}\" names no symbol this project defines")
        })
        .collect()
}

/// How an unqualified/qualified/FQ **function** call resolves (ADR-0001).
pub(crate) enum FnResolution {
    /// A user function defined in the project (its declaration site).
    User(Site),
    /// A catalogued builtin — no user body, but folding/effect labels apply.
    /// Carries the **resolved catalog name** (lowercase, single segment) —
    /// never the call's own spelling. An unaliased `use function trim;` and a
    /// bare `trim(...)` both carry `"trim"`; an aliased `use function trim as
    /// t;` also carries `"trim"` even though the call site spells it `t`
    /// (issue #279) — every catalog-keyed consumer (the ADR-0070
    /// argument-survival gate, the effects pass, the throws pass, and the
    /// effects/throws higher-order dispatch sites that ask
    /// [`steins_catalog::invocation_shape`]) must key the catalog by this
    /// name, not by [`steins_syntax::NameRef::simple`] or `.raw`, or an
    /// aliased import's calls silently fall back to "unknown name" and lose
    /// everything the catalog would otherwise state.
    ///
    /// **Decision, not an oversight**: diagnostic *display* text (the
    /// `t() has effect …` message body, throw provenance origins, …)
    /// deliberately keeps using [`steins_syntax::NameRef::simple`] — the
    /// call's own written spelling — even where the catalog answer above came
    /// from this canonical name instead. A reader looking at `t()` in their
    /// source wants the diagnostic to say `t()`, not the builtin it happens to
    /// alias; only the catalog *key* needed fixing, never what gets printed.
    Builtin(String),
    /// Ambiguous or unresolved — skip everything (no check, no fold, no effect
    /// classification). The silent side.
    Unknown,
}

/// The differential oracle for the shard delegation (issue #486): the frozen
/// pre-shard construction of [`Index`], kept test-only, and the assertions
/// that partition → shards → merge reproduces it exactly — under the
/// production grouping, under the real Composer partition, and under the
/// finest partition there is (one file per shard). Inside the module because
/// both the reference and the equality need the private fields.
#[cfg(test)]
mod shard_oracle {
    use steins_db::{GoverningRoot, PackagePartition, ProjectLayout};

    use super::*;

    /// The pre-#486 `Index::from_units` body, frozen verbatim: a single
    /// streaming pass with duplicate demotion, the literal `class_alias` fold
    /// against the textual snapshot, and the direct whole-slice scans.
    fn from_units_reference(units: &[FileUnit]) -> Index {
        fn insert_unique(
            map: &mut HashMap<String, Site>,
            ambiguous: &mut HashSet<String>,
            fqn: &str,
            site: Site,
        ) {
            if ambiguous.contains(fqn) {
                return;
            }
            if map.remove(fqn).is_some() {
                ambiguous.insert(fqn.to_owned());
            } else {
                map.insert(fqn.to_owned(), site);
            }
        }
        let mut idx = Index::default();
        for (fi, u) in units.iter().enumerate() {
            for (i, f) in u.tree.functions().iter().enumerate() {
                let site = Site { file: fi, index: i };
                idx.fn_by_simple.entry(f.name.to_ascii_lowercase()).or_default().push(site);
                insert_unique(&mut idx.functions, &mut idx.ambiguous_functions, &f.fqn, site);
            }
            for (i, c) in u.tree.classes().iter().enumerate() {
                let site = Site { file: fi, index: i };
                insert_unique(&mut idx.classes, &mut idx.ambiguous_classes, &c.fqn, site);
            }
        }
        // The fold is the one candidate-set fixpoint (class identity, #926); the
        // oracle's own job is the single-pass textual tables around it.
        let mut edges: Vec<(String, String)> = Vec::new();
        for u in units {
            for edge in u.tree.class_alias_edges() {
                edges.push((edge.alias_fqn.clone(), edge.target_fqn.clone()));
            }
        }
        let edges: Vec<(&str, &str)> = edges.iter().map(|(a, t)| (a.as_str(), t.as_str())).collect();
        idx.alias_candidates =
            steins_db::fold_class_aliases(&mut idx.classes, &mut idx.ambiguous_classes, &edges);
        let mut buf: Vec<MagicObstacle> = Vec::new();
        for u in units {
            for cd in u.tree.classes() {
                steins_db::class_magic_obstacles(u.tree, cd, &mut buf);
                if !buf.is_empty() {
                    idx.magic_obstacles.entry(cd.fqn.to_ascii_lowercase()).or_default().append(&mut buf);
                }
            }
            idx.property_writes.0.extend(u.tree.property_write_names().iter().cloned());
            idx.property_writes.1 |= u.tree.writes_computed_property_name();
            for decl in u.tree.global_const_decls() {
                idx.constants.insert(decl.fqn.clone());
            }
        }
        idx.files = units.iter().enumerate().map(|(i, u)| (u.path.to_owned(), i)).collect();
        idx
    }

    /// A fixture wide enough to make every merged table observable across
    /// shard boundaries: root and vendor paths, cross- and within-shard
    /// duplicate FQNs, cross-shard alias edges (minted and demoted), magic
    /// tags on two classes sharing one lowercase FQN in different shards,
    /// property writes (a computed one in vendor only), and constants.
    fn fixture() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "src/app.php",
                "<?php\nnamespace App;\nfunction run() {}\nfunction helper() {}\n/** @method int magic() */\nclass Kernel {}\nclass_alias('lib\\\\a\\\\widget', 'app\\\\widget');\nconst LIMIT = 3;\n$k->written = 1;\n",
            ),
            (
                "vendor/lib/a/src/widget.php",
                "<?php\nnamespace Lib\\A;\nfunction helper() {}\n/** @property string $p */\nclass Widget {}\nclass Dup {}\nclass Same {}\n",
            ),
            (
                "vendor/lib/b/src/dup.php",
                "<?php\nnamespace Lib\\A;\nclass Dup {}\nfunction helper() {}\n/** @mixin Widget */\nclass Same {}\ndefine('FLAG', true);\n$o->{$name} = 5;\n",
            ),
            (
                "vendor/lib/b/src/more.php",
                "<?php\nclass Local {}\nclass Local {}\nclass_alias('app\\\\kernel', 'shim');\nclass_alias('lib\\\\a\\\\dup', 'never');\nclass_alias('deep', 'deeper');\nclass_alias('shim', 'deep');\nclass_alias('b1', 'b2');\nclass_alias('b2', 'b1');\n",
            ),
            ("vendor/autoload.php", "<?php\nfunction stray_helper() {}\n"),
        ]
    }

    fn parse_all(
        sources: &[(&'static str, &'static str)],
    ) -> Vec<(&'static str, LazyTree<'static>)> {
        sources.iter().map(|&(p, s)| (p, LazyTree::ready(SourceTree::parse(s)))).collect()
    }

    fn units_of<'a>(parsed: &'a [(&'static str, LazyTree<'static>)]) -> Vec<FileUnit<'a>> {
        parsed.iter().map(|(p, t)| FileUnit { path: p, tree: t }).collect()
    }

    /// The oracle under the production grouping: `from_units` (which now
    /// delegates through the shard builder) reproduces the frozen
    /// construction on every table.
    #[test]
    fn from_units_matches_the_frozen_reference() {
        let parsed = parse_all(&fixture());
        let units = units_of(&parsed);
        let via_shards = Index::from_units(&units);
        let reference = from_units_reference(&units);
        assert!(via_shards == reference, "shard merge diverged from the frozen construction");
        // The fixture is only honest if the cross-shard machinery fired.
        assert!(via_shards.ambiguous_functions.contains("lib\\a\\helper"));
        assert!(via_shards.ambiguous_classes.contains("lib\\a\\dup"));
        assert!(via_shards.classes.contains_key("app\\widget"), "cross-shard alias minted");
        assert!(!via_shards.classes.contains_key("never"), "ambiguous target mints no site");
        assert!(via_shards.ambiguous_classes.contains("never"), "an alias of an ambiguous class is ambiguous");
        assert_eq!(via_shards.alias_candidates("never"), ["lib\\a\\dup"]);
        assert!(via_shards.alias_candidates("lib\\a\\dup").is_empty(), "a plain duplicate has none");
        let kernel = via_shards.classes["app\\kernel"];
        assert!(via_shards.classes["deep"] == kernel && via_shards.classes["deeper"] == kernel);
        assert!(!via_shards.classes.contains_key("b1") && !via_shards.ambiguous_classes.contains("b1"));
        assert!(!via_shards.classes.contains_key("b2") && !via_shards.ambiguous_classes.contains("b2"));
        assert_eq!(via_shards.fn_by_simple["helper"].len(), 3);
        assert_eq!(
            via_shards.magic_obstacles["lib\\a\\same"].len(),
            1,
            "the tag-carrying Same, not its tag-free twin"
        );
        assert!(via_shards.property_writes.1 && via_shards.property_writes.0.contains("written"));
        assert!(via_shards.declares_constant("app\\LIMIT") && via_shards.declares_constant("FLAG"));
        assert_eq!(via_shards.file_index_of("vendor/autoload.php"), Some(4));
    }

    /// The oracle under the real Composer partition (the classification the
    /// generation build will use): grouping the same units by
    /// [`PackagePartition::package_of`] — a *different* partition from the
    /// production heuristic (`lib/b`'s files land in stray here, since only
    /// `lib/a` is locked) — merges to the identical index.
    #[test]
    fn composer_partition_shards_merge_like_the_reference() {
        let dir = std::path::PathBuf::from("/proj");
        let root = GoverningRoot::new(
            dir.join("composer.json"),
            dir.clone(),
            vec![dir.join("vendor")],
            vec![dir.join("src")],
        );
        let layout = ProjectLayout::new(dir, vec![root]);
        let lock = r#"{"packages": [
            {"name": "lib/a", "require": {"php": ">=8.1"}},
            {"name": "local/pkg", "dist": {"type": "path"}}
        ]}"#;
        let partition = PackagePartition::from_lock(&layout, Some(lock));

        let parsed = parse_all(&fixture());
        let units = units_of(&parsed);
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (slot, u) in units.iter().enumerate() {
            groups.entry(partition.package_of(u.path).as_str().to_owned()).or_default().push(slot);
        }
        assert!(groups.len() > 1, "the partition must actually split the fixture");
        assert!(groups.contains_key("lib/a"), "the locked package claims its files");
        let mut shards: Vec<PackageShard> = Vec::new();
        for slots in groups.into_values() {
            let mut s = PackageShard::default();
            for slot in slots {
                s.add_file(slot, units[slot].path, units[slot].tree);
            }
            shards.push(s);
        }
        let via_partition = Index::from_merged(merge_shards(&shards));
        assert!(via_partition == from_units_reference(&units), "partition → shards → merge diverged");
        assert!(via_partition == Index::from_units(&units), "two groupings, one merge");
    }

    /// The finest partition there is — one file per shard — merges to the
    /// identical index: the strongest statement of partition invariance.
    #[test]
    fn a_per_file_partition_merges_identically() {
        let parsed = parse_all(&fixture());
        let units = units_of(&parsed);
        let shards: Vec<PackageShard> = units
            .iter()
            .enumerate()
            .map(|(slot, u)| {
                let mut s = PackageShard::default();
                s.add_file(slot, u.path, u.tree);
                s
            })
            .collect();
        let merged = Index::from_merged(merge_shards(&shards));
        assert!(merged == from_units_reference(&units));
    }
}
