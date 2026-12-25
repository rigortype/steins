//! The exemption of ADR-0109 §2.1, table by table: which guards leave the name they test on
//! the path it was on (`exact_guard`, issue #554).
//!
//! Each table was run twice: here, and in PHP 8.6.1 over a pool of values of every type. A
//! `!` after a letter says PHP never came to that site. No `D` may carry one.

use steins_infer::{ID, TYPE_MAYBE_ARGUMENT_MISMATCH_ID};

use crate::every_arm_definite::strict;

/// What the walk holds of `$v` before the guard: the column, the parameters, and the body
/// around the guard (`%`).
const PRIORS: &[(&str, &str, &str)] = &[
    // A declared `array` is held in no lane, and so is what is read out of one.
    ("nothing", "array $v", "%"),
    ("read", "array $a", "$v = $a['k'] ?? null; %"),
    ("mixed", "mixed $v", "%"),
    ("untyped", "$v", "%"),
    ("?int", "?int $v", "%"),
    ("int", "int $v", "%"),
    ("string", "string $v", "%"),
    ("?string", "?string $v", "%"),
    ("lane", "int|string $v", "%"),
    ("lane?", "int|string|null $v", "%"),
    ("bool", "int|bool $v", "%"),
    ("callable", "callable $v", "%"),
    ("finite", "bool $c", "$v = $c ? 1 : 'a'; %"),
    ("exact", "mixed $v", "if (is_string($v)) { if (is_numeric($v)) { % } }"),
    ("inexact", "string $v", "if (ctype_alpha($v)) { % }"),
];

/// Guard by prior state, three letters a cell: the side where the guard holds, the one where
/// it fails, and what runs after `if (!guard) { return; }`. `D` is an every-value finding on
/// the definite id, `X` one of the exact or finite rung, `P` the possibly grade, `-` none.
/// `X` rests on the value the guard states and not on this rule. No engine folds a call here.
const MATRIX: &str = "
guard                        nothing  read     mixed    untyped  ?int     int      string   ?string  lane     lane?    bool     callable finite   exact    inexact
is_int($v)                   P!-P!    P-P      D-D      D-D      DPD      D-!D     -!D-!    -!D-!    DDD      DDD      DDD      P!-P!    XXX      -!D-!    -!P-!
is_string($v)                P!-P!    P-P      D-D      D-D      -!D-!    -!D-!    D-!D     DPD      DDD      DDD      -!D-!    P-!P     XXX      D-!D     P-!P
is_numeric($v)               -!--!    ---      ---      ---      DPD      D-!D     DPD      DPD      PPP      PPP      DDD      -!--!    XXX      D-!D     P!PP!
is_bool($v)                  P!-P!    P-P      D-D      D-D      -!D-!    -!D-!    -!D-!    -!D-!    -!D-!    -!P-!    DDD      P!-P!    -!X-!    -!D-!    -!P-!
is_null($v)                  X!-X!    X-X      X-X      X-X      XDX      -!D-!    -!D-!    XDX      -!D-!    XDX      -!D-!    X!-X!    -!X-!    -!D-!    -!P-!
is_scalar($v)                -!--!    ---      ---      ---      DPD      D-!D     D-!D     DPD      D-!D     D-D      D-!D     --!-     X-!X     D-!D     P-!P
is_callable($v)              -!--!    ---      ---      ---      -!D-!    -!D-!    PPP      PPP      PPP      PPP      -!D-!    --!-     -!--!    P!PP!    PPP
$v !== null                  -X!-     -X-      -X-      -X-      DXD      D-!D     D-!D     DXD      D-!D     DXD      D-!D     -X!-     X-!X     D-!D     P-!P
isset($v)                    --!-     ---      ---      ---      DPD      DP!D     DP!D     DPD      DP!D     DPD      DP!D     --!-     X-!X     DP!D     PP!P
$v !== ''                    -X!-     -X-      -X-      -X-      D-!D     D-!D     DXD      DXD      PXP      PXP      D-!D     -X!-     X-!X     D-!D     P-!P
$v !== 'a'                   -X!-     -X-      -X-      -X-      D-!D     D-!D     PXP      PXP      PXP      PXP      D-!D     -X!-     XXX      D-!D     PXP
$v !== 0                     -X!-     -X-      -X-      -X-      PXP      PXP      D-!D     D-!D     PXP      PXP      PXP      -X!-     X-!X     D-!D     P-!P
$v > 0                       --!-     ---      ---      ---      PPP      DDD      PPP      PPP      PPP      PPP      PPP      --!-     --!-     PPP      PP!P
$v                           ---      ---      ---      ---      PPP      PPP      DPD      DPD      PPP      PPP      PPP      --!-     X-!X     DPD      PP!P
$v != null                   ---      ---      ---      ---      PPP      PPP      PPP      PPP      PPP      PPP      PPP      --!-     X-!X     PP!P     PP!P
in_array($v, [1, 'a'], true) X!-P!    X-P      X-P      X-P      XPX      XPX      XPX      XPX      XPP      XPP      XPP      X!-P!    X-!X     -!P-!    XPX
ctype_upper($v)              -!--!    ---      ---      ---      P!PP!    P!PP!    PPP      PPP      PPP      PPP      P!PP!    ---      -!--!    P!PP!    PPP
str_starts_with($v, 'x')     -!-!-!   ---      ---      ---      P!P!P!   P!P!P!   PPP      PPP      PPP      PPP      P!P!P!   -!--!    -!--!    P!PP!    PPP
class_exists($v)             -!-!-!   ---      ---      ---      P!P!P!   P!P!P!   PPP      PPP      PPP      PPP      P!P!P!   -!--!    -!--!    P!PP!    PPP
strlen((string) $v) > 3      --!-     ---      ---      ---      PPP      PPP      PPP      PPP      PPP      PPP      PPP      --!-     -!--!    PPP      PPP
$v instanceof Tagged         -!--!    -!--!    -!--!    -!--!    -!D-!    -!D-!    -!D-!    -!D-!    -!P-!    -!P-!    -!P-!    -!--!    -!X-!    -!D-!    -!P-!
isStr($v)                    -!--!    ---      ---      ---      -!--!    -!--!    --!-     ---      ---      ---      -!--!    --!-     ---      --!-     --!-
gettype($v) === 'string'     -!--!    ---      ---      ---      P!PP!    P!PP!    PP!P     PPP      PPP      PPP      P!PP!    --!-     ---      PP!P     PP!P
";

