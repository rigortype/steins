//! An assignment through a by-reference parameter is `writes-args` (ADR-0108 S4, #1278).
//!
//! PHP binds a by-reference parameter to the caller's variable, so a statement that assigns,
//! increments, destructures into, iterates into, catches into or unsets below the name
//! writes the caller's variable. Each such write is placed as a by-reference builtin's
//! argument is: `writes-args` where the frame cannot have rebound the name, the gap
//! `unplaced-write` where it may have (an aliasing construct, `unset($a)`), nothing for a
//! variadic parameter written whole. The first section is #1278's witness table, one test
//! per row; the rest is the table on `steins_syntax`'s `lower_site::param_write`, one test
//! per cell. PHP 8.6 agrees with every row that names a caller (the run's `probe/p4.php`,
//! `p5.php`, `reinit.php`, and the slice's own witness of every form below).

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
    assert!(exceeded(src).is_empty(), "{src}\n{:#?}", exceeded(src));
    assert!(unplaced(src).is_empty(), "{src}\n{:#?}", unplaced(src));
}

/// Exceeded at `contracts` by exactly one `writes-args` finding naming `spelling`, nothing
/// unplaced, and the function's summary carries the label.
fn writes_args(src: &str, spelling: &str) {
    let found = exceeded(src);
    assert_eq!(found.len(), 1, "{src}\nexpected exactly one effect finding, got: {found:#?}");
    let msg = &found[0].message;
    assert!(msg.contains(&format!("{spelling} has effect writes-args")), "{src}\n{msg}");
    assert!(unplaced(src).is_empty(), "{src}\n{:#?}", unplaced(src));
    assert!(summary(src, "f").labels.contains(&"writes-args".to_owned()), "{src}");
}

/// Clean at `contracts`, and `strict` names one unplaced write.
fn unplaced_only(src: &str) {
    assert!(exceeded(src).is_empty(), "{src}\n{:#?}", exceeded(src));
    assert_eq!(unplaced(src).len(), 1, "{src}\n{:#?}", unplaced(src));
    let s = summary(src, "f");
    assert!(!s.labels.iter().any(|l| l.starts_with("writes-")), "{s:?}");
    assert!(s.gaps.contains(&"unplaced-write"), "{s:?}");
}

/// A `#[\Steins\Pure]` free function `f` with `params` and `body`.
fn pure_fn(params: &str, body: &str) -> String {
    format!("<?php\n#[\\Steins\\Pure] function f({params}): void {{ {body} }}\n")
}

// ---- #1278's witness table ---------------------------------------------------------

#[test]
fn e1_an_assignment_to_a_by_ref_parameter_is_writes_args() {
    writes_args(&pure_fn("array &$a", "$a = [];"), "assignment");
}

#[test]
fn e1i_an_increment_of_a_by_ref_parameter_is_writes_args() {
    writes_args(&pure_fn("int &$n", "$n++;"), "increment");
}

#[test]
fn e1p_an_append_to_a_by_ref_parameter_is_writes_args() {
    writes_args(&pure_fn("array &$a", "$a[] = 1;"), "assignment");
}

/// The function's own summary was `{}`, exhaustive, before (P8).
#[test]
fn e1_the_summary_names_the_write() {
    let src = "<?php\n/** @param list<int> $a */\n\
        function assigns(array &$a): int { $a = []; return 1; }\n\
        function incr(int &$n): int { $n++; return $n; }\n";
    for name in ["assigns", "incr"] {
        let s = summary(src, name);
        assert_eq!(s.labels, ["writes-args"], "{name}: {s:?}");
        assert!(s.exhaustive, "{name}: {s:?}");
    }
}

/// E1c: the caller hands its own local, so the write stays in the caller's frame (S2's
/// edge judgement, J1).
#[test]
fn e1c_a_caller_passing_its_own_local_stays_clean() {
    let src = "<?php\n/** @param list<int> $a */\n\
        function assigns(array &$a): int { $a = []; return 1; }\n\
        #[\\Steins\\Pure] function caller(): int { $x = [1]; return assigns($x); }\n";
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert!(unplaced(src).is_empty(), "{:#?}", unplaced(src));
    assert!(summary(src, "caller").labels.is_empty());
}

