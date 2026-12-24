//! An enum case's `->value` and `->name` (issue #631): literals read off a case
//! written in place (`Status::Active->value`) or held by a local
//! (`$s = Status::Active; $s->value`). Each row's PHP outcome (8.6, strict mode)
//! is beside it.

use steins_infer::{Diagnostic, ID, check};
use steins_syntax::SourceTree;

const PRELUDE: &str = "<?php
declare(strict_types=1);
enum Status: string { case Active = 'active'; case Inactive = 'inactive'; }
enum Priority: int { case High = 10; case Low = -1; }
enum Pure { case One; }
function takesInt(int $v): void {}
function takesString(string $v): void {}
";

fn run(body: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(&format!("{PRELUDE}{body}\n"));
    let functions = tree.functions().to_vec();
    check(&tree, &functions, "t.php")
}

/// The native argument and return findings' messages.
fn mismatches(body: &str) -> Vec<String> {
    run(body)
        .into_iter()
        .filter(|d| d.id == ID || d.id == "type.return-mismatch")
        .map(|d| d.message)
        .collect()
}

#[track_caller]
fn reports(body: &str, value: &str) {
    let found = mismatches(body);
    assert_eq!(found.len(), 1, "{body}: {found:?}");
    assert!(found[0].contains(value), "{body}: {found:?}");
}

#[track_caller]
fn silent(body: &str) {
    let found = mismatches(body);
    assert!(found.is_empty(), "{body}: {found:?}");
}

#[test]
fn a_written_case_projects_its_literals() {
    // TypeError
    reports("function f(): void { takesInt(Status::Active->value); }", "\"active\"");
    // TypeError
    reports("function f(): void { takesString(Priority::High->value); }", "argument 10 ");
    // TypeError
    reports("function f(): void { takesInt(Status::Active->name); }", "\"Active\"");
    // TypeError
    reports("function f(): int { return Status::Active->value; }", "\"active\"");
    // TypeError
    reports("function f(): void { $x = Priority::Low->value; takesString($x); }", "-1");
    // clean
    silent("function f(): void { takesString(Status::Active->value); }");
    // clean
    silent("function f(): void { takesInt(Priority::High->value); }");
}

#[test]
fn a_local_holding_a_case_projects_its_literals() {
    // TypeError
    reports("function f(): void { $s = Status::Active; takesInt($s->value); }", "\"active\"");
    // TypeError
    reports("function f(): void { $s = Status::Active; $t = $s; takesInt($t->name); }", "\"Active\"");
    // TypeError: a branch that leaves `$s` alone, and two that agree
    reports(
        "function f(bool $c): void { $s = Status::Active; if ($c) { echo 1; } takesInt($s->value); }",
        "\"active\"",
    );
    reports(
        "function f(bool $c): void { if ($c) { $s = Status::Active; } else { $s = Status::Active; } takesInt($s->value); }",
        "\"active\"",
    );
    // TypeError: passing the case by value cannot change what the name holds
    reports(
        "function g(object $o): void {} function f(): void { $s = Status::Active; g($s); takesInt($s->value); }",
        "\"active\"",
    );
    // clean
    silent("function f(): void { $s = Status::Active; takesString($s->value); }");
}

#[test]
fn a_rebound_name_keeps_no_case() {
    // All clean.
    for body in [
        "function m(&$x): void { $x = Priority::High; } \
         function f(): void { $s = Status::Active; m($s); takesInt($s->value); }",
        "function f(): void { $s = Status::Active; $s = Priority::High; takesInt($s->value); }",
        "function f(): void { $s = Status::Active; $r = &$s; $r = Priority::High; takesInt($s->value); }",
        "function f(array $a): void { $s = Status::Active; foreach ($a as $s) {} takesInt($s->value); }",
        "function f(): void { $s = Status::Active; [$s] = [Priority::High]; takesInt($s->value); }",
        "function f(array $a): void { $s = Status::Active; extract($a); takesInt($s->value); }",
        "function f(bool $c): void { $s = Status::Active; if ($c) { $s = Priority::High; } takesInt($s->value); }",
        "function f(): void { $s = Status::Active; $f = function () use (&$s) { $s = Priority::High; }; $f(); takesInt($s->value); }",
    ] {
        silent(body);
    }
}

