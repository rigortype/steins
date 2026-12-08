//! `variable.undefined` (ADR-0078, issue #194): a read of a name its scope
//! **never binds**, by any binding form, anywhere in the scope.
//!
//! php -r witness (8.5.9): `Warning: Undefined variable $x`, read evaluates to `null`.
//!
//! Deliberately weaker than PHP: ordering/branching are ignored, so one binding form
//! anywhere in the scope is silence. A read before its only assignment is
//! `variable.maybe-undefined` territory instead (ADR-0081, issue #267) — the silences
//! below are that id's firing set, pinned here as the boundary.
//!
//! No sidecar/folder dependency: reads a lowering-computed syntactic fact, so every
//! fixture uses the sound-subset [`NoFold`] folder. Gates that DO apply: the
//! `warning-handler` posture (ADR-0049 §7) and the ADR-0077 out-parameter subtraction.

use steins_infer::{Diagnostic, NoFold, VARIABLE_UNDEFINED_ID, check_full};
use steins_syntax::SourceTree;

fn diags(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    check_full(&tree, "test.php", &mut NoFold, true)
        .into_iter()
        .filter(|d| d.id == VARIABLE_UNDEFINED_ID)
        .collect()
}

/// Assert the fixture is silent for this id.
fn silent(src: &str) {
    let d = diags(src);
    assert!(d.is_empty(), "expected silence, got: {d:#?}");
}

/// Assert exactly one finding, naming `$name`.
fn fires(src: &str, name: &str) -> Diagnostic {
    let d = diags(src);
    assert_eq!(d.len(), 1, "expected exactly one finding: {d:#?}");
    assert!(d[0].message.contains(&format!("${name}")), "{}", d[0].message);
    d[0].clone()
}

// Firing fixtures.

#[test]
fn fires_on_a_plain_read_of_a_never_bound_name() {
    let d = fires("<?php\nfunction f(): int {\n    return $count;\n}\n", "count");
    assert_eq!(d.line, 3, "the read's own line: {d:#?}");
    assert!(
        d.message.contains("PHP warns \"Undefined variable $count\""),
        "the message carries PHP's own sentence: {}",
        d.message
    );
    assert!(d.message.contains("evaluates to null"), "{}", d.message);
}

#[test]
fn fires_on_a_typo_beside_the_similar_name_it_meant() {
    let d = fires(
        "<?php\nfunction f(): int {\n    $result = 1;\n    return $reuslt;\n}\n",
        "reuslt",
    );
    assert_eq!(d.line, 4, "{d:#?}");
}

#[test]
fn fires_inside_a_method_body() {
    fires(
        "<?php\nclass C {\n    public function m(): int {\n        return $missing;\n    }\n}\n",
        "missing",
    );
}

#[test]
fn fires_inside_a_closure_body() {
    // Closures do NOT auto-capture: an outer name never `use`d is unbound in its own frame.
    fires(
        "<?php\nfunction f(): callable {\n    $outer = 1;\n    return function () {\n        return $outer;\n    };\n}\n",
        "outer",
    );
}

#[test]
fn fires_on_a_heredoc_interpolation() {
    // php -r witness (8.5.9): interpolating an unbound name warns, interpolates "".
    let d = fires(
        "<?php\nfunction f(): string {\n    return <<<TXT\n        val=$hnope\n        TXT;\n}\n",
        "hnope",
    );
    assert_eq!(d.line, 4, "{d:#?}");
}

#[test]
fn fires_on_a_double_quoted_interpolation() {
    fires("<?php\nfunction f(): string {\n    return \"val=$nope\";\n}\n", "nope");
}

#[test]
fn fires_on_a_foreach_subject() {
    // Subject is a read; the loop's own bindings are `$v`, not `$rows`.
    fires(
        "<?php\nfunction f(): void {\n    foreach ($rows as $v) {\n        echo $v;\n    }\n}\n",
        "rows",
    );
}

#[test]
fn fires_on_the_index_of_an_offset_write() {
    // `$out[...] = 1` binds `$out`; the INDEX is an ordinary read.
    fires("<?php\nfunction f(): void {\n    $out[$key] = 1;\n}\n", "key");
}

#[test]
fn fires_on_a_by_value_use_clause_naming_an_unbound_enclosing_name() {
    // php -r witness (8.5.9): `use ($un)` warns AT THE USE CLAUSE, in the enclosing
    // scope, which is where it is reported here.
    let d = fires(
        "<?php\nfunction f(): callable {\n    return function () use ($un) {\n        return 1;\n    };\n}\n",
        "un",
    );
    assert_eq!(d.line, 3, "the use clause's own line: {d:#?}");
}

#[test]
fn fires_once_per_read_site() {
    let d = diags("<?php\nfunction f(): int {\n    return $a + $a;\n}\n");
    assert_eq!(d.len(), 2, "two read sites, two findings: {d:#?}");
}

// Binding forms — each one a pinned silence.

#[test]
fn a_parameter_binds() {
    silent("<?php\nfunction f(int $x): int {\n    return $x;\n}\n");
}

#[test]
fn a_promoted_constructor_property_binds() {
    silent(
        "<?php\nclass C {\n    public function __construct(private int $x) {\n        echo $x;\n    }\n}\n",
    );
}

#[test]
fn a_variadic_parameter_binds() {
    silent("<?php\nfunction f(int ...$rest): array {\n    return $rest;\n}\n");
}

#[test]
fn a_by_ref_parameter_binds() {
    silent("<?php\nfunction f(array &$out): void {\n    $out[] = 1;\n}\n");
}

#[test]
fn a_plain_assignment_binds() {
    silent("<?php\nfunction f(): int {\n    $x = 1;\n    return $x;\n}\n");
}

#[test]
fn a_compound_assignment_binds() {
    // PHP itself warns (`$n .= 'x'` reads `$n` first), but an assignment target
    // anywhere in scope is this id's silence — ordering is `variable.maybe-undefined`'s
    // claim (issue #199).
    silent("<?php\nfunction f(): string {\n    $n .= 'x';\n    return $n;\n}\n");
}

#[test]
fn an_increment_binds() {
    silent("<?php\nfunction f(): int {\n    $c++;\n    return $c;\n}\n");
    silent("<?php\nfunction f(): int {\n    ++$d;\n    return $d;\n}\n");
}

#[test]
fn a_null_coalesce_assignment_binds() {
    silent("<?php\nfunction f(): int {\n    $x ??= 1;\n    return $x;\n}\n");
}

#[test]
fn an_offset_write_binds_its_base() {
    // php -r witness (8.5.9): `$arr['k'] = 1` auto-vivifies `$arr`, no warning.
    silent("<?php\nfunction f(): array {\n    $arr['k'] = 1;\n    return $arr;\n}\n");
    silent("<?php\nfunction f(): array {\n    $arr[] = 1;\n    return $arr;\n}\n");
}

#[test]
fn a_property_write_binds_its_base() {
    silent("<?php\nfunction f(): object {\n    $o->p = 1;\n    return $o;\n}\n");
}

