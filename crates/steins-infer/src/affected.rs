//! The affected set (ADR-0092 §5, issue #489 slice B): which files must be
//! walked when a generation is rebuilt, and — by subtraction — which may
//! replay their persisted walk block instead.
//!
//! The pinned rule:
//!
//! ```text
//! affected = changed_files
//!          ∪ { F : footprint(F) ∩ delta_names ≠ ∅ }
//!          ∪ { F : F reaches a changed file within MAX_BINDING_DEPTH in the
//!                  file-level call graph }
//!          ∪ ( every file, if a whole-universe verdict moved )
//! ```
//!
//! The third leg has the bound for an edit that moved no declaration, and none
//! for one that did (*How far the closure goes*, below). The fourth leg is not
//! here: it is the [`crate::walk_plan::UniverseVerdict`] digest, compared
//! against the one the artifact carries, and a mismatch means the orchestrator
//! never asks this module anything. What is here is the first three, plus two
//! refinements the pinned list does not spell and soundness needs: the
//! inheritance closure (see *Inheritance* and *What moves a question over
//! descendants*) and the removal seed (see *The delta leg and the descent*).
//!
//! ## What a walk of F reads, and which leg answers for it
//!
//! * **F's own tree** — `changed_files`. Change is *file-level, not semantic*:
//!   a descent diagnostic embeds the callee's position ("bound at f(1) call at
//!   path line N"), so a file whose lines merely moved changes a caller's
//!   message. Any byte moving in a file makes it changed. Since issue #512 the
//!   same predicate — the file's captured content fingerprint against the one
//!   its persisted row carries — also decides whether F's *tree* is loaded or
//!   re-parsed. That is a cost decision on a value a loaded tree and a fresh
//!   parse agree on byte for byte, so it leaves everything below untouched:
//!   the set this module is handed is computed from the same one predicate,
//!   never from which files happened to be parsed.
//! * **The merged index** (every absence verdict, every resolution) — the
//!   `delta_names` leg, whose completeness argument is *The name delta* below.
//! * **Other files' trees**, through the binding descent and through the class
//!   chains it dispatches on — the call-graph and inheritance legs.
//! * **The whole-universe verdicts** (dam, purity oracle, never-returning set,
//!   the PHP view, the property-write obstacle) — the digest, above.
//! * **Run config and engine identity** — the replay stamp, which gates the
//!   whole section rather than any one file.
//! * **Fold answers** — identity-scoped by the fold table (#500) and by the
//!   engine posture inside the stamp: the same key under the same engine is the
//!   same answer.
//!
//! ## The name delta
//!
//! The delta is computed by the orchestrator and handed here as
//! [`AffectedInputs::delta`]; what follows is the argument that a file whose
//! footprint misses it cannot have had a resolution move under it.
//!
//! **Per file, not per package** (issue #510). A name's merged answer is a
//! function of the multiset of declarations under it, and every declaration
//! belongs to exactly one file. So the answer can only move if some *file's*
//! contribution to that name moved — and a file whose bytes are identical to
//! the ones the published generation held contributes exactly what it
//! contributed then. The delta is therefore, over every changed package: the
//! names its OLD shard sites in a file that changed, and the names its NEW
//! shard sites in one ([`PackageShard::contributed_names_from`]). A package
//! whose sources did not move contributes nothing at all — both its sides are
//! the same set.
//!
//! The package-granular reading this replaces (the union of a changed
//! package's whole old and new key sets) was sound and useless: one edited
//! file put every name its package declares into the delta, so in a
//! single-package project — a first-party repo with no vendor tree, the
//! ordinary shape — every file's footprint intersected it and nothing
//! replayed.
//!
//! **Both sides, and why.** Promotion and ambiguity demotion show on the new
//! side; *demotion to absence* — a declaration deleted, a file emptied, a
//! package removed — is visible only on the old side, because nothing in this
//! run's universe names it any more. A cross-package ambiguity demotion needs
//! the name to be *defined* in the changed file, so it is on one side or the
//! other by construction. A package the published generation did not have
//! contributes an empty old side; a package it had and this run does not
//! contributes its whole old key set, since every file it held left it.
//!
//! **Old slots index the old universe.** A shard's sites are universe slots,
//! and slot numbers are not stable across generations (the load path tracks
//! this as `slots_stable`). The old side is therefore resolved through the old
//! shard's own path→slot map: which old *paths* changed decides which old
//! *slots* count, and a raw slot number is never compared across generations.
//!
//! **Unknowable falls back up, never down.** A file whose old slot cannot be
//! determined — an unreadable trace index, a package whose artifact will not
//! decode — makes its package's delta unknowable, and the answer is the
//! wholesale set or, where not even that can be read, walking every file. The
//! one direction that is never allowed is a *smaller* set.
//!
//! **The ambiguity sets ride a changed package wholesale**: a name a package
//! declares twice has no site because it has two, and the shard drops both
//! when it demotes. They are empty in a project that compiles. The other two
//! members that had no site when #510 was filed — the constants and the
//! `class_alias` edge list — have one now, because the measurement asked:
//! `nikic/PHP-Parser`'s back-compat aliases put 22 keys into *every* edit's
//! delta and matched 61 of its 341 files, 18% of the universe walked for an
//! alias no edit touched. [`PackageShard::contributed_names_from`] carries the
//! reading.
//!
//! ## The delta leg and the descent
//!
//! The delta leg is per file, and a walk is not: G descends into F's
//! declaration and re-derives F's body there, so a resolution that moved *under
//! F* can move what G's walk concludes. F is a delta hit; G is not, and G's own
//! footprint never mentions the name.
//!
//! The ordinary closure answers for that, as long as it does not stop at F. A
//! resolution moves because some file changed, and that file is the one
//! *declaring* the name — so F, which names it, has an edge straight to it, and
//! G reaches it through F at one hop more. An added declaration, a promotion,
//! an ambiguity demotion: all of them leave the moved declaration standing in a
//! changed file, and all of them are covered without a seed.
//!
//! **F is a hit and an edge at once, and the edge has to be followed** (issue
//! #1316). Every file naming an edited declaration is a delta hit, so a closure
//! that takes an affected file for a finished one ends at the first hop of
//! every real edit: `$o = mk(); $o->doc();` replays when `doc()` leaves the
//! class `mk()` returns, because `mk`'s file names the class and this one does
//! not. So the closure runs on from the edit's seeds whatever the delta already
//! hit. What G reads of the class is a declaration it comes to through F's, and
//! *The file asking never names the class* below has the ways.
//!
//! **Only for a declaration that moved.** The names a changed file declares are
//! in the delta whatever the edit was, so following every hit would walk most
//! of a project for a comment in some files. A file whose class-likes, functions and
//! constants say what they said ([`moved_declarations`],
//! [the surfaces](crate::class_surface)) keeps its hits as ends. What a file
//! writes once and every body in it is read under counts as said: its
//! `strict_types`, its namespace, its imports of classes, functions and
//! constants, and the condition a declaration stands under. A file-level
//! `return`, `declare(ticks)` and an encoding change nothing another file reads.
//!
//! The one shape with no edge at all is **removal**. A deleted file has no slot
//! in this run's universe, so it can never be in `changed`, and a name nothing
//! declares any more is an edge to nowhere: F's own hit is the only trace of
//! it, and G is invisible. So a delta hit seeds the descent closure when the
//! key it hit on resolves to **no** declaring file at all — which is a deleted
//! file, a deleted or renamed declaration, a removed package, and nothing else.
//! It is empty for every edit that only adds or modifies, so the leg costs
//! nothing until it is needed.
//!
//! A name declared *twice* that loses one copy, or gains one, still resolves to
//! a file, and it may be the one that did not move. That file is then a seed
//! beside the edited one: the names a moved file declares on one side of the
//! edit only are looked up for their other declarations. Seeding every delta
//! hit would close that too and cost the whole leg: on `nikic/PHP-Parser` one
//! permanently ambiguous class (`Internal\TokenPolyfill`, declared twice under a
//! version guard) rides every edit's delta through the wholesale ambiguity
//! concession, and seeding on it walked 313 of 341 files where this leg walks 14.
//!
//! **What it does not cover, stated rather than assumed**: a *body* that moved,
//! two descents down. G descends through F into the edited body and reports
//! there, with its line, and G is not walked when the edit moved no
//! declaration, by its text or by its position. The call-graph rule at the top
//! promises it, and the closure does not keep it where F names what it calls.
//! Keeping it costs every edit, a comment's included, what an edited
//! declaration costs: `Helper\Table` of `symfony/console` would go from 3 of 359
//! files to 173 for a touch.
//!
//! ## The footprint
//!
//! `footprint(F)` is a projection of F's loaded trace IR — never a walk, and no
//! new persistence: statically-named function references, `hard_class_refs`,
//! `callable_class_refs` (the `C` of `C::m(...)` and `C::class`), the functions
//! taken as a value (`f(...)`, `f(1, ?)`), the names a string literal spells
//! (`'f'`, the `C` of `'C::m'` and `['C', 'm']`: such a value can be called),
//! `const_refs`, the `class_alias` ends, and the **type expressions** of F's
//! comments. Names are normalized the way the index keys them, and every
//! spelling a resolution *could* take is emitted, not just the one it takes
//! today: an unqualified call in a namespace tries `Ns\f` and then global `f`,
//! and both candidates go in, because a definition appearing at either is a
//! resolution that moved.
//!
//! **Not emitted**: a name no one literal spells, as in `'Ns\\' . 'f'`. A file that calls
//! it and mentions it in no other way has no edge to it.
//!
//! **No `m:` key at all** (issue #513). A method name is not a delta key — a
//! shard carries no method table, by `PackageShard`'s own documented design —
//! and it is not an edge either: every method resolution in the analyzer enters
//! through `resolve_in_chain(start_fqn, method)`, so the class comes first and
//! the name is looked up *within* it, and the merged index holds no by-name
//! method table for anything to resolve against. A walk therefore cannot reach
//! a declaration that its file does not already reach by naming the class.
//!
//! The comment leg is the one the pinned list does not name, and it is load
//! bearing. `hard_class_refs` excludes docblock positions by design (it is the
//! `class.undefined` firing set, and a docblock name is not a hard error), so
//! without it a file whose only mention of a class is `@return Widget` has no
//! edge to Widget's file — and a caller two hops away, descending through that
//! return, would replay a stale finding. What it reads is what the phpdoc
//! scanners themselves delimit as a type: each tag's type text, the `@template`
//! bounds, the inheritance type arguments, the magic-member subjects
//! ([`docblock_type_texts`]). That is the whole of a docblock any name
//! resolution in the analysis sees, so it is the whole of what a stale answer
//! can hide in. It is still an over-approximation — `@return int the widget
//! count` hands its trailing description along with its type — and that is the
//! right side to err on.
//!
//! Those texts are not read against the file's imports. The names
//! `phpdoc.undefined-class` judges in a class-like's `@mixin`, `@property` and
//! `@method` types are emitted as it resolves them, imports included
//! ([`docblock_class_names`], issue #542): its answer moves with the declaration
//! of exactly that name, there or gone.
//!
//! It replaces a tokenizer that ran over every identifier of every comment,
//! whose cost the measurement in issue #513 finally priced: the word `param`
//! appears in 164 of `nikic/PHP-Parser`'s files, and one comment's `gettype`
//! met the 173 files declaring a `getType`, so prose alone edged most of that
//! universe to most of it and a core-file edit walked 337 of 341 files. The
//! same edit now walks 20.
//!
//! ## The call graph
//!
//! File-level, and derived from the names a file *references* rather than from
//! the effect/throw own-row edges, which answer a different question. An edge
//! `F → G` says the walk of F may read G's tree: F names a function, class,
//! constant or alias G declares.
//!
//! **Resolution is class-first and upward, and that is the whole design.** A
//! call site's target is found by `resolve_call_target`, which turns every
//! receiver shape into a class FQN — `$this`/`self` the enclosing class,
//! `parent` its parent, `Foo::`/`new Foo`/`(new Foo)->` the named class, a
//! variable receiver the class its heap object carries — and then walks that
//! class's chain **upward** with `resolve_in_chain`. Nothing resolves downward:
//! `resolve_guarded` refuses outright unless the method or its class is
//! `final`/`private`, and `resolve_exact` is reached only where the runtime
//! class is already exact. So the declarations a call site can reach are the
//! named class's and its ancestors', and a method *name* buys nothing.
//!
//! That is why each hop of the backwards closure first closes its frontier
//! **downwards** through the inheritance graph. Forwards, `F → G` reaches G's
//! ancestors too; backwards, the origins of an affected file X are the files
//! naming any class that descends from one of X's. The expansion costs no hop —
//! a chain walk is not a descent — so it runs inside each of the
//! closure's hops rather than consuming them, and a call chain of
//! length k is still covered at k hops however deep the class hierarchies under
//! it are.
//!
//! **The receiver whose class is not named** is the shape this cannot resolve:
//! `$w = make(); $w->render();` names neither `Widget` nor anything of its.
//! It stays sound through the descent chain rather than through a name edge —
//! the caller edges to `make()`'s file, `make()`'s own declaration names
//! `Widget` (a return hint, a `new`, a docblock type; a class the walk knows
//! about got into that store somehow, and the somewhere is a file this chain
//! passes through), so the closure reaches Widget's file one hop later than a
//! name edge would have. `an_untyped_receiver_still_reaches_the_class_its_walk_resolves`
//! pins it.
//!
//! **How far the closure goes** depends on what moved. A *declaration* that
//! moved is followed until no file is left to add. Calls nest at most
//! [`MAX_BINDING_DEPTH`] deep, and that bounds how many bodies are open at once,
//! not how many files stand between the asker and what it reads: calls that
//! follow one another in one body each start from the same depth. With final
//! classes `F1` to `Fn`, where `Fi::mk()` returns `new F(i+1)` and the last
//! returns `new K`, a body that writes `$a = new F1; $b = $a->mk(); ...` holds
//! a `K` after `n` such calls, one inside no other, and names only `F1`. What
//! `K` declares is then `n + 1` edges away, on top of the calls that led to the
//! body, for any `n` a file has room for. So no constant is sound here.
//!
//! The closure ends all the same: a file is expanded once, however many ways
//! lead back to it, so two files that call each other or a class that returns
//! itself add nothing the second time.
//!
//! An edit that moved *no* declaration keeps the descent's bound, which is how
//! deep in nested calls a body can stand and still be walked. It is not a claim
//! that every reader of a body is within it: that leg ends at the delta's hits,
//! and what it misses by either is the residue stated under *The delta leg and
//! the descent*.
//!
//! ## Inheritance
//!
//! One refinement the pinned leg list does not spell, added because the
//! `MAX_BINDING_DEPTH` bound does not hold for it: class-chain traversal is not
//! depth-bounded in the analysis — `magic_obstacles_in_reach` follows parents,
//! interfaces and `@mixin` targets transitively, and the declared-receiver
//! lane's descendant closure (ADR-0049 A4) walks the *other* way. So the
//! inheritance graph is closed **without a bound**, in both directions, but as
//! two separate legs rather than as one connected component:
//!
//! * **Subtypes of a changed file are affected.** Their own chain walks climb
//!   through the changed declaration, with no descent in between.
//! * **Supertypes of a moved class are seeds, not conclusions.** A superclass's
//!   walk does not read its subclass's file; what reads it is the *descendant
//!   enumeration* a third file performs, and that file names the superclass —
//!   so seeding the supertype puts every namer of it one hop away, which is
//!   exactly the reach that leg needs. Which classes count as moved is the
//!   whole of the leg, and the next section derives it.
//!
//! **The two legs are coupled, deliberately.** The call graph's class edge lands
//! on the class's own file and gets the chain above it from the per-hop subtype
//! expansion; the descendant reach that a non-final receiver might suggest comes
//! from the supertype seed instead of from a wider edge. Neither leg is sound
//! without the other, and the reason the affected set's answer to "what about a
//! subclass override?" differs from the resolver's method edge (which gates on
//! `is_final`, `private` and exactness) is that the two ask different questions:
//! the effect graph asks whether a propagation *edge* exists, this asks which
//! files a walk *reads*, and reading a class's declaration is an upward walk
//! while enumerating its subclasses is a separate, seeded one.
//!
//! What the undirected connected-component reading this replaces cost was
//! measured on `Seldaek/monolog`, where every handler and formatter shares one
//! interface: editing `Logger.php` seeded **201 of 217 files** before a single
//! call edge was considered. The two-leg reading seeds 4.
//!
//! ## What moves a question over descendants
//!
//! A file that asks about `Base` ("does anything below it have `extra()`") judges every
//! class `D` below `Base` by `D`'s **whole chain**: its own members, and those of every
//! parent, interface and trait it reaches, inside `Base`'s hierarchy or not (issue #1092).
//! So the answer moves with an edit to a class that has no edge to `Base` at all, and with
//! an edge this universe no longer holds (issue #1312). What moves it is a class `D` such
//! that
//!
//! 1. `D` is below `Base` in this universe or in the published one, and
//! 2. a declaration on `D`'s chain, in either universe, says another thing, or a name on
//!    it means another declaration;
//!
//! or, with no such `D`, whether the classes below `Base` can be enumerated at all, which
//! *A class with no edge to any of it* below answers.
//!
//! [`moved_descendants`] finds the files of every such `D`, and of what `D` was below; the
//! upward closure from them holds the file of `Base`, and the asker is a hop from it.
//!
//! *Every `D`.* Follow `D`'s chain, current or published, to the first point where the two
//! universes part. Every edge before it stands in a file that did not move, so this run's
//! graph has it. The point is one of three: a file whose class-likes say another thing
//! (its slot is in `from`); a name declared, now or then, by such a file or by one that is
//! gone (`names`: a class that inherits it, or shares it, is in `from` by that key, though
//! nothing declares it any more); or an alias of such a name (closed over the same way).
//! `D` is then in the downward closure of `from`.
//!
//! *Every `Base` above it.* By this run's edges, the upward closure. By a published edge
//! alone: the first one on the way up that this run lacks stood in a file that moved, so
//! it is in that file's published `inherits` (`had`), and either something declares its
//! name now and the closure goes on from there, or nothing does and that name is itself in
//! the delta of whoever asks about it. What was above *that* file, had it moved as well,
//! is in its own published facts.
//!
//! *Nothing for a body.* The asker reads declarations: whether a member is there, whether
//! a class is conditional, what a tag promises. An edit that leaves a file's
//! [class surface](crate::class_surface) as it was moves none of these, so it starts no
//! downward closure; without that, a line in a parent or a trait that most of a project
//! imports would walk the namers of everything those classes implement. The changed file's
//! own supertypes are seeded whatever the edit was, as they always were.
//!
//! **What it does not cover, stated rather than assumed**: the clone window
//! (`clone_window.rs`) does read bodies. It follows a `__clone` into every method body it
//! names, by method name over the whole project, and a trait's `__clone` counts for every
//! class. A class-like that declares a `__clone` has its bodies in the surface, which
//! covers an edit to that class-like only, for the classes above it; a body the window
//! reaches in another class-like, or a trait that gains a `__clone` or an adaptation off
//! the asked type's hierarchy, seeds nothing here. That residue is issue #1315.
//!
//! The table is the same argument by case: what was edited, where it sits from the asked
//! type, and which leg puts the asker in the set. *Now* and *then* are the side whose
//! facts name the edge: this run's, or the published generation's.
//!
//! | edit | the asked type itself | a class straight below it | on another path of a class below it: a second parent, a parent's interface, a trait, a trait's trait | above the class that holds the member |
//! |---|---|---|---|---|
//! | member or tag or modifier added, removed, changed | caller of a changed file | supertype of a changed file, now | downward from the changed file, then up, now | the same |
//! | edge added | caller | supertype, now | downward then up, now | the same |
//! | edge removed or retargeted (its text, an import, the namespace) | caller | `had`, then | downward then up, now; `had` for what the edge led to | the same |
//! | `class_alias` retargeted or dropped | delta | alias names in `names`: downward then up, now | the same | the same |
//! | class added | delta | supertype, now | a class inheriting its name: down then up, now | the same |
//! | class deleted, renamed, its file deleted, its package gone | delta | `had`, then | `names` by a class inheriting it, then up, now | the same |
//! | class moved to another file | delta | `had`, then, and supertype, now | `names` | the same |
//! | class declared twice, or no longer | delta | `names` by its other declaration, then up, now | `names` by a class inheriting it | the same |
//! | an unresolvable ancestor appears or goes away | delta | downward then up, now | the same | the same |
//! | a line, a comment, a method's body | caller, one hop | supertype, now (over-approximation) | not walked: no declaration moved (the clone window's residue, #1315, is above) | not walked |
//!
//! The kind of fact asked (a method, a property, a constant, a `@method` or `@property`
//! tag, `__call` or `__get`, the set of descendants) makes no difference to a row: each is
//! read off the same declarations, and the leg is about files. `tests/it/warm_generation.rs`
//! runs the rows, each forwards and back.
//!
//! *The file asking never names the class.* It comes to a value of the class through a
//! declaration in a third file, `mk`, and what moved is the class: any row above, or the
//! class itself being the type asked about. The leg is one for every way: `mk`'s file
//! names the class and is a hit, and the closure goes on to its callers.
//!
//! | the asker comes to the class through | a finding moves with it today | edges from the asker |
//! |---|---|---|
//! | a function's native return type, nullable or not; its `@return` | yes | asker, `mk`, class |
//! | a method's return type, static or not | yes | asker, `mk`'s class, class |
//! | a function that returns what another returns | yes | asker, `mk`, class |
//! | `static` returned by a parent's method | yes | asker, class, parent: by the chain, never a hit |
//! | any of these with the member on a parent, a trait or an alias of the class, or a class below it | yes | asker, `mk`, class; the class is a seed by the table above |
//! | a function `mk` calls, whose signature moved | yes, reported in `mk`'s file by the asker | asker, `mk`, function |
//! | what `mk`'s body returns, undeclared | no | asker, `mk`, class |
//! | a property's type, native, promoted or `@var` | no | asker, the property's class, class |
//! | a parameter of a callee, a callable's parameter, a value handed on | no | asker, callee, class |
//! | a closure's return type | no | asker, `mk`, class |
//! | an enum case in a class constant or a global one | no | asker, the constant's file, enum |
//! | a template's bound or argument | no | asker, the generic class, class |
//!
//! The rows that move no finding are followed all the same, so a reading that is added
//! needs no leg.
//!
//! *A class with no edge to any of it.* A class-like whose hierarchy leaves the project at
//! a name nothing declares, or that is declared twice, may be below anything, and while one
//! stands somewhere no class that is not above it can be enumerated (`Obstacle`, issue
//! #1314). The edit that brings the first, or takes the last away, shares no name with the
//! asker; it is the edit's effect on that one universal fact that is a seed: the files of
//! the classes it obstructed or stopped obstructing ([`crate::hierarchy`]). An edit that
//! leaves the set of them as it was, with a hundred such classes in the project or none,
//! seeds nothing. The kinds of edit are the rows above: an edge added to an unknown name
//! or taken from one, the class that has it or the class the name meant deleted, added,
//! renamed or declared twice, in a named class or an anonymous one.
//!
//! A package whose sources did not move contributes no moved file, and one this run no
//! longer has contributes every file it held; the published facts that cannot be read make
//! the delta unknown, which walks the run.
//!
//! ## What over-approximation costs, and why the direction is fixed
//!
//! Every judgement here is one-sided: a file wrongly in the affected set is
//! walked, which costs time; a file wrongly out of it replays a stale finding,
//! which is the zero-FP violation the project exists to prevent. So every
//! unknown resolves to *affected*, and the paranoid verifier
//! ([`crate::generation::PARANOID_ENV`]) is what turns "we believe this closure
//! is complete" into a number over a corpus.
//!
//! [`PackageShard::contributed_names_from`]: steins_db::PackageShard::contributed_names_from
//! [`MAX_BINDING_DEPTH`]: crate::MAX_BINDING_DEPTH

