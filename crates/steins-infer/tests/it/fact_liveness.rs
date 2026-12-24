//! Fact liveness (ADR-0110, issue #1297): no check reads a value fact, a declared lane
//! or a heap binding of a local at a point where PHP may already have written it.
//!
//! Every silent row was run on PHP 8.6 and accepted there; every kept one is a
//! `TypeError`. A silent row holds only while its twin is convicted, so each table
//! starts from a control: `ts($v)` after `$v = 5` is a finding.

use steins_db::{Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{
    CALL_ON_NON_OBJECT_ID, CALL_ON_NULL_ID, CALL_UNDEFINED_METHOD_ID, Folder, ID, NoFold,
    check_project,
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

// The invalidation set.

#[test]
fn an_anonymous_class_constructor_may_write_its_argument() {
    assert_silent(&[(
        "anonymous class",
        "function f(): void { $v = 5; \
         $o = new class($v) { public function __construct(mixed &$p) { $p = 'x'; } }; ts($v); }",
    )]);
    assert_kept(&[(
        "by-value anonymous class",
        "function f(): void { $v = 5; \
         $o = new class($v) { public function __construct(mixed $p) {} }; ts($v); }",
    )]);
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
            "function f(): void { $v = 1; $z = gen($v); $z->current(); $v = 5; $z->next(); ts($v); }",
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

#[test]
fn a_by_reference_parameter_is_exposed_from_entry() {
    assert_silent(&[
        ("closure", "function f(mixed &$v, Closure $g): void { $v = 5; $g(); ts($v); }"),
        ("function", "function f(mixed &$v): void { $v = 5; chg(); ts($v); }"),
        ("offsetSet", "function f(mixed &$v, $a): void { $v = 5; $a['k'] = 1; ts($v); }"),
        ("object", "function f(&$s): void { $s = new IntBox; chg(); ts($s->value); }"),
        // The #1296 review's row. A case's `value` is no premise before #1294 lands, so
        // the object row above is the one that witnesses the drop here.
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
            "function f(H $o): void { $v = 1; $o->hold($v); unset($v); $v = 5; $o->set(); ts($v); }",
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
