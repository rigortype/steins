//! `supertype_names`: the proper supertype closure of a class-like, as names, over the class
//! index of a run (issue #15, slice B).

use std::sync::atomic::{AtomicUsize, Ordering};

use steins_infer::{ClassIndex, FileUnit, LazyTree, Subject, Supertypes, supertype_names};
use steins_syntax::SourceTree;

const SOURCES: &[(&str, &str)] = &[
    (
        "a.php",
        "<?php
namespace N;
interface Marker {}
interface Sub extends Marker {}
abstract class Base extends \\Vendor\\Gone {}
class Leaf extends Base implements Sub {}
trait T {}
class UsesT { use T; }
enum Suit: string { case A = 'a'; }
class Boom extends \\RuntimeException {}
class Loop1 extends Loop2 {}
class Loop2 extends Loop1 {}
class Twinned extends Twin {}
class Alone {}
class_alias('N\\\\Base', 'N\\\\OldBase');
class ViaOld extends OldBase {}
",
    ),
    ("b.php", "<?php\nnamespace N;\nclass Twin extends Alone {}\n"),
    ("c.php", "<?php\nnamespace N;\nclass Twin {}\n"),
];

fn trees() -> Vec<SourceTree> {
    SOURCES.iter().map(|(_, text)| SourceTree::parse(text)).collect()
}

/// The supertypes of the class named `class` in file 0, over ready trees.
fn of(class: &str) -> Supertypes {
    let trees = trees();
    let handles: Vec<LazyTree<'_>> = trees.iter().map(LazyTree::borrowed).collect();
    let units: Vec<FileUnit<'_>> = SOURCES
        .iter()
        .zip(&handles)
        .map(|((path, _), tree)| FileUnit { path, tree })
        .collect();
    let index = ClassIndex::from_units(&units);
    let cd = trees[0].classes().iter().find(|c| c.name == class).expect("declared");
    supertype_names(&index, &units, Subject::Declared(&trees[0], cd))
}

fn names(s: &Supertypes) -> Vec<&str> {
    s.names.iter().map(String::as_str).collect()
}

#[test]
fn the_closure_is_transitive_through_extends_and_implements_and_proper() {
    let s = of("Leaf");
    assert_eq!(names(&s), ["N\\Base", "n\\oldbase", "Vendor\\Gone", "N\\Sub", "N\\Marker"]);
    assert!(!s.complete, "`Vendor\\Gone` is declared nowhere: the walk stops there");
    assert!(!names(&s).contains(&"N\\Leaf"), "a class is not its own supertype");
}

#[test]
fn a_root_has_none_and_is_complete() {
    let s = of("Alone");
    assert!(s.names.is_empty() && s.complete, "{s:?}");
}

#[test]
fn a_trait_is_not_a_supertype_and_has_none() {
    let s = of("UsesT");
    assert!(s.names.is_empty() && s.complete, "a used trait is not an ancestor: {s:?}");
    let s = of("T");
    assert!(s.names.is_empty() && s.complete, "{s:?}");
}

#[test]
fn an_enum_has_its_implicit_interfaces_and_the_catalog_reads_past_the_project() {
    let s = of("Suit");
    assert_eq!(names(&s), ["UnitEnum", "BackedEnum"]);
    assert!(s.complete, "{s:?}");
    let s = of("Boom");
    assert!(names(&s).contains(&"RuntimeException") && names(&s).contains(&"Throwable"), "{s:?}");
    assert!(s.complete, "the catalog holds the whole builtin chain: {s:?}");
}

#[test]
fn a_cycle_ends_on_the_visited_set() {
    let s = of("Loop1");
    assert_eq!(names(&s), ["N\\Loop2", "N\\Loop1"]);
    assert!(s.complete, "{s:?}");
}

#[test]
fn an_ambiguous_ancestor_matches_by_name_and_ends_the_walk() {
    let s = of("Twinned");
    assert_eq!(names(&s), ["N\\Twin"]);
    assert!(!s.complete, "two declarations share the name: none is read");
}

#[test]
fn a_class_alias_contributes_both_names() {
    let s = of("ViaOld");
    assert_eq!(names(&s)[..2], ["N\\OldBase", "N\\Base"], "{s:?}");
}