/// E1u: `unset($a)` unbinds the name, so the later assignment writes a local (PHP 8.6:
/// the caller is unchanged). Without statement order the frame cannot tell, so the write
/// is the gap.
#[test]
fn e1u_an_assignment_after_unset_is_the_gap() {
    unplaced_only(&pure_fn("array &$a", "unset($a); $a = [9];"));
}

#[test]
fn e1v_an_assignment_to_a_by_value_parameter_is_frame_private() {
    let src = pure_fn("array $rows", "$rows = [];");
    clean(&src);
    assert!(summary(&src, "f").labels.is_empty());
}

// ---- the images at callers (J5 through S2's edge) -------------------------------------

const ASSIGNS: &str =
    "/** @param list<int> $a */\nfunction assigns(array &$a): void { $a = []; }\n";

#[test]
fn a_caller_forwarding_its_own_by_ref_parameter_is_writes_args() {
    let src = format!(
        "<?php\n{ASSIGNS}#[\\Steins\\Pure] function f(array &$p): void {{ assigns($p); }}\n"
    );
    let found = exceeded(&src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("has effect writes-args (via assignment at line 3)"));
}

#[test]
fn a_caller_passing_its_own_property_is_writes_this() {
    let src = format!(
        "<?php\n{ASSIGNS}final class C {{ /** @var list<int> */ public array $items = [];\n    \
         #[\\Steins\\Pure] public function f(): void {{ assigns($this->items); }} }}\n"
    );
    let found = exceeded(&src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("has effect writes-this"), "{}", found[0].message);
}

/// A callee whose `@pure-unless-parameter-passed` names the parameter its body assigns:
/// the call reports one finding, not the contract's and the inferred one.
#[test]
fn a_declared_out_parameter_the_body_assigns_reports_once() {
    let lib = "/**\n * @param list<int> $out\n * @pure-unless-parameter-passed $out\n */\n\
        function contract(string $s, ?array &$out = null): bool { $out = [1]; return true; }\n";
    let this = format!(
        "<?php\n{lib}final class Q {{ /** @var list<int>|null */ public ?array $m = null;\n    \
         #[\\Steins\\Pure] public function f(): bool {{ return contract('a', $this->m); }} }}\n"
    );
    let found = exceeded(&this);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("has effect writes-this"), "{}", found[0].message);
    let forwarded = format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(?array &$p): bool \
         {{ return contract('a', $p); }}\n"
    );
    let found = exceeded(&forwarded);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("has effect writes-args"), "{}", found[0].message);
    clean(&format!(
        "<?php\n{lib}#[\\Steins\\Pure] function f(): bool {{ return contract('a', $m); }}\n"
    ));
}

// ---- the table: whole writes ---------------------------------------------------------

/// Every whole-write form, as `(params, body, spelling)`.
const WHOLE: &[(&str, &str, &str)] = &[
    ("array &$a", "$a = [];", "assignment"),
    ("array &$a", "[$a, $b] = [[5], 2];", "destructuring"),
    ("array &$a", "['k' => $a] = ['k' => [5]];", "destructuring"),
    ("array &$a", "list(, $a) = [1, [5]];", "destructuring"),
    ("array &$a", "foreach ([[1], [2]] as $a) {}", "foreach"),
    ("array &$a", "foreach ([[[5]]] as [$a]) {}", "foreach"),
    ("mixed &$a", "foreach (['k' => 1] as $a => $v) {}", "foreach"),
    ("mixed &$a", "try { throw new \\Exception('e'); } catch (\\Exception $a) {}", "catch"),
    ("string &$s", "$s .= 'x';", "compound assignment"),
    ("?int &$n", "$n ??= 5;", "compound assignment"),
    ("int &$n", "$n += 1;", "compound assignment"),
    ("int &$n", "++$n;", "increment"),
    ("int &$n", "$n--;", "decrement"),
    ("int &$n", "--$n;", "decrement"),
];

/// The by-reference parameter a [`WHOLE`] row's `params` declare.
fn name_of(params: &str) -> &'static str {
    ["$a", "$s", "$n"].into_iter().find(|n| params.contains(n)).unwrap_or("$a")
}

#[test]
fn a_whole_write_in_an_unaliased_frame_is_writes_args() {
    for (params, body, spelling) in WHOLE {
        writes_args(&pure_fn(params, body), spelling);
    }
}

