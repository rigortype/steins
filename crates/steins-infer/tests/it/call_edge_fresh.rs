//! What a write on a `new` or cloned object can reach (ADR-0108 §4, #1276's review).
//!
//! A `new` object is frame-private in its own property slots, not in what they hold: a
//! write that replaces or rearranges a slot whole stays in it, a write below a slot lands
//! in whatever the constructor stored, and a slot code bound by reference is a gap in the
//! row of the code that bound it. `__clone` runs on an unplaced copy. A write to a
//! by-reference variadic names no argument. Rows F1-F18 of the run's design §8.6, each
//! witnessed on PHP 8.6 (`probe/s8/`, the review's `w/`); F19 is the composition table's
//! unit test beside the edge judgement.

use steins_infer::{Diagnostic, EFFECT_ID, EFFECT_MAYBE_ENVELOPE_EXCEEDED_ID, check};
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

/// Every `strict` possibly-grade envelope finding.
fn maybe(src: &str) -> Vec<Diagnostic> {
    of(src, EFFECT_MAYBE_ENVELOPE_EXCEEDED_ID)
}

/// No definite finding, and `strict` names the gap `kind` at the caller `caller`.
fn gap_only(src: &str, caller: &str, kind: &str) {
    let found = exceeded(src);
    assert!(found.is_empty(), "no definite finding: {found:#?}");
    let maybe = maybe(src);
    assert!(
        maybe.iter().any(|d| d.message.contains(kind) && d.message.contains(caller)),
        "{caller}: `{kind}` at strict: {maybe:#?}"
    );
}

/// Nothing at `contracts` and nothing at `strict`.
fn silent(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    assert!(maybe(src).is_empty(), "{:#?}", maybe(src));
}

/// No definite finding, and neither `unplaced-write` nor `state-construct` at `strict`:
/// the write was dropped.
fn dropped(src: &str) {
    assert!(exceeded(src).is_empty(), "{:#?}", exceeded(src));
    let writes: Vec<_> = maybe(src)
        .into_iter()
        .filter(|d| d.message.contains("unplaced-write") || d.message.contains("state-construct"))
        .collect();
    assert!(writes.is_empty(), "{writes:#?}");
}

/// A `Box` whose promoted `items` holds what the caller handed in, with a write below the
/// slot (`popFirst`) and one of the slot whole (`popWhole`).
const BOX: &str = "final class Box {\n    \
    /** @param list<list<int>> $items */\n    \
    public function __construct(public array $items) {}\n    \
    public function popFirst(): void { array_pop($this->items[0]); }\n    \
    public function popWhole(): void { array_pop($this->items); }\n    \
    public function __toString(): string { array_pop($this->items[0]); return ''; }\n\
    }\n";

fn with_box(rest: &str) -> String {
    format!("<?php\n{BOX}{rest}")
}

// ---- below a fresh object's slot: the gap -----------------------------------------

#[test]
fn f1_a_write_below_a_new_receiver_s_slot_is_the_gap() {
    let src = with_box(
        "/** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function viaMethod(array $arr): void { (new Box($arr))->popFirst(); }\n",
    );
    gap_only(&src, "viaMethod", "unplaced-write");
}

#[test]
fn f2_a_constructor_writing_below_its_own_slot_is_the_gap_at_new() {
    let src = "<?php\nfinal class PoppedOnBuild {\n    \
        /** @var list<list<int>> */ public array $items;\n    \
        /** @param list<list<int>> $items */\n    \
        public function __construct(array $items)\n    \
        { $this->items = $items; array_pop($this->items[0]); }\n}\n\
        /** @param list<list<int>> $arr */\n\
        #[\\Steins\\Pure] function viaCtor(array $arr): PoppedOnBuild \
        { return new PoppedOnBuild($arr); }\n";
    gap_only(src, "viaCtor", "unplaced-write");
}

#[test]
fn f8_a_new_argument_written_below_its_slot_is_the_gap() {
    let src = with_box(
        "function u2(Box $o): void { array_pop($o->items[0]); }\n\
         /** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function viaArg(array $arr): void { u2(new Box($arr)); }\n",
    );
    gap_only(&src, "viaArg", "unplaced-write");
}