use std::collections::{HashMap, HashSet};

use steins_syntax::{Callee, NameRef, RefKind, SourceTree, normalize_const_fqn};

use crate::facts::{FileFacts, key_hash};
use crate::hierarchy::{CatalogView, obstruction_moved};

use crate::MAX_BINDING_DEPTH;
use crate::phpdoc_undefined_class::docblock_class_names;

/// What the affected-set computation needs about this run.
pub(crate) struct AffectedInputs<'a> {
    /// The universe's per-file facts, in slot order — the name projections
    /// below, and nothing else. Since issue #516 this is deliberately not the
    /// trees: deciding *which* files are walked must not itself decode one.
    pub(crate) facts: &'a [FileFacts],
    /// Slots whose bytes moved since the published generation — including
    /// every file the published generation did not have at all.
    pub(crate) changed: HashSet<usize>,
    /// The name delta, hashed the way the footprints are
    /// ([`crate::facts::key_hash`]) — see the module docs for what belongs in
    /// it and why.
    pub(crate) delta: HashSet<u64>,
    /// The files the edit moved, each with what the published generation held for it
    /// (see *What moves a question over descendants* in the module docs).
    pub(crate) moved: &'a [MovedFile],
    /// How the run reads the builtin catalog, which the walk above a class goes through.
    pub(crate) catalog: CatalogView,
}

