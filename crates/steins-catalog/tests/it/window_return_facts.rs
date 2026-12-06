//! The curated return-fact rows, held by the engine on the PATH (issue #1162).
//!
//! Each row of `return_facts.toml` claims two things for every window minor: the
//! engine's reflected return type is the row's `return_type` (the envelope the row
//! narrows within), and every value the function returns satisfies `refinement`. This
//! asks the engine both, with each row's recorded probe calls: the reflected type is
//! compared as a string, each call's value is held to the refinement, and a call whose
//! answer the transcript records exactly (`count([1,2,3])=3`) is compared too.
//!
//! A row this test has no probe calls for fails it, so a new row brings its calls here.

use std::collections::BTreeSet;

use super::window_engine::{Engine, floor, php, report, rows};

/// The fewest probe calls any build of a window minor answers: every row's but
/// `mb_strlen`'s two, which need mbstring.
const FLOORS: &[((u16, u16), usize)] = &[((8, 4), 35), ((8, 5), 35), ((8, 6), 35)];

/// Each row's probe calls, from its transcript in `return_facts.toml`: the PHP
/// expression, and the `var_export` of its value where the transcript records one that
/// does not vary by run.
/// One probe call: the PHP expression, and the recorded `var_export` of its value.
type Call = (&'static str, Option<&'static str>);

const PROBES: &[(&str, &[Call])] = &[
    ("count", &[
        ("count([])", Some("0")),
        ("count([1, 2, 3])", Some("3")),
        ("count(range(1, 100000))", Some("100000")),
        ("count([[1, 2], [3, 4, 5]], COUNT_RECURSIVE)", Some("7")),
    ]),
    ("sizeof", &[("sizeof([])", Some("0")), ("sizeof([1, 2])", Some("2"))]),
    ("strlen", &[("strlen('')", Some("0")), ("strlen('abc')", Some("3")), ("strlen(chr(0))", Some("1"))]),
    ("mb_strlen", &[("mb_strlen('')", Some("0")), ("mb_strlen(\"\\u{65E5}\\u{672C}\")", Some("2"))]),
    ("substr_count", &[
        ("substr_count('', 'x')", Some("0")),
        ("substr_count('aaa', 'a')", Some("3")),
        ("substr_count('abc', 'z')", Some("0")),
    ]),
    ("func_num_args", &[
        ("(function () { return func_num_args(); })()", Some("0")),
        ("(function () { return func_num_args(); })(1, 2, 3)", Some("3")),
    ]),
    ("array_push", &[
        ("(function () { $e = []; return array_push($e); })()", Some("0")),
        ("(function () { $e = []; return array_push($e, 1); })()", Some("1")),
        ("(function () { $e = [1, 2]; return array_push($e, 9, 9); })()", Some("4")),
    ]),
    ("array_unshift", &[
        ("(function () { $u = []; return array_unshift($u); })()", Some("0")),
        ("(function () { $u = [9]; return array_unshift($u, 1, 2); })()", Some("3")),
    ]),
    ("sha1", &[
        ("sha1('')", Some("'da39a3ee5e6b4b0d3255bfef95601890afd80709'")),
        ("sha1('', true)", None),
        ("sha1('0')", None),
    ]),
    ("md5", &[("md5('')", Some("'d41d8cd98f00b204e9800998ecf8427e'")), ("md5('', true)", None), ("md5('0')", None)]),
    ("uniqid", &[("uniqid()", None), ("uniqid('')", None)]),
    ("get_debug_type", &[
        ("get_debug_type('')", Some("'string'")),
        ("get_debug_type('0')", Some("'string'")),
        ("get_debug_type(null)", Some("'null'")),
        ("get_debug_type([])", Some("'array'")),
        ("get_debug_type(new class {})", Some("'class@anonymous'")),
        ("(function () { $h = fopen('php://memory', 'r'); fclose($h); return get_debug_type($h); })()", Some("'resource (closed)'")),
    ]),
    ("spl_object_hash", &[("spl_object_hash(new stdClass)", None), ("spl_object_hash(function () {})", None)]),
];

#[test]
fn every_return_fact_holds_on_this_engine() {
    let Some(engine) = Engine::on_path() else { return };
    let rows = rows("return_facts.toml", "function");
    let named: BTreeSet<&str> = rows.iter().map(|r| r["name"].as_str()).collect();
    let probed: BTreeSet<&str> = PROBES.iter().map(|(n, _)| *n).collect();
    assert_eq!(named, probed, "return_facts.toml's rows and this test's probe calls name different functions");

    // In: `name<TAB>return_type<TAB>refinement<TAB>expression` per call. Out: per call,
    // whether the reflected type is the row's, whether the value satisfies the
    // refinement (`?` for one this script cannot read), and the value's `var_export`.
    let script = r#"
        foreach (explode("\n", rtrim(stream_get_contents(STDIN), "\n")) as $line) {
            [$name, $type, $refinement, $expr] = explode("\t", $line, 4);
            if (!function_exists($name)) { echo "-\n"; continue; }
            $reflected = (string) ((new ReflectionFunction($name))->getReturnType() ?? 'none');
            $v = eval("return $expr;");
            $ok = match ($refinement) {
                'int<0, max>' => is_int($v) && $v >= 0,
                'non-falsy-string' => is_string($v) && $v !== '' && $v !== '0',
                default => null,
            };
            echo $reflected === $type ? '1' : "0:$reflected", "\t", $ok === null ? '?' : ($ok ? '1' : '0'),
                "\t", str_replace("\n", ' ', var_export($v, true)), "\n";
        }
    "#;
    let mut calls = Vec::new();
    let mut input = String::new();
    for row in &rows {
        let probes = PROBES.iter().find(|(n, _)| *n == row["name"]).expect("probed").1;
        for (expr, recorded) in probes {
            input.push_str(&format!("{}\t{}\t{}\t{expr}\n", row["name"], row["return_type"], row["refinement"]));
            calls.push((row, *expr, *recorded));
        }
    }
    let answer = php(script, &input);
    let lines: Vec<&str> = answer.lines().collect();
    assert_eq!(lines.len(), calls.len(), "the engine answered {} of {} calls:\n{answer}", lines.len(), calls.len());
    let (mut failures, mut skipped) = (Vec::new(), 0);
    for ((row, expr, recorded), line) in calls.iter().zip(&lines) {
        if *line == "-" {
            // The function's extension is not loaded here (`mb_strlen` without mbstring).
            skipped += 1;
            continue;
        }
        let mut fields = line.splitn(3, '\t');
        let (reflected, ok, value) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""), fields.next().unwrap_or(""));
        let name = &row["name"];
        if reflected != "1" {
            failures.push(format!("`{name}` reflects `{}`, the row says `{}`", &reflected[2..], row["return_type"]));
        }
        match ok {
            "1" => {}
            "?" => failures.push(format!("`{name}`: no rule here for refinement `{}`", row["refinement"])),
            _ => failures.push(format!("`{name}`: `{expr}` = {value}, outside `{}`", row["refinement"])),
        }
        if let Some(recorded) = recorded
            && value != *recorded
        {
            failures.push(format!("`{name}`: `{expr}` = {value}, the transcript records {recorded}"));
        }
    }
    report(&format!(
        "window_return_facts: PHP {}: {} rows, {} calls, {skipped} skipped (no such function), {} failures",
        engine.version,
        rows.len(),
        calls.len(),
        failures.len()
    ));
    floor(&engine, "return-fact calls", calls.len() - skipped, FLOORS);
    assert!(failures.is_empty(), "the return facts are not PHP {}'s: {failures:#?}", engine.version);
}
