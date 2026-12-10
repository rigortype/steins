//! A project callee's writes are judged at the call edge (ADR-0108, #1276).
//!
//! A write a callee makes to its `$this` or to one of its parameters is a write to
//! whatever the call put there: the edge re-places it in the caller's frame by the
//! receiver's and each argument's place, with the table a write the caller spells itself
//! is read with. A write landing in the caller's own frame leaves (J1), one landing in
//! the caller's `$this`, parameter or global state is renamed for it (J2), one the call
//! cannot place is the gap `unplaced-write` at the call (J3), and a property of a
//! never-written object parameter is now placed (J4, the U2 arm).
//!
//! The witness table of #1276 and its comment is the first section, one test per row,
//! each asserting the `contracts` column (`effect.envelope-exceeded`) and what `strict`
//! adds (`effect.maybe-envelope-exceeded` naming `unplaced-write`). PHP 8.6 agrees with
//! every row (the run's `probe/` and `s1-review/` witnesses).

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

/// Clean at `contracts`, and nothing unplaced at `strict`.
fn clean(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert!(unplaced(src).is_empty(), "{:#?}", unplaced(src));
}

/// Exceeded at `contracts` by exactly one finding of `label`, nothing unplaced.
fn exceeded_by(src: &str, label: &str) -> Diagnostic {
    let found = exceeded(src);
    assert_eq!(found.len(), 1, "expected exactly one effect finding, got: {found:#?}");
    let d = found.into_iter().next().unwrap();
    assert!(d.message.contains(&format!("has effect {label}")), "{label}: {}", d.message);
    assert!(unplaced(src).is_empty(), "{:#?}", unplaced(src));
    d
}

/// Clean at `contracts`, and `strict` names one unplaced write.
fn unplaced_only(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert_eq!(unplaced(src).len(), 1, "{:#?}", unplaced(src));
}

/// Neither a label of the write family nor the gap: the write stayed in the frame.
fn frame_private(s: &EffectSummary) {
    assert!(!s.labels.iter().any(|l| l.starts_with("writes-")), "{s:?}");
    assert!(!s.gaps.contains(&"unplaced-write"), "{s:?}");
}

const BYREF: &str = "/** @param list<int> $a */\nfunction byref(array &$a): void { sort($a); }\n\
    /** @param list<int> $a @param list<int> $b */\n\
    function byref2(array &$a, array &$b): void { sort($a); }\n";

const BOX: &str = "final class Box {\n    \
    /** @var list<int> */ public array $items = [3, 1, 2];\n    \
    /** @var list<int> */ public static array $pool = [3, 1, 2];\n    \
    public function sortOwn(): void { sort($this->items); }\n    \
    public function __toString(): string { sort($this->items); return 'b'; }\n";

/// `byref`, `byref2`, `Box` closed, and `u2`.
fn lib() -> String {
    format!("{BYREF}{BOX}}}\nfunction u2(Box $o): void {{ sort($o->items); }}\n")
}

/// A `#[\Steins\Pure]` free function `f` with `params` and `body`, after [`lib`].
fn pure_fn(params: &str, body: &str) -> String {
    format!("<?php\n{}#[\\Steins\\Pure] function f({params}): void {{ {body} }}\n", lib())
}

/// A method `Box::f` with `params` and `body` under `attr`, after `byref` and `u2`.
fn box_method(attr: &str, params: &str, body: &str) -> String {
    format!(
        "<?php\n{BYREF}function u2(Box $o): void {{ sort($o->items); }}\n{BOX}    \
         /** @param list<int> $a */\n    \
         private function helper(array &$a): void {{ sort($a); }}\n    \
         {attr} public function f({params}): void {{ {body} }}\n}}\n"
    )
}

// ---- must silence (J1) ------------------------------------------------------------

#[test]
fn l2_an_own_by_value_parameter_passed_by_reference_stays_in_the_frame() {
    let src = pure_fn("array $x", "byref($x);");
    clean(&src);
    frame_private(&summary(&src, "f"));
}

