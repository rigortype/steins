//! `L |> R` is judged as the call it is (issue #1178). Each row was run on PHP 8.6.1 with
//! `php -n`; the outcome is written beside it. `R`'s forms and the evaluation-order rows are
//! tabled in `steins-syntax`'s `lower_pipe`.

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
        Some(["abs", "extract", "intval", "strval", "var_dump"].contains(&fqn.trim_start_matches('\\')))
    }
}

fn findings(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    assert!(tree.parse_errors().is_empty(), "{src}: {:?}", tree.parse_errors());
    check_with(&tree, tree.functions(), "t.php", &mut Boot)
}

const PRELUDE: &str = "<?php
declare(strict_types=1);
final class User { public function name(): string { return 'n'; } }
function slug(string $t): User { return new User(); }
function two(int $a, int $b): void {}
function digit(int $n): string { return 'x'; }
function bail(string $m): never { exit; }
final class Repo {
    public function find(string $t): User { return new User(); }
    public static function make(int $i): User { return new User(); }
}
";

/// The ids `function t(Repo $r, $f) { <body> }` draws, apart from the signature ids the
/// bare fixtures invite.
fn ids(body: &str) -> Vec<String> {
    let src = format!("{PRELUDE}function t(Repo $r, $f) {{ {body} }}\n");
    findings(&src)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped."))
        .map(|d| d.id.to_owned())
        .collect()
}

#[test]
fn a_pipe_reports_what_the_call_it_is_reports() {
    for (body, php, id) in [
        ("$u = 'x' |> slug(...); $u->missing();", "Error: undefined method", "call.undefined-method"),
        ("5 |> slug(...);", "TypeError", "type.argument-mismatch"),
        ("$u = 'x' |> $r->find(...); $u->missing();", "Error", "call.undefined-method"),
        ("5 |> $r->find(...);", "TypeError", "type.argument-mismatch"),
        ("'x' |> Repo::make(...);", "TypeError", "type.argument-mismatch"),
        ("$g = slug(...); $u = 'x' |> $g; $u->missing();", "Error", "call.undefined-method"),
        ("$g = slug(...); 5 |> $g;", "TypeError", "type.argument-mismatch"),
        ("1 |> digit(...) |> digit(...);", "TypeError", "type.argument-mismatch"),
        ("$u = slug('x'); $u |> slug(...);", "TypeError", "type.argument-mismatch"),
        ("1 |> two(...);", "ArgumentCountError", "call.too-few-arguments"),
        ("'x' |> missing(...);", "Error", "call.undefined-function"),
        ("var_dump(slug(5 |> strval(...)), 5 |> slug(...));", "TypeError", "type.argument-mismatch"),
        ("echo $undefined |> strval(...);", "Warning: undefined variable", "variable.undefined"),
    ] {
        let found = ids(body);
        assert!(found.iter().any(|i| i == id), "{body} ({php}): {found:?}");
    }
}

#[test]
fn a_pipe_php_runs_cleanly_is_silent() {
    for body in [
        "$u = 'x' |> slug(...); $u->name();",
        "'x' |> slug(...);",
        "'5' |> intval(...) |> abs(...);",
        "$u = 'x' |> $f; $u->missing();",
        "if (('x' |> slug(...)) instanceof User) {}",
        "$a = match (true) { default => 'x' |> slug(...) }; $a->name();",
        "$u = $r->find('x')->name() |> $r->find(...); $u->name();",
        "5 |> (fn (int $i) => $i);",
        "$x = 'x' |> $r->find(...); $x->name();",
        // A method on a pipe's result, a receiver the lowering does not keep (`lower_receiver`).
        "('x' |> slug(...))->missing();",
    ] {
        assert_eq!(ids(body), Vec::<String>::new(), "{body}");
    }
}

/// `L` runs before `R`, so where it rebinds what `R` reads the member call is not judged
/// with the receiver the statement started with.
#[test]
fn a_left_operand_that_rebinds_the_receiver_reports_nothing_about_it() {
    for body in [
        "$o = new User; ($o = $r) |> $o->find(...);",
        "$o = new User; $u = ($o = 'x') |> $o->find(...);",
        "$g = 'two'; ($g = 'slug') |> $g;",
    ] {
        let found = ids(body);
        assert!(
            !found.iter().any(|i| i.starts_with("call.") || i.starts_with("type.")),
            "{body}: {found:?}"
        );
    }
}

