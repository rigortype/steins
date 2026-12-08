//! A parsed [`SourceTree`] keeps no unused capacity (issue #890). Capacity is
//! not visible through the tree's accessors, so this counts the heap bytes the
//! tree holds instead: a field added later is measured without naming it here.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use steins_db::wire;
use steins_syntax::SourceTree;

/// The system allocator with a per-thread count of live bytes, so tests running
/// beside this one do not move it.
struct Counting;

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

fn count(bytes: isize) {
    let _ = LIVE.try_with(|live| live.set(live.get() + bytes));
}

// SAFETY: every call is forwarded to `System` with the caller's own arguments.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size as isize - layout.size() as isize);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The value `build` returns, and the heap bytes it alone holds.
fn held<T>(build: impl FnOnce() -> T) -> (T, isize) {
    let before = LIVE.get();
    let value = build();
    (value, LIVE.get() - before)
}

/// Enough kinds of construct that the large vectors of a tree are non-empty and,
/// as lowering pushes them, longer in capacity than in length.
const SOURCE: &str = r#"<?php
declare(strict_types=1);
namespace App;
use Lib\Widget;
use function Lib\dup;
use const Lib\LIMIT;
const TOTAL = 3;
define('FLAG', true);
/** @param array<string, int> $a @return list<string> */
function run(array $a, ?Widget $w = null): array {
    // a comment
    $out = [];
    foreach ($a as $k => $v) { $out[] = dup((string) $v) . "k {$k}"; }
    if ($w !== null && isset($a['x'])) { $w->m($a['x'], 1 + 2); } else { $w = new Widget(); }
    try { throw new \RuntimeException('no'); } catch (\Exception $e) { echo $e; }
    $f = static fn (int $x): int => $x + 1;
    $g = function () use ($out): array { return $out; };
    switch (count($out)) { case 1: return $g(); default: eval('1;'); }
    unset($a['x']);
    return [1 => 'one', 'two' => $f(2), ...$out];
}
class Box extends Widget implements \Countable {
    use Helpers;
    public const NAME = 'box';
    private ?string $label = null;
    public function __construct(public readonly int $size = 0) { $this->label = self::NAME; }
    public function count(): int { return $this->size; }
    public static function of(int ...$n): static { return new static(array_sum($n)); }
}
interface Shape { public function area(): float; }
enum Colour: string { case Red = 'r'; }
class_alias('App\Box', 'App\Crate');
$o = new class extends Box {};
$o->{$name} = 5;
"#;

#[test]
fn a_parsed_tree_holds_no_more_heap_than_a_copy_decoded_from_the_wire() {
    // Once unmeasured, so that nothing first-use is charged to the tree.
    drop(SourceTree::parse(SOURCE));

    let (parsed, parsed_bytes) = held(|| SourceTree::parse(SOURCE));
    assert!(parsed.parse_errors().is_empty(), "{:?}", parsed.parse_errors());
    // The decoder sizes every container from the count on the wire, so its copy
    // is the exact fit, however the parsed tree was built.
    let bytes = wire::to_vec(&parsed).expect("a tree encodes");
    let (decoded, decoded_bytes) =
        held(|| wire::from_slice::<SourceTree>(&bytes).expect("a tree decodes"));
    assert_eq!(decoded, parsed);

    assert!(parsed_bytes > 0 && decoded_bytes > 0, "the allocator did not count");
    assert!(
        parsed_bytes <= decoded_bytes,
        "a parsed tree holds {parsed_bytes} bytes of heap, an exact-fit copy {decoded_bytes}"
    );
}