#[test]
fn array_destructuring_binds_every_target() {
    silent("<?php\nfunction f(array $in): int {\n    [$a, $b] = $in;\n    return $a + $b;\n}\n");
}

#[test]
fn list_destructuring_binds_every_target() {
    silent(
        "<?php\nfunction f(array $in): int {\n    list($a, $b) = $in;\n    return $a + $b;\n}\n",
    );
}

#[test]
fn a_partial_list_binds_the_targets_it_writes() {
    // php -r witness (8.5.9): `[$a, $b] = [1]` warns "Undefined array key 1" (an
    // offset finding, not this one); `$b` IS bound, to null.
    silent("<?php\nfunction f(): void {\n    [$a, $b] = [1];\n    echo $a, $b;\n}\n");
}

#[test]
fn a_skipped_list_slot_does_not_disturb_its_neighbours() {
    silent("<?php\nfunction f(array $in): mixed {\n    [, $b] = $in;\n    return $b;\n}\n");
}

#[test]
fn nested_destructuring_binds_the_inner_targets() {
    silent("<?php\nfunction f(array $in): int {\n    [[$a], $b] = $in;\n    return $a + $b;\n}\n");
}

#[test]
fn keyed_destructuring_binds_its_values() {
    silent(
        "<?php\nfunction f(array $in): int {\n    ['a' => $a, 'b' => $b] = $in;\n    return $a + $b;\n}\n",
    );
}

#[test]
fn a_global_declaration_binds() {
    // php -r witness (8.5.9): `global $neverset;` returns null, no warning.
    silent("<?php\nfunction f(): mixed {\n    global $g;\n    return $g;\n}\n");
}

#[test]
fn a_static_declaration_binds() {
    silent("<?php\nfunction f(): mixed {\n    static $s;\n    return $s;\n}\n");
    silent("<?php\nfunction f(): int {\n    static $n = 0;\n    return $n;\n}\n");
}

#[test]
fn a_by_value_closure_use_binds_inside_the_closure() {
    silent(
        "<?php\nfunction f(int $v): callable {\n    return function () use ($v) {\n        return $v;\n    };\n}\n",
    );
}

#[test]
fn a_by_ref_closure_use_binds_inside_the_closure() {
    silent(
        "<?php\nfunction f(): callable {\n    $r = 1;\n    return function () use (&$r) {\n        return $r;\n    };\n}\n",
    );
}

#[test]
fn a_by_ref_closure_use_binds_in_the_enclosing_scope_too() {
    // php -r witness (8.5.9): `use (&$r2)` on an unbound name is SILENT; the clause
    // itself creates the binding, readable back afterwards.
    silent(
        "<?php\nfunction f(): mixed {\n    $c = function () use (&$r) {\n        $r = 5;\n    };\n    $c();\n    return $r;\n}\n",
    );
}

#[test]
fn a_catch_binding_binds() {
    silent(
        "<?php\nfunction f(): string {\n    try {\n        g();\n    } catch (RuntimeException $e) {\n        return $e->getMessage();\n    }\n    return '';\n}\nfunction g(): void {}\n",
    );
}

#[test]
fn a_foreach_value_binding_binds() {
    silent(
        "<?php\nfunction f(array $rows): void {\n    foreach ($rows as $v) {\n        echo $v;\n    }\n}\n",
    );
}

#[test]
fn a_foreach_key_binding_binds() {
    silent(
        "<?php\nfunction f(array $rows): void {\n    foreach ($rows as $k => $v) {\n        echo $k, $v;\n    }\n}\n",
    );
}

#[test]
fn a_foreach_by_ref_value_binding_binds() {
    silent(
        "<?php\nfunction f(array $rows): void {\n    foreach ($rows as &$v) {\n        $v = 1;\n    }\n    echo $v;\n}\n",
    );
}

#[test]
fn a_foreach_destructuring_binding_binds() {
    silent(
        "<?php\nfunction f(array $rows): void {\n    foreach ($rows as [$a, $b]) {\n        echo $a, $b;\n    }\n}\n",
    );
}

#[test]
fn a_reference_assignment_binds_both_sides() {
    // php -r witness (8.5.9): `$a = &$b;` binds `$b` as well as `$a`, silently.
    silent("<?php\nfunction f(): array {\n    $a = &$b;\n    $b = 9;\n    return [$a, $b];\n}\n");
}

// The out-parameter binding form (ADR-0077) — the checker-side subtraction.

#[test]
fn a_builtin_out_parameter_binds() {
    // php -r witness (8.5.9): `preg_match('/a/', 'a', $m)` binds `$m`; the catalog's
    // `out_params` row for `preg_match` position 2 says so.
    silent(
        "<?php\nfunction f(string $s): array {\n    preg_match('/a/', $s, $m);\n    return $m;\n}\n",
    );
}

#[test]
fn a_userland_out_parameter_binds() {
    // `fill($z)` on `function fill(&$out)` binds `$z`; here the cross-file index —
    // not the catalog — carries the `&$out` declaration.
    silent(
        "<?php\nfunction fill(mixed &$out): void {\n    $out = 42;\n}\nfunction f(): mixed {\n    fill($z);\n    return $z;\n}\n",
    );
}

#[test]
fn a_sort_style_out_parameter_binds() {
    silent("<?php\nfunction f(): array {\n    sort($items);\n    return $items;\n}\n");
}

#[test]
fn a_method_argument_binds_because_no_callee_can_be_named() {
    silent(
        "<?php\nfunction f(object $o): mixed {\n    $o->fill($z);\n    return $z;\n}\n",
    );
}

#[test]
fn a_static_call_argument_binds() {
    silent("<?php\nfunction f(): mixed {\n    C::fill($z);\n    return $z;\n}\n");
}

#[test]
fn a_dynamic_call_argument_binds() {
    silent("<?php\nfunction f(callable $c): mixed {\n    $c($z);\n    return $z;\n}\n");
}

#[test]
fn a_constructor_argument_binds() {
    silent("<?php\nfunction f(): mixed {\n    new C($z);\n    return $z;\n}\n");
}

#[test]
fn a_named_argument_binds() {
    silent("<?php\nfunction f(): mixed {\n    g(out: $z);\n    return $z;\n}\nfunction g(mixed $out): void {}\n");
}

#[test]
fn an_unresolvable_function_argument_binds() {
    // `arg_is_by_value` refuses for every uncertainty, and refusal is silence here.
    silent(
        "<?php\nfunction f(): mixed {\n    some_extension_fn($z);\n    return $z;\n}\n",
    );
}

#[test]
fn an_out_parameter_inside_an_error_control_guard_still_binds() {
    // `@proc_open($cmd, $spec, $pipes, …)` binds `$pipes` in PHP exactly as it would
    // without the `@`; the guard must withhold the argument occurrence from the read
    // list rather than deriving the binding from reads (that misfired on all three
    // `$pipes` lines).
    silent(
        "<?php\nfunction f(string $cmd, array $spec): string {\n    if (!$p = @proc_open($cmd, $spec, $pipes, null, null, [])) {\n        return '';\n    }\n    $info = stream_get_contents($pipes[1]);\n    fclose($pipes[1]);\n    fclose($pipes[2]);\n    return $info;\n}\n",
    );
}