#[test]
fn l2b_a_fresh_local_passed_by_reference_stays_in_the_frame() {
    clean(&pure_fn("", "$y = [3, 1, 2]; byref($y);"));
}

#[test]
fn l2c_two_edges_deep_the_middle_and_the_top_are_both_frame_private() {
    let src = format!(
        "<?php\n{BYREF}/** @param list<int> $x */\n\
         function l2_mid(array $x): void {{ byref($x); }}\n\
         /** @param list<int> $x */\n\
         #[\\Steins\\Pure] function k3_chain(array $x): void {{ l2_mid($x); }}\n"
    );
    clean(&src);
    frame_private(&summary(&src, "l2_mid"));
    frame_private(&summary(&src, "k3_chain"));
    assert_eq!(summary(&src, "byref").labels, ["writes-args"]);
}

#[test]
fn l2m_an_own_local_handed_to_a_by_ref_method_stays_in_the_frame() {
    let src = box_method("#[\\Steins\\Pure]", "", "$x = [3, 1]; $this->helper($x);");
    clean(&src);
    frame_private(&summary(&src, "Box::f"));
}

#[test]
fn p2_a_callee_writing_only_its_first_parameter_writes_only_the_first_argument() {
    clean(&pure_fn("array $own, array &$out", "byref2($own, $out);"));
}

#[test]
fn n1_a_named_argument_binds_the_parameter_of_its_name() {
    clean(&pure_fn("array $x", "byref(a: $x);"));
}

#[test]
fn k2_a_body_local_closure_called_with_an_own_parameter() {
    clean(&pure_fn("array $x", "$f = function (array &$v): void { sort($v); }; $f($x);"));
}

#[test]
fn k1_array_walk_over_a_by_value_parameter_is_unplaced_at_the_closure_edge() {
    // The invoker hands the closure elements of its own choosing: no argument of this
    // frame binds the closure's parameter, so its write is the gap (J3), and `array_walk`'s
    // own row writes the frame's copy.
    let src = pure_fn("array $xs", "array_walk($xs, function (array &$v): void { sort($v); });");
    unplaced_only(&src);
}

#[test]
fn c1_r2_o1n_a_fresh_object_s_writes_stay_with_it() {
    let sorted = "final class Sorted { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $items */\n    \
        public function __construct(array $items)\n    \
        { $this->items = $items; sort($this->items); }\n}\n";
    let c1 = format!(
        "<?php\n{sorted}#[\\Steins\\Pure] function f(): Sorted \
         {{ return new Sorted([3, 1, 2]); }}\n"
    );
    clean(&c1);
    // The constructor's own row keeps the write (owner ruling 2026-12-10).
    assert_eq!(summary(&c1, "Sorted::__construct").labels, ["writes-this"]);
    clean(&pure_fn("", "(new Box)->sortOwn();"));
    let o1n = format!(
        "<?php\n{}#[\\Steins\\Pure] function f(): string {{ return (string) new Box; }}\n",
        lib()
    );
    clean(&o1n);
}

// ---- keep -------------------------------------------------------------------------

#[test]
fn a1f_forwarding_an_own_by_ref_parameter_keeps_writes_args() {
    let d = exceeded_by(&pure_fn("array &$a", "byref($a);"), "writes-args");
    assert!(d.message.contains("byref() has effect writes-args (via sort at line 3)"), "{d:?}");
}

#[test]
fn p2s_the_written_parameter_bound_to_a_by_ref_parameter_keeps_writes_args() {
    exceeded_by(&pure_fn("array $own, array &$out", "byref2($out, $own);"), "writes-args");
}

#[test]
fn k1r_array_walk_over_a_by_ref_parameter_is_its_own_row_and_a_maybe_at_the_closure() {
    let src = pure_fn("array &$xs", "array_walk($xs, function (array &$v): void { sort($v); });");
    let found = exceeded(&src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("array_walk() has effect writes-args"), "{found:#?}");
    assert_eq!(unplaced(&src).len(), 1, "{:#?}", unplaced(&src));
}