#[test]
fn a_guard_that_contradicts_the_case_drops_it() {
    // Every read sits where PHP never runs it.
    for body in [
        "if ($s === Status::Inactive) { takesInt($s->value); }",
        "if ($s !== Status::Active) { takesInt($s->value); }",
        "if ($s == Status::Inactive) { takesInt($s->value); }",
        "if ($s === Status::Active) { return; } takesInt($s->value);",
        "match ($s) { Status::Inactive => takesInt($s->value), default => 1 };",
        "match ($s) { Status::Active => 1, default => takesInt($s->value) };",
        "switch ($s) { case Status::Inactive: takesInt($s->value); break; }",
        "$s === Status::Inactive && takesInt($s->value);",
    ] {
        silent(&format!("function f(): void {{ $s = Status::Active; {body} }}"));
    }
    // TypeError
    reports(
        "function f(): void { $s = Status::Active; if ($s === Status::Active) { takesInt($s->value); } }",
        "\"active\"",
    );
}

#[test]
fn the_projection_declines_where_no_one_declaration_answers() {
    // `->value` on a unit case is a warning and `null`: the property family's claim.
    silent("function f(): void { takesString(Pure::One->value); }");
    silent("function f(): void { $p = Pure::One; takesInt($p->value); }");
    // TypeError, but a unit case's `name` is a projection like any other.
    reports("function f(): void { takesInt(Pure::One->name); }", "\"One\"");
    // Conditionally declared.
    let cond = "if (getenv('X')) { enum C: string { case A = 'a'; } } else { enum C: int { case A = 1; } } ";
    silent(&format!("{cond}function f(): void {{ takesInt(C::A->value); takesInt(C::A->name); }}"));
    silent(&format!("{cond}function f(): void {{ $s = C::A; takesInt($s->value); }}"));
    // Declared twice.
    silent(
        "enum C: string { case A = 'a'; } enum C: int { case A = 1; } \
         function f(): void { takesInt(C::A->value); takesString(C::A->value); }",
    );
    // A backing value that is not written as a literal.
    silent("enum C: string { case A = 'a' . 'b'; } function f(): void { takesInt(C::A->value); }");
    // No such case, property or enum.
    silent("function f(): void { takesInt(Status::Gone->value); takesInt(Status::Active->Value); }");
    silent("class H { const X = 'x'; } function f(): void { takesInt(H::X->value); takesInt(Gone::A->value); }");
}

/// A constant's initializer is read from other files and namespaces, where the names in
/// it would resolve differently, so a projection written in a declaration stays unknown.
/// Every row is clean.
#[test]
fn a_projection_in_a_constant_resolves_nowhere() {
    let program = |declaring: &str, read: &str| {
        format!(
            "<?php\ndeclare(strict_types=1);\n{declaring}\n\
             namespace Billing {{ enum Status: string {{ case Open = 'open'; }}\n\
             /** @param int $x */ function setLevel($x): void {{}}\n\
             {read} }}\n"
        )
    };
    let shop = "enum Status: int { case Open = 1; }";
    for source in [
        program(
            &format!("namespace Shop {{ {shop} class Conf {{ const LEVEL = Status::Open->value; }} }}"),
            "setLevel(\\Shop\\Conf::LEVEL);",
        ),
        // Through a `use` import.
        program(
            &format!(
                "namespace Levels {{ {shop} }}\n\
                 namespace Shop {{ use Levels\\Status; class Conf {{ const LEVEL = Status::Open->value; }} }}"
            ),
            "setLevel(\\Shop\\Conf::LEVEL);",
        ),
        // Inside an array constant.
        program(
            &format!("namespace Shop {{ {shop} class Conf {{ const ALL = [Status::Open->value]; }} }}"),
            "setLevel(\\Shop\\Conf::ALL[0]);",
        ),
    ] {
        let tree = SourceTree::parse(&source);
        let functions = tree.functions().to_vec();
        let found: Vec<String> = check(&tree, &functions, "t.php")
            .into_iter()
            .filter(|d| !d.id.starts_with("untyped."))
            .map(|d| format!("{}: {}", d.id, d.message))
            .collect();
        assert!(found.is_empty(), "{source}: {found:?}");
    }
}

/// An `assert` is a test too: what follows one that cannot hold, or that the walk cannot
/// decide, reads no case. PHP throws `AssertionError` before each silent read.
#[test]
fn an_assert_the_case_does_not_satisfy_forgets_it() {
    let body = |test: &str| {
        format!("function f(): void {{ $s = Status::Active; assert({test}); takesInt($s->value); }}")
    };
    for test in [
        "is_string($s)",
        "!($s instanceof Status)",
        "$s === Status::Inactive",
        "get_class($s) === 'Priority'",
        "in_array($s, [Status::Inactive], true)",
        "$s > Status::Inactive",
    ] {
        silent(&body(test));
    }
    // TypeError
    for test in ["$s instanceof Status", "is_object($s)", "$s === Status::Active"] {
        reports(&body(test), "\"active\"");
    }
    // A copy of the name is tested: the case is an object, so no scalar test holds.
    silent("function f(): void { $s = Status::Active; $u = $s; if (is_string($u)) { takesInt($s->value); } }");
}
