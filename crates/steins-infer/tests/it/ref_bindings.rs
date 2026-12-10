//! A reference the frame binds is placed by what it is bound to (ADR-0108 §10, #1277).
//!
//! In a frame whose only aliasing constructs are `global`/`static` of plain names and the
//! recognised bindings (`foreach (E as [$k =>] &$v)`, a statement of the frame's own list
//! `$v = &E;`, `[&$v, ...] = E;` or `['k' => &$v, ...] = E;`), a write to `$v` lands at
//! `E`'s root, at `E`'s own depth for `$v = &E` and one offset below it otherwise, only where
//! the binding must hold: inside the `foreach` body, or in a statement after the binding
//! statement. Elsewhere, and everywhere for a name bound twice, `unset` inside its region,
//! a by-reference parameter, a `global`/`static` name or one bound to a bound name, it is
//! the gap `unplaced-write`. Every other name is placed as in a frame with no aliasing
//! construct.
//!
//! The first section is #1277's witness table, one test per row, each asserting the
//! `contracts` column (`effect.envelope-exceeded`) and what `strict` adds
//! (`effect.maybe-envelope-exceeded` naming `unplaced-write`). The second is the region
//! table (form × region × depth), every cell asserted. PHP 8.6 agrees with every row that
//! names a write (the run's `probe/inv.php` and the slice's region witnesses).

use steins_infer::{
    Diagnostic, EFFECT_ID, EFFECT_MAYBE_ENVELOPE_EXCEEDED_ID, EffectSummary, check,
    effect_summary,
};
use steins_syntax::SourceTree;

fn of(src: &str, id: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "test.php").into_iter().filter(|d| d.id == id).collect()
}

/// The `contracts` column: definite envelope findings.
fn exceeded(src: &str) -> Vec<Diagnostic> {
    of(src, EFFECT_ID)
}

/// What `strict` adds that this slice is about: possibly-grade findings naming the
/// unplaced write.
fn unplaced(src: &str) -> Vec<Diagnostic> {
    of(src, EFFECT_MAYBE_ENVELOPE_EXCEEDED_ID)
        .into_iter()
        .filter(|d| d.message.contains("unplaced-write"))
        .collect()
}

fn summary(src: &str, symbol: &str) -> EffectSummary {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    let classes = tree.classes().to_vec();
    effect_summary(&tree, &functions, &classes)
        .into_iter()
        .find(|s| s.symbol == symbol)
        .unwrap_or_else(|| panic!("no summary for {symbol}"))
}

/// What a cell expects: a definite finding of a label, the gap, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Label(&'static str),
    Gap,
    Clean,
}
use Outcome::{Clean, Gap, Label};

const THIS: Outcome = Label("writes-this");
const ARGS: Outcome = Label("writes-args");
const GLOBAL: Outcome = Label("writes-global");

/// What `src` shows, in [`Outcome`]'s terms; `None` when it shows more than one write.
fn outcome(src: &str) -> Option<Outcome> {
    let definite = exceeded(src);
    let gaps = unplaced(src);
    match (definite.as_slice(), gaps.len()) {
        ([], 0) => Some(Clean),
        ([], 1) => Some(Gap),
        ([d], 0) => ["writes-this", "writes-args", "writes-global"]
            .into_iter()
            .find(|label| d.message.contains(&format!("has effect {label}")))
            .map(Label),
        _ => None,
    }
}

fn expect(src: &str, want: Outcome) {
    assert_eq!(
        outcome(src),
        Some(want),
        "{src}\ncontracts: {:#?}\nstrict: {:#?}",
        exceeded(src),
        unplaced(src)
    );
}

const BOX: &str = "final class Box { /** @var list<int> */ public array $items = [3, 1]; }\n";

/// A `#[\Steins\Pure]` method `T::f(array $p, array &$q, bool $c)` with `body`; `T` holds
/// `rows`, and `Box` is declared.
fn method(body: &str) -> String {
    format!(
        "<?php\n{BOX}final class T {{\n    \
         /** @var list<list<int>> */ public array $rows = [[3, 1], [2, 1]];\n    \
         /** @var list<list<int>> */ public static array $pool = [[3, 1]];\n    \
         /** @param list<list<int>> $p @param list<list<int>> $q */\n    \
         #[\\Steins\\Pure] public function f(array $p, array &$q, bool $c): void {{ {body} }}\n\
         }}\n"
    )
}

