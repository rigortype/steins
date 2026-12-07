//! The ADR-0049 A11 predicate table (amended 2026-12-06, #1161): every is-a verdict a
//! consumer may delete on is read through [`Cx::deletion_verdict`], so the five sites that
//! rule something out on a verdict agree on one predicate.
//!
//! A row is a (verdict, whether the walk expanded a catalog row) pair, realized by a real
//! one-file project and checked against [`Cx::supertype_walk`] before it is used, crossed
//! with the run being skewed against the catalog's pin or not. Each column is one site, read
//! through its own code path:
//!
//! * **closure**: [`descendant_closure`] of `Base` over the row's classes plus
//!   `class Probe extends <sub>`, whose only edge is the row's walk (`declared_receiver.rs`,
//!   the declared-class leg);
//! * **anon**: the same closure with `new class extends <sub>` in place of `Probe` (the
//!   anonymous-class leg);
//! * **guard**: [`conjuncts_is_a`] of the arm `<sub>` against the guard `Base` through a
//!   [`GuardReader`], as the guarded-arm exclusion reads it: excluded on `No`, admitted
//!   otherwise, and void (the arm is `Unknown`) when the reader met a demoted verdict;
//! * **contract**: [`ProjectIsa`], the contract-lane subtraction's oracle;
//! * **operator**: [`Cx::deletion_is_a`], which the operator site's `is_a` is;
//! * **stand-in**: [`may_stand_in`], the property-hook stand-in test.
//!
//! The expected cells are written out, not computed through the predicate under test. The
//! guard column reads the reader alone, so the guarded-arm site is also judged whole on a
//! dead branch whose exclusion only a demoted verdict proved
//! ([`a_demoted_guard_verdict_leaves_a_dead_branch_silent`]).

use steins_contract::normalize::IsaOracle;
use steins_domain::Certainty;
use steins_syntax::SourceTree;

use crate::contract::{IsA, ProjectIsa};
use crate::cx::{Cx, EMPTY_DAM};
use crate::declared_receiver::{
    DescendantClosure, GuardReader, conjuncts_is_a, descendant_closure,
};
use crate::project::{Index, LazyTree};
use crate::site::may_stand_in;
use crate::{FileUnit, RuntimePostures};

/// What the descendant closure of `Base` came to.
#[derive(Debug, PartialEq, Eq)]
enum Closure {
    /// Enumerated, with the probe class among the descendants or not.
    Closed { probe: bool },
    /// Immune (never: `Base` is an interface).
    Immune,
    /// An obstacle: silence.
    Obstacle,
}

/// What the guarded-arm exclusion makes of the guard `Base` on the arm `<sub>`.
#[derive(Debug, PartialEq, Eq)]
enum Guard {
    /// The arm is provably not the guard class: only its descendants that are enter.
    Excluded,
    /// The guard may hold on the arm as it is.
    Admitted,
    /// The reading met a demoted verdict and proves nothing: the arm is `Unknown`.
    Void,
}

/// One row: the project, the class whose walk to `Base` the row is about, and that walk's
/// verdict and catalog bit as [`Cx::supertype_walk`] reports them.
struct Row {
    name: &'static str,
    src: &'static str,
    sub: &'static str,
    verdict: IsA,
    catalog: bool,
}

const ROWS: [Row; 6] = [
    Row {
        name: "yes-project",
        src: "interface Base {} class Sub implements Base {}",
        sub: "Sub",
        verdict: IsA::Yes,
        catalog: false,
    },
    Row {
        name: "no-project",
        src: "interface Base {} class Other {}",
        sub: "Other",
        verdict: IsA::No,
        catalog: false,
    },
    Row {
        name: "unknown-project",
        src: "interface Base {} class Loose extends \\Vendor\\Missing {}",
        sub: "Loose",
        verdict: IsA::Unknown,
        catalog: false,
    },
    // The walk pops `Countable` (a catalog row) before `Mid` leads it to `Base`.
    Row {
        name: "yes-catalog",
        src: "interface Base {} class Mid implements Base {} class Both extends Mid \
              implements \\Countable { public function count(): int { return 0; } }",
        sub: "Both",
        verdict: IsA::Yes,
        catalog: true,
    },
    Row {
        name: "no-catalog",
        src: "interface Base {} class Failure extends \\RuntimeException {}",
        sub: "Failure",
        verdict: IsA::No,
        catalog: true,
    },
    Row {
        name: "unknown-catalog",
        src: "interface Base {} \
              class Hybrid extends \\RuntimeException implements \\Vendor\\Missing {}",
        sub: "Hybrid",
        verdict: IsA::Unknown,
        catalog: true,
    },
];