#[test]
fn an_out_parameter_inside_an_isset_guard_still_binds() {
    silent(
        "<?php\nfunction f(string $p, string $s): array {\n    if (empty(preg_match($p, $s, $m))) {\n        return [];\n    }\n    return $m;\n}\n",
    );
}

#[test]
fn a_certified_by_value_builtin_argument_still_fires() {
    // Not a blanket amnesty for call arguments: `strlen`'s parameter is certified
    // by value, so the read stands.
    fires("<?php\nfunction f(): int {\n    return strlen($s);\n}\n", "s");
}

#[test]
fn a_by_value_userland_argument_still_fires() {
    fires(
        "<?php\nfunction g(string $s): void {}\nfunction f(): void {\n    g($missing);\n}\n",
        "missing",
    );
}

// Scope dams — each one silences the WHOLE scope.

#[test]
fn extract_dams_the_scope() {
    // php -r witness (8.5.9): `extract($d)` mints `$minted` from an array key.
    silent(
        "<?php\nfunction f(array $d): mixed {\n    extract($d);\n    return $minted;\n}\n",
    );
}

#[test]
fn compact_dams_the_scope() {
    // `compact` only READS names and answers an undefined one with its own warning
    // (`compact(): Undefined variable $nope`, witnessed 8.5.9) — it dams anyway,
    // matching `closure.unused-use`.
    silent("<?php\nfunction f(): mixed {\n    $a = compact('x');\n    return $whatever;\n}\n");
}

#[test]
fn get_defined_vars_dams_the_scope() {
    silent(
        "<?php\nfunction f(): mixed {\n    $a = get_defined_vars();\n    return $whatever;\n}\n",
    );
}

#[test]
fn a_variable_variable_write_dams_the_scope() {
    // php -r witness (8.5.9): `$n = 'dyn'; $$n = 'ok';` mints `$dyn`.
    silent(
        "<?php\nfunction f(): mixed {\n    $n = 'dyn';\n    $$n = 'ok';\n    return $dyn;\n}\n",
    );
}

#[test]
fn a_variable_variable_read_dams_the_scope() {
    silent("<?php\nfunction f(string $n): mixed {\n    echo $$n;\n    return $whatever;\n}\n");
}

#[test]
fn a_braced_indirect_variable_dams_the_scope() {
    silent(
        "<?php\nfunction f(string $n): mixed {\n    echo ${$n};\n    return $whatever;\n}\n",
    );
}

#[test]
fn eval_dams_the_scope() {
    silent("<?php\nfunction f(string $c): mixed {\n    eval($c);\n    return $minted;\n}\n");
}

#[test]
fn include_dams_the_scope() {
    // `include` splices names into the including scope, so the closed world ends
    // here regardless of whether the path resolves in-universe.
    silent("<?php\nfunction f(): mixed {\n    include 'partial.php';\n    return $fromPartial;\n}\n");
    silent("<?php\nfunction f(): mixed {\n    require __DIR__ . '/p.php';\n    return $fromPartial;\n}\n");
}

// Static/dynamic property spellings: which `$name` token is a local? `Class::$prop`'s
// `$prop` names a slot on the class, not a frame variable — missing that made the id
// fire on one of the commonest shapes in legacy PHP (caught by the guzzle fixture below).

#[test]
fn a_static_property_fetch_is_not_a_variable_read() {
    // Witnessed silent at 8.5.9; the guzzle shape, verbatim (tests/ClientTest.php).
    silent("<?php\nfunction f(object $c): void {\n    $c->get(Server::$url);\n}\n");
    silent("<?php\nfunction f(): string {\n    return Server::$url;\n}\n");
}

#[test]
fn late_static_self_and_parent_property_fetches_are_not_variable_reads() {
    for class in ["static", "self", "parent"] {
        silent(&format!(
            "<?php\nclass C extends B {{\n    public static function m(): string {{\n        return {class}::$url;\n    }}\n}}\n"
        ));
    }
}

#[test]
fn a_static_property_write_binds_nothing_and_reads_nothing() {
    // The class carries the state: witnessed, `Server::$url = 'set';` is silent.
    silent("<?php\nfunction f(): void {\n    Server::$url = 'set';\n}\n");
}

#[test]
fn a_static_property_fetch_still_reads_a_local_class_expression() {
    // `$obj::$url` — the PROPERTY token is not a local, but the class token is.
    fires("<?php\nfunction f(): string {\n    return $obj::$url;\n}\n", "obj");
}

#[test]
fn a_dynamic_static_property_name_reads_its_local() {
    // php -r witness (8.5.9): `Server::$$nope` warns `Undefined variable $nope` before
    // fataling on the empty property name — not a dam, since the indirection reaches
    // the class's static table where no LOCAL binding can be minted.
    fires("<?php\nfunction f(): string {\n    return Server::$$n;\n}\n", "n");
    fires("<?php\nfunction f(): string {\n    return Server::${$n};\n}\n", "n");
}

#[test]
fn a_bound_dynamic_static_property_name_is_silent() {
    silent("<?php\nfunction f(): string {\n    $n = 'url';\n    return Server::$$n;\n}\n");
}

#[test]
fn a_dynamic_instance_property_name_reads_its_local() {
    // php -r witness (8.5.9): `$o->$nope2` warns `Undefined variable $nope2`.
    fires("<?php\nfunction f(object $o): mixed {\n    return $o->$n;\n}\n", "n");
}

#[test]
fn a_plain_instance_property_name_is_not_a_variable() {
    silent("<?php\nfunction f(object $o): mixed {\n    return $o->inst;\n}\n");
    silent("<?php\nfunction f(object $o): mixed {\n    return $o?->inst;\n}\n");
}

#[test]
fn a_static_method_called_through_a_local_reads_that_local() {
    // `Server::$m()` is a METHOD call named by `$m` — the CST tells it apart from
    // the property fetch, and PHP warns on the local (witnessed).
    fires("<?php\nfunction f(): mixed {\n    return Server::$m();\n}\n", "m");
}

#[test]
fn a_class_constant_fetch_is_not_a_variable_read() {
    silent("<?php\nfunction f(): mixed {\n    return Server::K;\n}\n");
}

// Names the engine always binds.

#[test]
fn superglobals_never_report() {
    for name in
        ["_SERVER", "_GET", "_POST", "_FILES", "_COOKIE", "_SESSION", "_REQUEST", "_ENV"]
    {
        silent(&format!("<?php\nfunction f(): mixed {{\n    return ${name}['k'];\n}}\n"));
    }
}

#[test]
fn globals_never_reports() {
    silent("<?php\nfunction f(): mixed {\n    return $GLOBALS['top'];\n}\n");
}