/// A `#[\Steins\Pure]` free function `f` with `params` and `body`.
fn function(params: &str, body: &str) -> String {
    format!("<?php\n{BOX}#[\\Steins\\Pure] function f({params}): void {{ {body} }}\n")
}

// ---- #1277's witness table --------------------------------------------------------

#[test]
fn d2_a_by_ref_foreach_over_this_writes_this_inside_the_body() {
    expect(&method("foreach ($this->rows as &$v) { sort($v); }"), THIS);
}

#[test]
fn d3_a_by_ref_foreach_over_a_by_ref_parameter_writes_args_inside_the_body() {
    let src = function("array &$rows", "foreach ($rows as &$r) { sort($r); }");
    expect(&src, ARGS);
    assert_eq!(summary(&src, "f").labels, ["writes-args"]);
}

#[test]
fn d4_a_destructured_reference_into_a_by_ref_parameter_writes_args() {
    expect(&function("array &$src", "[&$a] = $src; sort($a);"), ARGS);
}

#[test]
fn ra_an_alias_of_a_by_ref_parameter_writes_args() {
    expect(&function("array &$a", "$b = &$a; sort($b);"), ARGS);
}

#[test]
fn l3_another_name_of_a_frame_with_a_binding_is_frame_private() {
    let src = "<?php\n#[\\Steins\\Pure] function f(string $s, string $t): int \
               { $q = &$s; preg_match('/a/', $t, $m); return count($m); }\n";
    expect(src, Clean);
}

#[test]
fn rb_a_by_ref_parameter_rebound_to_a_local_is_unplaced() {
    // PHP 8.6: the caller is unchanged (`inv.php`); the write landed in `$b`.
    expect(&function("array &$a", "$b = [3, 1]; $a = &$b; sort($a);"), Gap);
}

#[test]
fn d3v_a_by_ref_foreach_over_a_by_value_parameter_stays_unplaced() {
    // An element of the frame's copy may still be a reference the caller handed in.
    expect(&function("array $rows", "foreach ($rows as &$r) { sort($r); }"), Gap);
}

#[test]
fn ta_a_write_after_the_loop_is_outside_the_region() {
    // PHP 8.6: the last row is sorted, but outside the body the binding need not hold.
    expect(&method("foreach ($this->rows as &$v) {} sort($v);"), Gap);
}

#[test]
fn tb_a_write_before_the_loop_is_outside_the_region() {
    expect(&method("$v = [3, 1]; sort($v); foreach ($this->rows as &$v) {}"), Gap);
}

#[test]
fn cn_a_conditional_binding_leaves_the_frame_aliased() {
    // PHP 8.6: unchanged when the branch is not taken.
    expect(&function("array &$p, bool $c", "$v = [3, 1]; if ($c) { $v = &$p; } sort($v);"), Gap);
}

#[test]
fn u1_a_global_and_a_static_local_keep_writes_global() {
    expect(&function("", "global $shared; sort($shared);"), GLOBAL);
    expect(&function("", "static $seen = []; sort($seen);"), GLOBAL);
    // Beside a recognised binding, too.
    expect(&function("array $p", "global $shared; $v = &$p; sort($shared);"), GLOBAL);
}

// ---- the region table: form × region × depth ---------------------------------------

/// The three depths a write to `$v` reaches: whole, through an offset, a property of the
/// object it holds.
const DEPTHS: [&str; 3] = ["sort($v);", "sort($v[0]);", "sort($v->items);"];

/// Over `$this->rows`: inside the region, `$v` whole and below an offset is `$this`'s; the
/// object an element holds is shared, so a property of it is the gap.
const HOLDS: [Outcome; 3] = [THIS, THIS, Gap];

/// Outside the region every depth is the gap.
const OUTSIDE: [Outcome; 3] = [Gap, Gap, Gap];

/// The `foreach` forms, with `{W}` where the write goes, per region.
fn foreach_cells(head: &str) -> Vec<(String, [Outcome; 3])> {
    vec![
        (format!("{head} {{ {{W}} }}"), HOLDS),
        (format!("{head} {{ if ($c) {{ {{W}} }} }}"), HOLDS),
        (format!("{head} {{}} {{W}}"), OUTSIDE),
        (format!("{{W}} {head} {{}}"), OUTSIDE),
        (format!("if ($c) {{ {head} {{}} }} else {{ {{W}} }}"), OUTSIDE),
    ]
}