#[test]
fn m1_a_property_of_this_handed_to_a_by_ref_method_is_writes_this() {
    let body = "$this->helper($this->items);";
    let d = exceeded_by(&box_method("#[\\Steins\\Pure]", "", body), "writes-this");
    assert!(d.message.contains("has effect writes-this (via sort at line"), "{}", d.message);
    clean(&box_method("#[\\Steins\\Effect('writes-this')]", "", body));
    exceeded_by(&box_method("#[\\Steins\\Effect('writes-args')]", "", body), "writes-this");
    clean(&box_method("#[\\Steins\\Effect('writes-this')]", "", "byref($this->items);"));
}

#[test]
fn m2_a_superglobal_or_static_handed_by_reference_is_writes_global() {
    for arg in ["$_SESSION['k']", "Box::$pool"] {
        let src = format!(
            "<?php\n{}#[\\Steins\\Effect('writes-args')] function f(): void {{ byref({arg}); }}\n",
            lib()
        );
        exceeded_by(&src, "writes-global");
    }
}

#[test]
fn m3_a_property_of_an_object_parameter_handed_by_reference_keeps_writes_args() {
    let src = pure_fn("Box $o", "byref($o->items);");
    exceeded_by(&src, "writes-args");
    assert_eq!(summary(&src, "f").labels, ["writes-args"]);
}

#[test]
fn o1_a_cast_of_an_object_parameter_is_writes_args() {
    let src = format!(
        "<?php\n{}#[\\Steins\\Pure] function f(Box $b): string {{ return (string) $b; }}\n",
        lib()
    );
    exceeded_by(&src, "writes-args");
}

#[test]
fn u2_a_property_of_a_never_written_object_parameter_is_writes_args() {
    let src = pure_fn("Box $o", "sort($o->items);");
    exceeded_by(&src, "writes-args");
    let s = summary(&src, "f");
    assert_eq!(s.labels, ["writes-args"]);
    assert!(!s.gaps.contains(&"unplaced-write"), "{s:?}");
    // A path under the property is the same object's.
    exceeded_by(&pure_fn("Box $o", "preg_match('/a/', 'a', $o->items['k']);"), "writes-args");
}

#[test]
fn u2_callers_are_judged_by_what_they_hand_over() {
    clean(&pure_fn("", "u2(new Box);"));
    exceeded_by(&pure_fn("Box $p", "u2($p);"), "writes-args");
    exceeded_by(&box_method("#[\\Steins\\Pure]", "", "u2($this);"), "writes-this");
    // A local holding an object is not tracked: the gap, never a drop.
    unplaced_only(&pure_fn("", "$b = new Box; u2($b);"));
}

#[test]
fn u2r_a_rebound_object_parameter_stays_unplaced() {
    let src = format!(
        "<?php\n{}#[\\Steins\\Pure] function f(Box $o): Box \
         {{ $o = clone $o; sort($o->items); return $o; }}\n",
        lib()
    );
    unplaced_only(&src);
}

#[test]
fn u2_a_parameter_a_call_takes_by_reference_is_unplaced() {
    // `rebind(&$x)` may hand `$o` another object before the sort runs.
    let src = format!(
        "<?php\n{}function rebind(mixed &$x): void {{ $x = new Box; }}\n\
         #[\\Steins\\Pure] function f(Box $o): void {{ rebind($o); sort($o->items); }}\n",
        lib()
    );
    assert!(exceeded(&src).is_empty(), "{:#?}", exceeded(&src));
    assert!(!unplaced(&src).is_empty());
}

#[test]
fn the_contract_rows_are_unchanged() {
    let lib = "/**\n * @param list<int> $out\n * @pure-unless-parameter-passed $out\n */\n\
        function contract(string $s, ?array &$out = null): bool \
        { if (func_num_args() > 1) { $out = [1]; } return true; }\n";
    clean(&format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(): bool {{ return contract('a'); }}\n"
    ));
    clean(&format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(): bool {{ return contract('a', $m); }}\n"
    ));
    let this = format!(
        "<?php\n{lib}final class Q {{ /** @var list<int>|null */ public ?array $m = null;\n    \
         #[\\Steins\\Pure] public function f(): bool {{ return contract('a', $this->m); }} }}\n"
    );
    exceeded_by(&this, "writes-this");
}