#[test]
fn this_never_reports() {
    silent("<?php\nclass C {\n    public function m(): mixed {\n        return $this->p;\n    }\n}\n");
}

#[test]
fn http_response_header_never_reports() {
    // Minted by the HTTP stream wrappers into the requesting scope, with nothing in
    // the scope's own text to show for it.
    silent(
        "<?php\nfunction f(string $u): array {\n    file_get_contents($u);\n    return $http_response_header;\n}\n",
    );
}

// The guard trio (ADR-0078 §3): PHP legalizes these reads, so they are not this
// finding at all. Deferred entirely — no id, pending triage.

#[test]
fn isset_is_not_a_read() {
    // php -r witness (8.5.9): `isset($u)` on an unbound name is silent, answers false.
    silent("<?php\nfunction f(): bool {\n    return isset($u);\n}\n");
    silent("<?php\nfunction f(): bool {\n    return isset($u['k']);\n}\n");
}

#[test]
fn empty_is_not_a_read() {
    silent("<?php\nfunction f(): bool {\n    return empty($u);\n}\n");
    // In a condition too, where it lowers as `!$u` (#1079).
    silent("<?php\nfunction f(): int {\n    if (empty($u)) {\n        return 0;\n    }\n    return 1;\n}\n");
    silent("<?php\nfunction f(): int {\n    if (!empty($u)) {\n        return 0;\n    }\n    return 1;\n}\n");
}

#[test]
fn null_coalesce_is_not_a_read_on_its_left() {
    silent("<?php\nfunction f(): string {\n    return $u ?? 'dflt';\n}\n");
}

#[test]
fn null_coalesce_still_judges_its_right() {
    fires("<?php\nfunction f(mixed $u): mixed {\n    return $u ?? $fallback;\n}\n", "fallback");
}

#[test]
fn unset_is_neither_a_read_nor_a_binding() {
    // php -r witness (8.5.9): `unset($nope)` on an unbound name is silent, and must
    // not be mistaken for a binding either.
    silent("<?php\nfunction f(): int {\n    unset($nope);\n    return 1;\n}\n");
    fires("<?php\nfunction f(): mixed {\n    unset($a);\n    return $a;\n}\n", "a");
}

// The same-variable guarded conditional (`??` discharge idiom, ternary and `if`).
// Orchestrator ruling, 2026-08-08: a corpus site left `empty($page) ? 0 : ($page - 1)
// * $view` standing after a binding was commented out — the else arm runs only when
// `$page` is non-empty, hence bound, so the id's runtime claim is FALSE there.

#[test]
fn a_same_variable_empty_ternary_shields_the_arm_it_proves() {
    silent(
        "<?php\nfunction f(int $view): int {\n    $start = (empty($page)) ? 0 : ($page - 1) * $view;\n    return $start;\n}\n",
    );
}

#[test]
fn a_same_variable_isset_ternary_shields_the_arm_it_proves() {
    silent("<?php\nfunction f(): mixed {\n    return isset($x) ? $x : null;\n}\n");
    silent("<?php\nfunction f(): mixed {\n    return !isset($x) ? null : $x;\n}\n");
    silent("<?php\nfunction f(): mixed {\n    return !empty($x) ? $x : null;\n}\n");
}

#[test]
fn a_guarded_ternary_shields_only_the_name_it_tests() {
    // Firing control: the guard names `$other`, so `$page` is still judged. `$other` is
    // a parameter: over a never-bound `$other` the arm is dead (issue #1108).
    fires("<?php\nfunction f(?int $other): int {\n    return empty($other) ? 0 : $page;\n}\n", "page");
}

#[test]
fn a_same_variable_isset_if_shields_its_body() {
    // The statement spelling: each arm takes the side of the guard that reaches it.
    silent(
        "<?php\nfunction f(): mixed {\n    if (isset($x)) {\n        return $x;\n    }\n    return null;\n}\n",
    );
    silent(
        "<?php\nfunction f(): mixed {\n    if (empty($x)) {\n        return null;\n    } else {\n        return $x;\n    }\n}\n",
    );
}

#[test]
fn a_guarded_if_stops_shielding_after_its_body() {
    // A read outside the guarded subtree is still judged: the shield is containment,
    // not a scope-wide binding.
    let d = diags(
        "<?php\nfunction f(): mixed {\n    if (isset($x)) {\n        echo $x;\n    }\n    return $x;\n}\n",
    );
    assert_eq!(d.len(), 1, "only the read outside the guarded body: {d:#?}");
    assert_eq!(d[0].line, 6, "{d:#?}");
}

#[test]
fn a_guarded_if_shields_only_the_name_it_tests() {
    // `$other` (inside the guarded body, not the tested name) still fires where the body
    // can run, here with a `$y` the parameter binds; `$x` fires only outside — pinning
    // the shield's two dimensions: which name, which subtree. Over a never-bound `$x`
    // the body is dead, and `$other` in it is silent (issue #1108).
    let d = diags(
        "<?php\nfunction f(?int $y): mixed {\n    if (isset($x) || isset($y)) {\n        echo $other;\n    }\n    return $x;\n}\n",
    );
    assert_eq!(d.len(), 2, "{d:#?}");
    assert!(d.iter().any(|d| d.line == 4 && d.message.contains("$other")), "{d:#?}");
    assert!(d.iter().any(|d| d.line == 6 && d.message.contains("$x")), "{d:#?}");
}

#[test]
fn a_conjunction_guard_shields_the_names_it_tests() {
    // Issue #929 retires the old carve-out: the arms run only when the whole
    // conjunction held, so `isset($x)` in it is as good a test as a bare one. php -r
    // witness (8.5.9): silent, the condition is false on every run.
    silent("<?php\nfunction f(bool $c): mixed {\n    return isset($x) && $c ? $x : null;\n}\n");
    // The shield is still only for the name the conjunction tests, where the arm can run…
    fires(
        "<?php\nfunction f(bool $c, ?int $x): mixed {\n    return isset($x) && $c ? $other : null;\n}\n",
        "other",
    );
    // …and only on the side the conjunction proves it: the else arm runs when `$c`
    // alone was false, with `$x` unbound.
    fires(
        "<?php\nfunction f(bool $c): mixed {\n    return isset($x) && $c ? null : $x;\n}\n",
        "x",
    );
    fires(
        "<?php\nfunction f(bool $c): void {\n    if (isset($x) && $c) {\n    } else {\n        echo $x;\n    }\n}\n",
        "x",
    );
}

// Issue #1108: without a `goto`, an `if` or `?:` no longer shields its arms merely for
// testing the name; only the side the condition proves bound is silent. php -r witness
// (8.3), `$u` never bound: each `fires` shape warns, each `silent` one runs clean.