#[test]
fn f9_a_new_argument_written_whole_is_dropped() {
    let src = with_box(
        "function u2w(Box $o): void { array_pop($o->items); }\n\
         #[\\Steins\\Pure] function a1(): void { u2w(new Box([[3, 1]])); }\n",
    );
    dropped(&src);
}

#[test]
fn f10_a_method_handing_its_slot_to_a_by_ref_callee() {
    let lib = "/** @param list<list<int>> $a */\n\
        function popFirstOf(array &$a): void { array_pop($a[0]); }\n\
        /** @param list<list<int>> $a */\n\
        function popOf(array &$a): void { array_pop($a); }\n\
        final class Hb {\n    \
        /** @param list<list<int>> $items */\n    \
        public function __construct(public array $items) {}\n    \
        public function below(): void { popFirstOf($this->items); }\n    \
        public function slot(): void { popOf($this->items); }\n}\n";
    let m1 = format!(
        "<?php\n{lib}/** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function m1(array $arr): void {{ (new Hb($arr))->below(); }}\n"
    );
    // `$this->items` handed to a callee popping `$a[0]` is `$this->items[0]`: Deep.
    gap_only(&m1, "m1", "unplaced-write");
    let m2 = format!(
        "<?php\n{lib}/** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function m2(array $arr): void {{ (new Hb($arr))->slot(); }}\n"
    );
    dropped(&m2);
}

#[test]
fn f11_a_cast_of_a_new_object_writing_below_its_slot_is_the_gap() {
    let src = with_box(
        "/** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function m3(array $arr): string { return (string) new Box($arr); }\n",
    );
    gap_only(&src, "m3", "unplaced-write");
}

#[test]
fn f12_a_write_re_entering_through_an_object_parameter_is_the_gap_at_new() {
    let src = with_box(
        "function str(Box $b): string { return (string) $b; }\n\
         /** @param list<list<int>> $arr */\n\
         #[\\Steins\\Pure] function m4(array $arr): string { return str(new Box($arr)); }\n",
    );
    gap_only(&src, "m4", "unplaced-write");
}

// ---- a slot the constructor bound: its own gap, inherited --------------------------

#[test]
fn f3_a_by_reference_promoted_parameter_is_the_constructor_s_gap() {
    let src = "<?php\nfinal class Promo {\n    \
        /** @param list<int> $items */\n    \
        public function __construct(public array &$items) {}\n    \
        public function popAll(): void { array_pop($this->items); }\n}\n\
        /** @param list<int> $z */\n\
        #[\\Steins\\Pure] function viaMethod(array &$z): void { (new Promo($z))->popAll(); }\n\
        #[\\Steins\\Pure] function viaGlobal(): void { (new Promo($GLOBALS['g']))->popAll(); }\n";
    gap_only(src, "viaMethod", "state-construct");
    gap_only(src, "viaGlobal", "state-construct");
}

#[test]
fn f4_a_constructor_binding_its_slot_to_a_by_ref_parameter_is_its_gap() {
    let src = "<?php\nfinal class RefCtor { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $z */\n    \
        public function __construct(array &$z) { $this->items = &$z; }\n    \
        public function popWhole(): void { array_pop($this->items); }\n}\n\
        /** @param list<int> $z */\n\
        #[\\Steins\\Pure] function c1(array &$z): void { (new RefCtor($z))->popWhole(); }\n";
    gap_only(src, "c1", "state-construct");
}

#[test]
fn f5_a_constructor_binding_its_slot_to_an_element_names_state_construct() {
    let src = "<?php\nfinal class ElemBind { /** @var list<int> */ public array $items = [];\n    \
        /** @param list<list<int>> $arr */\n    \
        public function __construct(array $arr) { $this->items = &$arr[0]; }\n    \
        public function popWhole(): void { array_pop($this->items); }\n}\n\
        /** @param list<list<int>> $a */\n\
        #[\\Steins\\Pure] function e4(array $a): void { (new ElemBind($a))->popWhole(); }\n";
    gap_only(src, "e4", "state-construct");
}

