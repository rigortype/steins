//! ADR-0088 §5 (issue #433): a `default`-less `match` whose arms do not cover
//! the subject's **Verified** domain throws `\UnhandledMatchError` at runtime,
//! and that throw is a direct-origin `throw.undeclared` contribution — no new
//! id, the existing envelope-escape machinery (ADR-0040/0007) asked one more
//! question about one more origin kind.
//!
//! The gate is the whole point: `UnhandledMatchError` extends `Error`, which
//! ADR-0007 keeps unchecked by default (the proof layer's prey, not envelope
//! bookkeeping), and every other `Error`/`LogicException` throw still gets that
//! answer unconditionally (see `throws.rs`'s checked-accounting section). This
//! ONE class is checked, but only where the dataflow walk itself proved the
//! no-match path's residue is a real, narrowed, non-empty leftover — the exact
//! chain-level evidence rule `#428`'s sentinel (`never_sentinel.rs`) already
//! reads off `Store::contract_narrowed`/`Store::contract_emptied` for the
//! opposite verdict. An unproven residue (an untouched lane, an opaque/
//! unstructured `match`, a `switch`'s always-over-approximate one) stays
//! silent, never a finding — ADR-0002's zero-false-positive floor.
//!
//! Enum subjects are where this pays off in practice (ADR-0088 §5's own
//! framing), which is why every fixture below uses one: it is the one place a
//! literal-value `match`'s arm-wise subtraction can actually prove a `Base`-typed
//! domain empty (an enum case dies exactly, where a scalar literal never
//! subsumes a whole scalar base — see the layered-row fixture's comment for
//! why that asymmetry is what makes the docblock fixture land where it does).

use steins_infer::{Diagnostic, Facet, Origin, THROW_UNDECLARED_ID, check};
use steins_syntax::SourceTree;

fn undeclared(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "test.php").into_iter().filter(|d| d.id == THROW_UNDECLARED_ID).collect()
}

const SUIT: &str = "enum Suit { case Hearts; case Spades; case Clubs; }";

// ---------------------------------------------------------------------------
// The core verdict: missing a case reports, covering every case is silent
// ---------------------------------------------------------------------------

#[test]
fn a_default_less_enum_match_missing_a_case_reports_direct() {
    let src = format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(Suit $s): int {{\n\
         \treturn match ($s) {{\n\
         \t\tSuit::Hearts => 1,\n\
         \t\tSuit::Spades => 2,\n\
         \t}};\n}}\n"
    );
    let ds = undeclared(&src);
    assert_eq!(ds.len(), 1, "got: {ds:#?}");
    assert_eq!(
        ds[0].message,
        "UnhandledMatchError can escape f() but is not declared (@throws RuntimeException) — proven escape"
    );
    assert_eq!(ds[0].facet, Some(Facet::Origin(Origin::Direct)));
}

#[test]
fn a_default_less_enum_match_covering_every_case_is_silent() {
    // ADR-0088 §5's own framing: this is the shape that breaks loudest if the
    // gate is wrong — the idiomatic exhaustive enum `match` has no `default`.
    let src = format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(Suit $s): int {{\n\
         \treturn match ($s) {{\n\
         \t\tSuit::Hearts => 1,\n\
         \t\tSuit::Spades => 2,\n\
         \t\tSuit::Clubs => 3,\n\
         \t}};\n}}\n"
    );
    assert_eq!(undeclared(&src), Vec::new(), "every case covered — the construct cannot throw");
}

#[test]
fn a_default_less_native_union_match_covering_every_alternative_is_silent() {
    // The native-union form of the "covers it" fixture: `?Suit` is a genuine
    // multi-alternative Verified union (not one enum's own case set), and
    // `null` plus every case is the whole thing.
    let src = format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(?Suit $s): int {{\n\
         \treturn match ($s) {{\n\
         \t\tnull => 0,\n\
         \t\tSuit::Hearts => 1,\n\
         \t\tSuit::Spades => 2,\n\
         \t\tSuit::Clubs => 3,\n\
         \t}};\n}}\n"
    );
    assert_eq!(undeclared(&src), Vec::new(), "null plus every case exhausts ?Suit");
}