/// A cell takes the strongest grade of the three: between them they refuse every type a
/// guard leaves.
const SINKS: [&str; 3] = ["takesInt", "takesString", "takesTagged"];

const SIDES: [&str; 3] =
    ["if (%) { # }", "if (%) { c(); } else { # }", "if (!(%)) { return; } #"];

#[test]
fn a_guard_keeps_the_name_it_narrowed_exactly() {
    judge(MATRIX, PRIORS, 29);
}

/// Where the guarded name's value comes from (ADR-0109 §2.1, D18), in the notation of
/// [`PRIORS`]. The caller chooses a by-value parameter, so any value of its type arrives;
/// everything else is an upper bound, or a name another reader writes.
const ROOTS: &[(&str, &str, &str)] = &[
    ("int", "int $v", "%"),
    ("mixed", "mixed $v", "%"),
    ("union", "int|string $v", "%"),
    ("call", "mixed $a", "$v = gu(); %"),
    ("strlen", "string $s", "$v = strlen($s . 'a'); %"),
    ("prop", "P $o", "$v = $o->n; %"),
    ("elem", "array $a", "$v = $a['k']; %"),
    ("const", "mixed $a", "$v = KI; %"),
    ("arith", "int $a", "$v = $a * 2; %"),
    ("copy", "mixed $a", "$v = $a; %"),
    ("copyint", "int $a", "$v = $a; %"),
    ("byref", "int &$v", "%"),
    ("refmix", "mixed &$v", "%"),
    ("capture", "mixed $v", "(function () use ($v) { % })();"),
    ("foreach", "array $a", "foreach ($a as $v) { % }"),
    ("catch", "mixed $a", "try { boom(); } catch (\\Exception $v) { % }"),
    ("static", "mixed $a", "static $v = 1; %"),
    ("global", "mixed $a", "global $v; %"),
];

const ROOT_HELPERS: &str = "const KI = 5;
class P { public int $n = 1; public int|string $p = 'a'; }
function gu(): int|string { return $GLOBALS['gu'] ?? 'a' . random_int(0, 9); }
function boom(): void { throw new \\Exception; }
";