#[test]
fn f13_a_constructor_writing_through_its_slot_is_its_gap() {
    let e1 = "<?php\nfinal class OffCtor { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $arr */\n    \
        public function __construct(array $arr) { $this->items = $arr; $this->items[0] = 9; }\n}\n\
        /** @param list<int> $a */\n\
        #[\\Steins\\Pure] function e1(array $a): OffCtor { return new OffCtor($a); }\n";
    gap_only(e1, "e1", "state-construct");
    let e3 = "<?php\nfinal class EachCtor { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $arr */\n    \
        public function __construct(array $arr)\n    \
        { $this->items = $arr; foreach ($this->items as &$v) { $v = 9; } }\n}\n\
        /** @param list<int> $a */\n\
        #[\\Steins\\Pure] function e3(array $a): EachCtor { return new EachCtor($a); }\n";
    gap_only(e3, "e3", "state-construct");
    let e7 = "<?php\nfinal class Nested { /** @var array<string, list<int>> */ public array $map = [];\n    \
        /** @param array<string, list<int>> $rows */\n    \
        public function __construct(array $rows)\n    \
        { foreach ($rows as $k => $row) { $this->map[$k] = $row; } $this->map['a'][0] = 9; }\n}\n\
        /** @param array<string, list<int>> $a */\n\
        #[\\Steins\\Pure] function e7(array $a): Nested { return new Nested($a); }\n";
    gap_only(e7, "e7", "state-construct");
}

#[test]
fn f14_a_constructor_that_only_fills_its_slots_stays_silent() {
    let e2 = "<?php\nfinal class AppCtor { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $arr */\n    \
        public function __construct(array $arr) { $this->items = $arr; $this->items[] = 9; }\n}\n\
        /** @param list<int> $a */\n\
        #[\\Steins\\Pure] function e2(array $a): AppCtor { return new AppCtor($a); }\n";
    silent(e2);
    let c1 = "<?php\nfinal class Sorted { /** @var list<int> */ public array $items;\n    \
        /** @param list<int> $items */\n    \
        public function __construct(array $items) { $this->items = $items; sort($this->items); }\n}\n\
        #[\\Steins\\Pure] function c1(): Sorted { return new Sorted([3, 1, 2]); }\n";
    // `sort` over a property may reach user code (`user-code-reach`), which is no write.
    dropped(c1);
    let r2 = "<?php\nfinal class Box { /** @var list<int> */ public array $items = [3, 1];\n    \
        public function sortOwn(): void { sort($this->items); }\n}\n\
        #[\\Steins\\Pure] function r2(): void { (new Box)->sortOwn(); }\n";
    dropped(r2);
}

// ---- a clone: unplaced ------------------------------------------------------------

#[test]
fn f6_a_clone_hook_writing_below_a_slot_is_the_gap() {
    let src = "<?php\nfinal class Cb {\n    \
        /** @var list<list<int>> */ public array $items = [];\n    \
        public function __clone() { array_pop($this->items[0]); }\n}\n\
        final class Host { public Cb $b;\n    \
        public function __construct() { $this->b = new Cb(); }\n    \
        #[\\Steins\\Pure] public function copy(): Cb { return clone $this->b; }\n}\n";
    gap_only(src, "copy", "unplaced-write");
}

#[test]
fn f7_a_clone_hook_writing_a_slot_whole_is_the_gap() {
    let src = "<?php\nfinal class SortClone { /** @var list<int> */ public array $items = [3, 1];\n    \
        public function __clone() { sort($this->items); }\n}\n\
        final class K { #[\\Steins\\Pure] public function k2(SortClone $d): SortClone \
        { return clone $d; } }\n";
    gap_only(src, "k2", "unplaced-write");
}

// ---- must stay ---------------------------------------------------------------------

#[test]
fn f15_a_write_to_this_s_slot_from_a_pure_method_stays_definite() {
    for call in ["$this->popFirst();", "$this->popWhole();"] {
        let src = format!(
            "<?php\nfinal class Own {{\n    \
             /** @var list<list<int>> */ public array $items = [];\n    \
             public function popFirst(): void {{ array_pop($this->items[0]); }}\n    \
             public function popWhole(): void {{ array_pop($this->items); }}\n    \
             #[\\Steins\\Pure] public function f(): void {{ {call} }}\n}}\n"
        );
        let found = exceeded(&src);
        assert_eq!(found.len(), 1, "{call}: {found:#?}");
        assert!(found[0].message.contains("has effect writes-this"), "{found:#?}");
    }
}