/// One file whose bytes are not the published generation's: edited, new or gone.
pub(crate) struct MovedFile {
    /// Its slot in this universe, or `None` for a file that is gone.
    pub(crate) now: Option<usize>,
    /// Its facts in the published generation, or `None` for a file that is new.
    pub(crate) old: Option<FileFacts>,
}

/// Which slots must be walked. Everything else may replay — subject to the
/// caller's own gates (its package loaded, its summaries decoded, the stamp and
/// the universe verdict unmoved).
pub(crate) fn affected_files(inputs: &AffectedInputs<'_>) -> HashSet<usize> {
    let n = inputs.facts.len();
    let decls = DeclTable::build(inputs.facts);

    // One pass over every file: its footprint decides both the delta leg and
    // its outgoing name edges.
    let mut affected: HashSet<usize> = inputs.changed.clone();
    let mut names: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut inherits: Vec<Vec<usize>> = vec![Vec::new(); n];
    // Delta hits on a name **nothing declares any more** — the removal case of
    // *The delta leg and the descent* in the module docs. Empty for every edit
    // that only adds or modifies.
    let mut undeclared_hits: Vec<usize> = Vec::new();
    for (file, facts) in inputs.facts.iter().enumerate() {
        let mut edges: HashSet<usize> = HashSet::new();
        let mut hit = false;
        let mut undeclared = false;
        for key in &facts.footprint {
            let declaring = decls.files_of(*key);
            if inputs.delta.contains(key) {
                hit = true;
                undeclared |= declaring.is_none();
            }
            if let Some(files) = declaring {
                edges.extend(files.iter().copied());
            }
        }
        if hit {
            affected.insert(file);
            if undeclared {
                undeclared_hits.push(file);
            }
        }
        edges.remove(&file);
        names[file] = edges.into_iter().collect();
        let mut up: HashSet<usize> = HashSet::new();
        for key in &facts.inherits {
            if let Some(files) = decls.files_of(*key) {
                up.extend(files.iter().copied());
            }
        }
        up.remove(&file);
        inherits[file] = up.into_iter().collect();
    }

    // `inherits` points a file at the files declaring its supertypes, so its
    // reverse points a file at the files declaring its subtypes.
    let subtypes = reverse(&inherits, n);
    let callers = reverse(&names, n);

    // The seeds — every file whose own walk reads a changed file with no
    // descent in between (see *Inheritance* in the module docs):
    //
    // * the changed files themselves;
    // * their **subtypes**, whose every chain walk climbs through the changed
    //   declaration;
    // * the **supertypes** of the classes an edit can have moved, which it does
    //   not move but which are what a descendant-enumerating file names — a
    //   seed rather than a target, so the file naming one is one hop away
    //   either way;
    // * the classes whose descendants became enumerable, or stopped being: the
    //   one leg an edit takes to a class it shares no name with;
    // * the delta hits on a name this universe no longer declares — the
    //   removal case, argued under *The delta leg and the descent*.
    //
    // The seeds of a declaration that moved are kept apart from those of a file that only
    // moved: the first carry their callers past a delta hit (*The delta leg and the
    // descent*).
    let declared = moved_declarations(inputs, &decls);
    let mut below = moved_descendants(inputs, &decls, &subtypes);
    below.extend(declared.iter().flatten());
    let mut told = closure(&inherits, &below, usize::MAX);
    if let Some(declared) = &declared {
        told.extend(closure(&subtypes, declared, usize::MAX));
        told.extend(undeclared_hits.iter().copied());
    }
    told.extend(obstruction_moved(inputs.facts, inputs.moved, inputs.catalog));

    let mut seeds = closure(&inherits, &inputs.changed, usize::MAX);
    seeds.extend(closure(&subtypes, &inputs.changed, usize::MAX));
    seeds.extend(undeclared_hits);
    seeds.extend(told.iter().copied());
    affected.extend(seeds.iter().copied());

    let hits = affected.clone();
    affected.extend(callers_of(seeds, &callers, &subtypes, &hits, Some(MAX_BINDING_DEPTH)));
    affected.extend(callers_of(told, &callers, &subtypes, &HashSet::new(), None));
    affected
}

