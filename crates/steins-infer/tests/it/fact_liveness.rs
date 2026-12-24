//! Fact liveness (ADR-0110, issue #1297): no check reads a value fact, a declared lane
//! or a heap binding of a local at a point where PHP may already have written it.
//!
//! Every silent row was run on PHP 8.6 and accepted there; every kept one is a
//! `TypeError`. A silent row holds only while its twin is convicted, so each table
//! starts from a control: `ts($v)` after `$v = 5` is a finding.

use steins_db::{Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{
    CALL_ON_NON_OBJECT_ID, CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, Folder, ID, NoFold,
    check_project, without_fact_liveness,
};
use steins_syntax::ArgValue;

/// The declarations every fixture shares. A line count is kept, so a finding's line says
/// whether it is the fixture's own.
const PRELUDE: &str = r"<?php
declare(strict_types=1);
function pair(mixed $a, string $v): void {}
function pair2(string $v, mixed $a): void {}
function ts(string $v): bool { return true; }
function ti(int $v): bool { return true; }
function mutate(mixed &$x): bool { $x = 'x'; return true; }
function mutvar(mixed &...$xs): bool { foreach ($xs as $k => $_) { $xs[$k] = 'x'; } return true; }
function byval(mixed $x): bool { return true; }
function chg(): void { H::$q = 'x'; }
final class H {
    public static mixed $q;
    private mixed $r;
    public function hold(mixed &$p): void { $this->r = &$p; }
    public function set(): void { $this->r = 'x'; }
    public static function shold(mixed &$p): void { self::$q = &$p; }
    public function mut(mixed &$p): bool { $p = 'x'; return true; }
    public static function smut(mixed &$p): bool { $p = 'x'; return true; }
    public function byval(mixed $p): bool { return true; }
    public function a(mixed $m): static { return $this; }
    public function b(mixed $m): static { return $this; }
}
final class C { public function __construct(mixed &$p) { $p = 'x'; } }
final class CH {
    private mixed $r;
    public function __construct(mixed &$p) { $this->r = &$p; }
    public function set(): void { $this->r = 'x'; }
}
interface I { public function im(mixed &$p): bool; public function iv(mixed $p): bool; }
enum S: string { case A = 'a'; case B = 'b'; }
class Box { public mixed $value = 'x'; }
class IntBox { public mixed $value = 5; }
function fhold(mixed &$p): void { H::$q = &$p; }
function fhold2(mixed &$p): void { fhold($p); }
function fholdv(mixed &...$p): void { H::$q = $p; }
function fholdg(mixed &$p): void { H::$q = get_defined_vars(); }
function gen(mixed &$p): Generator { yield 1; $p = 'x'; yield 2; }
function &same(mixed &$p): mixed { return $p; }
class Prom {
    public function __construct(private mixed &$r) {}
    public function set(): void { $this->r = 'x'; }
}
final class PromChild extends Prom {}
final class PubHold { public mixed $q; public function hold(mixed &$p): void { $this->q = &$p; } }
final class Rows { public static function all(PubHold $h): array { return get_object_vars($h); } }
function keep(mixed &$e): void { H::$q = &$e; }
class PV { public function __construct(public mixed $m = null, public mixed $n = null) {} }
class PVChild extends PV {}
class NoCtor {}
class Exc extends Exception {}
trait TV { public function __construct(mixed $m) {} }
trait TR { public function __construct(mixed &$m) { $m = 'x'; } }
trait TRR { use TR; }
trait TRRR { use TRR; }
trait TVV { use TV; }
trait TAd { use TN { other as __construct; } }
trait TAb { abstract public function __construct(mixed $m = null, mixed $n = null); }
trait TN { public function other(mixed &$m): void { $m = 'x'; } }
class PTV { use TV; }
final class M { public function m(mixed $p): void {} }
final class MR { public function m(mixed &$p): void { $p = 'x'; H::$q = &$p; } }
";

const JUDGED: [&str; 4] =
    [ID, CALL_ON_NULL_ID, CALL_ON_NON_OBJECT_ID, CALL_UNDEFINED_METHOD_ID];

/// The argument and receiver findings on the fixture's own lines, as `line: message`.
fn findings(fixture: &str) -> Vec<String> {
    findings_with(fixture, &mut NoFold)
}

fn findings_with(fixture: &str, folder: &mut dyn Folder) -> Vec<String> {
    let src = format!("{PRELUDE}{fixture}\n");
    let db = SteinsDatabase::default();
    let input = SourceFile::new(&db, "main.php".to_owned(), src.into());
    let project =
        Project::new(&db, vec![input], ProjectLayout::fallback(), steins_db::PluginFacts::none());
    let own = PRELUDE.lines().count() as u32;
    check_project(&db, project, folder)
        .into_iter()
        .filter(|d| JUDGED.contains(&d.id) && d.line > own)
        .map(|d| format!("{}: {}", d.line - own, d.message))
        .collect()
}

fn assert_silent(rows: &[(&str, &str)]) {
    let convicted: Vec<String> = rows
        .iter()
        .filter_map(|(name, src)| {
            let found = findings(src);
            (!found.is_empty()).then(|| format!("{name}: {src}\n    {found:?}"))
        })
        .collect();
    assert!(convicted.is_empty(), "PHP accepts these:\n{}", convicted.join("\n"));
}

fn assert_kept(rows: &[(&str, &str)]) {
    let lost: Vec<String> = rows
        .iter()
        .filter(|(_, src)| findings(src).len() != 1)
        .map(|(name, src)| format!("{name}: {src}\n    {:?}", findings(src)))
        .collect();
    assert!(lost.is_empty(), "PHP rejects these, one finding each:\n{}", lost.join("\n"));
}

// L1: a write and another mention in the same statement.

#[test]
fn a_name_the_same_statement_writes_is_no_premise() {
    assert_silent(&[
        ("by-ref argument", "function f(): void { $v = 5; pair(mutate($v), $v); }"),
        ("embedded assignment", "function f(): void { $v = 5; pair($v = 'x', $v); }"),
        ("embedded compound", "function f(): void { $v = 5; pair($v .= '', $v); }"),
        ("embedded coalesce", "function f(): void { $v = null; pair($v ??= 'x', $v); }"),
        ("settype", "function f(): void { $v = 5; pair(settype($v, 'string'), $v); }"),
        ("echo list", "function f(): void { $v = 5; echo $v = 'x', ts($v); }"),
        (
            "write below another call",
            "function f(): void { $v = 5; pair(byval((string) mutate($v)), $v); }",
        ),
        ("destructuring", "function f(): void { $v = 5; pair([$v] = ['x'], $v); }"),
        (
            "keyed list()",
            "function f(): void { $v = 5; pair(list('k' => $v) = ['k' => 'x'], $v); }",
        ),
        ("static method", "function f(): void { $v = 5; pair(H::smut($v), $v); }"),
        ("method", "function f(H $h): void { $v = 5; pair($h->mut($v), $v); }"),
        ("interface method", "function f(I $i): void { $v = 5; pair($i->im($v), $v); }"),
        ("constructor", "function f(): void { $v = 5; pair(new C($v), $v); }"),
        ("named argument", "function f(): void { $v = 5; pair(mutate(x: $v), $v); }"),
        ("variadic by-ref", "function f(): void { $v = 5; pair(mutvar($v), $v); }"),
        ("dynamic callee", "function f(): void { $v = 5; $g = 'mutate'; pair($g($v), $v); }"),
        (
            "anonymous-class constructor",
            "function f(): void { $v = 5; pair(new class($v) { \
             public function __construct(mixed &$p) { $p = 'x'; } }, $v); }",
        ),
        (
            "hoisted match",
            "function f(): void { $v = 5; $w = [mutate($v), match (true) { default => ts($v) }]; }",
        ),
        // The #1296 review's row: the store's binding, not the env's fact.
        (
            "heap binding",
            "function f(): void { $s = new IntBox; echo ($s = new Box)->value, ts($s->value); }",
        ),
    ]);
}

#[test]
fn rows_silent_before_the_gate_stay_silent() {
    assert_silent(&[
        ("&&", "function f(): void { $v = 5; $r = mutate($v) && ts($v); }"),
        ("array", "function f(): void { $v = 5; $a = [mutate($v), ts($v)]; }"),
        ("chain", "function f(H $o): void { $v = 5; $o->a(mutate($v))->b(ts($v)); }"),
        ("condition", "function f(): void { $v = 5; if (mutate($v) && ts($v)) { echo ''; } }"),
        ("concat", "function f(): void { $v = 5; $s = mutate($v) . (ts($v) ? 'a' : 'b'); }"),
        ("ternary", "function f(): void { $v = 5; $w = mutate($v) ? ts($v) : 0; }"),
        ("suspension", "function f(mixed &$v): Generator { $v = 5; yield 1; ts($v); }"),
        (
            "assert after the hold",
            "function f(H $o): void { $v = 1; $o->hold($v); assert(is_int($v)); $o->set(); \
             ts($v); }",
        ),
        (
            "a handler",
            "function f(H $o): void { $v = 1; try { $o->hold($v); $v = 5; $o->set(); \
             throw new Exception; } catch (Exception) { ts($v); } }",
        ),
        ("by-ref parameter's own type", "function f(int &$v): void { chg(); ts($v); }"),
    ]);
}

#[test]
fn a_single_mention_or_a_proven_by_value_one_keeps_the_fact() {
    assert_kept(&[
        ("control", "function f(): void { $v = 5; ts($v); }"),
        ("by-value function", "function f(): void { $v = 5; pair(byval($v), $v); }"),
        ("by-value method", "function f(H $h): void { $v = 5; pair($h->byval($v), $v); }"),
        ("by-value interface method", "function f(I $i): void { $v = 5; pair($i->iv($v), $v); }"),
        ("by-value builtin", "function f(): void { $v = 5; pair(is_int($v), $v); }"),
        (
            "by-value anonymous class",
            "function f(): void { $v = 5; pair(new class($v) { \
             public function __construct(mixed $p) {} }, $v); }",
        ),
        ("another name written", "function f(): void { $v = 5; $w = 1; pair($w = 'x', $v); }"),
        // `$v` is written after the call returns, so the argument is the old value.
        ("the statement's own target", "function f(): void { $v = 5; $v = ts($v); }"),
    ]);
}

/// Decision D9 of #1288: the rule reads no evaluation order, so a by-value argument that
/// PHP copies before the write in a later one is given up. PHP throws the `TypeError`
/// here; an ordered exception for argument slots is the follow-up ADR-0110 leaves open.
#[test]
fn a_read_before_the_write_in_one_argument_list_is_given_up() {
    assert_silent(&[("D9", "function f(): void { $v = 5; pair2($v, mutate($v)); }")]);
}

// An anonymous class's constructor.

#[test]
fn an_anonymous_class_constructor_may_write_its_argument() {
    assert_silent(&[
        (
            "its own",
            "function f(): void { $v = 5; \
             $o = new class($v) { public function __construct(mixed &$p) { $p = 'x'; } }; ts($v); }",
        ),
        (
            "its own, by name",
            "function f(): void { $v = 5; $o = new class(b: $v, a: 1) { \
             public function __construct(mixed $a, mixed &$b) { $b = 'x'; } }; ts($v); }",
        ),
        ("the parent's", "function f(): void { $v = 5; $o = new class($v) extends CR {}; ts($v); } \
          class CR { public function __construct(mixed &$p) { $p = 'x'; } }"),
        ("a trait's", "function f(): void { $v = 5; $o = new class($v) { use TR; }; ts($v); }"),
        (
            "a trait's before the parent's",
            "function f(): void { $v = 5; $o = new class($v) extends PV { use TR; }; ts($v); }",
        ),
        (
            "a trait's trait's",
            "function f(): void { $v = 5; $o = new class($v) { use TRR; }; ts($v); }",
        ),
        (
            "a trait's trait's trait's",
            "function f(): void { $v = 5; $o = new class($v) { use TRRR; }; ts($v); }",
        ),
        (
            "a trait's trait's before the parent's",
            "function f(): void { $v = 5; $o = new class($v) extends PV { use TRR; }; ts($v); }",
        ),
        (
            "a trait's trait's, held",
            "trait TH { public function __construct(mixed &$m) { H::$q = &$m; } } \
             trait TH2 { use TH; } function f(): void { $v = 1; \
             $o = new class($v) { use TH2; }; $v = 5; chg(); ts($v); }",
        ),
        (
            "renamed in a trait",
            "function f(): void { $v = 5; $o = new class($v) { use TAd; }; ts($v); }",
        ),
        (
            "a trait's method renamed",
            "function f(): void { $v = 5; \
             $o = new class($v) { use TN { other as __construct; } }; ts($v); }",
        ),
        (
            "in a header",
            "function f(): void { $v = 5; if (new class($v) { use TR; }) { ts($v); } }",
        ),
        (
            "in a loop",
            "function f(): void { $v = 5; foreach ([1] as $i) { $o = new class($v) { use TR; }; } \
             ts($v); }",
        ),
        (
            "before a handler",
            "function f(): void { $v = 5; try { $o = new class($v) { use TR; }; \
             throw new Exception; } catch (Exception) { ts($v); } }",
        ),
        (
            "in a switch arm",
            "function f(int $k): void { $v = 5; switch ($k) { case 1: \
             $o = new class($v) { use TR; }; break; default: return; } ts($v); }",
        ),
    ]);
    assert_kept(&[
        (
            "its own by value",
            "function f(): void { $v = 5; \
             $o = new class($v) { public function __construct(mixed $p) {} }; ts($v); }",
        ),
        (
            "its own by value, by name",
            "function f(): void { $v = 5; $w = 1; $o = new class(b: $v, a: $w) { \
             public function __construct(mixed &$a, mixed $b) {} }; ts($v); }",
        ),
        ("the parent's", "function f(): void { $v = 5; $o = new class($v) extends PV {}; ts($v); }"),
        (
            "the parent's, by name",
            "function f(): void { $v = 5; $o = new class(n: $v) extends PV {}; ts($v); }",
        ),
        (
            "the parent's, unpacked",
            "function f(): void { $v = [5]; $o = new class(...$v) extends PV {}; ts($v); }",
        ),
        (
            "a grandparent's",
            "function f(): void { $v = 5; $o = new class($v) extends PVChild {}; ts($v); }",
        ),
        ("a trait's", "function f(): void { $v = 5; $o = new class($v) { use TV; }; ts($v); }"),
        (
            "a trait's trait's",
            "function f(): void { $v = 5; $o = new class($v) { use TVV; }; ts($v); }",
        ),
        (
            "a trait's trait's, past a foreign run",
            "function f(): void { $v = 5; $o = new class($v) { use TVV; }; chg(); ts($v); }",
        ),
        (
            "the parent's beside an abstract one",
            "function f(): void { $v = 5; $o = new class($v) extends PV { use TAb; }; ts($v); }",
        ),
        (
            "a trait's in the parent",
            "function f(): void { $v = 5; $o = new class($v) extends PTV {}; ts($v); }",
        ),
        (
            "a trait without one",
            "function f(): void { $v = 5; $o = new class($v) extends PV { use TN; }; ts($v); }",
        ),
        (
            "an engine class's",
            "function f(): void { $v = 'e'; $o = new class($v) extends Exception {}; ti($v); }",
        ),
        (
            "an engine class's through a project class",
            "function f(): void { $v = 'e'; $o = new class($v) extends Exc {}; ti($v); }",
        ),
        ("none", "function f(): void { $v = 5; $o = new class($v) extends NoCtor {}; ts($v); }"),
        // Not exposed either: a later foreign run cannot reach it.
        (
            "past a foreign run",
            "function f(): void { $v = 5; $o = new class($v) extends PV {}; chg(); ts($v); }",
        ),
    ]);
}

// L2: a held reference and a foreign run.

#[test]
fn a_foreign_run_forgets_a_name_a_callee_holds() {
    assert_silent(&[
        ("method", "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; $o->set(); ts($v); }"),
        (
            "guard after the hold",
            "function f(H $o): void { $v = 1; $o->hold($v); if ($v === 1) { $o->set(); ts($v); } }",
        ),
        (
            "generator",
            "function f(): void { $v = 1; $z = gen($v); $z->current(); $v = 5; $z->next(); \
             ts($v); }",
        ),
        (
            "iterated generator",
            "function f(): void { $v = 1; $z = gen($v); $z->current(); $v = 5; \
             foreach ($z as $_) {} ts($v); }",
        ),
        ("function", "function f(): void { $v = 1; fhold($v); $v = 5; chg(); ts($v); }"),
        ("passed on", "function f(): void { $v = 1; fhold2($v); $v = 5; chg(); ts($v); }"),
        ("variadic", "function f(): void { $v = 1; fholdv($v); $v = 5; chg(); ts($v); }"),
        ("get_defined_vars", "function f(): void { $v = 1; fholdg($v); $v = 5; chg(); ts($v); }"),
        ("static method", "function f(): void { $v = 1; H::shold($v); $v = 5; chg(); ts($v); }"),
        (
            "constructor",
            "function f(): void { $v = 1; $o = new CH($v); $v = 5; $o->set(); ts($v); }",
        ),
        (
            "named argument",
            "function f(H $o): void { $v = 1; $o->hold(p: $v); $v = 5; $o->set(); ts($v); }",
        ),
        (
            "first-class callable",
            "function f(H $o): void { $v = 1; $g = $o->hold(...); $g($v); $v = 5; $o->set(); \
             ts($v); }",
        ),
        (
            "PDO",
            "function f(PDOStatement $st): void { $st->bindColumn(1, $col); $col = 5; \
             $st->fetch(PDO::FETCH_BOUND); ts($col); }",
        ),
        (
            "mysqli",
            "function f(mysqli_stmt $st): void { mysqli_stmt_bind_result($st, $col); $col = 5; \
             mysqli_stmt_fetch($st); ts($col); }",
        ),
    ]);
}

#[test]
fn an_exposed_name_survives_no_run_between_the_write_and_the_read() {
    assert_silent(&[
        (
            "in one argument list",
            "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; pair($o->set(), $v); }",
        ),
        (
            "in a condition",
            "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; \
             if (is_int($v) && $o->set() === null) { ts($v); } }",
        ),
        (
            "in a match head",
            "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; \
             $x = match (true) { $o->set() === null => ts($v), default => 0 }; }",
        ),
        (
            "a stored condition",
            "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; $b = is_int($v); $o->set(); \
             if ($b) { ts($v); } }",
        ),
        (
            "exposed on one branch",
            "function f(H $o, bool $b): void { $v = 1; if ($b) { $o->hold($v); } $v = 5; \
             $o->set(); ts($v); }",
        ),
        (
            "exposed by the previous iteration",
            "function f(H $o): void { foreach ([1, 2] as $i) { $v = 5; $o->set(); ts($v); \
             $o->hold($v); } }",
        ),
        (
            "a finally",
            "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; $o->set(); \
             try { echo 1; } finally { ts($v); } }",
        ),
    ]);
}

/// A function declared more than once resolves to no one of them: a polyfill beside the
/// engine's own, the branches of a version test, two packages of stubs. PHP runs one of
/// them, so a name is held where any of them may hold it and nowhere else.
#[test]
fn a_function_declared_twice_is_read_through_each_declaration() {
    const TWICE: &str = "if (PHP_VERSION_ID < 0) { function two(mixed $p): bool { return true; } }";
    let row = |decl: &str, call: &str| {
        format!("{decl} function f(): void {{ $v = 5; {call} $v = 5; chg(); ts($v); }}")
    };
    for (decl, call) in [
        ("else { function two(mixed $p): bool { return false; } }", "two($v);"),
        ("else { function two(mixed $p, mixed &$q): bool { return false; } }", "two($v, $w);"),
        (
            "if (PHP_VERSION_ID < 0) { function is_int(mixed $x): bool { return true; } }",
            "is_int($v);",
        ),
        (
            "if (PHP_VERSION_ID < 0) { function is_int(mixed $x): bool { return true; } } \
             if (PHP_VERSION_ID < 1) { function is_int(mixed $y): bool { return true; } }",
            "is_int($v);",
        ),
    ] {
        assert_kept(&[(decl, &row(&format!("{TWICE} {decl}"), call))]);
    }
    for (decl, call) in [
        ("else { function two(mixed &$p): bool { H::$q = &$p; return false; } }", "two($v);"),
        (
            "else { function two(mixed $p, mixed &$q): bool { H::$q = &$q; return false; } }",
            "two(1, $v);",
        ),
    ] {
        assert_silent(&[(decl, &row(&format!("{TWICE} {decl}"), call))]);
    }
    // No declaration of the imported function is on record, whatever the global one does.
    let import = row("use function Other\\is_int;", "is_int($v);");
    assert_eq!(findings(&import), Vec::<String>::new());
}

#[test]
fn a_by_reference_parameter_is_exposed_from_entry() {
    assert_silent(&[
        ("closure", "function f(mixed &$v, Closure $g): void { $v = 5; $g(); ts($v); }"),
        ("function", "function f(mixed &$v): void { $v = 5; chg(); ts($v); }"),
        ("offsetSet", "function f(mixed &$v, $a): void { $v = 5; $a['k'] = 1; ts($v); }"),
        ("object", "function f(&$s): void { $s = new IntBox; chg(); ts($s->value); }"),
        ("enum case", "function f(&$s): void { $s = S::A; chg(); ti($s->value); }"),
    ]);
}

#[test]
fn an_exposed_name_keeps_its_fact_until_foreign_code_runs() {
    assert_kept(&[
        ("no call between", "function f(H $o): void { $v = 1; $o->hold($v); $v = 5; ts($v); }"),
        ("by-ref parameter", "function f(mixed &$v): void { $v = 5; ts($v); }"),
        ("a quiet builtin", "function f(mixed &$v): void { $v = 5; $n = strlen('a'); ts($v); }"),
        (
            "unset ends it",
            "function f(H $o): void { $v = 1; $o->hold($v); unset($v); $v = 5; $o->set(); \
             ts($v); }",
        ),
        (
            "the callee keeps nothing",
            "function f(H $o): void { $v = 1; mutate($v); $v = 5; $o->set(); ts($v); }",
        ),
        (
            "a builtin keeps nothing",
            "function f(H $o): void { $v = [1]; sort($v); $v = 5; $o->set(); ts($v); }",
        ),
        (
            "another name is held",
            "function f(H $o): void { $w = 1; $v = 5; $o->hold($w); $o->set(); ts($v); }",
        ),
        ("object", "function f(&$s): void { $s = new IntBox; ts($s->value); }"),
        ("enum case", "function f(&$s): void { $s = S::A; ti($s->value); }"),
        (
            "an offset write on an array",
            "function f(mixed &$v): void { $v = 5; $a = []; $a['k'] = 1; ts($v); }",
        ),
        // `$v` is bound after the foreign call returned.
        (
            "assigned from the run",
            "function f(H $o): void { $v = 1; $o->hold($v); $o->set(); $v = 5; ts($v); }",
        ),
    ]);
}

// ADR-0110 §4: every way a callee keeps its parameter.

#[test]
fn a_callee_keeps_a_reference_its_signature_or_body_lets_out() {
    let after = |hold: &str, run: &str| {
        findings(&format!("function f(H $o): void {{ $v = 1; {hold} $v = 5; {run} ts($v); }}"))
    };
    for (name, hold, run) in [
        ("promoted parameter", "$h = new Prom($v);", "$h->set();"),
        ("inherited promoted parameter", "$h = new PromChild($v);", "$h->set();"),
        ("returned by reference", "$o->hold(same($v));", "$o->set();"),
        ("returned by reference to a function", "fhold(same($v));", "chg();"),
        (
            "closure value by reference",
            "$k = function (mixed &$p) { H::$q = &$p; }; $k($v);",
            "chg();",
        ),
    ] {
        assert_eq!(after(hold, run), Vec::<String>::new(), "PHP accepts {name}");
    }
    for (name, hold, run) in [
        ("closure value", "$k = fn(int $q) => $q; $k($v);", "chg();"),
        ("closure value that only writes", "$k = function (&$q) { $q = 2; }; $k($v);", "chg();"),
        ("callable value", "$k = byval(...); $k($v);", "chg();"),
    ] {
        assert_eq!(after(hold, run).len(), 1, "PHP rejects {name}");
    }
}

/// `array_walk` hands its callback the elements by reference, so the held cell is one.
#[test]
fn a_walked_array_shares_its_elements() {
    assert_silent(&[(
        "element",
        "function f(): void { $v = ['x']; array_walk($v, keep(...)); $v[0] = 5; chg(); ts($v[0]); }",
    )]);
    assert_kept(&[(
        "no run after",
        "function f(): void { $v = ['x']; array_walk($v, keep(...)); $v = 5; ts($v); }",
    )]);
}

#[test]
fn an_engine_method_takes_its_arguments_by_value() {
    assert_kept(&[
        (
            "DateTimeInterface::format",
            "function f(DateTimeInterface $d): void { $v = '5'; $d->format($v); $v = 5; chg(); \
             ts($v); }",
        ),
        (
            "a later argument of a try body",
            "function f(PharData $d, Iterator $i): void { $v = 5; \
             try { chg(); ts($v); $d->buildFromIterator($i, $v); } finally {} }",
        ),
    ]);
    assert_silent(&[(
        "a method the engine class lacks",
        "function f(PharData $d): void { $v = 1; $d->hold($v); $v = 5; chg(); ts($v); }",
    )]);
}

// ADR-0110 §2.1: which `unset` ends exposure.

#[test]
fn only_an_unset_on_every_path_ends_exposure() {
    let row = |unset: &str| {
        findings(&format!(
            "function f(H $o, int $k): void {{ $v = 1; $o->hold($v); {unset} $v = 5; $o->set(); \
             ts($v); }}"
        ))
    };
    for unset in [
        "if ($k) { unset($v); }",
        "if ($k) { goto e; } unset($v); e:",
        "switch ($k) { case 0: unset($v); break; }",
        "switch ($k) { case 0: unset($v); break; default: break; }",
        "switch ($k) { case 0: unset($v); case 7: break; }",
        "declare(ticks=1) { if (!$k) { unset($v); } }",
        "while ($k--) { unset($v); }",
        "foreach ([1] as $i) { if ($k) { continue; } unset($v); }",
        "try { if ($k) { throw new Exception; } unset($v); } catch (Exception) {}",
        "$w = $v; unset($w);",
        "$v = [1]; unset($v[0]);",
        "$v = null;",
    ] {
        assert_eq!(row(unset), Vec::<String>::new(), "PHP accepts {unset}");
    }
    for unset in [
        "unset($v);",
        "unset($k, $v);",
        "if ($k) { unset($v); } else { unset($v); }",
        "{ unset($v); }",
    ] {
        assert_eq!(row(unset).len(), 1, "PHP rejects {unset}");
    }
}

// ADR-0110 §2.2: a write of the frame's own, through the holder.

#[test]
fn a_write_through_the_holder_forgets_what_it_holds() {
    let row = |write: &str| {
        findings(&format!(
            "function f(PubHold $h, array $a, mixed $m, ArrayAccess $s): void {{ $v = 1; $h->hold($v); \
             $h->hold($v); $v = 5; \
             {write} ts($v); }}"
        ))
    };
    for write in [
        "$h->q = 'x';",
        "$h->q .= 'x';",
        "$v = null; $h->q ??= 'x';",
        "$h?->q; $h->{'q'} = 'x';",
        "settype($h->q, 'string');",
        "[$h->q] = ['x'];",
        "foreach (['x'] as $h->q) {}",
        "foreach (['x' => 1] as $h->q => $i) {}",
        "echo $h->q = 'x';",
        "if ($h->q = 'x') {}",
        "$k = clone $h; $k->q = 'x';",
        "$b = Rows::all($h); $b['q'] = 'x';",
        "$a['k'] = 'x';",
        "$m['k'] = 'x';",
        "$s['k'] = 'x';",
        "unset($s['k']);",
        "H::$q = 'x';",
        "$GLOBALS['q'] = 'x';",
        "while (rand(0, 1)) { $h->q = 'x'; }",
        "switch (rand(0, 1)) { case 0: $h->q = 'x'; break; default: break; }",
        "try { $h->q = 'x'; } finally {}",
    ] {
        assert_eq!(row(write), Vec::<String>::new(), "PHP accepts {write}");
    }
    for write in [
        "$n = $h->q;",
        "$n = 'x';",
        "$b = Rows::all($h); $v = 5; $b[] = 'x';",
        "$n = []; $n['k'] = 'x';",
        "$n = [1]; $n['k']['j'] = 'x';",
        "$n = strlen($h->q);",
    ] {
        assert_eq!(row(write).len(), 1, "PHP rejects {write}");
    }
}

/// `f($x, $x)` binds both parameters to one variable.
#[test]
fn a_write_to_one_reference_parameter_may_write_another() {
    assert_silent(&[
        ("assignment", "function f(mixed &$a, mixed &$b): void { $a = 5; $b = 'x'; ts($a); }"),
        ("embedded", "function f(mixed &$a, mixed &$b): void { $a = 5; pair($b = 'x', $a); }"),
        ("builtin", "function f(mixed &$a, mixed &$b): void { $a = 5; settype($b, 'string'); \
         ts($a); }"),
        (
            "loop",
            "function f(mixed &$a, mixed &$b): void { $a = 5; \
             foreach ([1, 2] as $i) { if ($i === 2) { ts($a); } $b = 'x'; } }",
        ),
        (
            "foreach target",
            "function f(mixed &$a, mixed &$b): void { $a = 5; foreach (['x'] as $b) {} ts($a); }",
        ),
    ]);
    assert_kept(&[
        ("read", "function f(mixed &$a, mixed &$b): void { $a = 5; $c = $b; ts($a); }"),
        ("the written one", "function f(mixed &$a, mixed &$b): void { $b = 'x'; $a = 5; ts($a); }"),
        ("one of them", "function f(mixed &$a, mixed $b): void { $a = 5; $b = 'x'; ts($a); }"),
        (
            "after unset",
            "function f(mixed &$a, mixed &$b): void { unset($b); $a = 5; $b = 'x'; ts($a); }",
        ),
    ]);
}

/// A receiver bound in the construct by `new C` is a `C` there, though the store has yet to
/// hold it when the construct is entered.
#[test]
fn a_receiver_a_construct_binds_by_new_is_read_through_its_class() {
    let arm = |class: &str, body: &str| {
        format!("function f(): void {{ {body} }}").replace("NEW", &format!("$o = new {class};"))
    };
    for body in [
        "foreach ([1, 2] as $_) { $v = 5; NEW $o->m($v); $v = 5; chg(); ts($v); }",
        "try { $v = 5; NEW $o->m($v); $v = 5; chg(); ts($v); } catch (LogicException) {}",
    ] {
        let (by_value, by_ref) = (arm("M", body), arm("MR", body));
        assert_kept(&[("by value", &by_value)]);
        assert_silent(&[("by reference", &by_ref)]);
    }
    assert_kept(&[(
        "each handed to the other",
        "function f(): void { try { $v = 5; $o = new M; $n = new M; $o->m($v); $n->m($o); \
         $o->m($n); $v = 5; chg(); ts($v); } finally {} }",
    )]);
    // Each may hand `$v` to a receiver that is no `M` any more.
    assert_silent(&[
        (
            "rebound in between",
            "function f(): void { foreach ([1, 2] as $_) { $v = 5; $o = new M; $o = new MR; \
             $o->m($v); $v = 5; chg(); ts($v); } }",
        ),
        (
            "rebound on a branch",
            "function f(): void { foreach ([1, 2] as $i) { $v = 5; $o = new M; \
             if ($i === 1) { $o = new MR; } $o->m($v); $v = 5; chg(); ts($v); } }",
        ),
        (
            "bound after the call",
            "function f(): void { $o = new MR; foreach ([1, 2] as $_) { $v = 5; $o->m($v); \
             $o = new M; $v = 5; chg(); ts($v); } }",
        ),
        (
            "held by a later statement",
            "function be(): void { H::$q = new MR; } \
             function f(): void { foreach ([1] as $_) { foreach ([1, 2] as $i) { \
             $o = new M; if ($i === 2) { be(); $v = 5; $o->m($v); $v = 5; chg(); ts($v); } \
             fhold($o); } } }",
        ),
        (
            "written by a receiver a later iteration rebinds",
            "final class R1 { public function m(mixed &$x): void { $x = new MR; } } \
             function f(): void { foreach ([1] as $_) { $b = new M; $a = new M; \
             foreach ([1, 2] as $i) { $v = 5; $b->m($v); $a = new R1; $a->m($b); \
             $v = 5; chg(); if ($i === 2) { ts($v); } } } }",
        ),
        (
            "rebound by a later iteration of an inner loop",
            "function f(): void { foreach ([1] as $_) { $o = new M; foreach ([1, 2] as $i) { \
             $v = 5; $o->m($v); $o = new MR; $v = 5; chg(); if ($i === 2) { ts($v); } } } }",
        ),
        (
            "a foreach target",
            "function f(): void { foreach ([1] as $_) { $o = new M; foreach ([new MR] as $o) { \
             $v = 5; $o->m($v); $v = 5; chg(); ts($v); } } }",
        ),
        (
            "a foreach pattern",
            "function f(): void { foreach ([1] as $_) { $o = new M; foreach ([[new MR]] as [$o]) { \
             $v = 5; $o->m($v); $v = 5; chg(); ts($v); } } }",
        ),
        (
            "destructured",
            "function f(): void { foreach ([1] as $_) { $o = new M; [$o] = [new MR]; \
             $v = 5; $o->m($v); $v = 5; chg(); ts($v); } }",
        ),
        (
            "written by a callee",
            "function re(mixed &$o): void { $o = new MR; } \
             function f(): void { foreach ([1] as $_) { $o = new M; re($o); \
             $v = 5; $o->m($v); $v = 5; chg(); ts($v); } }",
        ),
        (
            "written through a held reference",
            "function be(): void { H::$q = new MR; } \
             function f(): void { foreach ([1] as $_) { fhold($o); $o = new M; be(); \
             $v = 5; $o->m($v); $v = 5; chg(); ts($v); } }",
        ),
        (
            "caught",
            "final class ME extends Exception { \
             public function m(mixed &$p): void { $p = 'x'; H::$q = &$p; } } \
             function f(): void { foreach ([1] as $_) { $o = new M; \
             try { throw new ME; } catch (ME $o) { $v = 5; $o->m($v); $v = 5; chg(); ts($v); } } }",
        ),
    ]);
}

/// An array whose entries the walk cannot name may share a property's cell.
#[test]
fn a_write_in_a_cast_object_reaches_the_held_cell() {
    let row = |tail: &str| {
        format!("function f(PubHold $h): void {{ $v = 1; $h->hold($v); $v = 5; {tail} ts($v); }}")
    };
    for tail in [
        "$r = (array) $h; $r['q'] = 'x';",
        "$r = (array) $h; $r['z'] = 1; $r['q'] = 'x';",
        "foreach ([1, 2] as $i) { $r = (array) $h; $r['q'] = 'x'; }",
    ] {
        assert_silent(&[("cast", &row(tail))]);
    }
    for tail in [
        "$r = (array) $h;",
        "$r = (array) $h; $r[] = 'x';",
        "$r = ['q' => 1]; $r['q'] = 'x';",
    ] {
        assert_kept(&[("no held cell", &row(tail))]);
    }
}

#[test]
fn a_builtin_that_iterates_runs_a_generator() {
    for run in ["iterator_to_array($g);", "$n = iterator_count($g);"] {
        let src = format!("function f(): void {{ $v = 1; $g = gen($v); $v = 5; {run} ts($v); }}");
        assert_eq!(findings(&src), Vec::<String>::new(), "PHP accepts {run}");
    }
}

// ADR-0110 §2.3: the gate never adds a finding.

/// Every finding of any family, by place and id.
fn places(fixture: &str) -> Vec<(u32, u32, &'static str)> {
    let src = format!("{PRELUDE}{fixture}\n");
    let db = SteinsDatabase::default();
    let input = SourceFile::new(&db, "main.php".to_owned(), src.into());
    let project =
        Project::new(&db, vec![input], ProjectLayout::fallback(), steins_db::PluginFacts::none());
    check_project(&db, project, &mut Boot).iter().map(|d| (d.line, d.column, d.id)).collect()
}

/// A forget drops a stored guard as well as a fact, and a guard silences. Each row is
/// accepted by PHP, and each was a finding of the gate's own before the ungated walk had
/// to agree.
#[test]
fn a_forgotten_guard_reports_nothing_the_ungated_walk_does_not() {
    let rows = [
        "function f(H $l): void { $has = class_exists('NopeD'); $l->a($has); chg(); \
         if ($has) { new NopeD(); } }",
        "function f(bool &$has): void { $has = class_exists('NopeD'); chg(); \
         if ($has) { new NopeD(); } }",
        "function f(bool &$has): void { $has = class_exists('NopeD'); chg(); \
         if (!$has) { return; } new NopeD(); }",
        "function f(H $l): void { $m = method_exists('H', 'nope'); fhold($m); \
         $m = method_exists('H', 'nope'); \
         chg(); if ($m) { H::nope(); } }",
        "function f(H $l): void { $m = method_exists('H', 'nope'); \
         if ($m && fhold($m) === null) { H::nope(); } }",
        "function f(?string $s, bool &$ok): void { $ok = $s !== null; chg(); \
         if ($ok) { strlen($s); } }",
        "function f(?string $s, bool &$ok): void { $ok = is_string($s); chg(); \
         if (!$ok) { return; } strlen($s); }",
        "function f(?H $s, bool &$ok): void { $ok = $s !== null; chg(); if ($ok) { $s->set(); } }",
        "function f(bool &$has): void { $has = false; if ($has) { new NopeD(); } chg(); }",
        "function f(bool &$has): void { $has = false; chg(); if ($has) { new NopeD(); } }",
        // The closure is seeded with the guards its creator held.
        "function f(bool &$has): void { $has = class_exists('NopeD'); chg(); \
         $g = function () use ($has) { if ($has) { new NopeD(); } }; }",
        "/** @param array{k?: string} $a */ \
         function f(array $a, bool &$ok): void { $ok = isset($a['k']); chg(); \
          if ($ok) { strlen($a['k']); } }",
        "/** @param array{k?: string} $a */ \
         function f(array &$a): void { if (isset($a['k'])) { chg(); strlen($a['k']); } }",
        "function f(S &$s): int { $s = S::A; chg(); return match ($s) { S::A => 1 }; }",
    ];
    // The switch works: this one is a finding only without the gate.
    let stale = "function f(mixed &$v): void { $v = 5; chg(); ts($v); }";
    let ungated = without_fact_liveness(|| places(stale));
    assert_eq!(ungated.len(), places(stale).len() + 1, "{ungated:?}");
    for row in rows {
        let ungated = without_fact_liveness(|| places(row));
        let added: Vec<_> = places(row).into_iter().filter(|p| !ungated.contains(p)).collect();
        assert_eq!(added, Vec::new(), "the gate adds findings to {row}");
    }
}

/// The invariant speaks of the ungated walk, so it holds against the analyzer without the
/// gate only while that walk is the same: the gate shares no forget with it. Each row is
/// silent without the gate, and each was a finding of both walks while one was shared.
#[test]
fn the_ungated_walk_forgets_nothing_on_the_gate_s_account() {
    for row in [
        // The invalidation set does not hold an anonymous class's arguments.
        "function f(): void { $has = class_exists('NopeD'); $o = new class($has) extends PV {}; \
         if ($has) { new NopeD; } }",
        "function f(): void { $has = class_exists('NopeD'); $o = new class(n: $has) extends PV {}; \
         if ($has) { new NopeD; } }",
        "function f(): void { $has = class_exists('NopeD'); $o = new class($has) { use TV; }; \
         if ($has) { new NopeD; } }",
        "function f(): void { $has = class_exists('NopeD'); \
         $o = new class([], $has) extends ArrayObject {}; if ($has) { new NopeD; } }",
        "function f(): void { $has = class_exists('NopeD'); $o = new class($has) { use TR; }; \
         if ($has) { new NopeD; } }",
        "function f(): void { $has = class_exists('NopeD'); $o = new class($has) extends Nope {}; \
         if ($has) { new NopeD; } }",
        // Nor does the top-level rule (#762) ask whether a builtin iterates.
        "$it = new ArrayIterator([1]); $has = class_exists('NopeD'); $n = iterator_count($it); \
         if ($has) { new NopeD; }",
        "$has = class_exists('NopeD'); $a = iterator_to_array(new ArrayIterator([1])); \
         if ($has) { new NopeD; }",
    ] {
        let guarded = |found: Vec<(u32, u32, &'static str)>| {
            found.into_iter().filter(|p| p.1 > row.find("new NopeD").unwrap() as u32).count()
        };
        assert_eq!(guarded(without_fact_liveness(|| places(row))), 0, "ungated: {row}");
        assert_eq!(guarded(places(row)), 0, "gated: {row}");
    }
    // Nor does either walk lose a proof to them.
    let kept = "function f(): void { $v = 5; $o = new class($v) extends PV {}; ts($v); }";
    assert_eq!(without_fact_liveness(|| findings(kept)).len(), 1);
    let kept = "$it = new ArrayIterator([1]); $v = 5; $n = iterator_count($it); ts($v);";
    assert_eq!(findings(kept).len(), 1);
}

/// Known behaviour, ADR-0110's open list: `(string) $o` runs a `__toString` that may write
/// `$v`, and no call spells it. #762 leaves the same route open at top level
/// (`userland_the_engine_runs_behind_a_data_signature_is_not_seen`).
#[test]
fn userland_no_call_spells_is_not_a_foreign_run() {
    let found = findings("function f(mixed &$v, $o): void { $v = 5; $s = (string) $o; ts($v); }");
    assert_eq!(found.len(), 1, "{found:?}");
}

/// An engine whose class surface is known, which the undefined-method family needs.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

/// The declared-receiver lane, its non-class arms (#1289) included, reads the same gate:
/// each callee puts a `Guest`, which has the method, where the lane says `?User` or `int`.
#[test]
fn a_declared_receiver_is_no_premise_past_a_write() {
    const CLASSES: &str = "final class User {} \
        final class Guest { public function missing(): int { return 1; } } \
        function guest(mixed &$x): bool { $x = new Guest; return true; } \
        function free(): void { H::$q = new Guest; } ";
    let check = |body: &str| findings_with(&format!("{CLASSES}{body}"), &mut Boot);
    for body in [
        "function f(?User $u): void { byval([guest($u), $u->missing()]); }",
        "function f(?User $u): void { pair(guest($u), (string) $u->missing()); }",
        "function f(int $u): void { pair(guest($u), (string) $u->missing()); }",
        "function f(User $u): void { pair($u = new Guest, (string) $u->missing()); }",
        "function f(?User $u): void { fhold($u); if ($u === null) { free(); $u->missing(); } }",
        "function f(?User $u): void { fhold($u); $u = null; free(); $u->missing(); }",
        "function f(int $u): void { fhold($u); if (is_int($u)) { free(); $u->missing(); } }",
    ] {
        assert_eq!(check(body), Vec::<String>::new(), "PHP accepts this: {body}");
    }
    for body in [
        "function f(?User $u): void { $u->missing(); }",
        "function f(int $u): void { $u->missing(); }",
        "function f(?User $u): void { fhold($u); $u = null; $u->missing(); }",
        "function f(int $u): void { fhold($u); if (is_int($u)) { $u->missing(); } }",
    ] {
        assert_eq!(check(body).len(), 1, "PHP rejects this: {body}");
    }
}
