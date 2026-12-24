//! Which classes no run can enumerate the descendants of (issue #1314): the one input of a
//! descendant question that is a fact about the whole universe and about no file on the
//! asker's way.
//!
//! `descendant_closure` answers `Obstacle` for a class `C` as soon as one class-like
//! anywhere may be below `C` without its hierarchy saying so: its `extends` line, or a line
//! above it, leaves the project at a name nothing declares, or that is declared twice. Such
//! a class-like is **open**, and it obstructs every class it is not provably below. An
//! edit that makes a class open, or closes the last open one, moves the answer of files
//! that share no name with it.
//!
//! So the affected set asks, over this universe and the published one, which classes are
//! **unobstructed**: all of them when nothing is open, and otherwise those above every
//! open class-like at once. A class that is in one answer and not in the other seeds its
//! own file, as a moved supertype does, and whoever names it is a hop away.
//!
//! The answer is coarse on purpose, and that is what keeps it still. Two open class-likes
//! with nothing in common obstruct everything, which is where an installed project mostly
//! stands (one package extends a class of an optional dependency, another implements an
//! interface of one). From there an edit moves nothing by adding a third, and the
//! enumeration below stops at the second. Only the edit that opens a universe with nothing
//! open in it, or closes the last one, walks the files that name a class; and every one of
//! them asked over a set of descendants that has just become countable, or stopped being.
//!
//! Both sides are computed here from the per-file facts rather than one of them read back:
//! a file that did not move holds the same facts on both sides, and one that did brings its
//! published ones ([`MovedFile`]). Nothing is computed for an edit that leaves the names
//! and the supertypes of every class-like alone, which is most of them.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use steins_db::{ProjectLayout, fold_class_aliases};
use steins_syntax::SourceTree;

use crate::affected::MovedFile;
use crate::contract::project_supers;
use crate::facts::FileFacts;
use crate::fold_args::effective_php_view;

/// What one file says of the class hierarchy, names resolved in the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hierarchy {
    /// Every class-like the file declares: its lowercase FQN and its direct supertypes.
    classes: Vec<(String, Vec<String>)>,
    /// The direct supertypes of every anonymous class that has any.
    anonymous: Vec<Vec<String>>,
    /// The literal `class_alias` edges, `(alias, target)`.
    aliases: Vec<(String, String)>,
}

impl Hierarchy {
    pub(crate) fn from_tree(tree: &SourceTree) -> Self {
        let supers = |cd| project_supers(tree, cd).into_iter().map(|(name, _)| name).collect();
        let anonymous = tree.anonymous_class_edges().iter().map(|edge| {
            let refs = edge.parent.iter().chain(&edge.implements);
            refs.map(|r| tree.resolve_class_fqn(r)).collect::<Vec<_>>()
        });
        let aliases = tree.class_alias_edges().iter();
        Self {
            classes: tree.classes().iter().map(|cd| (cd.fqn.clone(), supers(cd))).collect(),
            anonymous: anonymous.filter(|supers| !supers.is_empty()).collect(),
            aliases: aliases.map(|e| (e.alias_fqn.clone(), e.target_fqn.clone())).collect(),
        }
    }
}

/// How the run reads the builtin catalog (ADR-0049 A11, issue #1160). Both sides of the
/// comparison read it the same way: a posture that moved is in the universe digest, and
/// walks everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CatalogView {
    /// Whether no catalog row may close a hierarchy ([`crate::cx::Cx::a11_demote_catalog`]).
    pub(crate) skew: bool,
    /// The analysis floor ([`crate::cx::Cx::row_newer_than_floor`]).
    pub(crate) floor: Option<(u16, u16)>,
}

impl CatalogView {
    /// The run's, from its engine's minor and the PHP the project declares.
    pub(crate) fn of_run(runtime: Option<(u16, u16)>, layout: &ProjectLayout) -> Self {
        let declared = (layout.php_target(), layout.php_target_unreadable());
        let view = effective_php_view(runtime, declared.0, declared.1);
        Self { skew: view.catalog_skew, floor: view.analysis_floor }
    }

    /// Whether the catalog's row for `name` leaves the hierarchy above it open.
    fn demotes(self, name: &str) -> bool {
        self.skew
            || steins_catalog::builtin_class_since(name)
                .is_some_and(|since| self.floor.is_none_or(|floor| floor < since))
    }
}

