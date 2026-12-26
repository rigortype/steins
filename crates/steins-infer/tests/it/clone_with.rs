//! Issue #1183: PHP 8.5's `clone($object, $withProperties)` writes its list through
//! the property type check (`type.property-mismatch`) and binds a copy of the source.
//! Every row was run with `php -n` on PHP 8.5.10 and 8.6.0; a fixture's comment
//! quotes what 8.6 says. A folder that reports a minor stands in for a run with that
//! analysis floor; `NoFold` is a run whose floor is unknown, which is silent.

use steins_infer::{DEBUG_TYPE_ID, Diagnostic, Folder, NoFold, PROP_MISMATCH_ID, check_with};
use steins_syntax::{ArgValue, SourceTree};

struct Minor((u16, u16));

impl Folder for Minor {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn php_minor(&mut self) -> Option<(u16, u16)> {
        Some(self.0)
    }
}

fn run(src: &str, folder: &mut dyn Folder) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(&format!("<?php\n{src}\n")), &[], "t.php", folder)
}

fn mismatches(src: &str, minor: (u16, u16)) -> Vec<Diagnostic> {
    run(src, &mut Minor(minor)).into_iter().filter(|d| d.id == PROP_MISMATCH_ID).collect()
}

/// One finding on PHP 8.6 naming `needle`, none on 8.4 or with no floor.
fn fires(src: &str, needle: &str) -> Diagnostic {
    assert!(
        run(src, &mut NoFold).iter().all(|d| d.id != PROP_MISMATCH_ID),
        "silent with no floor:\n{src}"
    );
    assert!(mismatches(src, (8, 4)).is_empty(), "silent below 8.5:\n{src}");
    let ds = mismatches(src, (8, 6));
    assert_eq!(ds.len(), 1, "expected one finding for:\n{src}\ngot {ds:?}");
    assert!(ds[0].message.contains(needle), "{:?} lacks `{needle}`", ds[0].message);
    ds.into_iter().next().unwrap()
}

fn silent(src: &str) {
    let ds = mismatches(src, (8, 6));
    assert!(ds.is_empty(), "expected silence for:\n{src}\ngot {ds:?}");
}

fn dumped(src: &str) -> Vec<String> {
    run(src, &mut Minor((8, 6)))
        .into_iter()
        .filter(|d| d.id == DEBUG_TYPE_ID)
        .map(|d| d.message)
        .collect()
}

const POINT: &str =
    "final class Point { public function __construct(public int $x, public string $label) {} }\n";

/// `body` inside a function, after `$p = new Point(1, 'o');`.
fn in_fn(body: &str) -> String {
    format!("{POINT}function t(): void {{\n    $p = new Point(1, 'o');\n    {body}\n}}")
}

// ---------------------------------------------------------------------------
// The type check
// ---------------------------------------------------------------------------

#[test]
fn a_refused_value_is_a_type_error() {
    // TypeError: Cannot assign string to property Point::$x of type int
    let d = fires(&in_fn("clone($p, ['x' => 'str']);"), "Point::$x of type int");
    assert_eq!(d.line, 5, "{d:?}");
    fires(&in_fn("$c = clone($p, ['x' => null]);"), "Cannot assign null");
    fires(&in_fn("$c = clone($p, ['label' => []]);"), "Point::$label");
    // a list value the walk proves
    fires(&in_fn("$v = 'str';\n    clone($p, ['x' => $v]);"), "Point::$x");
}

#[test]
fn the_list_is_written_in_coercive_mode_whatever_the_file_declares() {
    // declare(strict_types=1): `'5'` to int, `7` to string, `3` to float, `'yes'` to
    // bool and `1.5` to int (deprecated) are all accepted
    let strict = format!("declare(strict_types=1);\n{}", in_fn(
        "$c = clone($p, ['x' => '5', 'label' => 7]);\n    $d = clone($p, ['x' => 1.5]);\n    \
         $e = clone($p, ['x' => true]);",
    ));
    silent(&strict);
    let strict_refused = format!("declare(strict_types=1);\n{}", in_fn("clone($p, ['x' => 'str']);"));
    let d = fires(&strict_refused, "coercive mode");
    assert_eq!(d.line, 6);
}