// ---- rows added from S1's review --------------------------------------------------

/// A method of `A` whose body is `body`, with a closure `$f` writing `$this->items`.
fn closure_frame(body: &str) -> String {
    format!(
        "<?php\nfinal class B {{ /** @var list<int> */ public array $items = []; }}\n\
         final class A {{\n    /** @var list<int> */ public array $items = [];\n    \
         /** @param array<string, mixed> $v */\n    \
         #[\\Steins\\Pure] public function run(B $b, array $v): void {{ {body} }}\n}}\n"
    )
}

#[test]
fn a_closure_called_in_an_aliasing_frame_has_an_unplaced_receiver() {
    // PHP (w4, w5): the construct rebinds `$f` to a closure bound to `$b`; the write lands
    // there. The callee's `writes-this` is the gap, never `writes-this` of this frame.
    // Under a by-ref capture the scan resolves no closure at all (`dynamic-callee`); under
    // `extract` and `$r = &$f` it does, and the edge's receiver is unplaced.
    let f = "$f = function (): void { sort($this->items); };";
    let capture =
        "$g = function () use (&$f, $b): void { $f = \\Closure::bind($f, $b, B::class); }; $g();";
    let aliases =
        [(capture, false), ("extract($v);", true), ("$r = &$f;", true), ("global $f;", true)];
    for (alias, edge) in aliases {
        let src = closure_frame(&format!("{f} {alias} $f();"));
        assert!(exceeded(&src).is_empty(), "{alias}: {:#?}", exceeded(&src));
        let s = summary(&src, "A::run");
        assert!(s.labels.is_empty() && !s.exhaustive, "{alias}: {s:?}");
        assert_eq!(!unplaced(&src).is_empty(), edge, "{alias}");
        assert_eq!(s.gaps.contains(&"unplaced-write"), edge, "{alias}: {s:?}");
    }
}

#[test]
fn an_invoker_over_a_rebound_local_closure_neither_drops_nor_relabels_the_write() {
    // PHP (w6): `array_map($f, [1])` runs the closure bound to `$b`.
    let src = closure_frame(
        "$f = function (int $x): int { sort($this->items); return $x; }; \
         $g = function () use (&$f, $b): void { $f = \\Closure::bind($f, $b, B::class); }; \
         $g(); array_map($f, [1]);",
    );
    assert!(exceeded(&src).is_empty(), "{:#?}", exceeded(&src));
    let s = summary(&src, "A::run");
    assert!(!s.labels.contains(&"writes-this".to_owned()), "{s:?}");
    assert!(!s.exhaustive, "{s:?}");
}

#[test]
fn a_whole_write_through_an_argument_path_is_a_path_write_of_its_root() {
    // PHP (w1): `outer([&$z])` sorts `$z` through the reference element.
    let lib = "/** @param array<int> $a */\nfunction inner(array &$a): void { sort($a); }\n\
        /** @param array<string, array<int>> $b */\n\
        function mid(array &$b): void { inner($b['k']); }\n";
    let by_value = format!(
        "<?php\n{lib}/** @param array<string, array<int>> $x */\n\
         #[\\Steins\\Pure] function outer(array $x): void {{ mid($x); }}\n"
    );
    unplaced_only(&by_value);
    assert_eq!(summary(&by_value, "mid").labels, ["writes-args"]);
    let s = summary(&by_value, "outer");
    assert!(s.labels.is_empty() && s.gaps.contains(&"unplaced-write"), "{s:?}");
    // The same through a by-value `$b` in the middle: the gap there, never a drop.
    let lib2 = "/** @param array<int> $a */\nfunction inner(array &$a): void { sort($a); }\n\
        /** @param array<string, array<int>> $b */\n\
        #[\\Steins\\Pure] function mid(array $b): void { inner($b['k']); }\n";
    unplaced_only(&format!("<?php\n{lib2}"));
}

// ---- the invariants, attacked -----------------------------------------------------