// ---------------------------------------------------------------------------
// Propagation and damming — exactly like any other throw (ADR-0040)
// ---------------------------------------------------------------------------

#[test]
fn the_contribution_propagates_to_an_undammed_caller() {
    let src = format!(
        "<?php\n{SUIT}\n\
         /** @throws \\RuntimeException */\n\
         function inner(Suit $s): int {{ return match ($s) {{ Suit::Hearts => 1, Suit::Spades => 2, }}; }}\n\
         /** @throws \\RuntimeException */\n\
         function outer(Suit $s): int {{ return inner($s); }}\n"
    );
    let ds = undeclared(&src);
    assert_eq!(ds.len(), 2, "got: {ds:#?}");
    let by_origin: std::collections::HashSet<_> = ds.iter().map(|d| d.facet).collect();
    assert!(by_origin.contains(&Some(Facet::Origin(Origin::Direct))), "inner()'s own contribution");
    assert!(by_origin.contains(&Some(Facet::Origin(Origin::Propagated))), "outer() inherits it up the call edge");
}

/// A `match` in a `try` block with `catch` clause `catch_class`.
fn wrapped(catch_class: &str) -> String {
    format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(Suit $s): int {{\n\
         \ttry {{\n\
         \t\treturn match ($s) {{ Suit::Hearts => 1, Suit::Spades => 2, }};\n\
         \t}} catch (\\{catch_class} $e) {{\n\
         \t\treturn 0;\n\
         \t}}\n}}\n"
    )
}

#[test]
fn a_try_catch_wrapper_dams_the_contribution() {
    // Witnessed on 8.5.11: `f(Suit::Clubs)` returns 0 under this catch.
    let src = wrapped("UnhandledMatchError");
    assert_eq!(undeclared(&src), Vec::new(), "the catch absorbs the UnhandledMatchError");
}

#[test]
fn a_catch_of_another_class_does_not_dam_it() {
    // Witnessed on 8.5.11: `f(Suit::Clubs)` lets the `UnhandledMatchError` escape
    // past a `catch (RuntimeException)`. The block was not walked before issue
    // #943, so the match was never judged and this was silent.
    let ds = undeclared(&wrapped("RuntimeException"));
    assert_eq!(ds.len(), 1, "got: {ds:#?}");
    assert_eq!(ds[0].facet, Some(Facet::Origin(Origin::Direct)));
}

// ---------------------------------------------------------------------------
// A `default` arm silences the id regardless of coverage
// ---------------------------------------------------------------------------

#[test]
fn a_default_arm_stays_silent_even_missing_two_cases() {
    let src = format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(Suit $s): int {{\n\
         \treturn match ($s) {{\n\
         \t\tSuit::Hearts => 1,\n\
         \t\tdefault => 0,\n\
         \t}};\n}}\n"
    );
    assert_eq!(undeclared(&src), Vec::new(), "a default arm can never leave \\UnhandledMatchError reachable");
}

// ---------------------------------------------------------------------------
// The Verified grade: a docblock refinement suppresses nothing
// ---------------------------------------------------------------------------

#[test]
fn a_docblock_refinement_narrower_than_native_does_not_suppress_the_throw() {
    // ADR-0088's own layered worked-example row: `int` native, `@param 1|2`
    // docblock. The arms exhaust the DOCBLOCK's claim exactly, and the engine
    // enforces only `int` at the call boundary — a value like `3` genuinely
    // reaches the `match` at runtime, so the throw is real and must not be
    // suppressed by believing the docblock. (The asymmetry that makes this
    // land: `subtract_contract_lane` drops an emptied lane to *absent* rather
    // than *kept-empty* the moment any surviving arm is `Asserted` — so
    // `contract_emptied` never reads "the docblock's claim died" as "the
    // Verified domain died".)
    let src = "<?php\n\
        /**\n * @param 1|2 $x\n * @throws \\RuntimeException\n */\n\
        function f(int $x): int {\n\
        \treturn match ($x) {\n\
        \t\t1 => 10,\n\
        \t\t2 => 20,\n\
        \t};\n}\n";
    let ds = undeclared(src);
    assert_eq!(ds.len(), 1, "believing the docblock's 1|2 is exactly the mistake this finding surfaces");
    assert_eq!(ds[0].facet, Some(Facet::Origin(Origin::Direct)));
}