/// The callers closure, backwards from `seeds` over at most `bound` name edges, or over all
/// there are with `None` (*How far the closure goes* in the module docs); a file in `ends` is
/// reached and its own callers are not. Each hop first closes its frontier **downwards**
/// through the inheritance graph, because a file naming class `A` reads `A`'s whole ancestor
/// chain: backwards from an affected file, the origins are the files naming any of its
/// subtypes. That expansion costs no hop — a chain walk is not a descent — so it runs inside
/// each one. A file is expanded once, so a cycle of either edge ends.
fn callers_of(
    seeds: HashSet<usize>,
    callers: &[Vec<usize>],
    subtypes: &[Vec<usize>],
    ends: &HashSet<usize>,
    bound: Option<usize>,
) -> HashSet<usize> {
    let mut reached: HashSet<usize> = seeds.clone();
    let mut targets: HashSet<usize> = HashSet::new();
    let mut frontier: Vec<usize> = seeds.into_iter().collect();
    let mut hops = 0;
    while !frontier.is_empty() && bound.is_none_or(|bound| hops < bound) {
        hops += 1;
        let mut fresh: Vec<usize> = Vec::new();
        let mut stack = frontier;
        while let Some(node) = stack.pop() {
            if targets.insert(node) {
                fresh.push(node);
                stack.extend(subtypes[node].iter().copied());
            }
        }
        let mut next: Vec<usize> = Vec::new();
        for node in fresh {
            for &caller in &callers[node] {
                if reached.insert(caller) && !ends.contains(&caller) {
                    next.push(caller);
                }
            }
        }
        frontier = next;
    }
    reached
}

/// The files that declare another thing than they did, or `None` when the edit moved no
/// declaration anywhere: every moved file but those whose class-likes, functions and
/// constants say what they said, and with them the other declarations of a name one of them
/// started or stopped declaring, which is another resolution of that name.
fn moved_declarations(inputs: &AffectedInputs<'_>, decls: &DeclTable) -> Option<HashSet<usize>> {
    let mut still: HashSet<usize> = HashSet::new();
    let mut names: HashSet<u64> = HashSet::new();
    for moved in inputs.moved {
        let new = moved.now.map(|slot| &inputs.facts[slot]);
        if let (Some(old), Some(new)) = (&moved.old, new)
            && same_classes(old, new)
            && old.signatures == new.signatures
            && old.declares == new.declares
        {
            still.extend(moved.now);
            continue;
        }
        let side = |facts: Option<&FileFacts>| -> HashSet<u64> {
            facts.iter().flat_map(|facts| facts.declares.iter().copied()).collect()
        };
        names.extend(side(moved.old.as_ref()).symmetric_difference(&side(new)));
    }
    let mut out: HashSet<usize> = inputs.changed.difference(&still).copied().collect();
    if out.is_empty() && inputs.moved.len() == still.len() {
        return None;
    }
    out.extend(names.iter().filter_map(|name| decls.files_of(*name)).flatten());
    Some(out)
}

/// The files whose supertypes are seeds: every file holding a class whose chain the edit
/// can have moved, and what the published generation had above them. *What moves a question
/// over descendants* in the module docs argues that nothing else can.
fn moved_descendants(
    inputs: &AffectedInputs<'_>,
    decls: &DeclTable,
    subtypes: &[Vec<usize>],
) -> HashSet<usize> {
    // The files whose class-likes changed what they say, and the names those files
    // declare or declared. The rest moved in bodies at most, which only the clone window
    // reads (issue #1315).
    let mut from: HashSet<usize> = HashSet::new();
    let mut names: HashSet<u64> = HashSet::new();
    let mut had: Vec<u64> = Vec::new();
    for moved in inputs.moved {
        let new = moved.now.map(|slot| &inputs.facts[slot]);
        if let (Some(old), Some(new)) = (&moved.old, new)
            && same_classes(old, new)
        {
            continue;
        }
        from.extend(moved.now);
        for side in moved.old.iter().chain(new) {
            names.extend(side.declares.iter().copied());
        }
        had.extend(moved.old.iter().flat_map(|old| &old.inherits));
    }
    // An alias of a moved name is one, whoever writes the `class_alias`.
    loop {
        let before = names.len();
        for (alias, target) in inputs.facts.iter().flat_map(|facts| &facts.alias_edges) {
            if names.contains(target) {
                names.insert(*alias);
            }
        }
        if names.len() == before {
            break;
        }
    }
    // A name that moved moved for the class it names, so its other declarations count, and
    // for a class that inherits it, whether or not anything declares it still.
    from.extend(names.iter().filter_map(|name| decls.files_of(*name)).flatten());
    if !names.is_empty() {
        let inherits_moved = |facts: &FileFacts| facts.inherits.iter().any(|k| names.contains(k));
        from.extend((0..inputs.facts.len()).filter(|&file| inherits_moved(&inputs.facts[file])));
    }
    let mut below = closure(subtypes, &from, usize::MAX);
    below.extend(had.iter().filter_map(|key| decls.files_of(*key)).flatten());
    below
}

/// Whether the class-likes of one file say the same on both sides of an edit: their
/// surface, the names they inherit from and the aliases the file writes.
fn same_classes(old: &FileFacts, new: &FileFacts) -> bool {
    old.surface == new.surface
        && old.inherits == new.inherits
        && old.alias_edges == new.alias_edges
}

// ---------------------------------------------------------------------------
// The declaration table: which files could satisfy a name reference.
// ---------------------------------------------------------------------------

/// Name key → the files declaring something under it. Rebuilt per run from
/// the per-file projections already in hand (persisted or freshly derived), so
/// it costs no extra persistence and cannot go stale.
///
/// Keys are the 64-bit hashes of [`crate::facts::key_hash`] rather than the
/// strings, because that is the form the persisted footprints take (issue
/// #516): a string table would be the bulk of the per-file payload. A hash
/// collision is one-sided — it can only make two distinct names look like one,
/// which adds an edge or a delta hit and therefore walks a file that need not
/// have been. It cannot hide one.
struct DeclTable {
    files: HashMap<u64, Vec<usize>>,
}

