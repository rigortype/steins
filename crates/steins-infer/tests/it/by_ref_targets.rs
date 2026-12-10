//! A by-reference write names its target (ADR-0063 §2.3, ADR-0107 S3, #1259).
//!
//! An out-parameter write is a property of the *call*, not the function: the
//! arity leg asks whether the argument was supplied, the target leg where its
//! lvalue root lives. A frame-private variable written whole is no effect; `$this->p`
//! and `$this[]` are `writes-this`; a by-ref parameter of the enclosing function
//! `writes-args`, as is a property of the object a never-written by-value parameter
//! holds (U2, ADR-0108); a superglobal, a static property, or a `global` or `static` name
//! `writes-global`; anything else — an offset or append on a local or by-value
//! parameter included — no label and the gap `unplaced-write`, which only the strict
//! floor reports.
//!
//! The witness table of #1259 is the first section, one test per row, each
//! asserting the `contracts` column (`effect.envelope-exceeded`) and what `strict`
//! adds (`effect.maybe-envelope-exceeded` naming `unplaced-write`). PHP 8.6
//! agrees with every placement (`witness-s3.php` in the issue).

use steins_infer::{
    Diagnostic, EFFECT_ID, EFFECT_MAYBE_ENVELOPE_EXCEEDED_ID, EffectSummary, PARAM_MISMATCH_ID,
    UNKNOWN_LABEL_ID, check, effect_summary,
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

fn one(src: &str) -> Diagnostic {
    let f = exceeded(src);
    assert_eq!(f.len(), 1, "expected exactly one effect finding, got: {f:#?}");
    f.into_iter().next().unwrap()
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

/// A unit that is clean at `contracts` and adds nothing about this slice at `strict`.
fn clean(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert!(unplaced(src).is_empty(), "{:#?}", unplaced(src));
}

/// A unit exceeded at `contracts` by exactly `label`, with nothing unplaced.
fn exceeded_by(src: &str, label: &str) {
    let d = one(src);
    assert!(d.message.contains(&format!("has effect {label}")), "{label}: {}", d.message);
    assert!(unplaced(src).is_empty(), "{:#?}", unplaced(src));
}

/// A unit clean at `contracts` whose write `strict` names as unplaced.
fn unplaced_only(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert_eq!(unplaced(src).len(), 1, "{:#?}", unplaced(src));
}

const BOX: &str = "final class Box {\n    \
    /** @var list<int> */ public array $items = [3, 1, 2];\n    \
    /** @var list<int> */ public static array $pool = [3, 1, 2];\n";

// ---- the witness table of #1259 ---------------------------------------------

#[test]
fn l1_a_sort_of_a_by_value_parameter_carries_no_label() {
    let src = "<?php\n/** @param list<int> $rows @return list<int> */\n\
        #[\\Steins\\Pure] function w_local(array $rows): array { sort($rows); return $rows; }\n";
    clean(src);
    let s = summary(src, "w_local");
    assert!(s.labels.is_empty(), "{s:?}");
    assert!(!s.gaps.contains(&"unplaced-write"), "{s:?}");
}

#[test]
fn a_caller_of_l1_inherits_no_label() {
    // Defect 1 of #1254 §3.4: the call-site judgement no longer crosses the edge.
    let src = "<?php\nfunction w_local(array $rows): array { sort($rows); return $rows; }\n\
        function g(array $in): array { return w_local($in); }\n";
    assert!(summary(src, "g").labels.is_empty(), "{:?}", summary(src, "g"));
}

#[test]
fn l3_a_fresh_local_beside_a_read_binding_is_frame_private() {
    // PHP: nothing the caller holds changes. Before S3 a definite `mutate`; until #1277
    // (row L3) the aliased frame left it unplaced (`unplaced_only`, gap
    // `unplaced-write`). `$q = &$s` is a binding the scan reads, so `$m` is the frame's.
    let src = "<?php\n#[\\Steins\\Pure] function aliased_frame(string $s, string $t): int \
        { $q = &$s; preg_match('/a/', $t, $m); return count($m); }\n";
    clean(src);
    let s = summary(src, "aliased_frame");
    assert!(s.labels.is_empty() && !s.gaps.contains(&"unplaced-write"), "{s:?}");
}

#[test]
fn a_data_uri_is_the_empty_row() {
    let src = "<?php\n#[\\Steins\\Pure] function data_uri(): string \
        { return file_get_contents('data://text/plain,hi'); }\n";
    clean(src);
    assert!(summary(src, "data_uri").labels.is_empty());
    let memory = "<?php\nfunction m(): string { return file_get_contents('php://memory'); }\n";
    assert!(summary(memory, "m").labels.is_empty());
}

#[test]
fn t1_a_property_of_this_is_writes_this() {
    let src = format!(
        "<?php\n{BOX}    #[\\Steins\\Pure] public function sortOwn(): void \
         {{ sort($this->items); }}\n}}\n"
    );
    exceeded_by(&src, "writes-this");
}

#[test]
fn a1_the_function_s_own_by_ref_parameter_is_writes_args() {
    let src = "<?php\n/** @param list<int> $a */\n\
        #[\\Steins\\Pure] function byref_pure(array &$a): void { sort($a); }\n";
    exceeded_by(src, "writes-args");
}

#[test]
fn g1_a_static_property_is_writes_global() {
    let src = format!(
        "<?php\n{BOX}    #[\\Steins\\Pure] public function sortPool(): void \
         {{ sort(self::$pool); }}\n}}\n"
    );
    exceeded_by(&src, "writes-global");
}

#[test]
fn g2_a_superglobal_is_writes_global() {
    let src = "<?php\n#[\\Steins\\Pure] function into_superglobal(string $s): void \
        { preg_match('/a/', $s, $_SESSION['m']); }\n";
    exceeded_by(src, "writes-global");
}

#[test]
fn l2_an_own_local_passed_to_a_by_ref_project_function_is_judged_at_the_call_edge() {
    // The false positive S3 kept under a truer name: the call edge places the callee's
    // write in this frame's own copy (ADR-0108, `call_edge.rs`).
    let src = "<?php\n/** @param list<int> $a */\nfunction byref(array &$a): void { sort($a); }\n\
        /** @param list<int> $x @return list<int> */\n\
        #[\\Steins\\Pure] function passes_own_local(array $x): array { byref($x); return $x; }\n";
    clean(src);
}

#[test]
fn u1_a_global_imported_target_is_placed_as_writes_global() {
    // The `global` import is lexically visible and the frame's only aliasing
    // construct, so U1 stays a definite finding.
    let src = "<?php\n#[\\Steins\\Pure] function via_global(): void \
        { global $shared; sort($shared); }\n";
    exceeded_by(src, "writes-global");
}

#[test]
fn u2_a_property_of_an_object_parameter_is_writes_args() {
    // The true positive S3 demoted to the strict floor, placed with the call edge that
    // judges its callers (ADR-0108): the caller handed the object in.
    let src = format!(
        "<?php\n{BOX}}}\n#[\\Steins\\Pure] function foreign(Box $o): void {{ sort($o->items); }}\n"
    );
    exceeded_by(&src, "writes-args");
}

#[test]
fn the_new_spelling_admits_the_write_it_names() {
    let src = format!(
        "<?php\n{BOX}    #[\\Steins\\Effect('writes-this')] public function f(): void \
         {{ sort($this->items); }}\n}}\n"
    );
    clean(&src);
    assert!(of(&src, UNKNOWN_LABEL_ID).is_empty());
}

#[test]
fn writes_args_does_not_admit_a_write_to_this() {
    let src = format!(
        "<?php\n{BOX}    #[\\Steins\\Effect('writes-args')] public function f(): void \
         {{ sort($this->items); }}\n}}\n"
    );
    exceeded_by(&src, "writes-this");
}

#[test]
fn a_declared_mutate_is_an_unknown_label_with_the_three_way_guidance() {
    let src = format!(
        "<?php\n{BOX}    #[\\Steins\\Effect('mutate')] public function f(): void \
         {{ sort($this->items); }}\n}}\n"
    );
    let u = of(&src, UNKNOWN_LABEL_ID);
    assert_eq!(u.len(), 1, "{u:#?}");
    assert!(
        u[0].message.contains(
            "writes-this for the object's own state, writes-args for a by-reference argument, \
             writes-global for static or global state"
        ),
        "{}",
        u[0].message
    );
    let local = "<?php\n#[\\Steins\\Effect('mutate.local')] function f(): void {}\n";
    let u = of(local, UNKNOWN_LABEL_ID);
    assert_eq!(u.len(), 1, "{u:#?}");
    let why = "nothing: a write into the function's own local";
    assert!(u[0].message.contains(why), "{}", u[0].message);
}

// ---- the arity leg ------------------------------------------------------------

#[test]
fn the_out_param_row_attaches_only_when_the_argument_is_supplied() {
    let with = "<?php\nclass C { private $m; public function f(string $s): void \
        { preg_match('/a/', $s, $this->m); } }\n";
    let without = "<?php\nclass C { private $m; public function f(string $s): void \
        { preg_match('/a/', $s); } }\n";
    assert_eq!(summary(with, "C::f").labels, vec!["writes-this".to_owned()]);
    assert!(summary(without, "C::f").labels.is_empty(), "an omitted out-parameter is not written");
}

#[test]
fn a_named_argument_list_withholds_the_conditional_row() {
    // `preg_match(matches: $m, …)`: no position at all, so judgment is withheld, not guessed.
    let src = "<?php\nfunction f(array &$m, string $s): void \
        { preg_match(pattern: '/a/', subject: $s, matches: $m); }\n";
    let s = summary(src, "f");
    assert!(s.labels.is_empty() && !s.gaps.contains(&"unplaced-write"), "{s:?}");
}

#[test]
fn preg_replace_counts_at_position_four_and_str_replace_at_three() {
    let row = |call: &str| {
        let src = format!("<?php\nfunction f(string $s, &$n): string {{ return {call}; }}\n");
        summary(&src, "f").labels
    };
    assert!(row("preg_replace('/a/', 'b', $s, 1)").is_empty(), "no count argument, no write");
    assert_eq!(row("preg_replace('/a/', 'b', $s, 1, $n)"), ["writes-args"]);
    assert!(row("str_replace('a', 'b', $s)").is_empty());
    assert_eq!(row("str_replace('a', 'b', $s, $n)"), ["writes-args"]);
}

// ---- the target leg -------------------------------------------------------------

#[test]
fn the_sort_family_writes_its_array_argument_wherever_it_lives() {
    for f in ["sort", "rsort", "asort", "ksort", "array_pop", "array_shift", "reset"] {
        let local = format!("<?php\nfunction f(array $rows): void {{ {f}($rows); }}\n");
        assert!(summary(&local, "f").labels.is_empty(), "{f} on a local");
        let param = format!("<?php\nfunction f(array &$rows): void {{ {f}($rows); }}\n");
        assert_eq!(summary(&param, "f").labels, ["writes-args"], "{f} on a by-ref parameter");
    }
}

#[test]
fn offsets_and_appends_are_peeled_to_their_root() {
    let row = |param: &str, arg: &str| {
        let src = format!(
            "<?php\nclass C {{ private array $m = []; private static array $p = [];\n\
             public function f({param}): void {{ preg_match('/a/', 'a', {arg}); }} }}\n"
        );
        summary(&src, "C::f")
    };
    for (param, arg) in [("array $rows", "$rows['a']['b']"), ("", "$m[]")] {
        let s = row(param, arg);
        assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{arg}: {s:?}");
    }
    assert_eq!(row("", "$this->m['k']").labels, ["writes-this"]);
    assert_eq!(row("", "$this->m[]").labels, ["writes-this"]);
    assert_eq!(row("array &$a", "$a['k']").labels, ["writes-args"]);
    for root in ["self::$p['k']", "static::$p", "C::$p"] {
        assert_eq!(row("", root).labels, ["writes-global"], "{root}");
    }
}

#[test]
fn a_root_the_scan_cannot_place_is_a_gap_and_no_label() {
    for (param, arg) in [
        ("object $o", "$o->m->n"),
        ("", "$this->a->b"),
        ("string $n", "$$n"),
        ("", "g()['k']"),
        ("object $o", "$o->m()['k']"),
    ] {
        let src = format!(
            "<?php\nfunction g(): array {{ return []; }}\n\
             class C {{ public function f({param}): void {{ preg_match('/a/', 'a', {arg}); }} }}\n"
        );
        let s = summary(&src, "C::f");
        assert!(!s.labels.iter().any(|l| l.starts_with("writes-")), "{arg}: {s:?}");
        assert!(s.gaps.contains(&"unplaced-write"), "{arg}: {s:?}");
    }
}

#[test]
fn a_temporary_is_no_target_at_all() {
    // `sort([3, 1])` is an `Error` and `sort($a = [3, 1])` writes a temporary slot:
    // neither is a write anybody observes, so no label and no gap.
    for arg in ["[3, 1]", "@$rows", "$rows ?: []", "PHP_INT_MAX"] {
        let src = format!("<?php\nfunction f(array $rows): void {{ sort({arg}); }}\n");
        let s = summary(&src, "f");
        assert!(s.labels.is_empty() && !s.gaps.contains(&"unplaced-write"), "{arg}: {s:?}");
    }
}

// ---- the classification table (`ref_target_of_arg`), one row per branch ------------
//
// Each row is a `#[\Steins\Pure]` method writing `preg_match`'s `$matches` into the
// argument, and asserts both columns: what `contracts` reports and what `strict` adds.

/// A `#[\Steins\Pure]` method `C::f` with `param`, whose body runs `pre` and then writes
/// `arg` by reference.
fn pure_row(param: &str, pre: &str, arg: &str) -> String {
    format!(
        "<?php\nfunction g(): array {{ return []; }}\n\
         final class C implements \\ArrayAccess {{\n    \
         /** @var array<int|string, mixed> */ public array $d = [];\n    \
         /** @var array<int|string, mixed> */ public static array $p = [];\n    \
         public ?C $q = null;\n    \
         public function offsetExists(mixed $k): bool {{ return true; }}\n    \
         public function &offsetGet(mixed $k): mixed {{ return $this->d; }}\n    \
         public function offsetSet(mixed $k, mixed $v): void {{}}\n    \
         public function offsetUnset(mixed $k): void {{}}\n    \
         #[\\Steins\\Pure]\n    \
         public function f({param}): int {{ {pre} return preg_match('/a/', 'a', {arg}); }}\n}}\n"
    )
}

#[test]
fn table_a_frame_local_is_no_effect_written_whole_and_unplaced_through_a_path() {
    clean(&pure_row("", "$m = [];", "$m"));
    // PHP: a frame-born array's element is the frame's; the scan does not show the root
    // holds no object or reference element, so the path is unplaced, never a label.
    for arg in ["$m['k']", "$m[]", "$m['a'][]"] {
        unplaced_only(&pure_row("", "$m = [];", arg));
    }
}

#[test]
fn table_a_by_value_parameter_is_its_copy_whole_and_unplaced_through_a_path() {
    clean(&pure_row("array $rows", "", "$rows"));
    clean(&pure_row("C $o", "", "$o"));
    // R5/R1: `$o[]` on an `ArrayAccess` parameter lands in the caller's object
    // (PHP prints `[["a"]]`); R6: a by-value array may hold the caller's references.
    for (param, arg) in [
        ("C $o", "$o[]"),
        ("C $o", "$o['k']"),
        ("array $rows", "$rows[0]"),
        ("array $rows", "$rows[]"),
    ] {
        unplaced_only(&pure_row(param, "", arg));
    }
}

#[test]
fn table_a_by_ref_parameter_is_writes_args_by_any_path() {
    for arg in ["$a", "$a['k']", "$a[]", "$a['k'][]"] {
        exceeded_by(&pure_row("array &$a", "", arg), "writes-args");
    }
}

#[test]
fn table_this_under_any_path_is_writes_this() {
    // R5: `$this[]` runs `offsetGet` on the receiver (PHP: `[["a"]]`).
    let paths =
        ["$this[]", "$this['k']", "$this['a']['b']", "$this->d", "$this->d['k']", "$this->d[]"];
    for arg in paths {
        exceeded_by(&pure_row("", "", arg), "writes-this");
    }
}

#[test]
fn table_another_object_s_property_is_unplaced() {
    unplaced_only(&pure_row("", "", "$this->q->d"));
    // A parameter the frame writes may hold another object (U2r).
    unplaced_only(&pure_row("C $o", "$o = clone $o;", "$o->d"));
    // R4: `$x = $this` is an alias the scan does not follow.
    unplaced_only(&pure_row("", "$x = $this;", "$x->d"));
}

#[test]
fn table_a_never_written_object_parameter_s_property_is_writes_args() {
    // U2 (ADR-0108): the caller handed the object in.
    for arg in ["$o->d", "$o->d['k']", "$o->d[]"] {
        exceeded_by(&pure_row("C $o", "", arg), "writes-args");
    }
}

#[test]
fn table_static_and_superglobal_roots_are_writes_global() {
    for arg in ["self::$p", "self::$p[]", "C::$p['k']", "$_SESSION", "$GLOBALS['gg']"] {
        exceeded_by(&pure_row("", "", arg), "writes-global");
    }
}

#[test]
fn table_a_global_or_static_name_is_writes_global_by_any_path() {
    // R9 `memo`: a static local persists across calls (PHP prints `memo: 012`).
    for (pre, arg) in [
        ("global $g;", "$g"),
        ("global $g;", "$g[]"),
        ("static $s;", "$s"),
        ("static $s = [];", "$s[]"),
        ("static $s; global $g;", "$s['k']"),
    ] {
        exceeded_by(&pure_row("", pre, arg), "writes-global");
    }
}

#[test]
fn table_a_name_in_a_frame_with_another_aliasing_construct_is_unplaced() {
    for (param, pre, arg) in [
        ("string $s", "$q = ['k' => &$s];", "$m"),
        ("array &$a", "static $a;", "$a"),
        ("string $n", "", "$$n"),
    ] {
        unplaced_only(&pure_row(param, pre, arg));
    }
    // #1277 (row L3): a reference binding the scan reads is no longer "another aliasing
    // construct". Until then both rows were `unplaced_only`; now the fresh local is the
    // frame's and the static local the shared cell.
    clean(&pure_row("string $s", "$q = &$s;", "$m"));
    exceeded_by(&pure_row("string $s", "static $c; $q = &$s;", "$c"), "writes-global");
}

#[test]
fn table_a_call_result_is_unplaced() {
    for arg in ["g()", "g()['k']", "$this->offsetGet(0)"] {
        unplaced_only(&pure_row("", "", arg));
    }
}

#[test]
fn table_a_temporary_is_local_unless_a_path_runs_through_an_object() {
    for arg in ["[1]", "[[1]][0]", "@$x"] {
        clean(&pure_row("", "", arg));
    }
    // PHP refuses `(new C)[]` at compile time ("temporary expression in write context");
    // the scan places neither shape, whatever runs.
    for (param, arg) in [("", "(new C)[]"), ("C $o", "[$o][0][]")] {
        unplaced_only(&pure_row(param, "", arg));
    }
}

// ---- the reviewer's frame shapes (R4, R9), against PHP 8.6 ---------------------------

#[test]
fn r4_frame_shapes() {
    let pure =
        |sig: &str, body: &str| format!("<?php\n#[\\Steins\\Pure] function {sig} {{ {body} }}\n");
    // PHP `static_cache: 01`: the static local outlives the call.
    exceeded_by(
        &pure(
            "static_cache(string $s): int",
            "static $cache; preg_match('/a/', $s, $cache); return 1;",
        ),
        "writes-global",
    );
    // PHP `global_cond: ["a"]`; a conditional import is still an import.
    exceeded_by(
        &pure(
            "global_cond(bool $c): int",
            "if ($c) { global $gc; } return preg_match('/a/', 'a', $gc);",
        ),
        "writes-global",
    );
    // PHP `global_after: "unset"`: the write lands in the local; `writes-global`
    // over-approximates it, soundly.
    exceeded_by(
        &pure("global_after(): int", "$r = preg_match('/a/', 'a', $gm); global $gm; return $r;"),
        "writes-global",
    );
    // PHP `global_nested: "unset"`: a nested function's `global` is its own frame's.
    clean(&pure(
        "global_nested(): int",
        "function inner_g(): void { global $gn; } return preg_match('/a/', 'a', $gn);",
    ));
    // PHP `list_ref: [["a"]]`: demoted to strict-only (`unplaced_only`) until #1277
    // (D4's shape) placed `$a` as an element of `$src`, the caller's binding.
    exceeded_by(
        &pure("list_ref(array &$src): int", "[&$a] = $src; return preg_match('/a/', 'a', $a);"),
        "writes-args",
    );
    // PHP shows nothing the caller holds changes. Until #1277 (row L3) the aliasing frame
    // left `$m` unplaced (`unplaced_only`); a by-ref `foreach` is a binding the scan reads,
    // so `$m` is the frame's.
    clean(&pure(
        "foreach_ref_branch(array $rows, bool $c): int",
        "if ($c) { foreach ($rows as &$v) {} } return preg_match('/a/', 'a', $m);",
    ));
    // A by-ref capture: the closure's write is unplaced, inherited as a maybe.
    let closure = pure(
        "closure_byref(): array",
        "$m = null; $f = function () use (&$m) { preg_match('/a/', 'a', $m); }; $f(); return [$m];",
    );
    assert!(exceeded(&closure).is_empty(), "{:#?}", exceeded(&closure));
    assert!(!unplaced(&closure).is_empty());
}

#[test]
fn r9_foreach_by_reference_is_placed_and_a_static_memo_is_writes_global() {
    // PHP `sortEach: [[1,3],[0,2]]` and `sort_each: [[1,3],[0,2]]`: caller-visible
    // writes, demoted to strict-only (`unplaced_only`) until #1277 (rows D2, D3) read the
    // binding inside the body; the `unset` after the loop is outside its region.
    exceeded_by(
        "<?php\nfinal class Rows {\n    /** @var list<list<int>> */ public array $items = [];\n    \
         #[\\Steins\\Pure]\n    public function sortEach(): void \
         { foreach ($this->items as &$v) { sort($v); } unset($v); }\n}\n",
        "writes-this",
    );
    exceeded_by(
        "<?php\n/** @param list<list<int>> $rows */\n\
         #[\\Steins\\Pure] function sort_each(array &$rows): void \
         { foreach ($rows as &$r) { sort($r); } unset($r); }\n",
        "writes-args",
    );
    exceeded_by(
        "<?php\n#[\\Steins\\Pure] function memo(string $s): int \
         { static $seen = []; $n = count($seen); preg_match('/a/', $s, $seen[]); return $n; }\n",
        "writes-global",
    );
}

// ---- the `global` import (U1's placement) -----------------------------------------

#[test]
fn a_global_import_places_only_the_names_it_imports() {
    let row = |body: &str| summary(&format!("<?php\nfunction f(): void {{ {body} }}\n"), "f");
    assert_eq!(row("global $a, $b; sort($b);").labels, ["writes-global"]);
    assert_eq!(row("sort($a); global $a;").labels, ["writes-global"], "order is not read");
    // A name the frame does not import is a variable of an aliased frame.
    let s = row("global $a; $b = []; sort($b);");
    assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{s:?}");
    // A conditional import is still an import.
    assert_eq!(row("if (PHP_INT_SIZE > 4) { global $a; } sort($a);").labels, ["writes-global"]);
}

#[test]
fn a_global_import_beside_another_aliasing_construct_places_nothing() {
    // #1277 (global + `= &`): `$r = &$a` is a binding the scan reads, so `$a` stays the
    // imported cell. Until then this row placed nothing (labels empty, `unplaced-write`).
    let row = summary("<?php\nfunction f(): void { global $a; $r = &$a; sort($a); }\n", "f");
    assert_eq!(row.labels, ["writes-global"], "{row:?}");
    for body in [
        "global $a; $r = ['k' => &$a]; sort($a);",
        "global $a; extract([]); sort($a);",
        "global $$n; sort($a);",
        "global $a; $f = function () use (&$a) {}; sort($a);",
    ] {
        let s = summary(&format!("<?php\nfunction f(string $n): void {{ {body} }}\n"), "f");
        assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{body}: {s:?}");
    }
}

#[test]
fn a_by_ref_parameter_the_frame_also_imports_is_unplaced() {
    let src = "<?php\nfunction f(array &$a): void { global $a; sort($a); }\n";
    let s = summary(src, "f");
    assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{s:?}");
}

#[test]
fn a_closure_places_its_own_imports_unless_it_captures_by_reference() {
    let wrap = |closure: &str| {
        let src =
            format!("<?php\n#[\\Steins\\Pure]\nfunction f(): void {{ $g = {closure}; $g(); }}\n");
        (exceeded(&src), unplaced(&src))
    };
    let (ex, _) = wrap("function () { global $a; sort($a); }");
    assert_eq!(ex.len(), 1, "{ex:#?}");
    assert!(ex[0].message.contains("writes-global"), "{}", ex[0].message);
    let (ex, un) = wrap("function () use (&$b) { global $a; sort($a); }");
    assert!(ex.is_empty() && un.len() == 1, "{ex:#?} {un:#?}");
}

// ---- the composed axes ------------------------------------------------------------

#[test]
fn shuffle_carries_its_own_colour_and_the_target_s() {
    let local = "<?php\nfunction f(array $rows): void { shuffle($rows); }\n";
    assert_eq!(summary(local, "f").labels, ["nondeterministic.random"]);
    let this = "<?php\nclass C { private array $r = []; public function f(): void \
        { shuffle($this->r); } }\n";
    assert_eq!(summary(this, "C::f").labels, ["nondeterministic.random", "writes-this"]);
}

#[test]
fn usort_over_a_local_with_a_pure_comparator_is_pure() {
    let src = "<?php\n#[\\Steins\\Pure]\nfunction f(array $rows): array {\n    \
        usort($rows, function ($a, $b) { return $a <=> $b; });\n    return $rows;\n}\n";
    clean(src);
    assert!(summary(src, "f").labels.is_empty());
}

#[test]
fn usort_with_an_echoing_comparator_is_exceeded_by_the_echo_alone() {
    let src = "<?php\n#[\\Steins\\Pure]\nfunction f(array $rows): array {\n    \
        usort($rows, function ($a, $b) { echo $a; return $a <=> $b; });\n    return $rows;\n}\n";
    let d = one(src);
    assert!(d.message.contains("io.output.buffer"), "named by the echo: {}", d.message);
    assert_eq!(summary(src, "f").labels, ["io.output.buffer"]);
}

#[test]
fn array_walk_over_a_property_reports_writes_this() {
    let src = "<?php\nclass C {\n    private array $rows = [];\n    #[\\Steins\\Pure]\n    \
        public function f(): void { array_walk($this->rows, function ($v) { return $v; }); }\n}\n";
    let d = one(src);
    assert!(d.message.contains("array_walk() has effect writes-this"), "{}", d.message);
}

#[test]
fn a_statement_sort_stays_silent_for_the_dead_statement_check() {
    // `statement.no-effect` declines on the out-parameter row, not on a label.
    let src = "<?php\nfunction f(array $rows): array { sort($rows); return $rows; }\n";
    assert!(of(src, "statement.no-effect").is_empty());
}

// ---- the pure-callable consumer reads the same relation ---------------------------

#[test]
fn a_closure_that_preg_matches_into_a_local_satisfies_pure_callable() {
    const TAKES: &str = "<?php /** @param pure-callable $cb */ function takes($cb): void {}\n";
    let ok = format!(
        "{TAKES}takes(static function (string $s): bool \
         {{ return (bool) preg_match('/a/', $s, $m); }});"
    );
    assert_eq!(of(&ok, PARAM_MISMATCH_ID).len(), 0, "{:#?}", of(&ok, PARAM_MISMATCH_ID));
    let bad = format!(
        "{TAKES}takes(static function (string $s): bool \
         {{ return (bool) preg_match('/a/', $s, $_SESSION['m']); }});"
    );
    assert_eq!(of(&bad, PARAM_MISMATCH_ID).len(), 1, "a global write is not pure");
}
