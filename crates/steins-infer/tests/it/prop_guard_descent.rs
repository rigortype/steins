//! A guard over `$this->p` holds in a binding descent (issue #1159).
//!
//! A caller holding a freshly constructed receiver (`$c = new C; $c->verify();`)
//! descends into `verify()` with `$this->h` proven `false`, the property's default.
//! Before the fix the guard `if ($this->h === false) { return; }` evaluated
//! `Maybe` — a property read was not a comparison operand the walk could decide —
//! so the walk went on past it holding `false`, and the read after the guard was a
//! proven `TypeError` PHP never raises: PHP returns at the guard.
//!
//! The whole predicate, one test per row: (receiver proven from the heap, or a
//! parameter the walk knows nothing of) x (guard form) x (statement between the
//! guard and the use). Every expectation was decided by running the row on
//! `php -n` 8.6.0 first, with a fresh receiver and with one whose `h` was set to a
//! string by `start()`:
//!
//! ```text
//! guard                               mid          fresh receiver    started receiver
//! ----------------------------------- ------------ ----------------- ----------------
//! `=== false` + return / throw        none, call   returns / throws  ok
//! `!== false`, use inside the branch  none, call   ok                ok
//! any guard on `h`                    write false  never reached     TypeError
//! guard on another prop, `false`      any          returns           returns
//! guard on another prop, `true`       any          TypeError         ok (write: TE)
//! no guard                            any          TypeError         ok (write: TE)
//! ```
//!
//! A row the started receiver raises on keeps the finding the plain walk of the
//! method makes, whatever the receiver; a row a fresh receiver raises on keeps the
//! descent's finding; the rest are silent.

use steins_infer::{ID, check_with};
use steins_syntax::SourceTree;

#[derive(Clone, Copy)]
enum Guard {
    /// `if ($this->h === false) { return; }`
    Return,
    /// `if ($this->h !== false) { <use> }`
    NotIdentical,
    /// `if ($this->h === false) { throw …; }`
    Throw,
    /// `if ($this->o === false) { return; }` — `o` defaults to `false`.
    OtherFalse,
    /// `if ($this->t === false) { return; }` — `t` defaults to `true`.
    OtherTrue,
    /// No guard: the true positive.
    None,
}

#[derive(Clone, Copy)]
enum Mid {
    Nothing,
    /// A call to a free function that reaches no object.
    Call,
    /// `$this->h = false;`
    Write,
}

#[derive(Clone, Copy)]
enum Receiver {
    /// `$c = new C; $c->verify();` — the descent holds `$this` from the heap.
    Heap,
    /// `function drive(C $c) { $c->verify(); }` — nothing known of the receiver.
    Param,
}

fn fixture(guard: Guard, mid: Mid, recv: Receiver) -> String {
    let inner = matches!(guard, Guard::NotIdentical);
    let pad = if inner { "    " } else { "" };
    let mid = match mid {
        Mid::Nothing => String::new(),
        Mid::Call => format!("{pad}        noop();\n"),
        Mid::Write => format!("{pad}        $this->h = false;\n"),
    };
    let use_ = format!("{pad}        needString($this->h);\n");
    let ret = |prop: &str| {
        format!("        if ($this->{prop} === false) {{\n            return;\n        }}\n")
    };
    let body = match guard {
        Guard::Return => format!("{}{mid}{use_}", ret("h")),
        Guard::NotIdentical => {
            format!("        if ($this->h !== false) {{\n{mid}{use_}        }}\n")
        }
        Guard::Throw => format!(
            "        if ($this->h === false) {{\n            throw new \\LogicException('x');\n        }}\n{mid}{use_}"
        ),
        Guard::OtherFalse => format!("{}{mid}{use_}", ret("o")),
        Guard::OtherTrue => format!("{}{mid}{use_}", ret("t")),
        Guard::None => format!("{mid}{use_}"),
    };
    let caller = match recv {
        Receiver::Heap => "function drive(): void\n{\n    $c = new C;\n\n    $c->verify();\n}\n",
        Receiver::Param => "function drive(C $c): void\n{\n    $c->verify();\n}\n",
    };
    format!(
        "<?php\n\ndeclare(strict_types=1);\n\nfunction noop(): void\n{{\n}}\n\n\
         function needString(string $s): void\n{{\n}}\n\n\
         final class C\n{{\n    /**\n     * @var false|string\n     */\n    private mixed $h = false;\n\n\
         \x20   private bool $o = false;\n\n    private bool $t = true;\n\n\
         \x20   public function start(): void\n    {{\n        $this->h = 'abc';\n    }}\n\n\
         \x20   public function verify(): void\n    {{\n{body}    }}\n}}\n\n{caller}"
    )
}

