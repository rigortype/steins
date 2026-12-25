//! What a call that passes too few arguments hands on: PHP throws an `ArgumentCountError`
//! before its body runs. The table of `descent/short_call.rs`, run on PHP 8.6.1.

use steins_infer::{CALL_UNDEFINED_METHOD_ID, Diagnostic, Folder, ID, check_with};
use steins_syntax::{ArgValue, SourceTree};

/// The absence family's boot surface, with nothing of its own on it.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_function(&mut self, name: &str) -> Option<bool> {
        Some(name == "array_fill")
    }
    fn boot_surface_class_like(&mut self, _: &str) -> Option<bool> {
        Some(false)
    }
}

/// The findings about an argument's type on the last line of `src`.
fn judged(src: &str) -> usize {
    counted(src, ID)
}

fn counted(src: &str, id: &str) -> usize {
    let line = u32::try_from(src.lines().count()).expect("a short program");
    let all: Vec<Diagnostic> = check_with(&SourceTree::parse(src), &[], "test.php", &mut Boot);
    all.iter().filter(|d| d.line == line && d.id == id).count()
}

/// The consumer's last line is `$body`; `params` and `args` are the inner call's.
fn program(params: &str, args: &str, returns: &str, body: &str) -> String {
    format!("<?php
class U {{}} class Y {{}} function two(): array {{ return array_fill(0, 2, 1); }}
function tY(Y $y): void {{}}
function mk({params}) {{ {returns} }} function thru() {{ return mk({args}); }}
function past() {{ $x = mk({args}); return new U; }}
class K {{ public function mk({params}) {{ {returns} }} public static function make({params}) {{ {returns} }}
 public function tY(Y $y): void {{}} public function thru($z) {{ return $this->mk({args}); }} }}
function g(): void {{ {} }}", body.replace("ARGS", args))
}

/// `(params, arguments, whether PHP enters the body, whether the call is read at all)`.
const COUNTS: &[(&str, &str, bool, bool)] = &[
    ("$q", "", false, true),
    ("$p, $q", "1", false, true),
    ("$p = 1, $q", "1", false, true),
    ("$q, ...$r", "", false, true),
    ("$p, $q", "...[1]", false, true),
    ("", "", true, true),
    ("$q", "1", true, true),
    ("$p, $q = 2", "1", true, true),
    ("$q", "1, 2", true, true),
    ("...$q", "", true, true),
    ("$p, $q", "...[1, 2]", true, true),
    // The count of an unknown spread, and the parameter a name takes, are not known here.
    ("$p, $q", "...two()", true, false),
    ("$p, $q", "q: 1, p: 2", true, false),
    ("$p, $q", "q: 1", false, false),
];

const OBJECT: &str = "return new U;";
const SCALAR: &str = "$s = 's'; return $s;";

/// Every way a returned object reaches a parameter that issue #1174 opened.
#[test]
fn an_object_from_a_call_that_throws_is_judged_at_no_parameter() {
    for consumer in [
        "tY(mk(ARGS));", "tY((new K)->mk(ARGS));", "tY(K::make(ARGS));", "tY(thru());",
        "tY((new K)->thru(1));", "tY(past());", "(new K)->tY(mk(ARGS));",
        "(new K)->tY((new K)->mk(ARGS));", "(new K)->tY(thru());", "$v = thru(); tY($v);",
    ] {
        for (params, args, enters, _) in COUNTS.iter().filter(|c| c.3) {
            let src = program(params, args, OBJECT, consumer);
            assert_eq!(judged(&src), usize::from(*enters), "{src}");
        }
        // Not read, whether PHP enters the body or not. `thru()` and `past()` make the call
        // themselves, and `past()` returns its own object.
        for (params, args, enters, _) in COUNTS.iter().filter(|c| !c.3) {
            let src = program(params, args, OBJECT, consumer);
            assert!(judged(&src) == 0 || *enters || consumer.contains("past"), "{src}");
        }
    }
}

/// As a receiver (issue #945) the call answers as the variable bound to it does.
#[test]
fn an_object_from_a_call_that_throws_is_no_receiver() {
    for consumer in ["thru()->missing();", "$v = thru(); $v->missing();"] {
        for (params, args, enters, _) in COUNTS.iter().filter(|c| c.3) {
            let src = program(params, args, OBJECT, consumer);
            assert_eq!(counted(&src, CALL_UNDEFINED_METHOD_ID), usize::from(*enters), "{src}");
        }
    }
}

/// A scalar a function returns is read at a method's parameter since issue #1174 as well.
#[test]
fn a_scalar_from_a_call_that_throws_is_not_judged_where_none_was() {
    for consumer in ["(new K)->tY(mk(ARGS));", "(new K)->tY(thru());", "tY(thru());"] {
        for (params, args, enters, _) in COUNTS.iter().filter(|c| c.3) {
            let src = program(params, args, SCALAR, consumer);
            assert_eq!(judged(&src), usize::from(*enters), "{src}");
        }
    }
}

/// The call itself keeps its own finding, and what stands beside it is read as before.
#[test]
fn a_short_call_silences_only_what_it_returns() {
    let src = program("$q", "", OBJECT, "tY((new K)->mk(ARGS));");
    let ids: Vec<&str> =
        check_with(&SourceTree::parse(&src), &[], "test.php", &mut Boot).iter().map(|d| d.id).collect();
    assert!(!ids.contains(&ID), "{ids:?}");
    let beside = "if (random_int(0, 1)) { try { (new K)->mk(ARGS); } catch (Error) {} } tY((new K)->thru2());";
    let src = program("$q", "", OBJECT, beside)
        .replace("public function thru(", "public function thru2() { return new U; } public function thru(");
    assert_eq!(judged(&src), 1, "{src}");
}