impl DeclTable {
    fn build(facts: &[FileFacts]) -> Self {
        let mut files: HashMap<u64, Vec<usize>> = HashMap::new();
        for (file, f) in facts.iter().enumerate() {
            for key in &f.declares {
                let entry: &mut Vec<usize> = files.entry(*key).or_default();
                if entry.last() != Some(&file) {
                    entry.push(file);
                }
            }
        }
        // Second pass for the literal `class_alias` edges (ADR-0049 §2, issue
        // #36 — a literal alias mints an index edge rather than damming). The
        // alias resolves to the *target's* declaration, so a file that names
        // only the alias reads a class body in the target's file and needs an
        // edge there. Mapping the alias to the aliasing file alone (which the
        // first pass does, and which is also true — that file's `class_alias`
        // call is what mints the name) would leave the body's own file
        // unreachable and let its caller replay a stale finding.
        //
        // The merge folds an alias of an alias (issue #926), so this does too: the
        // pass repeats until no edge adds a file, and a chain's end reaches the
        // declaring file whatever order the calls are written in. The sets only
        // grow and are bounded by the file count, so a cycle of aliases ends.
        loop {
            let mut minted: Vec<(u64, Vec<usize>)> = Vec::new();
            for f in facts {
                for (alias, target) in &f.alias_edges {
                    if let Some(targets) = files.get(target) {
                        minted.push((*alias, targets.clone()));
                    }
                }
            }
            let mut grew = false;
            for (alias, targets) in minted {
                let entry = files.entry(alias).or_default();
                for target in targets {
                    if !entry.contains(&target) {
                        entry.push(target);
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        Self { files }
    }

    fn files_of(&self, key: u64) -> Option<&Vec<usize>> {
        self.files.get(&key)
    }
}

// ---------------------------------------------------------------------------
// The footprint.
// ---------------------------------------------------------------------------

/// Stream every name key file `tree` could resolve against. Over-approximate
/// on purpose: a key that names nothing is a hash lookup that finds nothing.
///
/// Keys are built into one reused buffer rather than formatted per call. The
/// footprint of a large universe runs to millions of keys, and this is the
/// difference between an allocation each and none.
///
/// **No `m:` key is emitted, and none is wanted** (issue #513). A method name
/// is not a delta key — [`PackageShard::contributed_names_from`] carries no
/// method table, by its own documented design — and it is not an edge either,
/// because every method resolution in the analyzer enters through
/// `resolve_in_chain(start_fqn, method)`: the class comes first and the name is
/// looked up *within* it. The merged index holds no by-name method table to
/// resolve against, so no walk can reach a declaration this file does not
/// already reach by naming its class.
///
/// [`PackageShard::contributed_names_from`]: steins_db::PackageShard::contributed_names_from
pub(crate) fn footprint_keys(tree: &SourceTree) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    footprint(tree, &mut |key: &str| out.push(key_hash(key)));
    out.sort_unstable();
    out.dedup();
    out
}

/// The [`DeclTable`] keys this file *declares* — the other half of the name
/// graph, and the same projection `DeclTable::build` used to take off a tree.
pub(crate) fn declared_keys(tree: &SourceTree) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    let mut add = |key: &str| out.push(key_hash(key));
    for f in tree.functions() {
        add(&format!("f:{}", f.fqn));
        add(&format!("s:{}", f.name.to_ascii_lowercase()));
    }
    for c in tree.classes() {
        add(&format!("c:{}", c.fqn));
    }
    for edge in tree.class_alias_edges() {
        add(&format!("c:{}", edge.alias_fqn));
    }
    for d in tree.global_const_decls() {
        add(&format!("k:{}", d.fqn));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The literal `class_alias` edges as key pairs, `(alias, target)`.
pub(crate) fn alias_key_edges(tree: &SourceTree) -> Vec<(u64, u64)> {
    tree.class_alias_edges()
        .iter()
        .map(|edge| {
            (key_hash(&format!("c:{}", edge.alias_fqn)), key_hash(&format!("c:{}", edge.target_fqn)))
        })
        .collect()
}

/// The class keys this file's class-likes inherit from — see
/// [`inheritance_edges`] for the reading. The trait widening is folded in here
/// rather than at lookup time, so the persisted list is self-contained.
pub(crate) fn inherit_keys(tree: &SourceTree) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    inheritance_refs(tree, &mut |fqn: &str| out.push(key_hash(&format!("c:{fqn}"))));
    out.sort_unstable();
    out.dedup();
    out
}

fn footprint(tree: &SourceTree, sink: &mut dyn FnMut(&str)) {
    let mut buf = String::with_capacity(64);
    let mut emit = |prefix: &str, name: &str, sink: &mut dyn FnMut(&str)| {
        buf.clear();
        buf.push_str(prefix);
        buf.push_str(name);
        sink(&buf);
    };
    // `SourceTree::calls()` is the file-wide **function**-call list: a method,
    // static or constructor call lowers into the statement IR and never reaches
    // here. That is not a gap — see the `m:` note above — and every class such
    // a call names (`new X`, `X::m()`, `X::CONST`, `X::$prop`) is a
    // `hard_class_refs` entry below.
    for call in tree.calls().iter().chain(tree.piped_calls()) {
        if let Some(r) = &call.callee_ref {
            for candidate in function_candidates(tree, r) {
                emit("f:", &candidate, sink);
            }
            emit("s:", &r.simple().to_ascii_lowercase(), sink);
        }
        if let Callee::Function(name) = &call.receiver {
            emit("s:", &name.to_ascii_lowercase(), sink);
        }
    }
    // `X::m(...)` names its class as `X::m()` does and is no hard reference.
    for r in tree.hard_class_refs().iter().chain(tree.callable_class_refs()) {
        emit("c:", &tree.resolve_class_fqn(r).to_ascii_lowercase(), sink);
    }
    for r in tree.function_value_refs().iter().chain(tree.partial_function_refs()) {
        for candidate in function_candidates(tree, r) {
            emit("f:", &candidate, sink);
        }
    }
    for name in tree.name_strings() {
        let name = name.to_ascii_lowercase();
        emit("c:", &name, sink);
        emit("f:", &name, sink);
    }
    // A literal `class_alias('target', 'alias')` names both ends in string
    // arguments, which no `NameRef` list carries. The aliasing file depends on
    // both — on the target's declaration, which the alias resolves to, and on
    // the alias name, whose minting the merge may refuse if the target went
    // ambiguous — so both are its footprint and both are edges.
    for edge in tree.class_alias_edges() {
        emit("c:", &edge.alias_fqn, sink);
        emit("c:", &edge.target_fqn, sink);
    }
    for r in tree.const_refs() {
        for candidate in const_candidates(tree, r) {
            emit("k:", &candidate, sink);
        }
    }
    // The docblock leg (see the module docs): a class named only in a comment is
    // invisible to `hard_class_refs` and still reachable by a descent. What is
    // read is the comment's **type expressions**, as the phpdoc scanners
    // themselves delimit them ([`docblock_type_texts`]) — a docblock name is
    // written against the file's own namespace and imports exactly like a code
    // reference, so the bare spelling, the trailing segment and the
    // namespace-qualified form all go in.
    let mut qualified = String::with_capacity(64);
    // The class-likes `phpdoc.undefined-class` judges, as it resolves them (issue #542): the
    // texts below are not read against the file's imports, so a `@mixin Foo` under
    // `use App\Foo;` has its edge from here alone.
    for named in docblock_class_names(tree) {
        emit("c:", &named.fqn.to_ascii_lowercase(), sink);
    }
    for comment in tree.comments() {
        let types = docblock_type_texts(&comment.text);
        if types.is_empty() {
            continue;
        }
        let ns = tree.ctx_at(comment.span.start).namespace.to_ascii_lowercase();
        for token in types.iter().flat_map(|text| identifiers(text)) {
            let lower = token.trim_start_matches('\\').to_ascii_lowercase();
            if lower.is_empty() {
                continue;
            }
            for prefix in ["c:", "f:", "s:"] {
                emit(prefix, &lower, sink);
            }
            emit("k:", &normalize_const_fqn(token), sink);
            if !ns.is_empty() {
                qualified.clear();
                qualified.push_str(&ns);
                qualified.push('\\');
                qualified.push_str(&lower);
                emit("c:", &qualified, sink);
                emit("f:", &qualified, sink);
                qualified.clear();
                qualified.push_str(&ns);
                qualified.push('\\');
                qualified.push_str(token);
                emit("k:", &normalize_const_fqn(&qualified), sink);
            }
            if let Some(pos) = lower.rfind('\\') {
                let tail = lower[pos + 1..].to_owned();
                emit("c:", &tail, sink);
                emit("s:", &tail, sink);
            }
        }
    }
}

/// Every stretch of a comment the phpdoc scanners read as a **type
/// expression**: each tag's type text (the text [`steins_phpdoc::parse_type`]
/// is handed), the `@template` bounds, the `@extends`/`@implements`/`@use` type
/// arguments, and the magic-member subjects — which is where `@mixin`'s target
/// lives.
///
/// That is the whole of a docblock any name resolution in the analysis ever
/// sees, which is why it is the whole of what the footprint reads. The
/// tokenizer it replaces ran over every identifier of every comment, and
/// measurement retired it (issue #513): on `nikic/PHP-Parser` the word `param`
/// in 164 files' `@param` tags, and `gettype` in one comment against the 173
/// files declaring a `getType`, edged most of the universe to most of the
/// universe. Restricted to type expressions, the same edit's affected set falls
/// from 337 of 341 files to 20.
fn docblock_type_texts(text: &str) -> Vec<String> {
    if !text.contains('@') {
        return Vec::new();
    }
    let mut out: Vec<String> = steins_phpdoc::scan_docblock(text)
        .into_iter()
        .map(|tag| tag.type_text)
        .filter(|text| !text.is_empty())
        .collect();
    out.extend(steins_phpdoc::scan_template_decls(text).into_iter().filter_map(|d| d.bound));
    out.extend(steins_phpdoc::scan_inheritance_args(text));
    out.extend(
        steins_phpdoc::scan_magic_member_tags(text)
            .into_iter()
            .map(|tag| tag.subject)
            .filter(|subject| !subject.is_empty()),
    );
    out
}

/// Every FQN an unqualified/qualified/fully-qualified **function** reference
/// could denote, lowercased — the index's key space. Mirrors
/// `project::resolves_to_user_function`'s resolution shape, but emits every
/// candidate instead of stopping at the first that resolves: a definition
/// appearing at *either* is a resolution that moved.
fn function_candidates(tree: &SourceTree, r: &NameRef) -> Vec<String> {
    match r.kind {
        RefKind::FullyQualified => vec![r.raw.to_ascii_lowercase()],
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
            vec![fqn.to_ascii_lowercase()]
        }
        RefKind::Unqualified => {
            let ctx = tree.ctx_at(r.offset);
            let name = r.raw.to_ascii_lowercase();
            if let Some(t) = ctx.fn_imports.get(&name) {
                return vec![t.to_ascii_lowercase()];
            }
            // The namespace candidate PHP tries first, and the global fallback
            // it falls back to — both, always.
            let mut out = vec![name.clone()];
            if !ctx.namespace.is_empty() {
                out.push(format!("{}\\{name}", ctx.namespace.to_ascii_lowercase()));
            }
            out
        }
        // ADR-0049 A8: `namespace\name` — the enclosing-namespace candidate only.
        RefKind::Relative => {
            let ctx = tree.ctx_at(r.offset);
            let fqn = if ctx.namespace.is_empty() {
                r.raw.clone()
            } else {
                format!("{}\\{}", ctx.namespace, r.raw)
            };
            vec![fqn.to_ascii_lowercase()]
        }
    }
}

/// Every normalized key a bare constant fetch could denote — the same shape
/// `absence::undefined_constant_target` resolves, every candidate emitted.
/// Constants are case-sensitive past the namespace, which is exactly what
/// [`normalize_const_fqn`] encodes.
fn const_candidates(tree: &SourceTree, r: &NameRef) -> Vec<String> {
    match r.kind {
        RefKind::FullyQualified => vec![normalize_const_fqn(&r.raw)],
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
            vec![normalize_const_fqn(&fqn)]
        }
        RefKind::Relative => {
            let ctx = tree.ctx_at(r.offset);
            let fqn = if ctx.namespace.is_empty() {
                r.raw.clone()
            } else {
                format!("{}\\{}", ctx.namespace, r.raw)
            };
            vec![normalize_const_fqn(&fqn)]
        }
        RefKind::Unqualified => {
            let ctx = tree.ctx_at(r.offset);
            if let Some(t) = ctx.const_imports.get(&r.raw) {
                return vec![normalize_const_fqn(t)];
            }
            let mut out = vec![normalize_const_fqn(&r.raw)];
            if !ctx.namespace.is_empty() {
                out.push(normalize_const_fqn(&format!("{}\\{}", ctx.namespace, r.raw)));
            }
            out
        }
    }
}

/// The identifier-ish tokens of a comment: maximal runs of PHP name characters
/// (`[A-Za-z0-9_\x80-\xff\\]`), skipping anything that is all digits or empty.
/// A tokenizer, not a docblock parser — the point is to miss no name, and a
/// non-name costs one lookup.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\\' || !c.is_ascii()))
        .filter(|t| !t.is_empty() && !t.chars().all(|c| c.is_ascii_digit()))
}