/// The `type.argument-mismatch` messages the fixture produces.
fn mismatches(guard: Guard, mid: Mid, recv: Receiver) -> Vec<String> {
    let src = fixture(guard, mid, recv);
    let tree = SourceTree::parse(&src);
    check_with(&tree, &[], "t.php", &mut steins_infer::NoFold)
        .into_iter()
        .filter(|d| d.id == ID)
        .map(|d| d.message)
        .collect()
}

const FALSE_TO_SINK: &str = "argument false (from $this->h) to needString() cannot become \
    string $s — proven TypeError (strict mode)";

fn reports(guard: Guard, mid: Mid, recv: Receiver) {
    let out = mismatches(guard, mid, recv);
    assert_eq!(out, vec![FALSE_TO_SINK.to_owned()],"for:\n{}", fixture(guard, mid, recv));
}

fn silent(guard: Guard, mid: Mid, recv: Receiver) {
    let out = mismatches(guard, mid, recv);
    assert!(out.is_empty(), "expected silence, got {out:?} for:\n{}", fixture(guard, mid, recv));
}

macro_rules! row {
    ($name:ident, $verdict:ident, $guard:ident, $mid:ident, $recv:ident) => {
        #[test]
        fn $name() {
            $verdict(Guard::$guard, Mid::$mid, Receiver::$recv);
        }
    };
}

// The reported shape and its kin: a fresh receiver returns (or throws) at the guard.
row!(return_guard_heap_receiver_is_silent, silent, Return, Nothing, Heap);
row!(return_guard_then_call_heap_receiver_is_silent, silent, Return, Call, Heap);
row!(return_guard_then_write_heap_receiver_reports, reports, Return, Write, Heap);
row!(return_guard_param_receiver_is_silent, silent, Return, Nothing, Param);
row!(return_guard_then_call_param_receiver_is_silent, silent, Return, Call, Param);
row!(return_guard_then_write_param_receiver_reports, reports, Return, Write, Param);

row!(not_identical_branch_heap_receiver_is_silent, silent, NotIdentical, Nothing, Heap);
row!(not_identical_branch_call_heap_receiver_is_silent, silent, NotIdentical, Call, Heap);
row!(not_identical_branch_write_heap_receiver_reports, reports, NotIdentical, Write, Heap);
row!(not_identical_branch_param_receiver_is_silent, silent, NotIdentical, Nothing, Param);
row!(not_identical_branch_call_param_receiver_is_silent, silent, NotIdentical, Call, Param);
row!(not_identical_branch_write_param_receiver_reports, reports, NotIdentical, Write, Param);

row!(throw_guard_heap_receiver_is_silent, silent, Throw, Nothing, Heap);
row!(throw_guard_then_call_heap_receiver_is_silent, silent, Throw, Call, Heap);
row!(throw_guard_then_write_heap_receiver_reports, reports, Throw, Write, Heap);
row!(throw_guard_param_receiver_is_silent, silent, Throw, Nothing, Param);
row!(throw_guard_then_call_param_receiver_is_silent, silent, Throw, Call, Param);
row!(throw_guard_then_write_param_receiver_reports, reports, Throw, Write, Param);