#[test]
fn a_native_arm_the_docblock_omits_keeps_the_throw_after_every_case_is_covered() {
    // PHP: `f(new Guest())` throws `\UnhandledMatchError` from both bodies. The enum arm
    // is `Verified` and expands to its cases, which keep the record of the omitted
    // `Guest` (issue #1289), so covering them all exhausts the docblock alone.
    for body in [
        "match ($s) { Suit::Hearts => 1, Suit::Spades => 2, Suit::Clubs => 3 }",
        "match (true) { $s instanceof Suit => 1 }",
    ] {
        let f = |doc: &str, native: &str| {
            undeclared(&format!(
                "<?php\n{SUIT}\nfinal class Guest {{}}\n\
                 /**\n{doc} * @throws \\RuntimeException\n */\n\
                 function f({native} $s): int {{ return {body}; }}\n"
            ))
        };
        assert_eq!(f(" * @param Suit $s\n", "Suit|Guest").len(), 1, "{body}");
        assert_eq!(f("", "Suit"), Vec::new(), "{body}");
    }
}

// ---------------------------------------------------------------------------
// A lane that never narrowed is ignorance, not evidence (ADR-0088 §4's rule,
// read here for the opposite verdict)
// ---------------------------------------------------------------------------

#[test]
fn an_untyped_subject_that_cannot_narrow_at_all_stays_silent() {
    // No native type and no `@param`: `Store::contract` is never seeded for
    // `$x`, so `contract_narrowed` can never read `true` — ignorance, and the
    // safe direction is silence, not a claimed exhaustion failure.
    let src = "<?php\n/** @throws \\RuntimeException */\nfunction f($x): int {\n\
        \treturn match ($x) {\n\
        \t\t'a' => 1,\n\
        \t\t1 => 2,\n\
        \t};\n}\n";
    assert_eq!(undeclared(src), Vec::new());
}

#[test]
fn switch_never_contributes_this_id_regardless_of_its_residue() {
    // `switch`'s residue is an over-approximation the codebase already refuses
    // to read as coverage evidence (`subtract_no_match_path`'s own doc); this
    // gate does not even ask the question for `loose` — `switch` cannot raise
    // `\UnhandledMatchError` at all, `default`-less or not.
    let src = format!(
        "<?php\n{SUIT}\n/** @throws \\RuntimeException */\nfunction f(Suit $s): void {{\n\
         \tswitch ($s) {{\n\
         \t\tcase Suit::Hearts: echo 1; break;\n\
         \t\tcase Suit::Spades: echo 2; break;\n\
         \t}}\n}}\n"
    );
    assert_eq!(undeclared(&src), Vec::new());
}

// ---------------------------------------------------------------------------
// An arm the subtraction cannot model voids the verdict, whatever an earlier
// guard narrowed (the mark is that guard's evidence, not this construct's)
// ---------------------------------------------------------------------------

/// A `@throws \RuntimeException` function over `$s: <ty>` running `<body>`.
fn suit_fn(ty: &str, body: &str) -> String {
    format!(
        "<?php\n{SUIT}\nfinal class Defaults {{ public const FALLBACK = Suit::Clubs; }}\n\
         /** @throws \\RuntimeException */\nfunction f({ty} $s): int {{\n{body}\n}}\n"
    )
}

/// `<arms>` inside an `if ($s instanceof Suit)` branch, `return 0;` after it.
fn inside_instanceof(arms: &str) -> String {
    format!("if ($s instanceof Suit) {{\n{arms}\n}}\nreturn 0;")
}