#[test]
fn an_anonymous_class_starts_at_its_own_parent_and_interfaces() {
    let tree = SourceTree::parse(
        "<?php\nnamespace N;\n\
         function f() { return new class extends \\Vendor\\Gone implements Marker {}; }\n\
         interface Marker {}\n",
    );
    let handle = LazyTree::borrowed(&tree);
    let units = [FileUnit { path: "a.php", tree: &handle }];
    let index = ClassIndex::from_units(&units);
    let edge = tree.anonymous_class_edges().first().expect("one anonymous class");
    let s = supertype_names(&index, &units, Subject::Anonymous(&tree, edge));
    assert_eq!(names(&s), ["Vendor\\Gone", "N\\Marker"]);
    assert!(!s.complete);
}

/// Ancestor files are decoded only where the walk reaches them: a class with no ancestor
/// in them decodes nothing, and one that does decodes the files it passes through.
#[test]
fn only_the_trees_the_walk_reaches_are_decoded() {
    let trees = trees();
    let ready: Vec<LazyTree<'_>> = trees.iter().map(LazyTree::borrowed).collect();
    let ready_units: Vec<FileUnit<'_>> = SOURCES
        .iter()
        .zip(&ready)
        .map(|((path, _), tree)| FileUnit { path, tree })
        .collect();
    let index = ClassIndex::from_units(&ready_units);
    let decoded = AtomicUsize::new(0);
    let deferred: Vec<LazyTree<'_>> = SOURCES
        .iter()
        .map(|(_, text)| {
            LazyTree::deferred(|| {
                decoded.fetch_add(1, Ordering::Relaxed);
                SourceTree::parse(text)
            })
        })
        .collect();
    let units: Vec<FileUnit<'_>> = SOURCES
        .iter()
        .zip(&deferred)
        .map(|((path, _), tree)| FileUnit { path, tree })
        .collect();
    let alone = trees[0].classes().iter().find(|c| c.name == "Alone").expect("declared");
    let _ = supertype_names(&index, &units, Subject::Declared(&trees[0], alone));
    assert_eq!(decoded.load(Ordering::Relaxed), 0, "a root reads no tree");
    let leaf = trees[0].classes().iter().find(|c| c.name == "Leaf").expect("declared");
    let _ = supertype_names(&index, &units, Subject::Declared(&trees[0], leaf));
    assert_eq!(decoded.load(Ordering::Relaxed), 1, "only a.php, where `Base` and `Sub` sit");
    assert!(deferred[1].is_pending() && deferred[2].is_pending());
}

#[test]
fn an_alias_that_points_at_a_reached_declaration_is_listed_too() {
    let tree = SourceTree::parse(
        "<?php\nnamespace N;\nclass Real {}\nclass_alias(Real::class, 'N\\\\Old');\n\
         class Kid extends Real {}\n",
    );
    let handle = LazyTree::borrowed(&tree);
    let units = [FileUnit { path: "a.php", tree: &handle }];
    let index = ClassIndex::from_units(&units);
    let kid = tree.classes().iter().find(|c| c.name == "Kid").expect("declared");
    let s = supertype_names(&index, &units, Subject::Declared(&tree, kid));
    assert_eq!(names(&s), ["N\\Real", "n\\old"]);
    assert!(s.complete, "{s:?}");
}

#[test]
fn an_ancestor_in_a_recovered_tree_leaves_the_enumeration_incomplete() {
    let good = SourceTree::parse("<?php\nnamespace N;\nclass Kid extends Base {}\n");
    let broken = SourceTree::parse(
        "<?php\nnamespace N;\nclass Base extends Root {\n    function f( { }\n}\n",
    );
    assert!(!broken.parse_errors().is_empty(), "the fixture must not parse");
    let handles = [LazyTree::borrowed(&good), LazyTree::borrowed(&broken)];
    let units = [
        FileUnit { path: "a.php", tree: &handles[0] },
        FileUnit { path: "b.php", tree: &handles[1] },
    ];
    let index = ClassIndex::from_units(&units);
    let kid = good.classes().first().expect("declared");
    let s = supertype_names(&index, &units, Subject::Declared(&good, kid));
    assert!(!s.complete, "{s:?}");
}