#[test]
fn a_whole_write_in_a_branch_or_a_loop_is_writes_args() {
    for (params, body, spelling) in WHOLE {
        let params = format!("{params}, bool $c");
        writes_args(&pure_fn(&params, &format!("if ($c) {{ {body} }}")), spelling);
        writes_args(&pure_fn(&params, &format!("while ($c) {{ {body} }}")), spelling);
    }
}

/// Another name's `&` makes the frame aliasing, which may have rebound any name.
#[test]
fn a_whole_write_in_an_aliasing_frame_is_the_gap() {
    for (params, body, _) in WHOLE {
        unplaced_only(&pure_fn(params, &format!("$q = 1; $r = &$q; {body}")));
    }
}

/// `$a = &$b` rebinds the name: after it the caller's variable is unchanged (PHP 8.6).
#[test]
fn a_whole_write_after_the_name_is_rebound_is_the_gap() {
    for (params, body, _) in WHOLE {
        let name = name_of(params);
        unplaced_only(&pure_fn(params, &format!("$b = null; {name} = &$b; {body}")));
    }
}

#[test]
fn a_whole_write_in_a_frame_that_unsets_the_name_is_the_gap() {
    for (params, body, _) in WHOLE {
        let name = name_of(params);
        let body = format!("if ($c) {{ unset({name}); }} {body}");
        unplaced_only(&pure_fn(&format!("{params}, bool $c"), &body));
    }
}

/// `global $a` and `static $a` rebind the name too (PHP 8.6: the caller is unchanged).
#[test]
fn a_whole_write_after_global_or_static_is_the_gap() {
    unplaced_only(&pure_fn("array &$a", "global $a; $a = [8];"));
    unplaced_only(&pure_fn("array &$a", "static $a; $a = [8];"));
}

/// A variadic by-reference parameter is an array the callee built: writing it whole
/// writes no argument (PHP 8.6).
#[test]
fn a_whole_write_of_a_variadic_parameter_is_frame_private() {
    let src = pure_fn("array &...$a", "$a = [[8]];");
    clean(&src);
    assert!(summary(&src, "f").labels.is_empty());
}

// ---- the table: writes below the parameter -------------------------------------------

/// Every write through an offset or append, as `(body, spelling)` over `array &$a`.
const PATH: &[(&str, &str)] = &[
    ("$a[] = 1;", "assignment"),
    ("$a['k'] = 1;", "assignment"),
    ("$a['k']['j'] = 1;", "assignment"),
    ("$a[0] .= 'x';", "compound assignment"),
    ("$a['k'] ??= 1;", "compound assignment"),
    ("$a['k']++;", "increment"),
    ("[$a[0]] = [5];", "destructuring"),
    ("foreach ([1] as $a['k']) {}", "foreach"),
    ("unset($a[0]);", "unset"),
];

#[test]
fn a_path_write_in_an_unaliased_frame_is_writes_args() {
    for (body, spelling) in PATH {
        writes_args(&pure_fn("array &$a", body), spelling);
    }
}

#[test]
fn a_path_write_in_a_loop_is_writes_args() {
    for (body, spelling) in PATH {
        let body = format!("for ($i = 0; $i < $n; $i++) {{ {body} }}");
        writes_args(&pure_fn("array &$a, int $n", &body), spelling);
    }
}

#[test]
fn a_path_write_in_an_aliasing_frame_is_the_gap() {
    for (body, _) in PATH {
        unplaced_only(&pure_fn("array &$a", &format!("$q = 1; $r = &$q; {body}")));
        unplaced_only(&pure_fn("array &$a", &format!("$b = []; $a = &$b; {body}")));
    }
}

#[test]
fn a_path_write_in_a_frame_that_unsets_the_name_is_the_gap() {
    for (body, _) in PATH {
        unplaced_only(&pure_fn("array &$a", &format!("unset($a); {body}")));
    }
}

/// Below a variadic parameter an offset writes an argument and an append or an `unset`
/// the callee's own array (PHP 8.6), so no definite finding: the gap.
#[test]
fn a_path_write_of_a_variadic_parameter_is_the_gap() {
    for body in ["$a[0] = [8];", "$a[] = [8];", "unset($a[0]);", "$a[0][] = 8;"] {
        unplaced_only(&pure_fn("array &...$a", body));
    }
}

// ---- the table: what writes nothing through the name ---------------------------------