#[test]
fn a_path_or_object_write_over_a_local_or_by_value_argument_is_the_gap() {
    let lib = "/** @param array<string, int> $a */\n\
        function path(array &$a): void { preg_match('/a/', 'a', $a['k']); }\n";
    for (params, body) in [
        ("", "$x = ['k' => 1]; path($x);"),
        ("array $x", "path($x);"),
        ("array $x", "path($x['k']);"),
    ] {
        let src =
            format!("<?php\n{lib}#[\\Steins\\Pure] function f({params}): void {{ {body} }}\n");
        unplaced_only(&src);
        let s = summary(&src, "f");
        assert!(s.gaps.contains(&"unplaced-write") && s.labels.is_empty(), "{body}: {s:?}");
    }
}

#[test]
fn an_argument_the_call_does_not_supply_takes_no_write() {
    let lib = "/** @param list<int> $a */\nfunction opt(?array &$a = null): void { sort($a); }\n";
    clean(&format!("<?php\n{lib}#[\\Steins\\Pure] function f(): void {{ opt(); }}\n"));
}

#[test]
fn a_spread_argument_list_is_the_gap() {
    let src = pure_fn("array $xs", "byref(...$xs);");
    unplaced_only(&src);
}

#[test]
fn every_argument_bound_to_a_variadic_parameter_is_judged() {
    let lib = "/** @param list<int> ...$xs */\n\
        function each_first(array &...$xs): void { sort($xs[0]); }\n";
    // A path write through the variadic array lands in one of the arguments: a by-ref
    // parameter among them is the caller's, and a local through a path is the gap.
    let src = format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(array &$a, array $b): void \
         {{ each_first($b, $a); }}\n"
    );
    let found = exceeded(&src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("has effect writes-args"), "{found:#?}");
    assert_eq!(unplaced(&src).len(), 1, "{:#?}", unplaced(&src));
}

#[test]
fn recursion_through_swapped_by_ref_parameters_terminates_with_both_written() {
    let src = "<?php\n/** @param list<int> $a @param list<int> $b */\n\
        function sw(array &$a, array &$b, bool $c): void \
        { if ($c) { sw($b, $a, false); } sort($a); }\n\
        /** @param list<int> $a @param list<int> $b */\n\
        function ping(array &$a, array $b): void { pong($b, $a); sort($a); }\n\
        /** @param list<int> $a @param list<int> $b */\n\
        function pong(array $a, array &$b): void { ping($b, $a); }\n\
        /** @param list<int> $x */\n\
        #[\\Steins\\Pure] function f(array $x): void { $y = [1]; sw($x, $y, true); }\n";
    assert_eq!(summary(src, "sw").labels, ["writes-args"]);
    assert_eq!(summary(src, "ping").labels, ["writes-args"]);
    assert_eq!(summary(src, "pong").labels, ["writes-args"]);
    clean(src);
}

#[test]
fn the_message_names_the_caller_side_label_and_the_origin() {
    let src = format!(
        "<?php\n{}#[\\Steins\\Pure] function f(Box $b): void {{ u2($b); }}\n",
        lib()
    );
    let d = exceeded_by(&src, "writes-args");
    assert!(d.message.contains("u2() has effect writes-args (via sort at line"), "{}", d.message);
}

#[test]
fn an_engine_method_s_receiver_write_reaches_a_row_only_through_this() {
    // `PDOStatement::setFetchMode` is the one engine row writing its receiver. A row
    // answers only an exact call (`parent::`, `C::`), which runs on `$this`, so its
    // `writes-this` is the frame's and crosses an edge as any other; a declared receiver
    // is the open-method gap, never the row.
    let src = "<?php\nfinal class St extends \\PDOStatement {\n    \
        public function m(): void { parent::setFetchMode(\\PDO::FETCH_ASSOC); }\n}\n\
        #[\\Steins\\Pure] function f(St $s): void { $s->setFetchMode(\\PDO::FETCH_ASSOC); }\n";
    assert_eq!(summary(src, "St::m").labels, ["writes-this"]);
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    let s = summary(src, "f");
    assert!(s.labels.is_empty() && !s.exhaustive, "{s:?}");
}