#[test]
fn a_variable_arm_after_a_guard_claims_no_missing_case() {
    // `$clubs` holds the third case; nothing can subtract it, so the residue
    // `Suit::Clubs` is ignorance about that arm, not a missing case. The
    // `instanceof` guard (either polarity) and the `=== null` guard each narrow
    // the lane before the match, and that mark must not stand in for its arms.
    let arms = "$clubs = Suit::Clubs;\n\
                return match ($s) { Suit::Hearts => 1, Suit::Spades => 2, $clubs => 3 };";
    for (ty, guard) in [
        ("Suit|null", "if (!($s instanceof Suit)) { return 0; }"),
        ("Suit|string", "if (!($s instanceof Suit)) { return 0; }"),
        ("?Suit", "if ($s === null) { return 0; }"),
        ("Suit", ""),
    ] {
        let src = suit_fn(ty, &format!("{guard}\n{arms}"));
        assert_eq!(undeclared(&src), Vec::new(), "{ty} / {guard}");
    }
    assert_eq!(undeclared(&suit_fn("Suit|null", &inside_instanceof(arms))), Vec::new());
}

#[test]
fn a_class_constant_arm_after_a_guard_claims_no_missing_case() {
    let arms = "return match ($s) {\n\
                Suit::Hearts => 1, Suit::Spades => 2, Defaults::FALLBACK => 3,\n\
                };";
    assert_eq!(undeclared(&suit_fn("Suit|null", &inside_instanceof(arms))), Vec::new());
    assert_eq!(undeclared(&suit_fn("Suit", arms)), Vec::new());
}

#[test]
fn a_guarded_match_missing_a_case_still_reports() {
    // The true positives the guard path opens: every arm is a modelled
    // condition, so the residue is a real missing case, inside or after an
    // `instanceof`.
    let missing = "return match ($s) { Suit::Hearts => 1, Suit::Spades => 2 };";
    for src in [
        suit_fn("Suit", &inside_instanceof(missing)),
        suit_fn(
            "Suit|int",
            "if (!($s instanceof Suit)) { return 0; }\nreturn match ($s) { Suit::Hearts => 1 };",
        ),
    ] {
        assert_eq!(undeclared(&src).len(), 1, "{src}");
    }
    // A literal that cannot shrink the arm it hits (`'a'` out of `string`) is not
    // a landed subtraction either, so this one is silent although it does miss
    // values: the residue would be the guard's evidence again, the rule above.
    let scalar = suit_fn(
        "Suit|string",
        "if ($s instanceof Suit) { return 0; }\nreturn match ($s) { 'a' => 1 };",
    );
    assert_eq!(undeclared(&scalar), Vec::new());
}

/// The runtime tests that together cover one native type.
const COVERS: &[(&str, &[&str], &[&str])] = &[
    ("User", &["$v instanceof User"], &["User"]),
    ("Guest", &["$v instanceof Guest"], &["Guest"]),
    ("Suit", &["$v === Suit::Hearts", "$v === Suit::Spades", "$v === Suit::Clubs"], &["Suit"]),
    ("int", &["is_int($v)"], &["int", "1", "int<0, max>"]),
    ("string", &["is_string($v)"], &["string", "'a'"]),
    ("null", &["$v === null"], &["null"]),
    ("bool", &["$v === true", "$v === false"], &["bool", "true"]),
];

fn guarded_match(native: &str, doc: Option<&str>, conditions: &[&str]) -> Vec<Diagnostic> {
    let doc = doc.map_or(String::new(), |d| format!(" * @param {d} $v\n"));
    let arms: Vec<String> = conditions.iter().map(|c| format!("{c} => 1")).collect();
    undeclared(&format!(
        "<?php\n{SUIT}\nfinal class User {{}}\nfinal class Guest {{}}\n\
         /**\n{doc} * @throws \\RuntimeException\n */\n\
         function f({native} $v): int {{ return match (true) {{ {} }}; }}\n",
        arms.join(", ")
    ))
}