// A guard on another property decides on that property's proven value.
row!(false_other_prop_guard_heap_receiver_is_silent, silent, OtherFalse, Nothing, Heap);
row!(false_other_prop_guard_then_call_heap_receiver_is_silent, silent, OtherFalse, Call, Heap);
row!(false_other_prop_guard_then_write_heap_receiver_reports, reports, OtherFalse, Write, Heap);
row!(false_other_prop_guard_param_receiver_is_silent, silent, OtherFalse, Nothing, Param);
row!(false_other_prop_guard_then_call_param_receiver_is_silent, silent, OtherFalse, Call, Param);
row!(false_other_prop_guard_then_write_param_receiver_reports, reports, OtherFalse, Write, Param);

row!(true_other_prop_guard_heap_receiver_reports, reports, OtherTrue, Nothing, Heap);
row!(true_other_prop_guard_then_call_heap_receiver_reports, reports, OtherTrue, Call, Heap);
row!(true_other_prop_guard_then_write_heap_receiver_reports, reports, OtherTrue, Write, Heap);
row!(true_other_prop_guard_param_receiver_is_silent, silent, OtherTrue, Nothing, Param);
row!(true_other_prop_guard_then_call_param_receiver_is_silent, silent, OtherTrue, Call, Param);
row!(true_other_prop_guard_then_write_param_receiver_reports, reports, OtherTrue, Write, Param);

// The true positive: no guard, and a fresh receiver reaches the read with `false`.
row!(unguarded_heap_receiver_reports, reports, None, Nothing, Heap);
row!(unguarded_then_call_heap_receiver_reports, reports, None, Call, Heap);
row!(unguarded_then_write_heap_receiver_reports, reports, None, Write, Heap);
row!(unguarded_param_receiver_is_silent, silent, None, Nothing, Param);
row!(unguarded_then_call_param_receiver_is_silent, silent, None, Call, Param);
row!(unguarded_then_write_param_receiver_reports, reports, None, Write, Param);

/// The same decision outside a descent: a local object the walk allocated, read
/// through its public property after a guard on it.
#[test]
fn a_guard_on_a_local_objects_property_holds_and_its_negation_still_reports() {
    let class = "final class P\n{\n    /**\n     * @var false|string\n     */\n    \
        public mixed $h = false;\n}\n";
    let run = |op: &str| {
        let src = format!(
            "<?php\n\ndeclare(strict_types=1);\n\nfunction needString(string $s): void\n{{\n}}\n\n\
             {class}\nfunction drive(): void\n{{\n    \
             $p = new P;\n    if ($p->h {op} false) {{\n        return;\n    }}\n    \
             needString($p->h);\n}}\n"
        );
        let tree = SourceTree::parse(&src);
        check_with(&tree, &[], "t.php", &mut steins_infer::NoFold)
            .into_iter()
            .filter(|d| d.id == ID)
            .map(|d| d.message)
            .collect::<Vec<_>>()
    };
    assert!(run("===").is_empty(), "`=== false` returns for the fresh object");
    assert_eq!(
        run("!=="),
        vec![
            "argument false (from $p->h) to needString() cannot become string $s — proven \
             TypeError (strict mode)"
                .to_owned()
        ],
    );
}

// ---------------------------------------------------------------------------
// The PR #1164 review: a slot fact the guard must not decide on. Each pair is a
// `tp` (PHP raises at `needArray(42)`, past a guard that does not return) and an
// `fp` (PHP takes the `$x = []` arm), run on `php -n` 8.6.0 first. The full
// predicate is `prop_slot_reads.rs`; these are the guard positions of its two
// families.
// ---------------------------------------------------------------------------

/// `needArray(42)` past a guard on `$read` that returns when it is `false`.
fn guarded_literal(classes: &str, setup: &str, read: &str) -> String {
    format!(
        "<?php\n\ndeclare(strict_types=1);\n\nfunction needArray(array $a): void\n{{\n}}\n\n\
         {classes}\nfunction w(): void\n{{\n{setup}    if ({read} === false) {{\n        \
         return;\n    }}\n    needArray(42);\n}}\n"
    )
}