/// Every class FQN a file's class-likes inherit from, in the widest reading
/// the lowering supports: `extends`, `implements`, `@mixin` targets, the traits
/// every class-like (a trait included) imports, whose members a class holds
/// through its trait composition (ADR-0105), and the **anonymous** classes' edges.
///
/// Anonymous classes matter and are easy to miss: they enter no index and
/// declare no name, so nothing can ever have a *call* edge to the file holding
/// one, yet the declared-receiver lane's descendant closure (ADR-0049 A4) reads
/// them precisely because an invisible descendant of a union member would
/// otherwise be missed. Adding a `new class extends Report {}` in a file that
/// declares nothing else would, without this leg, leave every reasoner about
/// `Report`'s descendants replaying a stale answer.
fn inheritance_refs(tree: &SourceTree, add: &mut dyn FnMut(&str)) {
    for c in tree.classes() {
        if let Some(parent) = &c.parent {
            add(&tree.resolve_class_fqn(parent).to_ascii_lowercase());
        }
        for r in &c.implements {
            add(&tree.resolve_class_fqn(r).to_ascii_lowercase());
        }
        if let Some(doc) = &c.docblock {
            for target in mixin_targets(doc) {
                add(&target.to_ascii_lowercase());
                // A `@mixin` may be written unqualified against the file's
                // imports; the trailing segment covers that without lowering
                // the docblock.
                if let Some(pos) = target.rfind('\\') {
                    add(&target[pos + 1..].to_ascii_lowercase());
                }
            }
        }
        for r in &c.used_traits {
            add(&tree.resolve_class_fqn(r).to_ascii_lowercase());
        }
    }
    for edge in tree.anonymous_class_edges() {
        if let Some(parent) = &edge.parent {
            add(&tree.resolve_class_fqn(parent).to_ascii_lowercase());
        }
        for r in edge.implements.iter().chain(&edge.used_traits) {
            add(&tree.resolve_class_fqn(r).to_ascii_lowercase());
        }
    }
}