/// The expected cells of one (row, skew) line: closure, anon closes, guard, contract,
/// operator, stand-in.
type Cells = (Closure, bool, Guard, Certainty, IsA, bool);

/// `(row name, skewed, cells)`, every combination once. Off the pin only the catalog rows
/// move, and all of them move to the `Unknown` column.
fn expected() -> Vec<(&'static str, bool, Cells)> {
    use Certainty::{Maybe, No as CNo, Yes as CYes};
    use Closure::{Closed, Obstacle};
    use Guard::{Admitted, Excluded, Void};
    use IsA::{No, Unknown, Yes};
    vec![
        ("yes-project", false, (Closed { probe: true }, false, Admitted, CYes, Yes, true)),
        ("yes-project", true, (Closed { probe: true }, false, Admitted, CYes, Yes, true)),
        ("no-project", false, (Closed { probe: false }, true, Excluded, CNo, No, false)),
        ("no-project", true, (Closed { probe: false }, true, Excluded, CNo, No, false)),
        ("unknown-project", false, (Obstacle, false, Admitted, Maybe, Unknown, true)),
        ("unknown-project", true, (Obstacle, false, Admitted, Maybe, Unknown, true)),
        ("yes-catalog", false, (Closed { probe: true }, false, Admitted, CYes, Yes, true)),
        ("yes-catalog", true, (Obstacle, false, Void, Maybe, Unknown, true)),
        ("no-catalog", false, (Closed { probe: false }, true, Excluded, CNo, No, false)),
        ("no-catalog", true, (Obstacle, false, Void, Maybe, Unknown, true)),
        ("unknown-catalog", false, (Obstacle, false, Admitted, Maybe, Unknown, true)),
        ("unknown-catalog", true, (Obstacle, false, Admitted, Maybe, Unknown, true)),
    ]
}

/// Run `f` over a one-file project of `src`, skewed against the pin or not.
fn with_cx<R>(src: &str, skewed: bool, f: impl FnOnce(&Cx) -> R) -> R {
    let tree = LazyTree::ready(SourceTree::parse(&format!("<?php {src}")));
    let units = [FileUnit { path: "t.php", tree: &tree }];
    let index = Index::from_units(&units);
    let cx = Cx::new_with(
        &units,
        &index,
        0,
        &EMPTY_DAM,
        RuntimePostures::default(),
        None,
        skewed,
        Some(steins_catalog::PINNED_PHP),
        None,
        None,
        None,
    );
    f(&cx)
}

fn closure(cx: &Cx) -> Closure {
    match descendant_closure(cx, "Base") {
        DescendantClosure::Obstacle => Closure::Obstacle,
        DescendantClosure::Immune => Closure::Immune,
        DescendantClosure::Enumerated(ds) => {
            Closure::Closed { probe: ds.iter().any(|(_, cd)| cd.fqn.eq_ignore_ascii_case("probe")) }
        }
    }
}

fn guard(cx: &Cx, sub: &str) -> Guard {
    let read = GuardReader::new(cx);
    let verdict = conjuncts_is_a(&read, &[sub.to_owned()], "Base");
    match (read.demoted(), verdict) {
        (true, _) => Guard::Void,
        (false, IsA::No) => Guard::Excluded,
        (false, _) => Guard::Admitted,
    }
}

