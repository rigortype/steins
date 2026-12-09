//! A bare `<?` in inline HTML (issue #1234): the parser fork lexes it as a short open tag by
//! default, but PHP under `short_open_tag=Off` (both shipped `php.ini` files) treats it as
//! text. A file is unparsable only when no admissible setting parses it.

use steins_syntax::SourceTree;

fn fn_names(tree: &SourceTree) -> Vec<String> {
    tree.functions().iter().map(|f| f.name.clone()).collect()
}

#[test]
fn an_xml_prolog_after_a_close_tag_parses_with_short_tags_off() {
    let tree = SourceTree::parse("<?php echo \"a\"; ?>\n<?xml version=\"1.0\"?>\n<root/>\n");
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
}

#[test]
fn a_serialized_cache_tail_with_a_nullable_docblock_parses() {
    let tree = SourceTree::parse("<?php return; ?>\na:1:{s:4:\"type\";s:14:\"array<?string>\";}");
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
}

#[test]
fn the_retry_keeps_what_the_file_declares() {
    let tree = SourceTree::parse("<?php function f() {} ?>\n<?xml version=\"1.0\"?>\n");
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
    assert_eq!(fn_names(&tree), ["f"]);
}

#[test]
fn a_file_valid_with_short_tags_is_still_parsed_with_them() {
    // Under `Off` this is inline text and declares nothing; the first reading wins.
    let tree = SourceTree::parse("<? function f() {} ?>\n");
    assert!(tree.parse_errors().is_empty());
    assert_eq!(fn_names(&tree), ["f"]);
}

#[test]
fn a_file_invalid_under_both_readings_still_reports() {
    let tree = SourceTree::parse("<?php function ( { ?>\n<?xml version=\"1.0\"?>\n");
    assert!(!tree.parse_errors().is_empty());
    let plain = SourceTree::parse("<?php function ( {");
    assert!(!plain.parse_errors().is_empty());
}

#[test]
fn parsing_twice_gives_the_same_tree() {
    let src = "<?php function g() {} ?>\n<?xml version=\"1.0\"?>\n";
    let a = SourceTree::parse(src);
    let b = SourceTree::parse(src);
    assert_eq!(fn_names(&a), fn_names(&b));
    assert_eq!(a.parse_errors().len(), b.parse_errors().len());
}

#[test]
fn a_short_tag_class_the_fork_rejects_keeps_its_errors() {
    // PHP accepts this under `short_open_tag=1`; the fork rejects the alternative `switch:`
    // syntax; read as inline HTML the file would declare nothing, so its errors must stay.
    let src = "<? class Foo { public static function run(): void { ?>\n<? switch (1): ?>\n\
               <? case 1: ?>a<? endswitch ?>\n<? } } ?>\n";
    let tree = SourceTree::parse(src);
    assert!(!tree.parse_errors().is_empty());
}

#[test]
fn a_broken_short_tag_declaration_stays_unparsable() {
    let tree = SourceTree::parse("<? class Foo { function bar( } ?>\n");
    assert!(!tree.parse_errors().is_empty());
}

#[test]
fn an_open_tag_glued_to_its_first_token_is_not_php() {
    // PHP reads `<?phpmissing_fn();` as text under both settings; the fork's off-mode lexer
    // would open PHP there and report a call that never runs.
    let src = "<?php echo 1; ?>\n<?xml version=\"1.0\"?>\n<?phpmissing_fn(); ?>\n";
    let tree = SourceTree::parse(src);
    assert!(!tree.parse_errors().is_empty());
}

#[test]
fn a_declaration_keyword_inside_a_longer_word_does_not_decline() {
    let src = "<?php echo 1; ?>\n<?xml version=\"1.0\"?>\n<p class=\"x\">classy</p>\n";
    let tree = SourceTree::parse(src);
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
    let tree = SourceTree::parse("<?php ?>\n<?my_function_tag ?>\n<?xml version=\"1.0\"?>\n");
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors());
}

#[test]
fn a_keyword_in_a_bare_region_declines_the_retry() {
    let tree = SourceTree::parse("<?php echo 1; ?>\n<?xml version=\"1.0\" class=\"x\"?>\n");
    assert!(!tree.parse_errors().is_empty());
}

#[test]
fn an_open_tag_followed_by_whitespace_or_the_end_is_php() {
    for tail in ["<?php\n", "<?PHP\t", "<?php\r\n", "<?php "] {
        let src = format!("<?php echo 1; ?>\n<?xml version=\"1.0\"?>\n{tail}function g() {{}}\n");
        let tree = SourceTree::parse(&src);
        assert!(tree.parse_errors().is_empty(), "{tail:?}: {:?}", tree.parse_errors());
        assert_eq!(fn_names(&tree), ["g"], "{tail:?}");
    }
}

/// A prolog that fails with short tags on and is inert, so the retry is decided by whatever
/// region follows it.
const PROLOG: &str = "<?php echo 1; ?>\n<?xml version=\"1.0\"?>\n";

/// `region` after [`PROLOG`] is a bare region that declines the retry: the file keeps errors.
fn keeps_its_errors(region: &str) {
    let tree = SourceTree::parse(&format!("{PROLOG}{region}\n"));
    assert!(!tree.parse_errors().is_empty(), "{region:?}");
    let control = SourceTree::parse(&format!("{PROLOG}<? 1 ?>\n"));
    assert!(control.parse_errors().is_empty(), "the prolog alone is retried");
}

#[test]
fn a_close_tag_inside_a_string_comment_or_heredoc_does_not_end_the_region() {
    let open = "class Foo { public static function run(): void { ?>";
    for region in [
        format!("<? $s = \"?>\"; {open}"),
        format!("<? /* ?> */ {open}"),
        format!("<? $h = <<<EOT\n?>\nEOT;\n{open}"),
    ] {
        keeps_its_errors(&region);
    }
}

#[test]
fn a_dam_site_in_a_bare_region_keeps_its_errors() {
    for region in [
        "<? class_alias('Bar', 'Baz'); ?>",
        "<? eval('fun' . 'ction missing_fn() {}'); ?>",
        "<? $f = __DIR__ . '/defs' . '.inc'; include $f; ?>",
        "<? dl('x.so'); ?>",
    ] {
        keeps_its_errors(region);
    }
}

#[test]
fn a_region_that_cuts_out_surrounding_code_keeps_its_errors() {
    // PHP with short tags on runs each of these; read as inline HTML the region would vanish
    // and change what the code around it means.
    for region in [
        "<? use Lib\\Bar; ?>",
        "<? namespace App; ?>",
        "<? if (function_exists('missing_fn')): ?><?php missing_fn() ?>",
        "<? /* ?><?php missing_fn() ?>*/ ?>",
        "<? if (false): ?>",
        "<? __halt_compiler(); ?>\n<?php missing_fn();",
    ] {
        keeps_its_errors(region);
    }
}

#[test]
fn the_retry_scan_is_linear_in_the_source() {
    // 20k inline lines holding `<?` and no `?>` after it: a rescan per `<?` took 37 s.
    let mut src = String::from("<?php echo 1; ?>\n");
    for _ in 0..20_000 {
        src.push_str("a:1:{s:4:\"type\";s:14:\"array<?string>\";}\n");
    }
    let start = std::time::Instant::now();
    let tree = SourceTree::parse(&src);
    let took = start.elapsed();
    assert!(tree.parse_errors().is_empty(), "{:?}", tree.parse_errors().first());
    let budget = if cfg!(debug_assertions) { 10 } else { 1 };
    assert!(took.as_secs() < budget, "{took:?}");
}