/// The statement forms, per region; a top-level statement has no sibling branch.
fn statement_cells(binding: &str) -> Vec<(String, [Outcome; 3])> {
    vec![
        (format!("{binding} {{W}}"), HOLDS),
        (format!("{binding} if ($c) {{ {{W}} }}"), HOLDS),
        (format!("{{W}} {binding}"), OUTSIDE),
    ]
}

#[test]
fn every_cell_of_the_region_table() {
    let mut cells = Vec::new();
    cells.extend(foreach_cells("foreach ($this->rows as &$v)"));
    cells.extend(foreach_cells("foreach ($this->rows as $k => &$v)"));
    cells.extend(statement_cells("$v = &$this->rows;"));
    cells.extend(statement_cells("[&$v] = $this->rows;"));
    cells.extend(statement_cells("['k' => &$v] = $this->rows;"));
    let mut count = 0;
    for (shape, wants) in &cells {
        for (write, want) in DEPTHS.iter().zip(wants) {
            expect(&method(&shape.replace("{W}", write)), *want);
            count += 1;
        }
    }
    assert_eq!(count, 57);
}

// ---- what the source is ----------------------------------------------------------------

#[test]
fn the_source_s_root_places_the_binding() {
    let cells = [
        ("foreach ($q as &$v) { sort($v); }", ARGS),
        ("foreach ($p as &$v) { sort($v); }", Gap),
        ("foreach ((new Box)->items as &$v) { sort($v); }", Gap),
        ("$l = [[3, 1]]; foreach ($l as &$v) { sort($v); }", Gap),
        ("foreach (self::$pool as &$v) { sort($v); }", GLOBAL),
        ("foreach ($GLOBALS['g'] as &$v) { sort($v); }", GLOBAL),
        ("global $g; foreach ($g as &$v) { sort($v); }", GLOBAL),
        ("$v = &$q; sort($v);", ARGS),
        ("$v = &$q; sort($v[0]);", ARGS),
        // The frame's copy whole is its own; below an offset, a reference element may
        // be the caller's.
        ("$v = &$p; sort($v);", Clean),
        ("$v = &$p; sort($v[0]);", Gap),
        ("$v = &$q[$c]; sort($v);", ARGS),
        ("$v = &$this->rows[$c]; sort($v);", THIS),
        ("$v = &self::$pool; sort($v);", GLOBAL),
        ("[, &$v] = $q; sort($v);", ARGS),
        ("[&$v, $w] = $q; sort($w);", Clean),
    ];
    for (body, want) in cells {
        expect(&method(body), want);
    }
}

// ---- what makes the name unplaced everywhere -----------------------------------------

#[test]
fn a_name_bound_twice_or_shared_is_unplaced_everywhere() {
    let cells = [
        // Two constructs.
        "foreach ($this->rows as &$v) { sort($v); } foreach ($this->rows as &$v) {}",
        "foreach ($this->rows as &$v) { foreach ($q as &$v) {} sort($v); }",
        "$v = &$this->rows; sort($v); $v = &$q;",
        "[&$v, &$v] = $q; sort($v);",
        // A `global` or `static` name.
        "global $v; $v = &$this->rows; sort($v);",
        "static $v = []; foreach ($this->rows as &$v) { sort($v); }",
        // Bound to a bound name.
        "$a = &$this->rows; $v = &$a; sort($v);",
        "foreach ($this->rows as &$a) { foreach ($a as &$v) { sort($v); } }",
        "foreach ($v as &$v) { sort($v); }",
    ];
    for body in cells {
        expect(&method(body), Gap);
    }
    // RB: a by-reference parameter, wherever the write stands.
    expect(&function("array &$a", "sort($a); $a = &$b;"), Gap);
    // The name a bound name is bound to keeps its own place.
    expect(&method("$a = &$this->rows; $v = &$a; sort($a);"), THIS);
}