/// The invariant: a pipe changes no flow. What the walk says of the rest of a program does
/// not depend on what the pipe calls, so a callee that never returns, which would end the
/// path written directly, leaves every other line reading as a callee that returns does.
#[test]
fn what_a_pipe_calls_changes_nothing_away_from_the_pipe() {
    const DECLS: &str = "function back(mixed $m): mixed { return $m; }
function thrown(mixed $m): mixed { throw new \\LogicException(); }
/** @return never */
function documented(mixed $m) { exit; }
final class Stop { public function it(mixed $m): never { exit; } public static function all(mixed $m): never { exit; } }
";
    let positions = [
        "@;",
        "$z = @;",
        "back(@);",
        "if (@) {}",
        "echo @;",
        "$t && @;",
        "while (@) { break; }",
        "if ($c) { @; }",
        "if ($c) { @; } else { @; }",
        "match (true) { $c => @, default => null };",
        "$z = match (true) { default => @ };",
        "switch (true) { case $c: @; break; default: break; }",
        "try { @; } catch (\\RuntimeException $e) {}",
        "try { @; } finally { $w = 1; }",
        "try { if ($c) { @; } return; } catch (\\RuntimeException $e) { return; }",
        "try { if ($c) { @; } throw new \\RuntimeException(); } catch (\\RuntimeException $e) { return; }",
        "switch ($c) { case true: if ($c) { @; } return; default: return; }",
        "foreach ([1, 2] as $_) { if ($c) { @; } continue; }",
        "do { @; } while ($c);",
    ];
    let operands = [
        "'x' |> exit(...)",
        "'x' |> die(...)",
        "'x' |> bail(...)",
        "'x' |> documented(...)",
        "'x' |> thrown(...)",
        "'x' |> (new Stop)->it(...)",
        "'x' |> Stop::all(...)",
    ];
    // The lines after the construct convict on any path that reaches them holding `$q`.
    let elsewhere = |position: &str, operand: &str, top: bool| {
        let body = format!("$q = $c ? 5 : 'a'; if (is_int($q)) {{\n{}\nslug($q); }}\nslug($q);",
            position.replace('@', operand));
        let src = if top {
            format!("{PRELUDE}{DECLS}$c = (bool) getenv('C'); $t = !$c;\n{body}\n")
        } else {
            format!("{PRELUDE}{DECLS}function t(bool $c, bool $t): void {{ {body} }}\nt(true, true);\n")
        };
        let line = src.lines().position(|l| l.contains(" |> ")).expect("the pipe line") as u32 + 1;
        findings(&src)
            .into_iter()
            .filter(|d| d.line != line)
            .map(|d| (d.line, d.column, d.id))
            .collect::<Vec<_>>()
    };
    for position in positions {
        for top in [false, true] {
            let returns = elsewhere(position, "'x' |> back(...)", top);
            for operand in operands {
                assert_eq!(elsewhere(position, operand, top), returns, "{position} {operand} {top}");
            }
        }
    }
}

/// A pipe statement falls through holding nothing, whatever it calls, and ends no path: the
/// part of a `try` or the `case` a written `return`, `throw` or `continue` ends stays ended.
#[test]
fn a_pipe_statement_leaves_the_written_ends_around_it_as_they_are() {
    for body in [
        "try { if ($a) { 1 |> exit(...); } return; } catch (\\RuntimeException $e) { return; }",
        "try { if ($a) { 1 |> exit(...); } throw new \\RuntimeException(); } catch (\\RuntimeException $e) { return; }",
        "switch ($a) { case true: if ($a) { 1 |> exit(...); } return; default: return; }",
        "while (true) { try { if ($a) { 1 |> exit(...); } return; } catch (\\RuntimeException $e) { return; } }",
    ] {
        let src = format!("{PRELUDE}function t(bool $a): void {{ {body} two('a', 'b'); }}\nt(false);\n");
        let found = findings(&src);
        assert!(!found.iter().any(|d| d.id == "type.argument-mismatch"), "{body}: {found:?}");
    }
    for pipe in [
        "'a' |> bail(...);",
        "3 |> exit(...);",
        "'m' |> die(...);",
        "strval(1) |> (new Repo)->find(...);",
        "'a' |> 'bail';",
    ] {
        let found = ids(&format!("$q = $f ? 5 : 'a'; if (is_int($q)) {{ {pipe} }} slug($q);"));
        assert!(!found.iter().any(|i| i == "type.argument-mismatch"), "{pipe}: {found:?}");
    }
}

/// The value is bound where the pipe is a plain assignment's, and not from a callee that
/// does not return.
#[test]
fn the_value_of_a_pipe_is_what_the_assignment_binds() {
    assert_eq!(ids("$u = 'x' |> slug(...); two($u, 1);"), ["type.argument-mismatch"]);
    assert_eq!(ids("$u = 'x' |> bail(...); two($u, 1);"), Vec::<String>::new());
}

/// A header's pipe is judged at the pipe, and only where the header is.
#[test]
fn a_header_or_operand_pipe_is_judged_where_a_written_call_is() {
    for body in [
        "if (5 |> slug(...)) {}",
        "while (5 |> slug(...)) { break; }",
        "$x = strval(5 |> slug(...));",
        "echo (5 |> slug(...))->name();",
    ] {
        let found = ids(body);
        assert!(found.iter().any(|i| i == "type.argument-mismatch"), "{body}: {found:?}");
    }
    for body in ["false && (5 |> slug(...));", "if (false) { 5 |> slug(...); }"] {
        assert_eq!(ids(body), Vec::<String>::new(), "{body}");
    }
}

/// `clone(...)` names the construct, so the pipe is `clone L`.
#[test]
fn a_pipe_into_clone_is_the_clone() {
    let src = format!(
        "{PRELUDE}function t(Repo $r) {{ $c = $r |> clone(...); \\PHPStan\\dumpType($c); }}\n"
    );
    let found = findings(&src);
    assert!(found.iter().any(|d| d.message == "dumped type: Repo"), "{found:?}");
}

/// The argument a finding is about is the left operand, the callee is where `R` names it.
#[test]
fn a_finding_points_at_the_operand_it_is_about() {
    let src = format!("{PRELUDE}function t(): void {{ 5 |> slug(...); }}\n");
    let found = findings(&src);
    let finding = found.iter().find(|d| d.id == "type.argument-mismatch").expect("B09");
    assert_eq!((finding.line, finding.column), (12, 22), "the `5`: {finding:?}");
}

/// Effects and throws are the callee's, as through a written call.
#[test]
fn a_pipe_carries_the_effects_and_throws_of_its_callee() {
    let src = "<?php
function shout(string $s): void { echo $s; }
#[\\Steins\\Pure]
function p(): void { 'x' |> shout(...); }
function boom(string $s): void { throw new \\RuntimeException($s); }
/** @throws \\LogicException */
function q(): void { 'x' |> boom(...); }
";
    let ids: Vec<&str> = findings(src).iter().map(|d| d.id).collect();
    for id in ["effect.envelope-exceeded", "throw.undeclared"] {
        assert!(ids.contains(&id), "{id}: {ids:?}");
    }
}