#[test]
fn a_guard_that_proves_nothing_on_its_side_does_not_shield_the_read() {
    for body in [
        "if (empty($u)) { echo $u; }",
        "if (!isset($u)) { echo $u; }",
        "if (isset($u)) { } else { echo $u; }",
        "if (!empty($u)) { } else { echo $u; }",
        "if (isset($u)) { } elseif ($c) { echo $u; }",
        "if (!isset($u, $v)) { echo $u; }",
        "echo !isset($u) ? $u : 0;",
        "echo empty($u) ? $u : 0;",
        "echo !isset($u) ? (isset($v) ? $v : $u) : 0;",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "u");
    }
}

#[test]
fn a_guard_still_shields_the_side_it_proves_bound() {
    for body in [
        "if (isset($u)) { echo $u; }",
        "if (!empty($u)) { echo $u; }",
        "if (isset($u, $v)) { echo $u, $v; }",
        "if (!isset($u)) { } elseif ($c) { echo $u; }",
        "echo isset($u) ? $u : 0;",
        "echo empty($u) ? 0 : $u;",
        "echo !empty($u) ? $u : 0;",
        "echo isset($u) ? (empty($u) ? $u : 1) : 0;",
    ] {
        silent(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"));
    }
    // A name bound anywhere in the scope is the maybe leg's, not this id's.
    silent("<?php\nfunction f(): void { if (!isset($u)) { $u = 1; } echo $u; }\n");
    silent("<?php\nfunction f(bool $c): void { if ($c) { $u = 1; } if (empty($u)) { echo $u; } }\n");
}

#[test]
fn an_arm_a_guard_on_a_never_bound_name_makes_dead_reads_nothing() {
    // Only the outcome that proves `$v` bound reaches the read, and nothing binds
    // `$v`, so the arm never runs: php -r witness (8.3), each runs clean.
    for body in [
        "if (isset($v)) { echo $u; }",
        "echo isset($v) ? $u : 1;",
        "if (!isset($u)) { if (isset($v)) { echo $u; } }",
        "if (!isset($u)) { echo isset($v) ? $u : 1; }",
        "if (empty($u)) { echo !empty($v) ? $u : 1; }",
        "echo empty($u) ? (isset($v) ? $u : 1) : 2;",
        "if (isset($v) && $c) { echo $u; }",
        "if (isset($v) || isset($w)) { echo $u; }",
    ] {
        silent(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"));
    }
    // A guard name the scope can bind leaves the arm reachable, and the read judged.
    for body in [
        "if (isset($v)) { echo $u; } $v = 1;",
        "echo isset($v) ? $u : 1; $v = 1;",
        "if (isset($v) || isset($w)) { echo $u; } $w = 1;",
        "if (isset($v) || $c) { echo $u; }",
        "if (isset($v)) { } else { echo $u; }",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "u");
    }
    // The arm's dead-ness is the sided rule's, so a `goto` stands it down too: these run
    // clean in PHP and report, as they did before #1108 — the boundary, not a goal.
    fires("<?php\nfunction f(): void { goto L; L: if (isset($v)) { echo $u; } }\n", "u");
    fires("<?php\nfunction f(): void { goto L; L: echo isset($v) ? $u : 1; }\n", "u");
}

#[test]
fn a_goto_in_the_scope_keeps_the_containment_shield() {
    // The sided rule stands down under a `goto`, so the containment stays: silence on
    // shapes PHP warns on, the cost the jump makes this pass pay.
    silent("<?php\nfunction f(): void { goto L; L: if (empty($u)) { echo $u; } }\n");
    silent("<?php\nfunction f(): void { goto L; L: echo empty($u) ? $u : 0; }\n");
    silent("<?php\nfunction f(): void { goto L; if (!isset($u)) { L: echo $u; } }\n");
}

// Issue #929: the guard's reach inside its own condition, after a terminating `if`, and
// through a disjunction. Every shape below runs clean in php -r (8.5.9), `$x` never bound.

#[test]
fn the_right_operand_of_a_short_circuit_is_shielded_by_the_names_the_left_tests() {
    silent("<?php\nfunction f(): void { if (isset($x) && $x > 1) {} }\n");
    silent("<?php\nfunction f(): void { print(isset($x) && $x > 1 ? 1 : 0); }\n");
    silent("<?php\nfunction f(): void { if (!isset($x) || $x > 1) {} }\n");
    silent("<?php\nfunction f(): void { !isset($x) || print($x); }\n");
    silent("<?php\nfunction f(): void { empty($x) || print($x); }\n");
    // The low-precedence spellings are the same operators.
    silent("<?php\nfunction f(): void { isset($x) and print($x); }\n");
    silent("<?php\nfunction f(): void { !isset($x) or print($x); }\n");
    // A longer chain keeps the shield for every later operand.
    silent("<?php\nfunction f(): void { if (isset($x) && $x > 1 && $x < 5 && $x !== 3) {} }\n");
    // A loop condition is a condition like any other.
    silent("<?php\nfunction f(): void { while (isset($x) && $x > 1) {} }\n");
}

#[test]
fn a_short_circuit_shield_names_only_what_the_left_tests() {
    // `$other` is judged where the right operand can run, and so is a read on the LEFT
    // of the operator, before any guard. `$x` is a parameter: over a never-bound `$x`
    // the right operand is dead (issue #1128).
    fires("<?php\nfunction f(?int $x): void { isset($x) && print($other); }\n", "other");
    fires("<?php\nfunction f(): void { print($x) && isset($x); }\n", "x");
    // Polarity: the right operand is shielded only where the left proves the name bound.
    // php -r witness (8.5.11): each of these warns, `$x` never bound.
    fires("<?php\nfunction f(): void { isset($x) || print($x); }\n", "x");
    fires("<?php\nfunction f(): void { !isset($x) && print($x); }\n", "x");
    fires("<?php\nfunction f(): void { empty($x) && print($x); }\n", "x");
    fires("<?php\nfunction f(): void { !empty($x) || print($x); }\n", "x");
    // Outside the operator the name is judged again.
    let d = diags("<?php\nfunction f(): void {\n    isset($x) && print($x);\n    echo $x;\n}\n");
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].line, 4, "{d:#?}");
}

#[test]
fn a_terminating_if_shields_the_statements_after_it() {
    silent("<?php\nfunction f(): void { if (!isset($x)) { return; } print($x); }\n");
    silent("<?php\nfunction f(): void { if (empty($x)) return; print($x); }\n");
    silent("<?php\nfunction f(): void { if (!isset($x)) { throw new Exception(); } print($x); echo $x; }\n");
    silent("<?php\nfunction f(): void { if (!isset($x)): return; endif; print($x); }\n");
    // Inside a nested list the shield reaches the rest of THAT list, and the guard's own
    // disjunction counts when every disjunct proves a name bound on its false side.
    silent(
        "<?php\nfunction f(bool $c): void { if ($c) { if (!isset($x) || !isset($y)) { return; } print($x); } }\n",
    );
    // A conjunction is false when either conjunct is, so the name is dead only while
    // both are never bound.
    silent(
        "<?php\nfunction f(): void { if (!isset($x) && !isset($y)) { return; } print($x); }\n",
    );
    // An offset chain proves its root.
    silent("<?php\nfunction f(): void { if (!isset($x['a'])) { return; } print($x); }\n");
    // A loop body is a statement list too: `continue` ends the iteration.
    silent("<?php\nfunction f(array $a): void { foreach ($a as $v) { if (!isset($x)) { continue; } print($x); } }\n");
}