/// `needArray($x)` where `$x` becomes an array only when `$read` is not `false`.
fn guarded_arm(classes: &str, setup: &str, read: &str) -> String {
    format!(
        "<?php\n\ndeclare(strict_types=1);\n\nfunction needArray(array $a): void\n{{\n}}\n\n\
         {classes}\nfunction w(): void\n{{\n{setup}    $x = 1;\n    if ({read} !== false) {{\n\
         \x20       $x = [];\n    }}\n    needArray($x);\n}}\n"
    )
}

fn messages(src: &str) -> Vec<String> {
    let tree = SourceTree::parse(src);
    check_with(&tree, &[], "t.php", &mut steins_infer::NoFold)
        .into_iter()
        .filter(|d| d.id == ID)
        .map(|d| d.message)
        .collect()
}

const CLONE_OWN: &str = "class P\n{\n    public $h = false;\n\n    public function __clone()\n    \
    {\n        $this->h = 'x';\n    }\n}\n";
const CLONE_INHERITED: &str = "class B\n{\n    public $h = false;\n\n    public function \
    __clone()\n    {\n        $this->h = 'x';\n    }\n}\n\nfinal class P extends B\n{\n}\n";
const CLONE_SETUP: &str = "    $p = new P;\n    $q = clone $p;\n";
const GET_PRIVATE: &str = "class P\n{\n    private $h = false;\n\n    public function __get($n)\n    \
    {\n        return 'x';\n    }\n}\n";
const GET_PROTECTED: &str = "class P\n{\n    protected $h = false;\n\n    public function \
    __get($n)\n    {\n        return 'x';\n    }\n}\n";
const NEW_SETUP: &str = "    $p = new P;\n";

#[test]
fn a_clone_whose_own_clone_hook_rewrites_the_slot_keeps_the_guard_undecided() {
    let tp = guarded_literal(CLONE_OWN, CLONE_SETUP, "$q->h");
    assert_eq!(messages(&tp).len(), 1, "PHP raises past the guard:\n{tp}");
    let fp = guarded_arm(CLONE_OWN, CLONE_SETUP, "$q->h");
    assert!(messages(&fp).is_empty(), "PHP takes the array arm:\n{fp}");
}

#[test]
fn a_clone_whose_inherited_clone_hook_rewrites_the_slot_keeps_the_guard_undecided() {
    let tp = guarded_literal(CLONE_INHERITED, CLONE_SETUP, "$q->h");
    assert_eq!(messages(&tp).len(), 1, "PHP raises past the guard:\n{tp}");
    let fp = guarded_arm(CLONE_INHERITED, CLONE_SETUP, "$q->h");
    assert!(messages(&fp).is_empty(), "PHP takes the array arm:\n{fp}");
}

#[test]
fn a_clone_with_no_clone_hook_still_decides_the_guard() {
    // PHP returns at the guard: the copy's `h` is the original's `false`.
    let class = "final class P\n{\n    public $h = false;\n}\n";
    assert!(messages(&guarded_literal(class, CLONE_SETUP, "$q->h")).is_empty());
}

#[test]
fn a_private_property_read_from_outside_goes_through_get_and_keeps_the_guard_undecided() {
    let tp = guarded_literal(GET_PRIVATE, NEW_SETUP, "$p->h");
    assert_eq!(messages(&tp).len(), 1, "PHP raises past the guard:\n{tp}");
    let fp = guarded_arm(GET_PRIVATE, NEW_SETUP, "$p->h");
    assert!(messages(&fp).is_empty(), "PHP takes the array arm:\n{fp}");
}

#[test]
fn a_protected_property_read_from_outside_goes_through_get_and_keeps_the_guard_undecided() {
    let tp = guarded_literal(GET_PROTECTED, NEW_SETUP, "$p->h");
    assert_eq!(messages(&tp).len(), 1, "PHP raises past the guard:\n{tp}");
}