const ROOT_MATRIX: &str = "
guard           int      mixed    union    call     strlen   prop     elem     const    arith    copy     copyint  byref    refmix   capture  foreach  catch    static   global
is_int($v)      D-!D     D-D      DDD      P!PP!    P-!P     P-!P     P-P      X-!X     P-!P     P-P      P-!P     P-!P     P-P      P-P      P-P      -!--!    --!-     -!--!
is_string($v)   -!D-!    D-D      DDD      PP!P     -!P-!    P!-P!    P-P      -!X-!    P!-P!    P-P      -!P-!    P!-P!    P-P      P-P      P-P      -!--!    -!--!    -!--!
is_numeric($v)  D-!D     ---      PPP      P!PP!    P-!P     --!-     ---      X-!X     --!-     ---      P-!P     --!-     ---      ---      ---      -!--!    --!-     -!--!
$v !== null     D-!D     -X-      D-!D     P-!P     P-!P     -X!-     -X-      X-!X     -X!-     -X-      P-!P     -X!-     -X-      -X-      -X-      --!-     --!-     -!--!
$v !== ''       D-!D     -X-      PXP      PX!P     P-!P     -X!-     -X-      X-!X     -X!-     -X-      P-!P     -X!-     -X-      -X-      -X-      --!-     --!-     --!-
$v > 0          DDD      ---      PPP      PP!P     PP!P     --!-     ---      X-!X     ---      ---      PPP      ---      ---      ---      ---      --!-     --!-     -!--!
$v              PPP      ---      PPP      PP!P     PP!P     --!-     ---      X-!X     ---      ---      PPP      ---      ---      ---      ---      --!-     --!-     -!--!
";

#[test]
fn only_a_parameter_is_exempt() {
    judge(ROOT_MATRIX, ROOTS, 16);
}