fn cells(row: &Row, skewed: bool) -> Cells {
    let probe = format!("{} class Probe extends {} {{}}", row.src, row.sub);
    let mk = "function mk(): object { return new class extends";
    let anon = format!("{} {mk} {} {{}}; }}", row.src, row.sub);
    let closed = with_cx(&probe, skewed, closure);
    let anon_closes = with_cx(&anon, skewed, |cx| matches!(closure(cx), Closure::Closed { .. }));
    with_cx(row.src, skewed, |cx| {
        let walk = cx.supertype_walk(row.sub, "Base");
        assert_eq!((walk.verdict, walk.catalog), (row.verdict, row.catalog), "row {}", row.name);
        (
            closed,
            anon_closes,
            guard(cx, row.sub),
            ProjectIsa { cx }.is_a(row.sub, "Base"),
            cx.deletion_is_a(row.sub, "Base"),
            may_stand_in(cx, row.sub, "Base"),
        )
    })
}

#[test]
fn every_site_reads_one_deletion_verdict() {
    let want = expected();
    assert_eq!(want.len(), ROWS.len() * 2, "one line per row and skew");
    for (name, skewed, cells_want) in want {
        let row = ROWS.iter().find(|r| r.name == name).expect("a named row");
        assert_eq!(cells(row, skewed), cells_want, "row {name}, skewed {skewed}");
    }
}

#[test]
fn the_predicate_demotes_only_a_catalog_walk_off_the_pin() {
    for row in &ROWS {
        for skewed in [false, true] {
            with_cx(row.src, skewed, |cx| {
                let walk = cx.supertype_walk(row.sub, "Base");
                let want = if skewed && row.catalog { IsA::Unknown } else { row.verdict };
                assert_eq!(cx.deletion_verdict(walk), want, "row {}, skewed {skewed}", row.name);
            });
        }
    }
}

/// A ready boot surface reporting `minor`: the absence family is open and no name is a
/// resident homonym, so only the A11 skew can silence the guarded-arm rows below.
struct Boot {
    minor: (u16, u16),
}

impl crate::Folder for Boot {
    fn fold(
        &mut self,
        _name: &str,
        _args: &[steins_syntax::ArgValue],
        _strict: bool,
    ) -> Option<steins_syntax::ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
    fn php_minor(&mut self) -> Option<(u16, u16)> {
        Some(self.minor)
    }
}

/// The `call.undefined-method` lines of `src` with the sidecar at `minor`.
fn undefined_method_lines(src: &str, minor: (u16, u16)) -> Vec<u32> {
    let tree = SourceTree::parse(src);
    crate::check_with(&tree, &[], "t.php", &mut Boot { minor })
        .into_iter()
        .filter(|d| d.id == crate::CALL_UNDEFINED_METHOD_ID)
        .map(|d| d.line)
        .collect()
}

/// The guarded-arm site judged whole, not only its is-a reader: a candidate's catalog
/// `No` against the guard (`SoloC implements \Countable` is not a `Fin`) excludes it at
/// the pin, so the arm is dead. Off the pin that `No` is demoted, and only the
/// [`GuardReader`]'s demotion leg keeps the dead branch silent: an `Unknown` would admit
/// `SoloC` and report `qq()` inside a branch PHP never enters. The project-only twin
/// reports on both minors.
#[test]
fn a_demoted_guard_verdict_leaves_a_dead_branch_silent() {
    const SKEWED: (u16, u16) = (8, 3);
    let pin = steins_catalog::PINNED_PHP;
    let dead = "<?php\nfinal class Fin {}\nclass Solo {}\n\
                class SoloC extends Solo implements \\Countable \
                { public function count(): int { return 0; } }\n\
                function c(Solo $x): int { if ($x instanceof Fin) { return $x->qq(); } return 0; }\n";
    assert_eq!(undefined_method_lines(dead, pin), Vec::<u32>::new(), "PHP never enters");
    assert_eq!(undefined_method_lines(dead, SKEWED), Vec::<u32>::new(), "nor off the pin");
    let live = "<?php\ninterface T {}\nclass Solo {}\nclass SoloT extends Solo implements T {}\n\
                function c(Solo $x): int { if ($x instanceof T) { return $x->qq(); } return 0; }\n";
    assert_eq!(undefined_method_lines(live, pin), vec![5]);
    assert_eq!(undefined_method_lines(live, SKEWED), vec![5]);
}
