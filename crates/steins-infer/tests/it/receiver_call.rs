//! `e->m(args)`, `e` a call, is judged as `$v = e; $v->m(args);` is (ADR-0109 §5, issue #945).
//! Every row was run on PHP 8.6.1 with no ini file; where a row reports, PHP throws.

use steins_infer::{Diagnostic, Folder, check_with};
use steins_syntax::{ArgValue, SourceTree};

/// A ready boot surface with no resident homonyms, so the absence families speak.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
    fn boot_surface_function(&mut self, fqn: &str) -> Option<bool> {
        Some(["strval", "random_int", "method_exists", "is_callable"].contains(&fqn.trim_start_matches('\\')))
    }
}

const PRELUDE: &str = "<?php
declare(strict_types=1);
interface Named { public function name(): string; }
class User implements Named {
    public function name(): string { return 'n'; }
    public function self(): static { return $this; }
    public function take(int $i): string { return 'x'; }
    public function two(int $a, int $b): string { return 'x'; }
    private function hid(): int { return 1; }
    public function maybe(): ?User { return null; }
    public function is(): bool { return false; }
    public function has(string $m): bool { return method_exists($this, $m); }
    public function nl(int $i): ?User { return null; }
}
final class Fin { public function name(): string { return 'n'; } }
class Base {}
class Open extends Base { public function extra(): int { return 1; } }
class Magic { public function __call(string $n, array $a): mixed { return 1; } }
class Repo {
    public function find(): User { return new User(); }
    public function fin(): Fin { return new Fin(); }
    public function open(): Base { return new Open(); }
    public static function sfind(): User { return new User(); }
    public function me(): static { return $this; }
    public function make(int $i) { return new User(); }
    public function bare() { return new User(); }
    public static function smake() { return new User(); }
}
final class Acc {
    public ?User $u = null;
    public function set(): string { $this->u = new User(); return 's'; }
    public function get() { return $this->u; }
    public function past(mixed ...$x) { return $this->u; }
    public int $hook { get { $this->u = new User(); return 1; } }
    public function __toString(): string { $this->u = new User(); return 's'; }
}
final class Need {
    public function s(string $s): string { return $s; }
}
function makeUserFrom(int $x) { return new User(); }
function makeUser($q = null) { if ($q === null) { return new User(); } return 3; }
function makeNul() { return null; }
function makeOpen(): Base { return new Open(); }
function makeMagic(): Magic { return new Magic(); }
function typed(int $x): User { return new User(); }
function fin(): Fin { return new Fin(); }
function iface(): Named { return new User(); }
function union(int $x): User|Fin { return $x > 0 ? new User() : new Fin(); }
function maybeUser(bool $b): ?User { return $b ? new User() : null; }
function nul(int $x) { return null; }
function num(int $x) { return $x; }
function inum(): int { return 1; }
function nev(int $x): never { throw new RuntimeException('never'); }
function voi(int $x): void {}
function gen(int $x) { yield 1; }
function cur() { return $GLOBALS['cu']; }
function id(mixed $x) { return $x; }
function deep(mixed $v) { return id($v)->name(); }
function need(mixed $x): Need { return new Need(); }
function setAcc(Acc $a): int { $a->u = new User(); return 1; }
function past(Acc $a, mixed ...$x) { return $a->u; }
function all(mixed ...$x): void {}
";

/// The findings of `function t() { <body> }`, apart from the signature ids the bare
/// fixtures invite.
fn findings(body: &str) -> Vec<Diagnostic> {
    let src = format!("{PRELUDE}function t() {{ {body} }}\n");
    let tree = SourceTree::parse(&src);
    assert!(tree.parse_errors().is_empty(), "{src}: {:?}", tree.parse_errors());
    check_with(&tree, tree.functions(), "t.php", &mut Boot)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped.") && !d.id.starts_with("debug."))
        .collect()
}

fn ids(body: &str) -> Vec<&'static str> {
    findings(body).into_iter().map(|d| d.id).collect()
}

