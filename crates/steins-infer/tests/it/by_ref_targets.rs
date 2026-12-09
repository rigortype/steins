//! A by-reference write names its target (ADR-0063 §2.3, ADR-0107 S3, #1259).
//!
//! An out-parameter write is a property of the *call*, not the function: the
//! arity leg asks whether the argument was supplied, the target leg where its
//! lvalue root lives. A frame-private local is no effect; `$this->p` is
//! `writes-this`; a by-ref parameter of the enclosing function `writes-args`; a
//! superglobal, a static property or a `global`-imported name `writes-global`;
//! anything else no label and the gap `unplaced-write`, which only the strict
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
fn l3_a_fresh_local_in_an_aliased_frame_is_unplaced_not_exceeded() {
    // PHP: nothing the caller holds changes. Before S3 a definite `mutate`.
    let src = "<?php\n#[\\Steins\\Pure] function aliased_frame(string $s, string $t): int \
        { $q = &$s; preg_match('/a/', $t, $m); return count($m); }\n";
    unplaced_only(src);
    let s = summary(src, "aliased_frame");
    assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{s:?}");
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
fn l2_an_own_local_passed_to_a_by_ref_project_function_keeps_its_finding_under_writes_args() {
    // A false positive kept, under a truer name: the call edge judges it in #1261.
    let src = "<?php\n/** @param list<int> $a */\nfunction byref(array &$a): void { sort($a); }\n\
        /** @param list<int> $x @return list<int> */\n\
        #[\\Steins\\Pure] function passes_own_local(array $x): array { byref($x); return $x; }\n";
    let d = one(src);
    assert!(d.message.contains("byref() has effect writes-args (via sort"), "{}", d.message);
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
fn u2_a_property_of_an_object_parameter_is_unplaced_until_the_call_edge_judges_it() {
    // A true positive demoted to the strict floor until #1261.
    let src = format!(
        "<?php\n{BOX}}}\n#[\\Steins\\Pure] function foreign(Box $o): void {{ sort($o->items); }}\n"
    );
    unplaced_only(&src);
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
    assert!(row("array $rows", "$rows['a']['b']").labels.is_empty());
    assert!(row("", "$m[]").labels.is_empty(), "an append to a local");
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
        ("object $o", "$o->m"),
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
    for body in [
        "global $a; $r = &$a; sort($a);",
        "global $a; static $s; sort($a);",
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