#[test]
fn a_terminating_if_stops_shielding_where_its_list_ends() {
    // Firing controls: the shield is the *following* statements of the *same* list.
    // Nothing terminates, so the read after the guard is reachable with `$x` unbound.
    fires("<?php\nfunction f(): void { if (isset($x)) {} echo $x; }\n", "x");
    fires("<?php\nfunction f(): void { if (!isset($x)) { echo 1; } echo $x; }\n", "x");
    // The successor is reached by the condition coming out FALSE, and a false `isset`
    // proves nothing about the binding. php -r witness (8.5.11): both warn.
    fires("<?php\nfunction f(): mixed { if (isset($x)) { return 1; } return $x; }\n", "x");
    fires("<?php\nfunction f(): void { if (!empty($x)) { return; } print($x); }\n", "x");
    // Neither does a false conjunction: `$c` alone can be what came out false.
    fires(
        "<?php\nfunction f(bool $c): void { if (!isset($x) && $c) { return; } print($x); }\n",
        "x",
    );
    fires(
        "<?php\nfunction f(int $y): void { if (!isset($x) && !isset($y)) { return; } print($x); }\n",
        "x",
    );
    // An `else` or `elseif` makes the successor reachable another way.
    fires(
        "<?php\nfunction f(): void { if (!isset($x)) { return; } else { echo 1; } echo $x; }\n",
        "x",
    );
    fires(
        "<?php\nfunction f(bool $c): void { if (!isset($x)) { return; } elseif ($c) { echo 1; } echo $x; }\n",
        "x",
    );
    // A `try` that falls through is no terminator (issue #943); one whose block
    // returns under a falling `finally` is, and shields the read after it.
    fires(
        "<?php\nfunction f(): void { if (!isset($x)) { try { echo 1; } finally {} } echo $x; }\n",
        "x",
    );
    silent(
        "<?php\nfunction f(): void { if (!isset($x)) { try { return; } finally {} } echo $x; }\n",
    );
    // The guard names another variable.
    fires("<?php\nfunction f(): void { if (!isset($y)) { return; } echo $x; }\n", "x");
    // The shield does not climb out of the list the guard sits in.
    fires(
        "<?php\nfunction f(bool $c): void { if ($c) { if (!isset($x)) { return; } } echo $x; }\n",
        "x",
    );
    // …nor reach back before it.
    let d = diags("<?php\nfunction f(): void {\n    echo $x;\n    if (!isset($x)) { return; }\n}\n");
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].line, 3, "{d:#?}");
}

#[test]
fn a_disjunction_of_guards_shields_its_body_while_every_name_is_never_bound() {
    silent("<?php\nfunction f(): void { if (isset($x) || isset($y)) { echo $x; } }\n");
    silent("<?php\nfunction f(): void { if (isset($y) || isset($x)) { echo $x; } }\n");
    silent("<?php\nfunction f(): void { if (isset($x) or isset($y)) { echo $x; } }\n");
    silent("<?php\nfunction f(): void { print(isset($x) || !empty($y) ? $x : 0); }\n");
    // A conjunct inside a disjunct contributes its names too.
    silent("<?php\nfunction f(): void { if (isset($x) || (isset($y) && isset($z))) { echo $x; } }\n");
}

#[test]
fn a_disjunction_guard_fires_when_another_disjunct_can_hold() {
    // `$y` is bound, so the body runs with `$x` unbound whenever `isset($y)` holds.
    fires(
        "<?php\nfunction f(int $y): void { if (isset($x) || isset($y)) { echo $x; } }\n",
        "x",
    );
    fires(
        "<?php\nfunction f(int $y): void { if (isset($y) || isset($x)) { echo $x; } }\n",
        "x",
    );
    // The false side of a disjunction proves nothing: it is reached with `$x` unbound.
    fires(
        "<?php\nfunction f(): void { if (isset($x) || isset($y)) {} else { echo $x; } }\n",
        "x",
    );
    // `empty($y)` is TRUE for an unbound `$y`, so that disjunct holds on its own.
    fires("<?php\nfunction f(): void { print(isset($x) || empty($y) ? $x : 0); }\n", "x");
    // A disjunct that tests no name can hold on its own: the disjunction guards nothing.
    fires("<?php\nfunction f(int $y): void { if (isset($x) || $y > 0) { echo $x; } }\n", "x");
    fires("<?php\nfunction f(): void { if (isset($x) || rand()) { echo $x; } }\n", "x");
    // A name some path binds still counts as bound for the disjunction.
    fires(
        "<?php\nfunction f(bool $c): void { if ($c) { $y = 1; } if (isset($x) || isset($y)) { echo $x; } }\n",
        "x",
    );
}

#[test]
fn a_disjunction_name_a_callee_or_php_can_bind_counts_as_bound() {
    // `bound` omits what a function call binds by reference through an argument, and the
    // names PHP supplies, and either can make a disjunct hold. php -r witness (8.5.11):
    // each of these warns on `$x`.
    for body in [
        "preg_match('/a/', 'a', $y); if (isset($x) || isset($y)) { echo $x; }",
        "preg_match('/a/', 'a', $y); if (!isset($x) && !isset($y)) { return; } echo $x;",
        "preg_match('/a/', 'a', $y); if (!isset($x) && !isset($y)) { } else { echo $x; }",
        "parse_str('a=1', $y); if (!isset($x) && !isset($y['a'])) { return; } echo $x;",
        "if (isset($x) || isset($_SERVER['argv'])) { echo $x; }",
        "if (!isset($x) && !isset($_SERVER['argv'])) { return; } echo $x;",
        "if (isset($x) || isset($GLOBALS['argv'])) { echo $x; }",
        "echo isset($x) || isset($_SERVER['argv']) ? $x : null;",
        "(isset($x) || isset($_SERVER['argv'])) && print($x);",
    ] {
        fires(&format!("<?php\nfunction f(): void {{ {body} }}\n"), "x");
    }
    // A dim-rooted argument is no out-parameter candidate, so its own read of `$y` still
    // reports (as on the base); the guarded `$x` must report beside it.
    let d = diags(
        "<?php\nfunction f(): void { preg_match('/a/', 'a', $y['k']); if (isset($x) || isset($y)) { echo $x; } }\n",
    );
    assert!(d.iter().any(|d| d.message.contains("$x")), "{d:#?}");
    fires(
        "<?php\nclass K { public int $p = 1; function f(): void { if (isset($x) || isset($this->p)) { echo $x; } } }\n",
        "x",
    );
    // Control: with no callee in sight the same shapes are dead code.
    silent("<?php\nfunction f(): void { preg_match('/a/', 'a', $m); if (isset($x) || isset($y)) { echo $x; } }\n");
}