#[test]
fn an_accepted_or_unproven_list_is_silent() {
    silent(&in_fn("$c = clone($p, ['x' => 2]);"));
    silent(&in_fn("$c = clone($p, []);"));
    silent(&in_fn("$c = clone($p);"));
    silent(&format!("{POINT}function t(Point $p, array $a, string $s): void {{ clone($p, $a); clone($p, ['x' => $s]); }}"));
    // named arguments are not read
    silent(&in_fn("clone(object: $p, withProperties: ['x' => 'str']);"));
}

#[test]
fn an_unknown_key_is_declined_and_stops_the_list() {
    // Deprecated: Creation of dynamic property Point::$nope is deprecated
    silent(&in_fn("clone($p, ['nope' => 1]);"));
    silent(&in_fn("clone($p, [0 => 1]);"));
    // the first key that is not read stops the judgment: what follows may never run
    silent(&in_fn("clone($p, ['nope' => 1, 'x' => 'str']);"));
    // …and a clean key before the refused one does not
    fires(&in_fn("clone($p, ['label' => 'a', 'x' => 'str']);"), "Point::$x");
}

#[test]
fn only_the_first_refused_key_reports() {
    // TypeError: Cannot assign string to property P2::$a of type int (the first one)
    let src = "final class P2 { public int $a = 1; public int $b = 2; }\nfunction t(): void { $o = new P2; clone($o, ['a' => 'str', 'b' => 'str']); }";
    fires(src, "P2::$a");
}

// ---------------------------------------------------------------------------
// The slot the write reaches
// ---------------------------------------------------------------------------

#[test]
fn a_write_the_calling_scope_cannot_make_declines() {
    // Error: Cannot access private property V::$a (not a TypeError)
    silent("class V { private int $a = 1; protected int $b = 2; }\nfunction t(): void { $v = new V; clone($v, ['a' => 'str']); clone($v, ['b' => 'str']); }");
    // Error: Cannot modify private(set) property V::$c from global scope
    silent("class V { public private(set) int $c = 3; public protected(set) int $d = 4; }\nfunction t(): void { $v = new V; clone($v, ['c' => 'str']); clone($v, ['d' => 'str']); }");
    // Error: Cannot modify protected(set) readonly property R::$x from global scope
    silent("final class R { public function __construct(public readonly int $x) {} }\nfunction t(): void { $r = new R(1); clone($r, ['x' => 'str']); }");
    silent("final readonly class R { public function __construct(public int $x) {} }\nfunction t(): void { $r = new R(1); clone($r, ['x' => 'str']); }");
}

#[test]
fn the_class_own_scope_reaches_its_private_and_readonly_slots() {
    // TypeError: Cannot assign string to property V::$p of type int
    fires("final class V { private int $p = 5;\n  public function inside(): void { $c = new V; clone($c, ['p' => 'str']); } }", "V::$p");
    // TypeError: Cannot assign string to property R::$x of type int
    fires("final class R { public function __construct(public readonly int $x) {}\n  public function w(): void { $r = new R(1); clone($r, ['x' => 'str']); } }", "R::$x");
}

#[test]
fn a_hook_or_magic_on_the_path_declines() {
    // TypeError: HK::$x::set(): Argument #1 ($v) must be of type int — the hook runs
    silent("final class HK { public int $x { set(int $v) { $this->x = $v * 2; } } }\nfunction t(): void { $h = new HK; clone($h, ['x' => 'str']); }");
    silent("final class SetM { public int $x = 1; public function __set($n, $v) {} }\nfunction t(): void { $o = new SetM; clone($o, ['x' => 'str']); }");
    // a `__clone` runs first and may throw or unset the slot
    silent("final class H { public int $x = 1; public function __clone() {} }\nfunction t(): void { $h = new H; clone($h, ['x' => 'str']); }");
}

#[test]
fn a_promoted_hook_an_ancestor_declares_declines() {
    // PHP 8.6.1: the inherited `set` runs for the child's plain redeclaration (issue #1290).
    const HOOK: &str = " { set(int|string $v) { $this->c = (int) $v; } }";
    let src = format!(
        "class PH {{ function __construct(public int $c = 1{HOOK}) {{}} }}\n\
         class UH extends PH {{ public int $c; }}\n\
         function t(): void {{ $u = new UH; $v = clone($u, ['c' => 'abc']); }}"
    );
    silent(&src);
    fires(&src.replace(HOOK, ""), "UH::$c");
}

