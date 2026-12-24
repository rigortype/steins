//! Guards over a variable holding an enum case (issue #631). Each row is the body of
//! `function fN(bool $c, int $n)`; the tag is what PHP 8.6 and the walk do with it over
//! `$c` in {false, true} and `$n` in {0, 1}.

use std::collections::BTreeMap;

use steins_infer::check;
use steins_syntax::SourceTree;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// PHP never throws the `TypeError`, and nothing is reported.
    Silent,
    /// PHP throws it, and it is reported.
    Reports,
    /// PHP throws it, and nothing is reported: an alias of a case or a call such as
    /// `in_array` is not modelled, so the case is forgotten.
    Missed,
    /// Reported where PHP never runs the read, as the same shape is over a class
    /// constant: a case written in place in the guard itself, or a verdict that needs
    /// the relation between two operands.
    Inherited,
    /// Silent from the command line, where the sidecar answers `enum_exists`; reported
    /// here, where nothing does.
    Sidecar,
}
use Outcome::{Inherited, Missed, Reports, Sidecar, Silent};

const PRELUDE: &str = r#"<?php
declare(strict_types=1);
enum Status: string { case Active = 'active'; case Inactive = 'inactive'; const DEFAULT = self::Active; }
enum P: int { case High = 10; case Low = -1; case Mid = 5; }
final class Box { public int $value = 5; public int $name = 6; public $s; public static $st; }
final class It implements IteratorAggregate { function getIterator(): Iterator { yield new Box; } }
class Ex extends Exception { public int $value = 5; }
function takesInt(int $v): void {}
function takesString(string $v): void {}
function byref(&$x): void { $x = new Box; }
function byrefArr(array &$x): void { $x[0] = new Box; }
function cb(callable $f): void { $f(); }
function thr(): void { throw new Exception('x'); }
function maybe(bool $c): void { if ($c) { throw new Exception('m'); } }
function val(object $o): void {}
function ob(): object { return new Box; }
function st(): Status { return Status::Inactive; }
class BoxS { public string $value = 'active'; public string $name = 'Active'; }
function val2(...$a): void {}
final class K { const A = 'active'; const B = 'inactive'; }
"#;

