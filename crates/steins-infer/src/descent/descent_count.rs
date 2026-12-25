//! How many descents a call tree makes, counted and not timed (issue #1174): a chain or a
//! recursion through folds cost a power of its links before one answer stood for a call.

use std::cell::Cell;

use steins_syntax::{ArgValue, SourceTree};

use crate::{Folder, MAX_BINDING_DEPTH, check_with};

thread_local! {
    static DESCENTS: Cell<usize> = const { Cell::new(0) };
}

/// One descent into a callee's body.
pub(crate) fn note() {
    DESCENTS.set(DESCENTS.get() + 1);
}

/// The string folds the programs below are written with.
struct Strings;

impl Folder for Strings {
    fn fold(&mut self, name: &str, args: &[ArgValue], _: bool) -> Option<ArgValue> {
        let [ArgValue::Str(s)] = args else { return None };
        let s = s.as_str()?;
        Some(match name {
            "strlen" => ArgValue::Int(i64::try_from(s.len()).ok()?),
            "ltrim" => ArgValue::Str(s.trim_start().into()),
            "rtrim" | "trim" => ArgValue::Str(s.trim().into()),
            "strtoupper" => ArgValue::Str(s.to_uppercase().into()),
            "strtolower" => ArgValue::Str(s.to_lowercase().into()),
            _ => return None,
        })
    }
}

fn descents(src: &str) -> usize {
    DESCENTS.set(0);
    let tree = SourceTree::parse(&format!("<?php\n{src}"));
    let _ = check_with(&tree, &[], "test.php", &mut Strings);
    DESCENTS.get()
}

/// `inner` under `folds` nested folds.
fn folded(folds: usize, inner: &str) -> String {
    ["strtoupper", "strtolower", "trim", "rtrim"][..folds]
        .iter()
        .fold(inner.to_owned(), |inner, f| format!("{f}({inner})"))
}

/// `t()` calls `a0`, and `a0` to `a{links - 1}` each return the next under `folds` folds.
fn chain(folds: usize, links: usize) -> String {
    let mut src = "function t() { $x = a0('1'); }\n".to_owned();
    for i in 0..links {
        let next = folded(folds, &format!("a{}($x)", i + 1));
        src += &format!("function a{i}($x) {{ return {next}; }}\n");
    }
    src + &format!("function a{links}($x) {{ $r = 'z'; return $r; }}\n")
}

#[test]
fn a_chain_through_folds_costs_its_links_and_not_their_power() {
    for folds in 1..=4 {
        for links in 4..=12 {
            let made = descents(&chain(folds, links));
            // Every link asks from each depth it is reached at, whatever the folds. The base
            // made 31 for 4 links and 8,111 to 8,591 for 12.
            let deep = (links + 1).min(MAX_BINDING_DEPTH);
            assert_eq!(made, deep * (deep + 1) / 2, "{folds} folds, {links} links");
        }
    }
}

/// One tree is at most `8 * 9 / 2` descents. A call at the root of a tree is asked again by
/// each road that found no answer, so an endless one costs that a few times.
#[test]
fn a_recursion_through_folds_costs_its_depth() {
    for (id, src) in [
        ("statement", "function t() { $x = pad('1'); }
            function pad($s) { if (strlen($s) >= 10) { return $s; }
                $r = ltrim(rtrim(pad('0' . $s))); return $r; }"),
        ("static", "function t() { $x = P::pad('1'); }
            final class P { static function pad($s) { if (strlen($s) >= 10) { return $s; }
                return ltrim(rtrim(P::pad('0' . $s))); } }"),
        ("static_statement", "function t() { $x = P::pad('1'); }
            final class P { static function pad($s) { if (strlen($s) >= 10) { return $s; }
                $r = ltrim(rtrim(P::pad('0' . $s))); return $r; } }"),
        ("four_folds", "function t() { $x = pad('1'); }
            function pad($s) { if (strlen($s) >= 12) { return $s; }
                return strtoupper(strtolower(ltrim(rtrim(pad('0' . $s))))); }"),
        ("endless", "function t($x) { $v = strtoupper(strtolower(r('q'))); }
            function r($x) { return strtoupper(strtolower(r($x . 'a'))); }"),
        ("mutual", "function t() { $x = p('1'); }
            function p($s) { if (strlen($s) >= 10) { return $s; }
                return ltrim(rtrim(q('0' . $s))); }
            function q($s) { if (strlen($s) >= 10) { return $s; }
                return strtoupper(strtolower(p('0' . $s))); }"),
        ("nothing_passed", "function t() { $x = p(); }
            function p() { return ltrim(rtrim(q())); }
            function q() { return strtoupper(strtolower(p())); }"),
    ] {
        let made = descents(src);
        assert!(made <= 4 * 36, "{id}: {made}");
    }
}