#[test]
fn a_receiver_that_may_be_a_subclass_declines() {
    silent(&format!("{}function t(P $p): void {{ clone($p, ['x' => 'str']); }}", "class P { public int $x = 1; }\n"));
    silent("class P { public int $x = 1; }\nfunction t(): void { $p = rand(0, 1) ? new P : null; if ($p) { clone($p, ['x' => 'str']); } }");
    silent("class P { public int $x = 1; }\nclass Q extends Unknown { public int $x = 1; }\nfunction t(): void { $q = new Q; clone($q, ['x' => 'str']); }");
}

// ---------------------------------------------------------------------------
// The copy
// ---------------------------------------------------------------------------

#[test]
fn the_copy_keeps_the_class_and_the_written_values() {
    let src = "final class P2 { public int $x = 1; public int $y = 3; }\nfunction t(): void {\n    \
               $o = new P2;\n    $c = clone($o, ['x' => 2]);\n    \\PHPStan\\dumpType($c);\n    \
               \\PHPStan\\dumpType($c->x);\n    \\PHPStan\\dumpType($c->y);\n    \
               \\PHPStan\\dumpType($o->x);\n}";
    let ds = dumped(src);
    // The class is the source's; a property value is never the stale one (the walk
    // reads a unary clone's properties back as their declared type too).
    assert_eq!(ds.len(), 4, "{ds:?}");
    assert!(ds[0].ends_with(": P2"), "{ds:?}");
    assert!(!ds[1].ends_with(": 1"), "{ds:?}");
}

#[test]
fn the_copy_stores_the_coerced_value() {
    let src = format!(
        "declare(strict_types=1);\n{}",
        in_fn("$c = clone($p, ['x' => '5']);\n    \\PHPStan\\dumpType($c->x);")
    );
    let ds = dumped(&src);
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert!(!ds[0].ends_with("'5'"), "a typed slot stores what coercion makes: {ds:?}");
}

#[test]
fn an_unread_key_or_a_clone_hook_drops_the_copied_facts() {
    let dyn_key = "final class P2 { public int $x = 1; }\nfunction t(): void { $o = new P2; $c = clone($o, ['nope' => 1]); \\PHPStan\\dumpType($c->x); }";
    let ds = dumped(dyn_key);
    assert!(ds.iter().all(|d| !d.ends_with(": 1")), "{ds:?}");
    let hook = "final class H { public int $x = 1; public function __clone() { $this->x = 7; } }\nfunction t(): void { $h = new H; $c = clone($h, []); \\PHPStan\\dumpType($c->x); }";
    let ds = dumped(hook);
    assert!(ds.iter().all(|d| !d.ends_with(": 1")), "{ds:?}");
}

// ---------------------------------------------------------------------------
// The conformance fixture (php-typing-conformance)
// ---------------------------------------------------------------------------

#[test]
fn objects_clone_with_properties() {
    let decls = r"declare(strict_types=1);
namespace Conformance\Tests\ObjectsCloneWithProperties;
final class Point
{
    public function __construct(
        public int $x,
        public string $label,
    ) {
    }
}
function takesPoint(Point $point): void
{
}
function takesInt(int $value): void
{
}
";
    let body = r"$point = new Point(1, 'origin');
$unary = clone $point;
takesPoint($unary);
$copy = clone($point, ['x' => 2]);
takesPoint($copy);
takesInt($copy->x);
clone($point, ['nope' => 1]);
clone($point, ['x' => 'str']);
";
    // As the suite writes it, at file scope: the top-level frame forgets `$point`
    // after the constructor call (#762), so nothing is reported until #840 lands.
    let ds = run(&format!("{decls}{body}"), &mut Minor((8, 6)));
    assert!(ds.iter().all(|d| d.line == 25 && d.id == PROP_MISMATCH_ID), "{ds:?}");
    // Inside a function: the `nope` line is a deprecation, declined; the last line is
    // the TypeError.
    let ds = run(&format!("{decls}function t(): void {{\n{body}}}"), &mut Minor((8, 6)));
    let lines: Vec<(u32, &str)> = ds.iter().map(|d| (d.line, d.id)).collect();
    assert_eq!(lines, [(26, PROP_MISMATCH_ID)], "{ds:?}");
}