/// A `match` that tests every type the native hint admits never throws, whatever part of
/// the hint the docblock names (issue #1289), and one that tests only what the docblock
/// names throws for the rest. Every pair of types, every docblock over it, both orders.
#[test]
fn a_docblock_moves_neither_side_of_the_native_exhaustion() {
    let mut moved = Vec::new();
    for (a, cover_a, docs_a) in COVERS {
        for (b, cover_b, docs_b) in COVERS.iter().filter(|c| c.0 != *a) {
            let native = format!("{a}|{b}");
            let total: Vec<&str> = [*cover_a, *cover_b].concat();
            let both = docs_a.iter().flat_map(|x| docs_b.iter().map(move |y| format!("{x}|{y}")));
            let one = docs_a.iter().chain(*docs_b).map(|d| (*d).to_owned());
            for doc in one.chain(both) {
                if !guarded_match(&native, Some(&doc), &total).is_empty() {
                    moved.push(format!("total: @param {doc} over {native}"));
                }
            }
            for doc in *docs_a {
                if guarded_match(&native, Some(doc), cover_a).len() != 1 {
                    moved.push(format!("missing {b}: @param {doc} over {native}"));
                }
            }
        }
    }
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[test]
fn an_implicit_null_is_covered_by_its_own_arm() {
    let f = |arms: &str| {
        undeclared(&format!(
            "<?php\nfinal class User {{}}\n/** @throws \\RuntimeException */\n\
             function f(User $v = null): int {{ return match (true) {{ {arms} }}; }}\n"
        ))
    };
    assert_eq!(f("$v instanceof User => 1, $v === null => 2"), Vec::new());
    assert_eq!(f("$v === null => 2, $v instanceof User => 1"), Vec::new());
    // PHP: `f()` throws `\UnhandledMatchError`.
    assert_eq!(f("$v instanceof User => 1").len(), 1);
}

/// An assertion helper checks nothing, so the type it names still needs its arm.
#[test]
fn an_asserted_deletion_is_covered_by_a_runtime_test_of_the_deleted_type() {
    let f = |arms: &str| {
        undeclared(&format!(
            "<?php\nfinal class User {{}}\nfinal class Guest {{}}\n\
             /** @phpstan-assert !Guest $x */\nfunction ng(mixed $x): void {{}}\n\
             /** @throws \\RuntimeException */\n\
             function f(User|Guest $v): int {{ ng($v); return match (true) {{ {arms} }}; }}\n"
        ))
    };
    assert_eq!(f("$v instanceof User => 1, $v instanceof Guest => 2"), Vec::new());
    // PHP: `f(new Guest())` throws `\UnhandledMatchError`.
    assert_eq!(f("$v instanceof User => 1").len(), 1);
}

#[test]
fn an_exhaustive_foreach_alias_union_match_is_silent() {
    // Issue #960: a docblock alias union bound by foreach is narrowed arm by
    // arm; covering every arm must silence the synthetic UnhandledMatchError.
    let src = r#"<?php declare(strict_types=1);
final class NodeA { public string $text = ""; }
final class NodeB {}
final class NodeC {}
/** @phpstan-type Node NodeA|NodeB|NodeC */
final class Walker {
    /**
     * @param list<Node> $nodes
     * @throws \RuntimeException
     */
    public static function render(array $nodes): string {
        $out = "";
        foreach ($nodes as $node) {
            $out .= match (true) {
                $node instanceof NodeA => $node->text,
                $node instanceof NodeB => "b",
                $node instanceof NodeC => "c",
            };
        }
        return $out;
    }
}
"#;
    assert_eq!(undeclared(src), Vec::new(), "exhaustive alias union should be silent");
    let missing = src.replace("                $node instanceof NodeC => \"c\",\n", "");
    assert_eq!(undeclared(&missing).len(), 1, "a missing alias arm should still report");
}