/// The `@mixin` targets a class docblock names (ADR-0049 A14's own tag), as
/// written. A one-tag scan, not a docblock parse.
fn mixin_targets(doc: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (i, _) in doc.match_indices("@mixin") {
        let rest = &doc[i + "@mixin".len()..];
        if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue; // `@mixinFoo` is a different tag, not this one.
        }
        if let Some(token) = identifiers(rest).next() {
            out.push(token);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Graph closure.
// ---------------------------------------------------------------------------

/// The reverse of an adjacency list.
fn reverse(edges: &[Vec<usize>], n: usize) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (from, tos) in edges.iter().enumerate() {
        for &to in tos {
            out[to].push(from);
        }
    }
    out
}

/// Breadth-first closure of `seeds` over `edges`, at most `depth` hops.
/// `usize::MAX` is the unbounded reading.
fn closure(edges: &[Vec<usize>], seeds: &HashSet<usize>, depth: usize) -> HashSet<usize> {
    let mut seen: HashSet<usize> = seeds.clone();
    let mut frontier: Vec<usize> = seeds.iter().copied().collect();
    let mut hops = 0usize;
    while !frontier.is_empty() && hops < depth {
        let mut next = Vec::new();
        for node in frontier {
            for &neighbour in &edges[node] {
                if seen.insert(neighbour) {
                    next.push(neighbour);
                }
            }
        }
        frontier = next;
        hops += 1;
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: CatalogView = CatalogView { skew: false, floor: Some((8, 5)) };

    fn trees(sources: &[&str]) -> Vec<SourceTree> {
        sources.iter().map(|s| SourceTree::parse(s)).collect()
    }

    fn affected(trees: &[SourceTree], changed: &[usize], delta: &[&str]) -> Vec<usize> {
        // The tests speak trees and name keys; the computation speaks per-file
        // facts and hashed keys, so the fixture is projected the way a run
        // projects it.
        let facts: Vec<FileFacts> =
            trees.iter().map(|tree| FileFacts::from_tree("t.php", tree)).collect();
        let inputs = AffectedInputs {
            facts: &facts,
            changed: changed.iter().copied().collect(),
            delta: delta.iter().map(|s| key_hash(s)).collect(),
            moved: &[],
            catalog: CATALOG,
        };
        let mut out: Vec<usize> = affected_files(&inputs).into_iter().collect();
        out.sort_unstable();
        out
    }

    /// A changed file is affected, and so is anything that calls into it — but
    /// a file that neither changed nor reaches it replays.
    #[test]
    fn the_call_graph_leg_reaches_callers_and_stops() {
        let t = trees(&[
            "<?php function leaf(): int { return 1; }\n",
            "<?php function mid(): int { return leaf(); }\n",
            "<?php function top(): int { return mid(); }\n",
            "<?php function alone(): int { return 7; }\n",
        ]);
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2]);
        assert_eq!(affected(&t, &[3], &[]), vec![3]);
    }

    /// [`affected`] of an edit given as the old and the new source of each file, `None` on
    /// the side that lacks it: the changed set, the delta and the moved files a run derives
    /// from it. Answers with the files' names.
    fn walked_after(files: &[(&'static str, Option<&str>, Option<&str>)]) -> Vec<&'static str> {
        let facts_of = |src: &str| FileFacts::from_tree("t.php", &SourceTree::parse(src));
        let (mut names, mut facts) = (Vec::new(), Vec::new());
        let (mut changed, mut delta, mut moved) = (HashSet::new(), HashSet::new(), Vec::new());
        for (name, old, new) in files {
            let slot = new.map(|src| {
                names.push(*name);
                facts.push(facts_of(src));
                facts.len() - 1
            });
            if old != new {
                let old = old.map(facts_of);
                delta.extend(old.iter().flat_map(|f| f.declares.clone()));
                delta.extend(slot.iter().flat_map(|slot| facts[*slot].declares.clone()));
                changed.extend(slot);
                moved.push(MovedFile { now: slot, old });
            }
        }
        let inputs =
            AffectedInputs { facts: &facts, changed, delta, moved: &moved, catalog: CATALOG };
        let mut out: Vec<&str> = affected_files(&inputs).into_iter().map(|f| names[f]).collect();
        out.sort_unstable();
        out
    }

    /// The ways a file comes to a class it never names, each through a declaration in a
    /// third file (`mk`), over an edit of what the class declares. `ask` reaches it whether
    /// or not a walk reads a type there today; an edit of a body leaves the reach as it was.
    #[test]
    fn a_class_reached_through_another_file_is_followed_to_the_asker() {
        let doc = "public function doc(): void { f(1); }";
        for (way, mk, ask) in [
            ("function return", "function mk(): K { }", "mk()"),
            ("docblock return", "/** @return K */ function mk() { }", "mk()"),
            ("body", "function mk() { return new K; }", "mk()"),
            ("method return", "class F { function mk(): K { } }", "(new F)->mk()"),
            ("property type", "class F { public K $k; }", "(new F)->k"),
            ("property docblock", "class F { /** @var K */ public $k; }", "(new F)->k"),
            ("promoted property", "class F { function __construct(public K $k) {} }", "F::f()->k"),
            ("parameter of a callee", "function mk(K $k): void { }", "mk($x)"),
            ("callable parameter", "/** @param callable(K): void $f */ function mk($f) { }", "mk(fn ($k) => $k)"),
            ("closure return", "/** @return \\Closure(): K */ function mk() { }", "mk()()"),
            ("closure in the body", "function mk() { return fn (): K => k(); }", "mk()()"),
            ("static in a parent", "class F extends K { }", "F::make()"),
            ("enum case in a constant", "class F { const A = K::A; }", "F::A"),
            ("global constant", "const F = K::A;", "F"),
            ("template bound", "/** @template T of K */ class F { /** @return T */ function mk() { } }", "(new F)->mk()"),
            ("template argument", "/** @extends Box<K> */ class F { }", "(new F)->get()"),
        ] {
            let mk = format!("<?php {mk}\n");
            let ask = format!("<?php function ask() {{ $o = {ask}; $o->doc(); }}\n");
            let top = Some("<?php function top() { ask(); }\n");
            let alone = Some("<?php function alone(): int { return 7; }\n");
            let k = |body: &str| format!("<?php class K {{ {body} }}\n");
            let walked = |old: &str, new: &str| {
                walked_after(&[
                    ("k", Some(old), Some(new)),
                    ("mk", Some(&mk), Some(&mk)),
                    ("ask", Some(&ask), Some(&ask)),
                    ("top", top, top),
                    ("alone", alone, alone),
                ])
            };
            assert_eq!(walked(&k(doc), &k("")), ["ask", "k", "mk", "top"], "{way}");
            assert_eq!(walked(&k(""), &k(doc)), ["ask", "k", "mk", "top"], "{way}, back");
            let body = walked(&k(doc), &k(&doc.replace("f(1)", "f(2)")));
            // `F` below `K` puts `ask` a hop from the edit rather than behind a hit.
            let through_a_hit = way != "static in a parent";
            assert_eq!(!body.contains(&"top"), through_a_hit, "{way}: {body:?}");
            assert!(!body.contains(&"alone"), "{way}: {body:?}");
        }
    }

    /// A name that gains or loses one of two declarations is another resolution: the callers
    /// of whoever names it are walked, whichever file holds the declaration that stands.
    #[test]
    fn a_second_declaration_is_followed_to_the_asker() {
        let two = Some("<?php class K { } function h() { }\n");
        for (one, mid) in [
            ("<?php class K { function doc() { } }\n", "<?php function mk(): K { }\n"),
            ("<?php function h(int $x) { }\n", "<?php function mk() { h(1); }\n"),
        ] {
            let ask = Some("<?php function ask() { mk(); }\n");
            for (old, new) in [(two, None), (None, two)] {
                let out = walked_after(&[
                    ("one", Some(one), Some(one)),
                    ("two", old, new),
                    ("mk", Some(mid), Some(mid)),
                    ("ask", ask, ask),
                ]);
                assert!(out.contains(&"ask"), "{mid}: {out:?}");
            }
        }
    }

    /// A changed file that stops extending a class is still an edit to that class's
    /// descendants, for whoever names the class or one above it.
    #[test]
    fn a_base_the_changed_file_had_is_seeded() {
        let mid = Some("<?php class Mid extends Base { }\n");
        let base = Some("<?php class Base { }\n");
        let user = Some("<?php function u(Base $b) { }\n");
        let alone = Some("<?php function alone(): int { return 7; }\n");
        let had = Some("<?php class Z extends Mid { }\n");
        for z in [None, Some("<?php class Z { }\n")] {
            let out = walked_after(&[
                ("z", had, z),
                ("mid", mid, mid),
                ("base", base, base),
                ("user", user, user),
                ("alone", alone, alone),
            ]);
            assert_eq!(out[..3], ["base", "mid", "user"], "{out:?}");
            assert!(!out.contains(&"alone"), "{out:?}");
        }
    }

    /// A class reaches the type asked about by one edge and takes the member from another:
    /// what moves that other parent walks whoever names the type, and an edit to a body of
    /// it does not.
    #[test]
    fn a_second_parent_that_moves_seeds_the_first() {
        let unmoved = [
            ("base", "<?php interface Base { }\n"),
            ("below", "<?php class Below extends P implements Base { }\n"),
            ("user", "<?php function u(Base $b) { }\n"),
            ("alone", "<?php function alone(): int { return 7; }\n"),
        ];
        let p = "<?php class P { function f() { return 1; } }\n";
        let walked = |new: Option<&str>| {
            let mut files: Vec<_> = unmoved.map(|(n, src)| (n, Some(src), Some(src))).to_vec();
            files.push(("p", Some(p), new));
            walked_after(&files)
        };
        for new in [
            None,
            Some("<?php class P { function g() { return 1; } }\n"),
            Some("<?php class P extends G { function f() { return 1; } }\n"),
            Some("<?php class Q { function f() { return 1; } }\n"),
        ] {
            let out = walked(new);
            assert!(out.contains(&"user") && !out.contains(&"alone"), "{new:?}: {out:?}");
        }
        let body = walked(Some("<?php class P { function f() { return 2; } }\n// x\n"));
        assert_eq!(body, ["below", "p"]);
    }

    /// An edit of a body is followed as deep as calls nest, and one of a declaration as far
    /// as files name each other.
    #[test]
    fn only_a_declaration_is_followed_past_the_binding_depth() {
        let mut sources: Vec<String> =
            vec!["<?php function f0(): int { return 1; }\n".to_owned()];
        for i in 1..=3 * MAX_BINDING_DEPTH {
            sources.push(format!("<?php function f{i}(): int {{ return f{}(); }}\n", i - 1));
        }
        let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
        let t = trees(&refs);
        let f0 = "<?php function f0(): int { return 2; }\n";
        let walked = |old| {
            let facts: Vec<FileFacts> =
                t.iter().map(|tree| FileFacts::from_tree("t.php", tree)).collect();
            let old = Some(FileFacts::from_tree("t.php", &SourceTree::parse(old)));
            let inputs = AffectedInputs {
                facts: &facts,
                changed: HashSet::from([0]),
                delta: HashSet::new(),
                moved: &[MovedFile { now: Some(0), old }],
                catalog: CATALOG,
            };
            affected_files(&inputs).len()
        };
        assert_eq!(walked(f0), MAX_BINDING_DEPTH + 1, "a body");
        assert_eq!(walked("<?php function f0(): string { return 2; }\n"), t.len());
    }

    /// Files that name each other, by a call, a return type or a class of their own, are
    /// followed once, and whoever stands past the cycle is reached.
    #[test]
    fn a_cycle_ends_the_closure_and_hides_nobody() {
        let k = "<?php class K { function me(): K { return ping(); } }\n";
        let ping = Some("<?php function ping(): K { return pong(); }\n");
        let pong = Some("<?php class L extends K { } function pong(): L { return ping(); }\n");
        let out = Some("<?php function out() { pong(); }\n");
        let alone = Some("<?php function alone(): int { return 7; }\n");
        let walked = walked_after(&[
            ("k", Some(k), Some("<?php class K { function me(): ?K { return ping(); } }\n")),
            ("ping", ping, ping),
            ("pong", pong, pong),
            ("out", out, out),
            ("alone", alone, alone),
        ]);
        assert_eq!(walked, ["k", "out", "ping", "pong"]);
    }

    /// The delta leg: an untouched file whose footprint names a delta key is
    /// affected even with no call edge to anything changed — this is the leg
    /// that catches an absence finding moving under a symbol addition.
    #[test]
    fn the_delta_leg_catches_a_name_whose_resolution_could_move() {
        let t = trees(&[
            "<?php namespace App; function user(): int { return helper(); }\n",
            "<?php function unrelated(): int { return 1; }\n",
        ]);
        // `helper()` in namespace App tries `helper` then `app\helper`; a
        // definition appearing at either moves the answer.
        assert_eq!(affected(&t, &[], &["f:helper"]), vec![0]);
        assert_eq!(affected(&t, &[], &["f:app\\helper"]), vec![0]);
        assert_eq!(affected(&t, &[], &["f:something-else"]), Vec::<usize>::new());
    }

    /// Class, constant and method keys all take part, and a `new` reaches the
    /// constructor's class.
    #[test]
    fn the_delta_leg_covers_classes_constants_and_methods() {
        let t = trees(&[
            "<?php $w = new \\Acme\\Widget(); $w->render(); echo \\Acme\\LIMIT;\n",
        ]);
        assert_eq!(affected(&t, &[], &["c:acme\\widget"]), vec![0]);
        assert_eq!(affected(&t, &[], &["k:acme\\LIMIT"]), vec![0]);
    }

    /// The docblock leg: a class named only in a `@return` still puts an edge
    /// on the file that names it, so a caller two hops away is pulled in.
    #[test]
    fn a_docblock_only_class_reference_still_makes_an_edge() {
        let t = trees(&[
            "<?php namespace Acme; class Widget { public int $n = 1; }\n",
            "<?php namespace Acme;\n/** @return Widget */\nfunction make() { return new Widget(); }\n",
            "<?php namespace Acme; function top() { return make()->n; }\n",
        ]);
        // File 2 reaches file 0 through file 1's docblock-named return.
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2]);
    }

    /// Inheritance closes without a bound and in both directions: a changed
    /// base pulls in its subclasses, and a changed subclass pulls in files that
    /// enumerate the base's descendants.
    #[test]
    fn inheritance_closes_unbounded_and_both_ways() {
        let mut sources = vec!["<?php class B0 {}\n".to_owned()];
        for i in 1..=MAX_BINDING_DEPTH + 3 {
            sources.push(format!("<?php class B{i} extends B{} {{}}\n", i - 1));
        }
        let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
        let t = trees(&refs);
        let deepest = MAX_BINDING_DEPTH + 3;
        let from_root = affected(&t, &[0], &[]);
        assert!(from_root.contains(&deepest), "a changed base reaches past the depth bound");
        let from_leaf = affected(&t, &[deepest], &[]);
        assert!(from_leaf.contains(&0), "a changed subclass reaches its base");
    }

    /// A trait-using class inherits from the traits it imports, read off the
    /// lowered trait names (ADR-0105), and so does a trait that imports a trait.
    #[test]
    fn a_trait_user_inherits_from_its_traits() {
        let t = trees(&[
            "<?php trait U { public function u(): int { return 1; } }\n",
            "<?php trait T { use U; }\n",
            "<?php class C { use T; }\n",
            "<?php class Other {}\n",
        ]);
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2]);
        assert_eq!(affected(&t, &[3], &[]), vec![3]);
    }

    /// Nothing changed and nothing in the delta: nothing is affected, which is
    /// the no-change warm run's whole point.
    #[test]
    fn an_unchanged_universe_affects_nothing() {
        let t = trees(&[
            "<?php namespace App; class A { public function go(): int { return \\App\\help(); } }\n",
            "<?php namespace App; function help(): int { return 1; }\n",
        ]);
        assert_eq!(affected(&t, &[], &[]), Vec::<usize>::new());
    }

    /// An anonymous class declares no name, so no call edge can ever reach the
    /// file holding one — and the declared-receiver lane reads it anyway, as an
    /// invisible descendant. The inheritance leg is what connects it.
    #[test]
    fn an_anonymous_subclass_is_an_inheritance_edge() {
        let t = trees(&[
            "<?php\nnamespace App;\nclass Report {}\n",
            "<?php\nnamespace App;\n$r = new class extends Report {};\n",
            "<?php\nnamespace App;\nfunction consume(Report $r): int { return 1; }\n",
        ]);
        // The file holding the anon subclass changed: everything reasoning
        // about `Report`'s descendants must be walked.
        let out = affected(&t, &[1], &[]);
        assert!(out.contains(&0), "the parent's file: {out:?}");
        assert!(out.contains(&2), "a file naming the parent: {out:?}");
    }

    /// A literal `class_alias` mints an index edge rather than damming (issue
    /// #36), so a file that names only the alias reads a class body in the
    /// *target's* file and must be walked when that file changes. Neither end
    /// is a `NameRef`, so both legs are alias-specific.
    #[test]
    fn a_class_alias_reaches_the_target_declarations_file() {
        let t = trees(&[
            "<?php\nnamespace Lib;\nclass Real { public int $n = 1; }\n",
            "<?php\nclass_alias('lib\\\\real', 'shortcut');\n",
            "<?php\nfunction use_it(\\Shortcut $s): int { return $s->n; }\n",
        ]);
        // File 2 names only the alias; file 0 declares the body it reads.
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2]);
        // And the delta leg reaches the aliasing file through either end.
        assert_eq!(affected(&t, &[], &["c:lib\\real"]), vec![1]);
        assert_eq!(affected(&t, &[], &["c:shortcut"]), vec![1, 2]);
    }

    /// The merge folds an alias of an alias (issue #926), so a file naming only
    /// the chain's end reads the body in the declaring file, whatever order the
    /// `class_alias` calls are written in.
    #[test]
    fn a_chain_of_aliases_reaches_the_target_declarations_file() {
        let t = trees(&[
            "<?php\nnamespace Lib;\nclass Real { public int $n = 1; }\n",
            "<?php\nclass_alias('mid', 'top');\n",
            "<?php\nclass_alias('lib\\\\real', 'mid');\n",
            "<?php\nfunction use_it(\\Top $s): int { return $s->n; }\n",
        ]);
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2, 3]);
    }

    /// The receiver shape this leg cannot resolve, pinned so a later tightening
    /// cannot drop it (issue #513). `$w`'s class is named in *neither* the
    /// calling file nor its docblocks — it arrives through `make()`'s return
    /// type — and the walk still resolves `$w->render()` into `Widget`'s file.
    /// The chain that keeps it sound is the descent one: the caller edges to
    /// `make()`'s file, which names `Widget`, so the closure reaches it at the
    /// second hop rather than the first.
    #[test]
    fn an_untyped_receiver_still_reaches_the_class_its_walk_resolves() {
        let t = trees(&[
            "<?php final class Widget { public function render(): int { return 1; } }\n",
            "<?php function make(): Widget { return new Widget(); }\n",
            "<?php function top(): int { $w = make(); return $w->render(); }\n",
        ]);
        assert_eq!(affected(&t, &[0], &[]), vec![0, 1, 2]);
    }

    /// A named receiver resolves *upwards*: `Impl::run()` runs `Base`'s body,
    /// and the file naming `Impl` names neither `Base` nor `run`. The subtype
    /// expansion inside each descent hop is what carries it — and it costs no
    /// hop, so a two-deep call chain through two such receivers still lands
    /// inside the budget.
    #[test]
    fn a_named_receiver_reaches_the_ancestor_that_declares_the_body() {
        let t = trees(&[
            "<?php class Base { public static function run(): int { return 1; } }\n",
            "<?php class Impl extends Base {}\n",
            "<?php class Mid { public static function go(): int { return Impl::run(); } }\n",
            "<?php function top(): int { return Mid::go(); }\n",
        ]);
        let out = affected(&t, &[0], &[]);
        assert!(out.contains(&2), "the file naming the subclass: {out:?}");
        assert!(out.contains(&3), "and its own caller: {out:?}");
    }

    /// A subclass appearing or moving reaches every file that *names the
    /// superclass*, because the declared-receiver lane enumerates the whole
    /// descendant set — the seed leg the call graph cannot answer for.
    #[test]
    fn a_changed_subclass_reaches_the_files_naming_its_supertype() {
        let t = trees(&[
            "<?php namespace App; class Report {}\n",
            "<?php namespace App; class Detailed extends Report {}\n",
            "<?php namespace App; function consume(Report $r): int { return 1; }\n",
        ]);
        let out = affected(&t, &[1], &[]);
        assert!(out.contains(&0), "the supertype's file: {out:?}");
        assert!(out.contains(&2), "a file naming the supertype: {out:?}");
    }

    /// ADR-0099 §4.4's universe gate reads a subclass in another file (one that
    /// imports a trait, or declares `__get`): whether `Base::r` reads a declared
    /// property without running user code depends on it, and no call edge says so.
    /// The inheritance leg is what keeps a warm run correct: editing the subclass
    /// reaches the file of the class it extends and the files naming that class.
    #[test]
    fn a_changed_subclass_reaches_the_property_readers_of_its_parent() {
        for sub in [
            "<?php class Sub extends Base { use Magic; }\n",
            "<?php class Sub extends Base { public function __get($n) { return 1; } }\n",
        ] {
            let t = trees(&[
                "<?php class Base { public int $x; function r() { return $this->x; } }\n",
                sub,
                "<?php function f(Base $b) { return $b->x; }\n",
            ]);
            let out = affected(&t, &[1], &[]);
            assert!(out.contains(&0), "the parent's file: {out:?}");
            assert!(out.contains(&2), "the file naming the parent: {out:?}");
        }
    }

    /// A name a comment merely *says* is not an edge. Method resolution is
    /// class-first, so nothing can arrive at `Report::render` without naming
    /// `Report`; the tokenizer this replaces edged every file whose prose
    /// spelled `render` to every file declaring one (issue #513).
    #[test]
    fn a_name_in_comment_prose_is_not_an_edge() {
        let t = trees(&[
            "<?php class Report { public function render(): int { return 1; } }\n",
            "<?php\n// Report: this helper renders nothing.\n/** A summary about Report. */\nfunction show(): int { return 1; }\n",
            "<?php\n/** @return int Renders by calling render twice. */\nfunction count_it(): int { return 1; }\n",
        ]);
        assert_eq!(affected(&t, &[0], &[]), vec![0]);
        // …and the delta leg does not fire on prose either.
        assert_eq!(affected(&t, &[], &["c:report"]), Vec::<usize>::new());
    }

    /// A **removed** declaration is the one delta shape the ordinary closure
    /// cannot answer for: a deleted file has no slot to be `changed`, so the
    /// file naming it reaches nothing, and a caller descending into that file
    /// sees the moved answer with no key of its own. Such a hit seeds the
    /// descent closure — and a hit whose key still resolves to a changed file
    /// does not, because the edge to that file already carries its callers.
    #[test]
    fn a_removed_declaration_seeds_the_descent_closure() {
        let t = trees(&[
            "<?php function user(): int { return helper(); }\n",
            "<?php function top(): int { return user(); }\n",
        ]);
        // Nothing in this universe declares `helper` any more: the caller of
        // `user()` must be walked too.
        assert_eq!(affected(&t, &[], &["f:helper"]), vec![0, 1]);
    }

    /// `@mixin` targets are inheritance edges, and `@mixinFoo` is not `@mixin`.
    #[test]
    fn mixin_targets_are_read_as_one_tag() {
        assert_eq!(mixin_targets("/** @mixin Widget */"), vec!["Widget"]);
        assert_eq!(mixin_targets("/** @mixin \\Acme\\Widget */"), vec!["\\Acme\\Widget"]);
        assert!(mixin_targets("/** @mixinFoo Widget */").is_empty());
        assert_eq!(mixin_targets("/** @mixin A\n * @mixin B */"), vec!["A", "B"]);
    }
}