const ROWS: &[(Outcome, &str)] = &[
    (Silent, r#"$s = Status::Active; if ($s === Status::Inactive) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s !== Status::Active) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s == Status::Inactive) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s != Status::Active) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!($s === Status::Active)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Active) { echo 1; } else { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Active) { return 1; } takesInt($s->value);"#),
    (Inherited, r#"$s = Status::Active; if ($s === Status::Active && $c) { echo 1; } else { if (!$c) { return 1; } takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Inactive && $c) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($c && $s === Status::Inactive) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Inactive || $s === P::High) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Inactive || $s === Status::Inactive) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Active || $c) { return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if ($s instanceof P) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s instanceof Box) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!$s instanceof Status) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!($s instanceof Status)) { return takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!($s instanceof BackedEnum)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!($s instanceof UnitEnum)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === null) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s == null) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_null($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!$s) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s) { echo 1; } else { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (empty($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!isset($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_string($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_int($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_array($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_scalar($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_callable($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!is_object($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_resource($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_iterable($s)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (in_array($s, [Status::Inactive], true)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!in_array($s, [Status::Active], true)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->value === 'inactive') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->value !== 'active') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->value !== Status::Active->value) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->name === 'Inactive') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->name === Status::Inactive->name) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_int($s->value)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!is_string($s->value)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s->value === 5) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::from('inactive')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::tryFrom('inactive')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s !== Status::DEFAULT) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::cases()[1]) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (in_array($s, [Status::Inactive])) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s !== $s) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; $t = Status::Inactive; if ($s === $t) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; $t = Status::Active; if ($s !== $t) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; $e = $s === Status::Inactive; if ($e) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (get_class($s) === 'Box') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s::class === Box::class) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_a($s, Box::class)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (is_a($s, 'P')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (gettype($s) !== 'object') { takesInt($s->value); }"#),
    (Sidecar, r#"$s = Status::Active; if (!enum_exists('Status')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (property_exists($s, 'zz')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (method_exists($s, 'zz')) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (!isset($s->value)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s <=> Status::Active) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s > Status::Inactive) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; echo match($s) { Status::Active => 1, Status::Inactive => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s) { Status::Active => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s) { Status::Inactive, P::High => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; echo match($s) { Status::Inactive, Status::Active => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match(true) { $s === Status::Active => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match(true) { $s === Status::Inactive => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; echo match(true) { $s === Status::Inactive, $s === P::High => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; echo match(true) { $s instanceof Box => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; echo match(false) { $s === Status::Active => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; echo match($s->value) { 'active' => 1, 'inactive' => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s->value) { 'active' => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s->name) { 'Active' => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s) { Status::DEFAULT => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; echo match($s) { null => takesInt($s->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; $x = match($s) { Status::Active => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; return match($s) { Status::Active => 1, default => takesInt($s->value) };"#),
    (Silent, r#"$s = Status::Active; switch ($s) { case Status::Active: echo 1; break; case Status::Inactive: takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; switch ($s) { case Status::Active: echo 1; break; default: takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; switch ($s) { case Status::Active: return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; switch ($s) { case Status::Inactive: case P::High: takesInt($s->value); break; case Status::Active: echo 1; }"#),
    (Silent, r#"$s = Status::Active; switch (true) { case $s === Status::Inactive: takesInt($s->value); break; }"#),
    (Silent, r#"$s = Status::Active; switch ($s->value) { case 'inactive': takesInt($s->value); break; }"#),
    (Silent, r#"$s = Status::Active; switch ($s->value) { case 'active': return 1; default: takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; switch ($s->value) { case 'active': break; default: takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; $x = $s === Status::Inactive ? takesInt($s->value) : 1;"#),
    (Silent, r#"$s = Status::Active; $x = $s !== Status::Inactive ? 1 : takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; $x = $s->value === 'inactive' ? takesInt($s->value) : 1;"#),
    (Silent, r#"$s = Status::Active; $x = $s instanceof Box ? takesInt($s->value) : 1;"#),
    (Silent, r#"$s = Status::Active; $s === Status::Inactive && takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; $s === Status::Active || takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; $s === Status::Active or takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; while ($s !== Status::Active) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; for (; $s === Status::Inactive;) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; while ($s === Status::Active) { if ($n++ > 1) return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if (Status::Inactive === $s) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if (($s) === (Status::Inactive)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Inactive xor false) { takesInt($s->value); }"#),
    (Inherited, r#"if (Status::Active->value === 'x') { takesInt(Status::Active->value); }"#),
    (Inherited, r#"if (Status::Active->value !== 'active') { takesInt(Status::Active->value); }"#),
    (Inherited, r#"if (is_int(Status::Active->value)) { takesInt(Status::Active->value); }"#),
    (Silent, r#"$x = Status::Active->value; if (is_int($x)) { takesInt($x); }"#),
    (Silent, r#"$x = Status::Active->value; if ($x === 'inactive') { takesInt($x); }"#),
    (Inherited, r#"$x = is_int(Status::Active->value) ? takesInt(Status::Active->value) : 1;"#),
    (Inherited, r#"$x = match(Status::Active->value) { 'inactive' => takesInt(Status::Active->value), default => 1 };"#),
    (Silent, r#"$s = Status::Active; assert($s === Status::Active); if ($c) return 1; if ($s === Status::Active) return 1; takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if ($s === Status::Active) { throw new Ex; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if ($s->value === 'active') { return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if ($s->value == 'active') { return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if ($s instanceof Status) { return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if (is_object($s)) { return 1; } takesInt($s->value);"#),
    (Silent, r#"$s = Status::Active; if (in_array($s, Status::cases(), true)) { return 1; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; if ($s === Status::Active) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s == Status::Active) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s !== Status::Inactive) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($c || $s === Status::Inactive) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s === Status::Active || $s === Status::Inactive) { takesInt($s->value); }"#),
    (Missed, r#"$s = Status::Active; if ($s === Status::DEFAULT) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s === Status::Inactive) { return 1; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; if ($s === Status::Inactive) { echo 1; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; if ($s === Status::Inactive) { echo 1; } else { echo 2; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; if ($s instanceof Status) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s instanceof Box) { echo 1; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; if ($s) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s->value === 'active') { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s->value === 'inactive') { echo 1; } takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; echo match($s) { Status::Active => takesInt($s->value), default => 1 };"#),
    (Reports, r#"$s = Status::Active; echo match($s) { Status::Inactive => 1, default => takesInt($s->value) };"#),
    (Reports, r#"$s = Status::Active; echo match($s) { Status::Inactive, Status::Active => takesInt($s->value) };"#),
    (Reports, r#"$s = Status::Active; echo match($s) { Status::Inactive => 1, Status::Active => 2 }; takesInt($s->value);"#),
    (Reports, r#"$s = Status::Active; echo match(true) { $s === Status::Active => takesInt($s->value), default => 1 };"#),
    (Reports, r#"$s = Status::Active; switch ($s) { case Status::Active: takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; switch ($s) { case Status::Inactive: case Status::Active: takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; switch ($s) { case Status::Inactive: echo 1; break; } takesInt($s->value);"#),
    (Missed, r#"$s = Status::Active; switch ($s) { case Status::Active: echo 1; case Status::Inactive: takesInt($s->value); }"#),
    (Missed, r#"$s = Status::Active; if (in_array($s, [Status::Active], true)) { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s == 'active') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === 'active') { takesInt($s->value); }"#),
    (Silent, r#"$s = Status::Active; if ($s === true) { takesInt($s->value); }"#),
    (Reports, r#"$s = Status::Active; if ($s == true) { takesInt($s->value); }"#),
];

#[test]
fn a_guard_over_a_held_case_reports_only_what_php_runs() {
    let mut source = PRELUDE.to_owned();
    let first = source.lines().count() as u32 + 1;
    for (i, (_, body)) in ROWS.iter().enumerate() {
        source.push_str(&format!("function f{i}(bool $c, int $n) {{ {body} }}\n"));
    }
    let tree = SourceTree::parse(&source);
    let functions = tree.functions().to_vec();
    let mut found: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for d in check(&tree, &functions, "t.php") {
        if d.line >= first && !d.id.starts_with("untyped.") {
            found.entry(d.line - first).or_default().push(format!("{}: {}", d.id, d.message));
        }
    }
    let wrong: Vec<String> = ROWS
        .iter()
        .enumerate()
        .filter_map(|(i, (outcome, body))| {
            let reported = found.get(&(i as u32));
            let expected = matches!(outcome, Reports | Inherited | Sidecar);
            (reported.is_some() != expected)
                .then(|| format!("[{i}] {outcome:?} {body}\n    {reported:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