#[test]
fn a_read_under_several_disjunctions_is_discharged_by_any_one_of_them() {
    // The second disjunction alone proves the body dead: `$x` and `$w` are never bound,
    // so `isset($x) || isset($w)` is false and the conjunction with it.
    silent(
        "<?php\nfunction f(): void { if ((isset($x) || isset($_SERVER['argv'])) && (isset($x) || isset($w))) { echo $x; } }\n",
    );
}

#[test]
fn a_goto_in_the_scope_stands_the_outcome_rules_down() {
    // A forward `goto` lands after a guard, or inside an arm, without evaluating its
    // condition, so "only this outcome reaches here" does not hold. php -r witness
    // (8.5.11): each warns.
    for body in [
        "goto L; if (!isset($x)) { return; } L: echo $x;",
        "if ($c) { goto L; } if (!isset($x)) { return; } L: echo $x;",
        "goto L; if (isset($x) && $c) { L: echo $x; }",
        "goto L; if (!isset($x) || $c) { } else { L: echo $x; }",
        "goto L; if (!isset($x)) { return; } if (true) { L: echo $x; }",
        "L: if ($c) { echo $x; } if (!isset($x)) { return; } if ($c) { goto L; }",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "x");
    }
    // The right operand is reached only through the left, whatever jumps elsewhere.
    silent("<?php\nfunction f(): void { goto L; L: !isset($x) || print($x); }\n");
}

// Issue #1120: an `elseif` body is reached by its own condition coming out true, on top
// of every earlier condition coming out false. php -r witness (8.6), `$u`, `$a`, `$b`
// and `$v` never bound, `f` called with both values of `$c`: each `silent` shape runs
// clean, each `fires` shape warns.

#[test]
fn an_elseif_body_takes_the_side_its_own_condition_proves() {
    for body in [
        "if ($c) {} elseif (isset($u)) { echo $u; }",
        "if ($c) {} elseif (isset($u) && $u) { echo $u; }",
        "if ($c): elseif (isset($u)): echo $u; endif;",
        // Later clauses accumulate the false side of every earlier condition.
        "if ($c) {} elseif (!isset($u)) {} elseif (true) { echo $u; }",
        "if (isset($a)) {} elseif (!isset($b)) {} else { echo $b; }",
        "if (!isset($a)) {} elseif (!isset($b)) {} else { echo $a, $b; }",
        // A dead `elseif` arm, as a dead `if` arm (issue #1108).
        "if ($c) {} elseif (isset($v)) { echo $u; }",
    ] {
        silent(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"));
    }
    for (body, name) in [
        ("if ($c) {} elseif (!isset($u)) { echo $u; }", "u"),
        ("if ($c) {} elseif (isset($u)) {} else { echo $u; }", "u"),
        ("if ($c) {} elseif (isset($u)) {} elseif (!$c) { echo $u; }", "u"),
        ("if ($c) {} elseif (isset($u)) { echo 1; } echo $u;", "u"),
        // A false `isset` proves nothing, for an `else` as for an `elseif`.
        ("if (isset($a)) {} elseif (isset($b)) {} else { echo $a; }", "a"),
        ("if (isset($a)) {} elseif (isset($b)) {} else { echo $b; }", "b"),
        // A guard name some statement binds leaves the arm reachable.
        ("foreach ([1, 2] as $_) { if ($c) {} elseif (isset($v)) { echo $u; } $v = 1; }", "u"),
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), name);
    }
    // Under a `goto` the sided rule stands down for the `elseif` too: the first shape
    // runs clean in PHP and reports, as before (the boundary, not a goal); the second
    // jumps into the arm and warns.
    for body in [
        "goto L; L: if ($c) {} elseif (isset($u)) { echo $u; }",
        "goto L; if ($c) {} elseif (isset($u)) { L: echo $u; }",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "u");
    }
}

// Issue #1128: the guard spellings and positions the sided rule missed. php -r witness
// (8.6), names never bound unless a statement binds them: each `silent` shape runs
// clean, each `fires` shape warns.

#[test]
fn a_guard_compared_with_a_boolean_literal_is_the_guard_itself() {
    for body in [
        "if (isset($u) === true) { echo $u; }",
        "if (isset($u) !== false) { echo $u; }",
        "if (isset($u) == true) { echo $u; }",
        "if (isset($u) != false) { echo $u; }",
        "if (isset($u) <> false) { echo $u; }",
        "if (isset($u) === TRUE) { echo $u; }",
        "if (true === isset($u)) { echo $u; }",
        "if (false == isset($u)) { } else { echo $u; }",
        "if (isset($u) === false) { } else { echo $u; }",
        "if (empty($u) === false) { echo $u; }",
        "if (!isset($u) === false) { echo $u; }",
        "if ((isset($u) && $c) === true) { echo $u; }",
        "echo isset($u) === true ? $u : 0;",
        "isset($u) === true && print($u);",
        "if (isset($u) === false) { return; } echo $u;",
        // The dead-arm rule reads through the comparison too.
        "if (isset($v) === true) { echo $u; }",
    ] {
        silent(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"));
    }
    for body in [
        "if (isset($u) === false) { echo $u; }",
        "if (isset($u) !== true) { echo $u; }",
        "if (isset($u) == false) { echo $u; }",
        "if (isset($u) === true) { } else { echo $u; }",
        "if (empty($u) === true) { echo $u; }",
        "if ((isset($u) || $c) === true) { echo $u; }",
        "if (isset($u) === true) { return; } echo $u;",
        "foreach ([1, 2] as $_) { if (isset($v) === true) { echo $u; } $v = 1; }",
        "goto L; if (isset($u) === true) { L: echo $u; }",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "u");
    }
}

