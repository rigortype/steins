//! The hierarchy's edges and `since`, held by the engine on the PATH (issue #1162).
//!
//! The catalog's hierarchy is one table, mined at the newest window tag, and the lanes
//! that read it answer for every window minor. That is sound only while two things hold
//! on each of them, and this asks the engine both:
//!
//! * **Edges.** For every row the engine declares, the catalog's transitive supertypes
//!   ([`steins_catalog::builtin_class_supers`], walked) are exactly the engine's
//!   `class_parents` and `class_implements`. Enum rows are not walked: the catalog
//!   leaves them out of the hierarchy on purpose.
//! * **Presence.** A row whose `since` ([`steins_catalog::builtin_class_since`]) is
//!   above this engine's minor is absent; a row with no `since`, or one at or below this
//!   minor, is present unless it explains its absence the way `engine_hierarchy_keys`
//!   accepts: its extension is not loaded, the stub declares it under a preprocessor
//!   condition (`guard`), or it is a stub-only pseudo-class.
//!
//! An engine sees only its loaded extensions, so the stub-level merge
//! (`merge_hierarchy.py`, at mining time) is what holds the rows of the others. Below
//! the window this fails, and that is the measurement the floor rests on: PHP 8.3 lacks
//! `SplObjectStorage`'s `SeekableIterator` edge.

use std::collections::BTreeSet;

use super::window_engine::{Engine, floor, php, report, rows};

/// The fewest rows any build of a window minor declares: those of the extensions PHP
/// always compiles in (Zend, standard, SPL, Reflection, date, pcre, random, hash, json),
/// with no preprocessor guard and a `since` at or below the minor. A runner under it is
/// checking a thin build, not the catalog.
const FLOORS: &[((u16, u16), usize)] = &[((8, 4), 154), ((8, 5), 156), ((8, 6), 176)];

/// Rows declared in a stub that says it is no class (`PDO_PGSql_Ext`, `PDO_SQLite_Ext`).
const STUB_ONLY: &[&str] = &["pdo_pgsql_ext", "pdo_sqlite_ext"];

/// The catalog's transitive supertypes of `name`, lowercased, without `name` itself.
fn catalog_supers(name: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue = vec![name.to_owned()];
    while let Some(next) = queue.pop() {
        for parent in steins_catalog::builtin_class_supers(&next).unwrap_or_default() {
            if seen.insert(parent.to_ascii_lowercase()) {
                queue.push(parent.to_owned());
            }
        }
    }
    seen
}

#[test]
fn the_catalog_edges_and_since_hold_on_this_engine() {
    let Some(engine) = Engine::on_path() else { return };
    let rows = rows("hierarchy.toml", "class");
    assert!(rows.len() >= 300, "hierarchy.toml lists only {} rows", rows.len());
    // One name per line in, `name<TAB>1<TAB>super,super` or `name<TAB>0` out.
    let script = r#"
        foreach (explode("\n", rtrim(stream_get_contents(STDIN), "\n")) as $name) {
            if (!class_exists($name, false) && !interface_exists($name, false) && !enum_exists($name, false)) {
                echo $name, "\t0\n";
                continue;
            }
            $supers = array_merge(array_values(class_parents($name, false)), array_values(class_implements($name, false)));
            echo $name, "\t1\t", strtolower(implode(",", $supers)), "\n";
        }
    "#;
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str()).collect();
    let answer = php(script, &names.join("\n"));
    let lines: Vec<&str> = answer.lines().collect();
    assert_eq!(lines.len(), rows.len(), "the engine answered {} of {} rows", lines.len(), rows.len());

    let (mut present, mut differences) = (0, Vec::new());
    for (row, line) in rows.iter().zip(&lines) {
        let name = &row["name"];
        let mut fields = line.split('\t');
        assert_eq!(fields.next(), Some(name.as_str()), "the engine answered out of order");
        let since = steins_catalog::builtin_class_since(name);
        let newer = since.is_some_and(|m| m > engine.minor);
        if fields.next() == Some("0") {
            let explained = newer
                || !engine.loads(&row["source"])
                || row.contains_key("guard")
                || STUB_ONLY.contains(&name.to_ascii_lowercase().as_str());
            if !explained {
                differences.push(format!("`{name}` (since {since:?}) is absent with its extension loaded"));
            }
            continue;
        }
        present += 1;
        if newer {
            differences.push(format!("`{name}` has since {since:?} and this engine declares it"));
        }
        if row["kind"] == "enum" {
            continue;
        }
        let engine_supers: BTreeSet<String> =
            fields.next().unwrap_or("").split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect();
        let catalog = catalog_supers(name);
        if catalog != engine_supers {
            let extra: Vec<_> = catalog.difference(&engine_supers).collect();
            let missing: Vec<_> = engine_supers.difference(&catalog).collect();
            differences.push(format!("`{name}`: the catalog adds {extra:?} and lacks {missing:?}"));
        }
    }
    report(&format!(
        "window_edges: PHP {} ({}in the window): {present} of {} rows declared, {} differences",
        engine.version,
        if engine.in_window() { "" } else { "NOT " },
        rows.len(),
        differences.len()
    ));
    floor(&engine, "hierarchy rows", present, FLOORS);
    assert!(
        differences.is_empty(),
        "the catalog's hierarchy is not PHP {}'s: {differences:#?}",
        engine.version
    );
}