/// Every cell of `table`, whose guards take `width` columns.
#[track_caller]
fn judge(table: &str, priors: &[(&str, &str, &str)], width: usize) {
    let mut lines = table.trim().lines();
    let heads: Vec<&str> = lines.next().unwrap().split_whitespace().skip(1).collect();
    assert_eq!(heads, priors.iter().map(|p| p.0).collect::<Vec<_>>());
    let mut wrong = String::new();
    for line in lines {
        let (guard, cells) = line.split_at(width);
        let guard = guard.trim_end();
        for (cell, (prior, params, around)) in cells.split_whitespace().zip(priors) {
            assert!(!cell.contains("D!"), "{guard} over {prior}: definite on a dead site");
            let expected: String = cell.chars().filter(|c| *c != '!').collect();
            let got: String = SIDES
                .iter()
                .map(|side| {
                    let grade = |sink: &str| {
                        let call = format!("{sink}($v);");
                        let guarded = side.replace('%', guard).replace('#', &call);
                        let body = around.replace('%', &guarded);
                        grade(&format!("{ROOT_HELPERS}function f({params}): void {{ {body} }}"))
                    };
                    SINKS.iter().map(|s| grade(s)).min_by_key(|g| "DXP-".find(*g)).unwrap()
                })
                .collect();
            if got != expected {
                wrong.push_str(&format!("{guard} over {prior}: {got}, not {expected}\n"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The bound of a value is not a value: PHP never enters any of these sides (D18).
#[test]
fn an_envelope_is_not_what_arrives() {
    for (row, body) in [
        (
            "an engine range",
            "function f(string $s): void { $l = strlen($s . 'a'); if ($l < 1) { takesString($l); } }",
        ),
        (
            "an engine range, after a return",
            "function f(string $s): void { $l = strlen($s . 'a'); if ($l > 0) { return; } takesString($l); }",
        ),
        (
            "a union return one arm of which is never returned",
            "function f(): void { $r = gu(); if (is_int($r)) { takesString($r); } }",
        ),
        (
            "a typed property",
            "function f(P $o): void { $r = $o->p; if (is_int($r)) { takesString($r); } }",
        ),
        (
            "a test alone",
            "function f(mixed $a): void { $r = gu(); if (is_int($r)) { if (is_int($r)) { takesString($r); } } }",
        ),
    ] {
        let found = strict(&format!("{ROOT_HELPERS}{body}"));
        assert_eq!(
            found.iter().map(|d| d.id).collect::<Vec<_>>(),
            [TYPE_MAYBE_ARGUMENT_MISMATCH_ID],
            "{row}: {found:?}"
        );
    }
}

/// A parameter stops being what was passed at any write; a promoted one, a hook's and a
/// closure's own are parameters. PHP comes to each `D` and raises a `TypeError`.
#[test]
fn a_write_ends_the_root() {
    let v = "if (is_int($v)) { takesString($v); }";
    for (expected, src) in [
        ("D", format!("class Q {{ public function __construct(public mixed $v) {{ {v} }} }}")),
        ("D", "class Q { public int $h { set { if ($value > 0) { takesString($value); } } } }".into()),
        ("D", format!("function f(): void {{ $h = function (mixed $v) {{ {v} }}; }}")),
        ("D", format!("function f(mixed $v): void {{ $w = $v; {v} }}")),
        ("P", format!("function f(mixed $v): void {{ $v = g(); {v} }}")),
        ("P", format!("function f(mixed $v, bool $c): void {{ if ($c) {{ $v = g(); }} {v} }}")),
        ("P", format!("function f(mixed $v): void {{ mutate($v); {v} }}")),
        ("P", format!("function f(mixed $v): void {{ foreach ([1, c()] as $v) {{ {v} }} }}")),
        ("P", format!("function f(mixed $v): void {{ [$v] = [c()]; {v} }}")),
        ("P", format!("function f(mixed $v): void {{ unset($v); {v} }}")),
        ("P", "function f(int $v): void { $v = $v; if ($v > 0) { takesString($v); } }".into()),
    ] {
        assert_eq!(grade(&src).to_string(), expected, "{src}");
    }
}

/// Guards put together, in the notation of [`MATRIX`].
#[test]
fn a_composed_guard_is_put_again_to_what_it_leaves() {
    let mut wrong = String::new();
    for (expected, params, body) in COMPOSED {
        assert!(!expected.contains("D!"), "{body}");
        let got = grade(&format!("function f({params}): void {{ {body} }}"));
        if !expected.starts_with(got) {
            wrong.push_str(&format!("{got}, not {expected}: ({params}) {body}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

const COMPOSED: &[(&str, &str, &str)] = &[
    // `&&` that holds, `||` that fails: every operand, asked of what the whole guard leaves.
    ("D", "mixed $v", "if (is_int($v) && $v > 0) { takesString($v); }"),
    ("D", "int $v", "if (is_int($v) && $v > 0) { takesString($v); }"),
    ("D", "?string $v", "if ($v !== null && $v !== '') { takesInt($v); }"),
    ("D", "int|string|null $v", "if (is_string($v) || $v === null) { return; } takesString($v);"),
    ("D", "mixed $v", "if (!(!is_int($v) || $v < 0)) { takesString($v); }"),
    ("P", "mixed $v", "if (is_string($v) && ctype_upper($v)) { takesInt($v); }"),
    ("P!", "string $v", "if (is_numeric($v) && ctype_upper($v)) { takesInt($v); }"),
    ("P!", "string $v", "if (str_starts_with($v, 'x') && is_numeric($v)) { takesInt($v); }"),
    ("P!", "string $v", "if (ctype_upper($v) && ctype_lower($v)) { takesInt($v); }"),
    ("P!", "string $v", "if (!(!is_numeric($v) || !ctype_upper($v))) { takesInt($v); }"),
    // The first operand reads a copy, the second narrows the name.
    ("P!", "int $v", "$w = $v; if (is_string($w) && $v > 0) { takesString($v); }"),
    ("P!", "int $v", "$w = $v; if ($v > 0 && is_string($w)) { takesString($v); }"),
    // `||` that holds, `&&` that fails: one operand, asked of what both leave together.
    ("D", "int $v", "if ($v > 5 || $v > 0) { takesString($v); }"),
    ("D", "string $v", "if (is_numeric($v) || $v !== '') { takesInt($v); }"),
    ("D", "int $v", "if ($v > 5 && $v > 0) { return; } takesString($v);"),
    ("P", "int $v", "if ($v > 5 || $v < 3) { takesString($v); }"),
    ("P", "string $v", "if (ctype_upper($v) || is_numeric($v)) { takesInt($v); }"),
    // A second guard on the name.
    ("D", "mixed $v", "if (is_int($v)) { if (is_int($v)) { takesString($v); } }"),
    ("D", "?int $v", "if ($v !== null) { if ($v > 0) { takesString($v); } }"),
    ("D", "mixed $v", "if (!is_int($v)) { return; } if ($v > 0) { takesString($v); }"),
    (
        "D",
        "int|string|null $v",
        "if ($v === null) { return; } if (is_string($v)) { return; } takesString($v);",
    ),
    ("P!", "string $v", "if (!is_numeric($v)) { return; } if (ctype_upper($v)) { takesInt($v); }"),
    ("P!", "string $v", "if (ctype_upper($v)) { if (is_numeric($v)) { takesInt($v); } }"),
    ("P!", "string $v", "if (ctype_upper($v)) { if ($v !== '') { if (is_numeric($v)) { takesInt($v); } } }"),
    // Forgotten between the two: nothing is held where the second stands.
    ("P!", "int $v", "mutate($v); if (is_int($v)) { takesString($v); }"),
    // `elseif`, `switch (true)`, `match (true)`: every earlier condition failed.
    (
        "D",
        "int|string|null $v",
        "if (is_string($v)) { c(); } elseif ($v !== null) { takesString($v); }",
    ),
    // A declared arm has no interval to narrow.
    ("P", "int|string $v", "if (is_string($v)) { c(); } elseif ($v > 0) { takesString($v); }"),
    ("D", "mixed $v", "switch (true) { case is_int($v): takesString($v); }"),
    ("D", "mixed $v", "match (true) { is_int($v) => takesString($v), default => 1 };"),
    ("D", "int|string $v", "match (true) { is_string($v) => 1, default => takesString($v) };"),
    ("P!", "array $v", "switch (true) { case is_int($v): takesString($v); }"),
    ("P!", "string $v", "match (true) { !is_numeric($v) => 1, ctype_upper($v) => takesInt($v), default => 1 };"),
    // `match` by value: the arm holds its labels less the earlier ones, `default` none.
    ("D", "?int $v", "match ($v) { null => 1, default => takesString($v) };"),
    ("D", "string $v", "match ($v) { '' => 1, default => takesInt($v) };"),
    ("P", "int $v", "match ($v) { 1 => 1, default => takesString($v) };"),
    ("P", "?int $v", "switch ($v) { case null: break; default: takesString($v); }"),
    // `assert`.
    ("D", "mixed $v", "assert(is_int($v)); takesString($v);"),
    ("D", "mixed $v", "assert(is_int($v)); assert($v > 0); takesString($v);"),
    ("P!", "string $v", "assert(is_numeric($v)); assert(ctype_upper($v)); takesInt($v);"),
    ("P!", "array $v", "assert(is_int($v)); takesString($v);"),
    // Joins and loops.
    ("D", "mixed $v, bool $c", "if ($c) { c(); } if (is_int($v)) { takesString($v); }"),
    ("P", "mixed $v, bool $c", "if ($c) { return; } if (is_int($v)) { takesString($v); }"),
    ("D", "int $v", "if ($v > 0) { c(); } else { c(); } takesString($v);"),
    ("D", "string $v", "if (ctype_upper($v)) { c(); } takesInt($v);"),
    ("D", "?int $v", "while ($v === null) { c(); } takesString($v);"),
    // The body wrote the name, or the header handed it to a call: a loop forgets either.
    ("P", "mixed $v", "while (!is_int($v)) { c(); } takesString($v);"),
    ("P", "mixed $v", "while (!is_int($v)) { $v = 5; } takesString($v);"),
    ("P!", "int|string $v", "if (is_int($v)) { while (is_string($v)) { takesInt($v); } }"),
    // Neither a name nothing is held of, nor a parameter written since, is every value.
    ("P", "mixed $v", "$w = $v; if (is_int($w)) { takesString($w); }"),
    ("-!", "mixed $v", "$v = [1]; if (is_int($v)) { takesString($v); }"),
    ("-!", "mixed $v", "$v = []; $v['k'] = 1; if (is_int($v)) { takesString($v); }"),
    ("P", "mixed &$v", "if (is_int($v)) { takesString($v); }"),
    ("P!", "int ...$v", "if (is_int($v)) { takesString($v); }"),
];

/// The letter of the one site in `body`.
fn grade(body: &str) -> char {
    let found = strict(body);
    match found.iter().map(|d| (d.id, d.message.contains("every value of"))).min() {
        None => '-',
        Some((id, every)) if id == ID => if every { 'D' } else { 'X' },
        Some((id, _)) => {
            assert_eq!(id, TYPE_MAYBE_ARGUMENT_MISMATCH_ID, "{body}: {found:?}");
            'P'
        }
    }
}