#[test]
fn f16_a_property_that_is_no_slot_stays_a_gap_on_a_new_receiver() {
    let hooked = "<?php\nfinal class Hooked { /** @var list<int> */ public static array $pool = [3, 1];\n    \
        /** @var list<int> */ public array $p { &get => self::$pool; }\n    \
        public function popP(): void { array_pop($this->p); }\n}\n\
        #[\\Steins\\Pure] function c5(): void { (new Hooked)->popP(); }\n";
    let magic = "<?php\nfinal class Magic { /** @var list<int> */ public static array $pool = [3, 1];\n    \
        public function &__get(string $n): mixed { return self::$pool; }\n    \
        public function popV(): void { array_pop($this->virtual); }\n}\n\
        #[\\Steins\\Pure] function c6(): void { (new Magic)->popV(); }\n";
    let props = "<?php\nfinal class Props extends \\ArrayObject {\n    \
        public function popItems(): void { array_pop($this->items); }\n}\n\
        #[\\Steins\\Pure] function c7(): void { (new Props)->popItems(); }\n";
    for (src, caller) in [(hooked, "c5"), (magic, "c6"), (props, "c7")] {
        assert!(exceeded(src).is_empty(), "{caller}: {:#?}", exceeded(src));
        assert!(
            maybe(src).iter().any(|d| d.message.contains(caller)),
            "{caller} stays a gap: {:#?}",
            maybe(src)
        );
    }
}

// ---- a by-reference variadic -------------------------------------------------------

const VARIADIC: &str = "/** @param list<int> ...$xs */\n\
    function vFirst(array &...$xs): void { array_pop($xs[0]); }\n\
    /** @param list<int> ...$xs */\n\
    function vSecond(array &...$xs): void { array_pop($xs[1]); }\n\
    /** @param list<int> ...$xs */\n\
    function vEach(array &...$xs): void { foreach ($xs as &$x) { array_pop($x); } }\n\
    /** @param list<int> ...$xs */\n\
    function vWhole(array &...$xs): void { array_pop($xs); }\n";

fn variadic_method(name: &str, params: &str, body: &str) -> String {
    format!(
        "<?php\n{VARIADIC}final class H {{ /** @var list<int> */ public array $b = [3, 1];\n    \
         #[\\Steins\\Pure] public function {name}({params}): void {{ {body} }}\n}}\n"
    )
}

#[test]
fn f18_a_whole_write_of_a_variadic_writes_no_argument() {
    silent(&variadic_method("whole", "", "$own = [1]; vWhole($own, $this->b);"));
}

#[test]
fn f18_a_write_below_a_variadic_is_the_gap_never_a_finding() {
    for (name, params, body) in [
        ("first", "", "$own = [1]; vFirst($own, $this->b);"),
        ("second", "", "$own = [1]; vSecond($own, $this->b);"),
        ("each", "", "$own = [1]; vEach($own, $this->b);"),
        ("ownOnly", "", "$own = [1]; $own2 = [2]; vSecond($own, $own2);"),
        ("paramSecond", "array $p", "$own = [1]; vSecond($own, $p);"),
    ] {
        gap_only(&variadic_method(name, params, body), name, "unplaced-write");
    }
    let x2 = format!(
        "<?php\n/** @param list<int> ...$xs */\n\
         function v(array &...$xs): void {{ foreach ($xs as $k => $_) {{ sort($xs[$k]); }} }}\n\
         /** @param list<int> $p */\n\
         #[\\Steins\\Pure] function c(array &$p): void {{ v(foo: $p); }}\n{}",
        ""
    );
    gap_only(&x2, "c()", "unplaced-write");
}

#[test]
fn f18_a_write_below_a_variadic_over_temporaries_is_dropped() {
    dropped(&variadic_method("temps", "", "vFirst([1], [2]);"));
}