#[test]
fn the_right_operand_a_guard_on_a_never_bound_name_makes_dead_reads_nothing() {
    for body in [
        "isset($v) && print($u);",
        "isset($v) and print($u);",
        "!isset($v) || print($u);",
        "!isset($v) or print($u);",
        "empty($v) || print($u);",
        "$r = isset($v) && $u; var_dump($r);",
        "if ($c && isset($v) && $u) {}",
        "(isset($v) || isset($w)) && print($u);",
        // A jump cannot land inside an expression, so a `goto` leaves the rule standing.
        "goto L; L: isset($v) && print($u);",
    ] {
        silent(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"));
    }
    for body in [
        // The other side of the guard reaches the operand.
        "isset($v) || print($u);",
        "!isset($v) && print($u);",
        "(isset($v) || $c) && print($u);",
        // A read outside the operand, or in the `else` the conjunction reaches.
        "isset($v) && print($u); echo $u;",
        "if (isset($v) && $u) {} else { echo $u; }",
        // A binding elsewhere in the scope, by assignment or through a by-ref argument,
        // makes the guard satisfiable: on the second iteration PHP warns.
        "foreach ([1, 2] as $_) { isset($v) && print($u); preg_match('/a/', 'a', $v); }",
        "foreach ([1, 2] as $_) { (isset($v) && print($u)) || preg_match('/a/', 'a', $v); }",
    ] {
        fires(&format!("<?php\nfunction f(bool $c): void {{ {body} }}\n"), "u");
    }
    // A by-ref write inside the dead operand still counts as a binding: PHP runs this
    // clean and it reports, as before (the boundary, not a goal).
    fires(
        "<?php\nfunction f(): void { isset($v) && preg_match('/a/', 'a', $v) && print($u); }\n",
        "u",
    );
}

#[test]
fn an_isset_of_http_response_header_is_judged_as_any_engine_name() {
    // PHP mints `$http_response_header` in the frame that ran an HTTP stream read, and
    // code runs in the frame with no call node in sight: a pipe into a first-class
    // callable, a string or a variable, a `new` in a parameter default. The guard is
    // therefore never read as dead (issue #1128, review of #1203). php -n witness (8.6),
    // a local HTTP server answering: each warns on `$u`.
    let read = "if (isset($http_response_header)) { echo $u; }";
    for (params, before) in [
        ("", "$r = 'http://127.0.0.1:8765/' |> file_get_contents(...);"),
        ("", "$r = 'http://127.0.0.1:8765/' |> 'file_get_contents';"),
        ("string $fn", "$r = 'http://127.0.0.1:8765/' |> $fn;"),
        ("SplFileObject $o = new SplFileObject('http://127.0.0.1:8765/')", ""),
        ("", "file_get_contents('http://127.0.0.1:8765/');"),
    ] {
        fires(&format!("<?php\nfunction f({params}): void {{ {before} {read} }}\n"), "u");
    }
}

#[test]
fn the_guards_left_open_still_report() {
    // ADR-0078's left-open list (issue #1128): each runs clean in PHP 8.6 and reports.
    for body in [
        // A name bound only inside the arm its own guard makes dead.
        "if (isset($v)) { $v = 1; echo $u; }",
        // A static property's guard proves nothing about a local, and the arm runs
        // whenever the property is non-null.
        "if (isset(K::$q)) { echo $u; }",
        // A boolean-valued ternary is not a comparison spelling.
        "if (isset($u) ? true : false) { echo $u; }",
        // `$http_response_header` counts as possibly bound in every scope.
        "if (isset($http_response_header)) { echo $u; }",
        "isset($http_response_header) && print($u);",
    ] {
        let class = "class K { public static $q = null; }";
        fires(&format!("<?php\n{class}\nfunction f(): void {{ {body} }}\n"), "u");
    }
}

#[test]
fn error_control_is_not_a_read() {
    // php -r witness (8.5.9): `@$nope2` suppresses the warning entirely; the author
    // silenced it in the source, so reporting it would be crying wolf.
    silent("<?php\nfunction f(): mixed {\n    return @$nope2;\n}\n");
}

// The `variable.maybe-undefined` boundary (ADR-0081, issue #267): everything
// ordering- or path-sensitive is silence HERE by construction, reported instead by
// the sibling id (`tests/it/variable_maybe_undefined.rs`).

#[test]
fn a_read_before_its_only_assignment_is_silence() {
    // PHP warns, and so does Steins, under `variable.maybe-undefined` at the
    // `strict` floor — proving the read comes FIRST is a path claim, not a claim
    // about the scope's text, so it is never this id's.
    silent("<?php\nfunction f(): int {\n    $y = $x;\n    $x = 1;\n    return $y;\n}\n");
}

#[test]
fn a_binding_on_only_some_paths_is_silence() {
    // Sibling-id shape (path-conditional binding), never this one's.
    silent(
        "<?php\nfunction f(bool $c): int {\n    if ($c) {\n        $x = 1;\n    }\n    return $x;\n}\n",
    );
}

#[test]
fn a_binding_in_a_dead_branch_is_still_a_binding() {
    // Ordering-blindness cuts both ways: the finding never depends on a path claim.
    silent(
        "<?php\nfunction f(): int {\n    if (false) {\n        $x = 1;\n    }\n    return $x;\n}\n",
    );
}

// Scopes that report nothing at all.

#[test]
fn an_arrow_function_body_captures_instead_of_reading() {
    // php -r witness (8.5.9): silent — arrow functions auto-capture every free
    // variable from the enclosing scope.
    silent("<?php\nfunction f(): int {\n    $x = 3;\n    $g = fn () => $x + 1;\n    return $g();\n}\n");
}

#[test]
fn an_arrow_function_body_is_silent_even_on_a_name_nothing_binds() {
    // Capture is derived from the body, so an arrow scope cannot prove a name
    // unbound in its own frame; the enclosing scope's question is issue #199's.
    silent("<?php\nfunction f(): callable {\n    return fn () => $nope;\n}\n");
}

#[test]
fn a_nested_arrow_function_does_not_leak_reads_outward() {
    silent("<?php\nfunction f(): callable {\n    return fn () => $nope;\n}\n");
}

#[test]
fn the_top_level_script_scope_never_reports() {
    // `include` splices the including scope's whole symbol table into the included
    // file's top level (the template-partial idiom), so a file's own text can never
    // prove a top-level name unbound.
    silent("<?php\necho $title;\n");
}

#[test]
fn a_function_in_a_file_with_a_top_level_read_still_reports() {
    let d = diags("<?php\necho $title;\nfunction f(): int {\n    return $count;\n}\n");
    assert_eq!(d.len(), 1, "only the function scope judges: {d:#?}");
    assert_eq!(d[0].line, 4, "{d:#?}");
}

#[test]
fn a_nested_closure_mention_does_not_bind_the_outer_scope() {
    // The inner closure has its own frame; `$x = 1` inside it binds nothing outside.
    fires(
        "<?php\nfunction f(): mixed {\n    $c = function (): void {\n        $x = 1;\n    };\n    $c();\n    return $x;\n}\n",
        "x",
    );
}

// The `warning-handler` gate (ADR-0049 §7) — both postures.

#[test]
fn warning_handler_null_silences() {
    let tree = SourceTree::parse("<?php\nfunction f(): int {\n    return $count;\n}\n");
    let d: Vec<Diagnostic> = check_full(&tree, "test.php", &mut NoFold, false)
        .into_iter()
        .filter(|d| d.id == VARIABLE_UNDEFINED_ID)
        .collect();
    assert!(d.is_empty(), "\"null\" posture silences the warning-grade finding: {d:#?}");
}

#[test]
fn warning_handler_abort_emits() {
    let tree = SourceTree::parse("<?php\nfunction f(): int {\n    return $count;\n}\n");
    let d: Vec<Diagnostic> = check_full(&tree, "test.php", &mut NoFold, true)
        .into_iter()
        .filter(|d| d.id == VARIABLE_UNDEFINED_ID)
        .collect();
    assert_eq!(d.len(), 1, "the default \"abort\" posture emits: {d:#?}");
}