/// A receiver: what stands before it, its links, and how a message names it.
type Form = (&'static str, &'static [&'static str], &'static str);

const FORMS: &[Form] = &[
    ("", &["makeUserFrom(1)"], "makeUserFrom()"),
    ("", &["typed(1)"], "typed()"),
    // These pass nothing, and the summary of a walk that binds nothing answers them (#1174).
    ("", &["makeUser()"], "makeUser()"),
    ("", &["makeUser()", "->self()"], "makeUser()->self()"),
    ("", &["Repo::smake()"], "Repo::smake()"),
    ("$o = new Repo();", &["$o->bare()"], "$o->bare()"),
    ("", &["makeNul()"], "makeNul()"),
    ("", &["fin()"], "fin()"),
    ("", &["Repo::sfind()"], "Repo::sfind()"),
    ("$o = new Repo();", &["$o->find()"], "$o->find()"),
    ("$o = new Repo();", &["$o->fin()"], "$o->fin()"),
    ("$o = new Repo();", &["$o->make(1)"], "$o->make()"),
    ("", &["(new Repo())->find()"], "(new Repo())->find()"),
    ("", &["(new Repo())->open()"], "(new Repo())->open()"),
    ("$o = new Repo();", &["$o->me()", "->find()", "->self()"], "$o->me()->find()->self()"),
    ("", &["makeUserFrom(1)", "->self()"], "makeUserFrom()->self()"),
    ("", &["makeUserFrom(1)", "->name()"], "makeUserFrom()->name()"),
    ("$o = new Repo();", &["$o?->find()"], "$o?->find()"),
    ("$o = new Repo();", &["$o->find()", "?->self()"], "$o->find()?->self()"),
    ("", &["union(1)"], "union()"),
    ("", &["maybeUser(false)"], "maybeUser()"),
    ("", &["maybeUser(true)"], "maybeUser()"),
    ("$o = new User();", &["$o->maybe()"], "$o->maybe()"),
    ("", &["iface()"], "iface()"),
    ("", &["makeOpen()"], "makeOpen()"),
    ("", &["makeMagic()"], "makeMagic()"),
    ("", &["nul(1)"], "nul()"),
    ("", &["num(3)"], "num()"),
    ("", &["inum()"], "inum()"),
    ("", &["nev(1)"], "nev()"),
    ("", &["voi(1)"], "voi()"),
    ("", &["gen(1)"], "gen()"),
    ("", &["cur()"], "cur()"),
];

const CALLS: &[&str] = &[
    "->missing()", "?->missing()", "->name()", "?->name()", "->take('a')", "->two(1)", "->hid()",
    "->extra()",
];

/// `%` is the call.
const POSITIONS: &[&str] = &[
    "%;",
    "$q = %;",
    "$q = $w = %;",
    "[$q] = %;",
    "echo %;",
    "return %;",
    "throw %;",
    "all(1, %);",
    "all([%]);",
    "if (%) { echo 1; }",
    "while (%) { break; }",
    "foreach (% as $q) {}",
    "$q = random_int(0, 1) ? % : 1;",
    "$q = random_int(0, 1) && %;",
    "$q = % ?? 1;",
    "$q = match (random_int(0, 1)) { 0 => %, default => 1 };",
    "$q = % |> strval(...);",
    "$q = isset(%->foo);",
    "@%;",
];

/// What each of `bodies` draws, the slot or variable `var` spelled as `name`. One file holds
/// them all, a function to a line.
fn said(bodies: &[String], name: &str, var: &str) -> Vec<Vec<(&'static str, String)>> {
    let functions: String =
        bodies.iter().enumerate().map(|(i, b)| format!("function t{i}() {{ {b} }}\n")).collect();
    let tree = SourceTree::parse(&format!("{PRELUDE}{functions}"));
    assert!(tree.parse_errors().is_empty(), "{functions}: {:?}", tree.parse_errors());
    let first = u32::try_from(PRELUDE.lines().count()).unwrap() + 1;
    let mut out = vec![Vec::new(); bodies.len()];
    for d in check_with(&tree, tree.functions(), "t.php", &mut Boot) {
        if d.line >= first && !d.id.starts_with("untyped.") && !d.id.starts_with("debug.") {
            out[(d.line - first) as usize].push((d.id, d.message.replace(var, name)));
        }
    }
    out.iter_mut().for_each(|found| found.sort());
    out
}

/// The invariant of ADR-0109 §5, over the product of the tables above, none of which writes
/// its receiver twice: with a second use of it that is read, D24 declines and what is left is
/// within what the two statements report.
#[test]
fn a_call_on_a_call_reports_what_the_two_statements_report() {
    let mut spoke = 0;
    for (setup, links, name) in FORMS {
        let mut named = String::new();
        let mut held = String::new();
        for (i, link) in links.iter().enumerate() {
            named += &format!(" $zz{i} = {held}{link};");
            held = format!("$zz{i}");
        }
        let rows = || CALLS.iter().flat_map(|c| POSITIONS.iter().map(move |p| (c, p)));
        let direct: Vec<_> = rows()
            .map(|(c, p)| format!("{setup} {}", p.replace('%', &format!("{}{c}", links.concat()))))
            .collect();
        let twin: Vec<_> = rows()
            .map(|(c, p)| format!("{setup}{named} {}", p.replace('%', &format!("{held}{c}"))))
            .collect();
        let (one, two) = (said(&direct, name, "\0"), said(&twin, name, &held));
        for (i, (one, two)) in one.iter().zip(&two).enumerate() {
            assert_eq!(one, two, "{}\n{}", direct[i], twin[i]);
            spoke += usize::from(!one.is_empty());
        }
        // `all(…)` after each: the receiver again, as an argument.
        let again = |bodies: &[String]| -> Vec<_> {
            bodies.iter().map(|b| format!("{b} all({});", links.concat())).collect()
        };
        let receiver = |id: &&str| id.starts_with("call.on-") || *id == "call.undefined-method";
        let e = said(&[format!("{setup} {};", links.concat())], name, "\0").remove(0);
        let declined = said(&again(&direct), name, "\0");
        for (i, (left, two)) in declined.iter().zip(&two).enumerate() {
            assert!(left.iter().all(|f| two.contains(f)), "{}: {left:?}", direct[i]);
            assert!(
                left.iter().all(|f| !receiver(&f.0) || e.contains(f)),
                "{}: {left:?}",
                direct[i]
            );
        }
    }
    assert!(spoke > 500, "the product is mostly silent: {spoke}");
}

#[test]
fn a_call_on_a_call_php_refuses_is_reported() {
    for (body, id) in [
        ("makeUserFrom(1)->missing();", "call.undefined-method"),
        ("(new Repo())->find()->missing();", "call.undefined-method"),
        ("Repo::sfind()->missing();", "call.undefined-method"),
        ("(makeUserFrom(1))->missing();", "call.undefined-method"),
        ("makeUserFrom(1)->self()->self()->missing();", "call.undefined-method"),
        ("makeUserFrom(1)->hid();", "call.inaccessible-method"),
        ("makeUserFrom(1)->take('a');", "type.argument-mismatch"),
        ("makeUserFrom(1)->two(1);", "call.too-few-arguments"),
        ("nul(1)->name();", "call.on-null"),
        ("makeUser()->missing();", "call.undefined-method"),
        ("makeUser()->self()->missing();", "call.undefined-method"),
        ("Repo::smake()->missing();", "call.undefined-method"),
        ("makeNul()->name();", "call.on-null"),
        ("maybeUser(false)->name();", "call.on-null"),
        ("num(1)->name();", "call.on-non-object"),
        ("makeUserFrom(1)->name()->x();", "call.on-non-object"),
        // Judged in the body a call binds, as the statement's own.
        ("deep(null);", "call.on-null"),
        ("deep(3);", "call.on-non-object"),
        ("$f = fn () => makeUserFrom(1)->missing(); $f();", "call.undefined-method"),
        ("$f = function () { nul(1)->name(); }; $f();", "call.on-null"),
    ] {
        assert_eq!(ids(body), [id], "{body}");
    }
}

#[test]
fn a_call_on_a_call_php_runs_is_silent() {
    for body in [
        "makeUserFrom(1)->name();",
        "makeUser()->self()->name();",
        "makeOpen()->extra();",
        "makeMagic()->anything();",
        "cur()->name();",
        "maybeUser(true)?->name();",
        "maybeUser(true)->name();",
        "(new Repo())->open()->extra();",
        "deep(new User());",
        "return; nul(1)->foo();",
        // PHP evaluates nothing past a `?->` on null, parentheses or not.
        "nul(1)?->foo()->bar()->baz();",
        "$q = (nul(1)?->foo())->bar();",
        "$q = nul(1)?->foo(nul(1)->bar());",
        // A test on a call says nothing of the next call, so nothing is known either way.
        "$a = new Acc(); $a->u = null; if ($a->get()) { $a->get()->name(); }",
        "$a = new Acc(); $a->u = null; $q = $a->get() !== null ? $a->get()->name() : 1;",
    ] {
        assert_eq!(ids(body), Vec::<&str>::new(), "{body}");
    }
}

/// A test on a call, each a program PHP runs cleanly to the end because the call fails it: any
/// other use of the receiver that is read declines it (D24, `steins-syntax`'s `lower_tested`).
#[test]
fn a_receiver_the_body_also_tests_is_not_judged() {
    for body in [
        "if (method_exists(typed(1), 'nope')) { typed(1)->nope(); }",
        "if (!method_exists(typed(1), 'nope')) { return; } typed(1)->nope();",
        "if (is_callable([typed(1), 'nope'])) { typed(1)->nope(); }",
        "if (typed(1) instanceof Magic) { typed(1)->nope(); }",
        "$q = typed(1) instanceof Magic ? typed(1)->nope() : 1;",
        "if (typed(1)::class === 'X') { typed(1)->nope(); }",
        "if (isset(typed(1)->z)) { typed(1)->nope(); }",
        "if (nul(1)) { nul(1)->name(); }",
        "if (!nul(1)) { return; } nul(1)->name();",
        "if (nul(1) !== null) { nul(1)->name(); }",
        "$t = nul(1); if ($t) { nul(1)->name(); }",
        "nul(1) ?? exit(); nul(1)->name();",
        "if (match (nul(1)) { null => false, default => true }) { nul(1)->name(); }",
        "while (nul(1)) { nul(1)->name(); }",
        "if (nul(1)?->name()) { nul(1)->name(); }",
        "if (nul(1)) { $f = fn () => nul(1)->name(); $f(); }",
        "if (nul(1)) { nul( 1 )->name(); }",
        "if (nul(1)) { nul(1)->name()->x(); }",
        "$q = nul(1) ? (1 |> nul(1)->name(...)) : 1;",
        // The test is a method of the receiver.
        "if (makeUserFrom(1)->is()) { makeUserFrom(1)->nope(); }",
        "if (makeUserFrom(1)->has('nope')) { makeUserFrom(1)->nope(); }",
        "if (makeUserFrom(1)->self()->is()) { makeUserFrom(1)->nope(); }",
        "if (!makeUserFrom(1)->is()) { return; } makeUserFrom(1)->nope();",
        "$q = makeUserFrom(1)->is(); if ($q) { makeUserFrom(1)->nope(); }",
        "if (makeUserFrom(1)->nl(1)) { makeUserFrom(1)->nope(); }",
        "$q = makeUserFrom(1)->is() ? makeUserFrom(1)->nope() : 1;",
        "$q = match (makeUserFrom(1)->is()) { true => makeUserFrom(1)->nope(), false => 1 };",
        "makeUserFrom(1)->is() && makeUserFrom(1)->nope();",
        "makeUserFrom(1)->nl(1)?->take(makeUserFrom(1)->nope());",
        // Printing the test's value beside it changes nothing.
        "echo makeUserFrom(1)->name(); if (makeUserFrom(1)->is()) { echo makeUserFrom(1)->nope(); }",
        "echo makeUserFrom(1)->is() ? makeUserFrom(1)->nope() : 1;",
        "echo makeUserFrom(1)->is() && makeUserFrom(1)->nope();",
        "echo 'a' . (makeUserFrom(1)->is() ? makeUserFrom(1)->nope() : 1);",
        "echo makeUserFrom(1)->nl(1)?->take(makeUserFrom(1)->nope());",
        "if (print makeUserFrom(1)->is()) {} elseif (makeUserFrom(1)->is()) { makeUserFrom(1)->nope(); }",
        "$r = new Repo(); if ($r->me() instanceof Magic) { $r->me()->fin()->nope(); }",
    ] {
        assert_eq!(ids(body), Vec::<&str>::new(), "{body}");
    }
    // A chain whose value is dropped is no test, and neither is another call.
    for (body, id) in [
        ("makeUserFrom(1)->name(); makeUserFrom(1)->missing();", "call.undefined-method"),
        ("makeUserFrom(1)->missing(); makeUserFrom(1)->name();", "call.undefined-method"),
        ("makeUserFrom(1)->self()->name(); makeUserFrom(1)->missing();", "call.undefined-method"),
        ("makeUserFrom(1)->name(); $q = makeUserFrom(1)->missing();", "call.undefined-method"),
        // Neither is one a statement prints whole (D27).
        ("echo makeUserFrom(1)->name(); echo makeUserFrom(1)->missing();", "call.undefined-method"),
        ("echo makeUserFrom(1)->missing(); echo makeUserFrom(1)->name();", "call.undefined-method"),
        ("echo makeUserFrom(1)->name(), makeUserFrom(1)->missing();", "call.undefined-method"),
        ("echo makeUserFrom(1)->missing(), makeUserFrom(1)->name();", "call.undefined-method"),
        ("echo (makeUserFrom(1)->name()); makeUserFrom(1)->missing();", "call.undefined-method"),
        ("print makeUserFrom(1)->name(); makeUserFrom(1)->missing();", "call.undefined-method"),
        (
            "?><?= makeUserFrom(1)->name() ?><p><?= makeUserFrom(1)->missing() ?></p><?php ",
            "call.undefined-method",
        ),
        (
            "foreach ([1, 2] as $i) { echo makeUserFrom(1)->name(); } echo makeUserFrom(1)->missing();",
            "call.undefined-method",
        ),
        (
            "$g = function () { echo makeUserFrom(1)->name(); }; $g(); makeUserFrom(1)->missing();",
            "call.undefined-method",
        ),
        ("all(makeUserFrom(1)->missing());", "call.undefined-method"),
        ("if (makeUserFrom(2)) { makeUserFrom(1)->missing(); }", "call.undefined-method"),
    ] {
        assert_eq!(ids(body), [id], "{body}");
    }
}

/// What PHP does before the receiver, and what the receiver does before the arguments. Each
/// row reports where `%` runs nothing, and is silent where it fills `$a->u`.
#[test]
fn a_receiver_is_judged_in_the_order_php_evaluates() {
    for body in ["$x = 1; need($x = 's')->s($x);", "$x = 1; need(1)->s($x = 's');"] {
        assert_eq!(ids(body), Vec::<&str>::new(), "{body}");
    }
    for row in [
        "all(%, $a->get()->name());",
        "$q = [%, $a->get()->name()];",
        // In the receiver's own arguments.
        "$a->past(%)->name();",
        "all($a->past(%)->name());",
        "past($a, %)->name();",
    ] {
        let with = |call: &str| format!("$a = new Acc(); $a->u = null; {}", row.replace('%', call));
        for quiet in ["1", "$a", "[1, $a]", "-1", "E_ALL", "User::class", "strval(...)"] {
            let quiet = with(quiet);
            assert!(ids(&quiet).contains(&"call.on-null"), "{quiet}: {:?}", ids(&quiet));
        }
        for writer in [
            "$a->set()", "setAcc($a)", "$a->u = new User()", "$a |> setAcc(...)",
            "new class($a) { function __construct($a) { $a->u = new User(); } }", "$a->hook",
            "\"x$a\"", "'x' . $a", "(string) $a", "eval('$a->u = new User();')", "@$a->set()",
            "(function () use ($a) { $a->u = new User(); return 1; })()", "[$a->set()]",
            "random_int(1, 1) ? $a->set() : 1", "match (true) { default => $a->set() }",
            "...(function () use ($a) { $a->u = new User(); yield 1; })()",
        ] {
            let body = with(writer);
            assert_eq!(ids(&body), Vec::<&str>::new(), "{body}");
        }
    }
}

/// `echo a, b` prints `a` before it evaluates `b`, and printing an object converts it.
#[test]
fn an_echo_operand_is_printed_before_the_next_is_evaluated() {
    for (operands, found) in [
        ("1, $a->get()->name()", true),
        ("$a->get()->name(), $a", true),
        ("$a, $a->get()->name()", false),
        ("($a), $a->get()->name()", false),
        ("$a->set(), $a->get()->name()", false),
        ("1, $a->hook, $a->get()->name()", false),
        // Printing these runs nothing, read off the syntax alone.
        ("'a', $a->get()->name()", true),
        ("(1), $a->get()->name()", true),
        ("-1, +1.5, (-1), $a->get()->name()", true),
        ("Acc::class, \\Acc::CLASS, (Acc::class), $a->get()->name()", true),
        ("__LINE__, __FUNCTION__, (__DIR__), $a->get()->name()", true),
        ("true, FALSE, null, (null), $a->get()->name()", true),
        ("-1, $a, $a->get()->name()", false),
        ("(string) $a, $a->get()->name()", false),
        ("\"$a\", $a->get()->name()", false),
    ] {
        for (before, after) in [("echo ", ";"), ("?><?= ", " ?><?php ")] {
            let body = format!("$a = new Acc(); $a->u = null; {before}{operands}{after}");
            let expected: &[&str] = if found { &["call.on-null"] } else { &[] };
            assert_eq!(ids(&body), expected, "{body}");
        }
    }
    // Lost, though PHP throws: a variable or a constant may hold an object with a `__toString`.
    for operand in ["$i", "PHP_EOL"] {
        let body = format!("$a = new Acc(); $a->u = null; $i = 1; echo {operand}, $a->get()->name();");
        assert_eq!(ids(&body), Vec::<&str>::new(), "{body}");
    }
}

/// A pipe is no call the lowering keeps as a receiver, and its finding would start before the
/// pipe, outside what the second reading contributes (PHP throws).
#[test]
fn a_pipe_result_as_receiver_stays_silent() {
    assert_eq!(ids("(1 |> makeUserFrom(...))->missing();"), Vec::<&str>::new());
}

/// A pipe into `f()->m(...)` is that call, and is judged as the written one (PHP throws).
#[test]
fn a_pipe_into_a_method_of_a_call_is_judged() {
    for (body, id) in [
        ("1 |> makeUserFrom(1)->missing(...);", "call.undefined-method"),
        ("$q = 'a' |> makeUserFrom(1)->take(...);", "type.argument-mismatch"),
        ("$q = 1 |> makeUserFrom(1)->two(...);", "call.too-few-arguments"),
        ("$q = 1 |> nul(1)->name(...);", "call.on-null"),
        ("if (1 |> nul(1)->name(...)) {}", "call.on-null"),
    ] {
        assert_eq!(ids(body), [id], "{body}");
    }
    assert_eq!(ids("$q = 1 |> makeUserFrom(1)->take(...);"), Vec::<&str>::new());
}

/// The statement after `e->m()` sees what it saw when `e->m()` was opaque.
#[test]
fn the_binding_stays_out_of_the_flow() {
    let dumps = |body: &str| -> Vec<String> {
        let src = format!("{PRELUDE}function t() {{ {body} }}\n");
        let tree = SourceTree::parse(&src);
        check_with(&tree, tree.functions(), "t.php", &mut Boot)
            .into_iter()
            .filter(|d| d.id == "debug.type")
            .map(|d| d.message)
            .collect()
    };
    for (call, opaque) in [
        // Both are a barrier, or an assignment of an unknown value.
        ("typed(1)->name();", "$f()->name();"),
        ("$q = typed(1)->name();", "$q = $f()->name();"),
        ("nev(1)->name();", "$f()->name();"),
        ("$q = nev(1)->name();", "$q = $f()->name();"),
        ("$q = nul(1)->name();", "$q = $f()->name();"),
        ("if (nul(1)->name()) {}", "if ($f()->name()) {}"),
    ] {
        let around = |statement: &str| {
            dumps(&format!(
                "$x = 1; $a = new Acc(); $f = $GLOBALS['f']; {statement} \
                 \\PHPStan\\dumpType($x); \\PHPStan\\dumpType($a); \\PHPStan\\dumpType($a->u);"
            ))
        };
        let seen = around(call);
        assert_eq!(seen.len(), 3, "{call}");
        assert_eq!(seen, around(opaque), "{call}");
    }
}