/// `unset($v)` unbinds the name only where the binding holds (ADR-0108 §10, beyond #1277's
/// first wording): inside the region the name may be a fresh local after it, so the name
/// is unplaced everywhere, conservatively even for a write the `unset` follows (an inner
/// loop can run it again); one outside the region, the idiom after a by-reference
/// `foreach`, leaves the region placed. PHP 8.6 (`w/unset.php`): `unset($v); $v = [3, 1];
/// sort($v);` inside the body leaves the rows unchanged; `unset($v)` after the loop leaves
/// the body's sort visible.
#[test]
fn an_unset_unbinds_the_name_only_inside_its_region() {
    let foreach = |body: &str| format!("foreach ($this->rows as &$v) {{ {body} }}");
    let cells = [
        (format!("unset($v); {}", foreach("sort($v);")), THIS),
        (foreach("unset($v); $v = [3, 1]; sort($v);"), Gap),
        (foreach("sort($v); unset($v);"), Gap),
        (format!("{} unset($v);", foreach("sort($v);")), THIS),
        (format!("while ($c) {{ {} unset($v); }}", foreach("sort($v);")), THIS),
        (foreach("if ($c) { unset($v); } sort($v);"), Gap),
        (foreach("$f = function () { unset($v); }; sort($v);"), THIS),
        ("unset($v); $v = &$this->rows; sort($v);".to_owned(), THIS),
        ("$v = &$this->rows; unset($v); $v = [3, 1]; sort($v);".to_owned(), Gap),
        ("$v = &$this->rows; sort($v); unset($v);".to_owned(), Gap),
        ("$v = &$this->rows; if ($c) { unset($v); } sort($v);".to_owned(), Gap),
        ("$v = &$this->rows; $f = function () { unset($v); }; sort($v);".to_owned(), THIS),
    ];
    for (body, want) in &cells {
        expect(&method(body), *want);
    }
}

#[test]
fn a_frame_with_goto_recognises_nothing() {
    expect(&method("$v = &$this->rows; sort($v); goto end; end:"), Gap);
    expect(&method("foreach ($this->rows as &$v) { sort($v); } end: return;"), Gap);
}

#[test]
fn any_other_reference_leaves_the_frame_aliased() {
    let cells = [
        "$x = ['k' => &$y]; foreach ($this->rows as &$v) { sort($v); }",
        "$x = [3, 1]; $this->rows[0] = &$x; foreach ($this->rows as &$v) { sort($v); }",
        "$g = function () use (&$v) {}; foreach ($this->rows as &$v) { sort($v); }",
        // A binding that is not a statement of the frame's own list.
        "if ($c) { $v = &$this->rows; } sort($v);",
        "for ($i = 0; $i < 2; $i++) { $v = &$this->rows[$i]; sort($v); }",
        // A nested destructuring, and a destructuring `foreach` target.
        "[[&$v]] = [$this->rows]; sort($v);",
        "foreach ($this->rows as [&$v]) { sort($v); }",
        // Every other name of such a frame: `$m` is no longer provably the frame's.
        "$x = ['k' => &$y]; preg_match('/a/', 'a', $m);",
    ];
    for body in cells {
        expect(&method(body), Gap);
    }
}

#[test]
fn every_other_name_of_a_recognised_frame_is_placed_as_unaliased() {
    let cells = [
        ("foreach ($this->rows as &$v) {} preg_match('/a/', 'a', $m);", Clean),
        ("foreach ($this->rows as &$v) {} sort($q);", ARGS),
        ("foreach ($this->rows as &$v) {} sort($p[0]);", Gap),
        ("foreach ($this->rows as &$v) {} sort($this->rows);", THIS),
        ("$v = &$p; sort($p);", Clean),
        ("global $g; $v = &$p; $l = [3, 1]; sort($l);", Clean),
        // A frame binding nothing by reference keeps its other names unplaced.
        ("global $g; $l = [3, 1]; sort($l);", Gap),
    ];
    for (body, want) in cells {
        expect(&method(body), want);
    }
}

// ---- the regions, attacked ---------------------------------------------------------------

#[test]
fn the_body_region_survives_jumps_handlers_and_nested_frames() {
    let cells = [
        // `break` leaves the body; after it the binding need not hold.
        ("foreach ($this->rows as &$v) { if ($c) { break; } } sort($v);", Gap),
        ("foreach ($this->rows as &$v) { if ($c) { continue; } sort($v); }", THIS),
        ("foreach ($this->rows as &$v) { sort($v); return; }", THIS),
        // A `finally` inside the body is in it; one outside the loop is not.
        ("foreach ($this->rows as &$v) { try { $c = !$c; } finally { sort($v); } }", THIS),
        ("try { foreach ($this->rows as &$v) {} } finally { sort($v); }", Gap),
        // A closure or arrow function in the body is a frame of its own: a by-value
        // capture is its copy.
        ("foreach ($this->rows as &$v) { (function () use ($v) { sort($v); })(); }", Clean),
        ("foreach ($this->rows as &$v) { (fn () => sort($v))(); }", Clean),
        // A loop around the binding: an earlier iteration's write is outside the body.
        ("while ($c) { sort($v); foreach ($this->rows as &$v) {} }", Gap),
        ("while ($c) { foreach ($this->rows as &$v) { sort($v); } }", THIS),
    ];
    for (body, want) in cells {
        expect(&method(body), want);
    }
}