/// The slots of the files declaring a class the edit obstructed, or stopped obstructing.
pub(crate) fn obstruction_moved(
    facts: &[FileFacts],
    moved: &[MovedFile],
    view: CatalogView,
) -> Vec<usize> {
    let none = Hierarchy::default();
    let still = |file: &MovedFile| {
        let old = file.old.as_ref().map_or(&none, |old| &old.hierarchy);
        let new = file.now.map_or(&none, |slot| &facts[slot].hierarchy);
        old == new
    };
    if moved.iter().all(still) {
        return Vec::new();
    }
    let edited: HashSet<usize> = moved.iter().filter_map(|file| file.now).collect();
    let unmoved = facts.iter().enumerate().filter(|(slot, _)| !edited.contains(slot));
    let old = moved.iter().filter_map(|file| file.old.as_ref());
    let old = Universe::of(unmoved.map(|(_, facts)| facts).chain(old).map(|f| &f.hierarchy));
    let new = Universe::of(facts.iter().map(|f| &f.hierarchy));
    // The own rows are read under no skew whatever the run's is (`Cx::new`).
    let mut views = vec![view];
    if view.skew {
        views.push(CatalogView { skew: false, ..view });
    }
    let mut out: HashSet<usize> = HashSet::new();
    for view in views {
        let (old, new) = (old.unobstructed(view), new.unobstructed(view));
        if old == new {
            continue;
        }
        let is_in = |set: &Option<HashSet<&str>>, fqn: &str| {
            set.as_ref().is_none_or(|set| set.contains(fqn))
        };
        let moves = |fqn: &str| is_in(&old, fqn) != is_in(&new, fqn);
        out.extend(facts.iter().enumerate().filter_map(|(slot, facts)| {
            facts.hierarchy.classes.iter().any(|(fqn, _)| moves(fqn)).then_some(slot)
        }));
    }
    out.into_iter().collect()
}

/// One universe's class hierarchy, by the names the index resolves.
struct Universe<'a> {
    files: Vec<&'a Hierarchy>,
    /// Every name that means one declaration, as `(file, class)`.
    classes: HashMap<String, (usize, usize)>,
}

impl<'a> Universe<'a> {
    /// Resolve the names as the merge does: a name declared once is that declaration, one
    /// declared twice is none, and the aliases are folded over both.
    fn of(files: impl Iterator<Item = &'a Hierarchy>) -> Self {
        let files: Vec<&Hierarchy> = files.collect();
        let mut classes: HashMap<String, (usize, usize)> = HashMap::new();
        let mut ambiguous: HashSet<String> = HashSet::new();
        for (file, hierarchy) in files.iter().enumerate() {
            for (index, (fqn, _)) in hierarchy.classes.iter().enumerate() {
                if classes.insert(fqn.clone(), (file, index)).is_some() {
                    ambiguous.insert(fqn.clone());
                }
            }
        }
        classes.retain(|fqn, _| !ambiguous.contains(fqn));
        let aliases = files.iter().flat_map(|hierarchy| &hierarchy.aliases);
        let aliases: Vec<(&str, &str)> =
            aliases.map(|(alias, target)| (alias.as_str(), target.as_str())).collect();
        fold_class_aliases(&mut classes, &mut ambiguous, &aliases);
        Self { files, classes }
    }