/// `unset($a)` unbinds the name; `$a = &$x`, a by-reference `foreach` and `[&$a] = ..`
/// bind it. None writes the caller's variable (PHP 8.6).
#[test]
fn an_unbinding_or_binding_of_the_name_writes_nothing() {
    for body in [
        "unset($a);",
        "$b = [3]; $a = &$b;",
        "$xs = [[1]]; foreach ($xs as &$a) {}",
        "$src = [[1]]; [&$a] = $src;",
    ] {
        let src = pure_fn("array &$a", body);
        assert!(exceeded(&src).is_empty(), "{body}: {:#?}", exceeded(&src));
        assert!(!summary(&src, "f").labels.iter().any(|l| l == "writes-args"), "{body}");
    }
}

/// A property of the object the parameter holds is the existing property-write construct:
/// its gap, not a label of this slice.
#[test]
fn a_property_write_through_the_parameter_stays_the_property_write_gap() {
    for body in ["$o->p = 2;", "$o->p[] = 2;", "$o->p++;"] {
        let src = pure_fn("\\stdClass &$o", body);
        assert!(exceeded(&src).is_empty(), "{body}: {:#?}", exceeded(&src));
        let s = summary(&src, "f");
        assert!(s.labels.is_empty() && s.gaps.contains(&"state-construct"), "{body}: {s:?}");
        assert!(!s.gaps.contains(&"unplaced-write"), "{body}: {s:?}");
    }
}

/// A by-value parameter, a local and `$GLOBALS['a']` are no by-reference parameter's name.
#[test]
fn another_name_is_no_write_through_the_parameter() {
    clean(&pure_fn("array &$a, array $b", "$b = []; $b[] = 1; $c = 1; $c++;"));
    let src = pure_fn("array &$a", "$GLOBALS['a'] = [8];");
    assert!(!summary(&src, "f").labels.iter().any(|l| l == "writes-args"));
    assert!(unplaced(&src).is_empty(), "{:#?}", unplaced(&src));
}

// ---- the table: closures -------------------------------------------------------------

/// A closure capturing the name by reference writes the caller's variable whenever it
/// runs (PHP 8.6): the capturing frame holds the gap.
#[test]
fn a_by_reference_capture_the_closure_writes_is_the_gap() {
    for body in ["$a = [8];", "$a[] = 8;", "unset($a[0]);", "foreach ([[1]] as $a) {}"] {
        let src = pure_fn("array &$a", &format!("$g = function () use (&$a) {{ {body} }}; $g();"));
        assert!(exceeded(&src).is_empty(), "{body}: {:#?}", exceeded(&src));
        assert!(!unplaced(&src).is_empty(), "{body}");
        assert!(summary(&src, "f").gaps.contains(&"unplaced-write"), "{body}");
    }
    // One closure nested in another, each capturing by reference.
    let nested = "$g = function () use (&$a) { $h = function () use (&$a) { $a = [8]; }; };";
    assert!(summary(&pure_fn("array &$a", nested), "f").gaps.contains(&"unplaced-write"));
}

/// A by-value capture, an arrow function (static or not) and a by-reference capture the
/// closure only reads write nothing the caller sees (PHP 8.6).
#[test]
fn a_by_value_capture_or_a_read_writes_nothing() {
    for body in [
        "$g = function () use ($a) { $a = [8]; }; $g();",
        "$g = fn() => $a = [8]; $g();",
        "$g = static fn() => $a = [8]; $g();",
    ] {
        clean(&pure_fn("array &$a", body));
    }
    let read = pure_fn("array &$a", "$g = function () use (&$a): int { return count($a); }; $g();");
    assert!(exceeded(&read).is_empty(), "{:#?}", exceeded(&read));
    assert!(!summary(&read, "f").labels.iter().any(|l| l == "writes-args"));
}

/// A closure's or an arrow function's own by-reference parameter is its own frame's.
#[test]
fn a_closure_s_own_by_ref_parameter_is_its_own_write() {
    let src = "<?php\nfunction f(): void { $g = function (array &$x): void { $x = []; }; }\n";
    assert!(summary(src, "f").labels.is_empty());
}

// ---- messages -----------------------------------------------------------------------

#[test]
fn the_finding_names_the_line_of_the_write() {
    let src = "<?php\n#[\\Steins\\Pure] function f(array &$a): void {\n    \
        $x = 1;\n    $a[] = $x;\n}\n";
    let found = exceeded(src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].line, 4, "{found:#?}");
}