#[test]
fn a_generator_s_body_keeps_its_binding_across_a_yield() {
    let src = "<?php\nfinal class T {\n    \
         /** @var list<list<int>> */ public array $rows = [[3, 1]];\n    \
         /** @return \\Generator<int, int> */\n    \
         #[\\Steins\\Pure] public function g(): \\Generator \
         { foreach ($this->rows as &$v) { yield 1; sort($v); } }\n}\n";
    expect(src, THIS);
}

// ---- the depth a bound write reaches, across an edge ------------------------------------

#[test]
fn a_bound_write_crosses_an_edge_at_its_composed_depth() {
    // `$r` is an element of `$rows`: the write is `Path` below the parameter, so a caller
    // passing a fresh object's property sees it below the slot (the gap), not the slot.
    let lib = "/** @param list<list<int>> $rows */\n\
               function d3(array &$rows): void { foreach ($rows as &$r) { sort($r); } }\n\
               final class Bag { /** @var list<list<int>> */ public array $rows = [[3, 1]]; }\n";
    let fresh = format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(): void {{ d3((new Bag)->rows); }}\n"
    );
    expect(&fresh, Gap);
    let own = format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(): void {{ $x = [[3, 1]]; d3($x); }}\n"
    );
    // A frame-born array's element may still be a reference element (#1273).
    expect(&own, Gap);
    let param = format!(
        "<?php\n{lib}/** @param list<list<int>> $x */\n\
         #[\\Steins\\Pure] function f(array &$x): void {{ d3($x); }}\n"
    );
    expect(&param, ARGS);
}

// ---- a by-reference parameter the frame may rebind -------------------------------------

/// No definite finding, and `strict` names some unplaced write.
fn gap_only(src: &str) {
    assert!(exceeded(src).is_empty(), "{src}\n{:#?}", exceeded(src));
    assert!(!unplaced(src).is_empty(), "{src}");
}

/// A by-reference parameter is `ByRefParam` only where nothing in the frame may bind its
/// name to anything else: an `unset` anywhere (the region rule for bound names does not
/// reach a parameter), a `=&` anywhere, a binding target, a `global`/`static` name. Each
/// cause stands after the write and before it, so statement order cannot be what decides.
/// Every entry point the classifier has: a by-reference builtin's argument, the root of a
/// binding's source, a property of the object a parameter holds (`object_place`, never a
/// by-reference parameter's), and an assignment through the parameter (S4's `param_write`).
#[test]
fn a_by_ref_parameter_the_frame_may_rebind_is_unplaced_at_every_entry() {
    let entries = [
        ("sort($q);", ARGS),
        ("foreach ($q as &$v) { sort($v); }", ARGS),
        ("[&$v] = $q; sort($v);", ARGS),
        ("$v = &$q; sort($v);", ARGS),
        ("sort($o->items);", Gap),
        ("$q = [[1]];", ARGS),
    ];
    let causes = [
        "unset($q);",
        "if ($c) { unset($q); }",
        "if ($c) { $q = &$l; }",
        "foreach ([[1]] as &$q) {}",
        "[[&$q]] = [[[1]]];",
        "global $q;",
        "static $q = [];",
    ];
    let params = "array &$q, Box &$o, bool $c";
    for (entry, want) in entries {
        expect(&function(params, entry), want);
        for cause in causes {
            gap_only(&function(params, &format!("{entry} {cause}")));
            gap_only(&function(params, &format!("$l = [[1]]; {cause} {entry}")));
        }
    }
}

/// The review's witnesses: PHP 8.6 leaves the caller unchanged in each (`r2-s3-review/fp`,
/// and `w/b04.php` for the second, which predates the slice).
#[test]
fn b03_b04_b10_b14_a_by_ref_parameter_unset_first_writes_a_local() {
    for body in [
        "unset($q); $q = [[3, 1]]; foreach ($q as &$v) { sort($v); }",
        "unset($q); $q = [3, 1]; sort($q);",
        "unset($q); $v = &$q; $v = [5, 4]; sort($v);",
        "unset($q); $q = [[3, 1]]; [&$v] = $q; sort($v);",
    ] {
        gap_only(&function("array &$q", body));
    }
}