    /// The classes above every open class-like, that class-like included; `None` when
    /// nothing is open and so nothing is obstructed.
    fn unobstructed(&self, view: CatalogView) -> Option<HashSet<&'a str>> {
        let mut out: Option<HashSet<&'a str>> = None;
        for hierarchy in &self.files {
            let named = hierarchy.classes.iter().map(|(fqn, supers)| (Some(fqn.as_str()), supers));
            let anonymous = hierarchy.anonymous.iter().map(|supers| (None, supers));
            for (own, supers) in named.chain(anonymous) {
                let Some(mut above) = self.above_open(supers, view) else { continue };
                above.extend(own);
                let both = match out.take() {
                    Some(set) => set.intersection(&above).copied().collect(),
                    None => above,
                };
                if both.is_empty() {
                    return Some(both);
                }
                out = Some(both);
            }
        }
        out
    }

    /// The project classes a class-like with these direct supertypes is below, when the
    /// class-like is open; `None` when every name above it resolves. The walk is
    /// `Cx::supertype_walk`'s.
    fn above_open(&self, supers: &'a [String], view: CatalogView) -> Option<HashSet<&'a str>> {
        let mut above: HashSet<&'a str> = HashSet::new();
        let mut open = false;
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: Vec<&str> = supers.iter().map(String::as_str).collect();
        while let Some(name) = queue.pop() {
            let key = name.trim_start_matches('\\').to_ascii_lowercase();
            if let Some(&(file, index)) = self.classes.get(&key) {
                let (fqn, supers) = &self.files[file].classes[index];
                if above.insert(fqn) {
                    queue.extend(supers.iter().map(String::as_str));
                }
            } else if let Some(supers) = steins_catalog::builtin_class_supers(&key) {
                open |= view.demotes(&key);
                if seen.insert(key) {
                    queue.extend(supers);
                }
            } else {
                open = true;
            }
        }
        open.then_some(above)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cx::Cx;
    use crate::declared_receiver::{DescendantClosure, descendant_closure};
    use crate::project::{FileUnit, Index, LazyTree};

    const PLAIN: CatalogView = CatalogView { skew: false, floor: Some((8, 5)) };

    /// The universe's reading is the engine's own: over every universe below, a class is
    /// obstructed here exactly when the enumeration says `Obstacle`. (No anonymous class of
    /// them is provably below a class asked about, which is an `Obstacle` its own file
    /// answers for.)
    #[test]
    fn a_class_is_obstructed_exactly_when_its_enumeration_is() {
        let universes: [&[&str]; 12] = [
            &["class A {} class B extends A {} class C {}"],
            &["class A {} class X extends Missing {}"],
            &["class A {} interface I {} class X implements I, Missing {} class Y extends A {}"],
            &["class A {} class X extends A implements Missing {} class Y extends X {}"],
            &["class A {} class X extends A implements Missing {}", "class Y extends Gone {}"],
            &["class A {} $x = new class extends Missing {};"],
            &["class A {} class X extends Mid {}", "class Mid {}", "class Mid extends A {}"],
            &["class A {} class X extends Al {}", "class_alias('A', 'Al');"],
            &["class A {} class X extends Al {}", "class_alias('Missing', 'Al');"],
            &["class A {} class X extends Al {}", "class_alias('A', 'Al'); class Al {}"],
            &["class A {} class X extends RuntimeException {} enum E: int implements Missing {}"],
            &["class A {} trait T { use Missing; } class X extends A { use Missing; }"],
        ];
        let mut obstructed = 0;
        for sources in universes {
            let trees: Vec<SourceTree> =
                sources.iter().map(|src| SourceTree::parse(&format!("<?php {src}"))).collect();
            let hierarchies: Vec<Hierarchy> = trees.iter().map(Hierarchy::from_tree).collect();
            let universe = Universe::of(hierarchies.iter());
            let ours = universe.unobstructed(PLAIN);
            let lazy: Vec<LazyTree<'_>> = trees.iter().map(LazyTree::borrowed).collect();
            let units: Vec<FileUnit<'_>> =
                lazy.iter().map(|tree| FileUnit { path: "t.php", tree }).collect();
            let index = Index::from_units(&units);
            let cx = Cx::new(&units, &index, 0, PLAIN.floor);
            for class in trees.iter().flat_map(|tree| tree.classes()) {
                // An ambiguous class has no enumeration, and an enum needs none.
                if cx.find_class(&class.fqn).is_none() || class.is_enum {
                    continue;
                }
                let theirs = descendant_closure(&cx, &class.fqn);
                let theirs = matches!(theirs, DescendantClosure::Obstacle);
                let mine = ours.as_ref().is_some_and(|set| !set.contains(class.fqn.as_str()));
                assert_eq!(mine, theirs, "{} in {sources:?}", class.fqn);
                obstructed += usize::from(mine);
            }
        }
        assert!(obstructed > 6, "the universes obstruct something: {obstructed}");
    }

    /// Under a skew no catalog row closes a hierarchy, and a row newer than the floor never
    /// does.
    #[test]
    fn a_catalog_row_the_run_cannot_read_leaves_a_class_open() {
        let of = |src: &str, view| {
            let hierarchy = Hierarchy::from_tree(&SourceTree::parse(src));
            Universe::of([&hierarchy].into_iter()).unobstructed(view).is_none()
        };
        let runtime = "<?php class X extends RuntimeException {}";
        assert!(of(runtime, PLAIN));
        assert!(!of(runtime, CatalogView { skew: true, ..PLAIN }));
        let newer = "<?php class X extends \\Io\\IoException {}";
        assert!(!of(newer, PLAIN));
        assert!(of(newer, CatalogView { floor: Some((8, 6)), ..PLAIN }));
    }

    /// Two unrelated open classes are where the answer stops moving.
    #[test]
    fn a_third_open_class_moves_nothing() {
        let facts = |src: &str| FileFacts::from_tree("t.php", &SourceTree::parse(src));
        let moved = |old: &str, rest: &[&str]| {
            let mut now: Vec<FileFacts> = vec![facts("<?php class Z extends Missing {}")];
            now.extend(rest.iter().map(|src| facts(src)));
            let file = MovedFile { now: Some(0), old: Some(facts(old)) };
            let mut out = obstruction_moved(&now, &[file], PLAIN);
            out.sort_unstable();
            out
        };
        let closed = "<?php class Z {}";
        let open = "<?php class X extends Missing {}";
        let other = "<?php class Y extends Gone {}";
        assert_eq!(moved(closed, &["<?php class A {}", "<?php f();"]), [1]);
        assert_eq!(moved(closed, &[open, other, "<?php class A {}"]), Vec::<usize>::new());
        assert_eq!(moved(closed, &[open, "<?php class A {}"]), [1], "only X is above X");
        // An edit that leaves the hierarchy alone asks nothing.
        let touched = "<?php class Z extends Missing { function f() {} }";
        assert_eq!(moved(touched, &["<?php class A {}"]), Vec::<usize>::new());
    }
}
