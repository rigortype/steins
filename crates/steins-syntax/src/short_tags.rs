//! The `short_open_tag` posture of a parse (issue #1234).
//!
//! The fork lexes a bare `<?` in inline HTML as a short open tag, which is PHP's compiled-in
//! `short_open_tag=1`; both shipped `php.ini` files set `0`, and nothing in a project declares
//! which setting it deploys with. A file is therefore unparsable only when no admissible
//! setting parses it: [`with_program`] parses with the fork's default first, and a file that
//! fails there is parsed again with short tags off when [`retry_is_sound`] holds.

use mago_allocator::LocalArena;
use mago_database::file::FileId;
use mago_syntax::cst::Program;
use mago_syntax::lexer::Lexer;
use mago_syntax::parser::parse_file_content_with_settings;
use mago_syntax::settings::{LexerSettings, ParserSettings};
use mago_syntax::token::TokenKind;
use mago_syntax_core::input::Input;

use crate::lower_decl::NAME_MINTING_FNS;

/// Run `f` over the program PHP's runtimes admit for `source`.
///
/// The retry's clean parse is used when [`retry_is_sound`] holds: the fork failing is not PHP
/// failing, and a retry that reads a short-tag file as inline HTML would drop what it declares.
/// A file that parses first time pays one parse and nothing more, and one that fails both ways
/// keeps the first parse's errors.
///
/// At most one parse's arena is live while `f` runs: the first is dropped before the retry is
/// parsed, and the retry's arena is dropped again before the winning mode is parsed for `f`.
/// The choice is a function of the bytes alone, so cold and warm runs agree, and the tree
/// records nothing of it: a file clean under both settings parses to the same tree with either
/// lexer.
pub(crate) fn with_program<R>(source: &[u8], f: impl for<'a> FnOnce(&'a Program<'a>) -> R) -> R {
    let file_id = FileId::new(b"<steins>");
    let on = ParserSettings::default();
    let arena = LocalArena::new();
    let program = parse_file_content_with_settings(&arena, file_id, source, on);
    if program.errors.is_empty() || !retry_is_sound(source, file_id) {
        return f(program);
    }
    drop(arena);
    let off = ParserSettings { lexer: LexerSettings { enable_short_tags: false } };
    let off_is_clean = {
        let arena = LocalArena::new();
        parse_file_content_with_settings(&arena, file_id, source, off).errors.is_empty()
    };
    let arena = LocalArena::new();
    let settings = if off_is_clean { off } else { on };
    f(parse_file_content_with_settings(&arena, file_id, source, settings))
}

/// Whether reading `source` with short tags off can only be what PHP does.
///
/// There must be a bare `<?` to read differently, and the retry is declined when
/// - a `<?php` is followed by a byte other than a space, tab, CR, LF or the end of the file:
///   the fork's off-mode lexer opens PHP there, PHP does not (`<?phpx` is inline text under
///   both settings); or
/// - a region opened by a bare `<?` holds anything but [`is_inert`] tokens. Reading a region
///   as inline HTML cuts it out of the file, and what is cut out can change the code around
///   it (a `use`, a `namespace`, an `if (…):` that guards what follows, a comment that
///   swallows a `?><?php`, a `__halt_compiler`), so the regions that may be cut are the ones
///   that can do none of that, and a deny list of the ways to do it cannot be complete. The
///   file keeps the first parse's errors, as it did before the retry existed.
///
/// The regions are the fork's own: the lexer runs once with short tags on, so a `?>` inside a
/// string does not end one, and a lexing error declines. The pass is linear in the source.
///
/// A known gap: a file PHP accepts under `short_open_tag=Off` that holds a `<?phpx` (as inline
/// text there) is declined, so it still reports `syntax.unparsable`.
fn retry_is_sound(source: &[u8], file_id: FileId) -> bool {
    if has_glued_php_tag(source) {
        return false;
    }
    let on = LexerSettings { enable_short_tags: true };
    let mut lexer = Lexer::new(Input::new(file_id, source), on);
    let (mut in_bare, mut seen_bare) = (false, false);
    while let Some(token) = lexer.advance() {
        let Ok(token) = token else { return false };
        match token.kind {
            TokenKind::ShortOpenTag => (in_bare, seen_bare) = (true, true),
            TokenKind::OpenTag | TokenKind::EchoTag | TokenKind::CloseTag => in_bare = false,
            kind if in_bare && !is_inert(kind, token.value) => return false,
            _ => {}
        }
    }
    seen_bare
}

/// Whether a token of a bare region can be cut out without changing the code around it: an
/// identifier that is no keyword (the fork's lexer classifies every reserved word, in any
/// case, as its own kind, so `use`, `namespace`, `if`, `else`, `switch`, `__halt_compiler`,
/// `class` and `function` all fail here), a number, a string that cannot hold a tag, an
/// operator, punctuation, or whitespace.
///
/// An unterminated string is inert, whatever it holds: it runs to the end of the file, so
/// PHP with short tags on never parses the file (`array<?string>";}` ends a serialized tail
/// this way) and there is no reading of the region to disagree with.
///
/// Not inert: a comment (it can swallow a tag), a variable, a cast, a brace (it opens or
/// closes a block that the code around the region owns), an interpolated string, a heredoc,
/// an attribute, and a call of a [`NAME_MINTING_FNS`] function (`define`,
/// `class_alias` and `dl` are plain identifiers to the lexer and dam the existence ids).
///
/// `string`, `int`, `float`, `bool`, `mixed`, `object`, `iterable`, `void` and `never` are
/// plain identifiers to the lexer and so inert. `array`, `callable`, `null`, `true` and
/// `false` are keywords to it and are named here: they are the type names that can change
/// nothing around them, and `array<?string>` is the shape the retry exists for.
fn is_inert(kind: TokenKind, value: &[u8]) -> bool {
    use TokenKind as T;
    match kind {
        T::Identifier | T::FullyQualifiedIdentifier => {
            let name = value.strip_prefix(b"\\").unwrap_or(value);
            !NAME_MINTING_FNS.iter().any(|f| name.eq_ignore_ascii_case(f.as_bytes()))
        }
        T::LiteralString => !value.windows(2).any(|w| w == b"<?" || w == b"?>"),
        T::Whitespace
        | T::PartialLiteralString
        | T::QualifiedIdentifier
        | T::LiteralInteger
        | T::LiteralFloat
        | T::Array
        | T::Callable
        | T::Null
        | T::True
        | T::False => true,
        _ => is_operator_or_punctuation(kind),
    }
}

/// The operator and punctuation tokens [`is_inert`] admits, named one by one so that a token
/// the fork adds declines until it is listed here. Braces are left out on purpose.
const fn is_operator_or_punctuation(kind: TokenKind) -> bool {
    use TokenKind as T;
    matches!(
        kind,
        T::Ampersand
            | T::AmpersandEqual
            | T::AmpersandAmpersand
            | T::AmpersandAmpersandEqual
            | T::MinusGreaterThan
            | T::QuestionMinusGreaterThan
            | T::At
            | T::Asterisk
            | T::Bang
            | T::BangEqual
            | T::LessThanGreaterThan
            | T::BangEqualEqual
            | T::LessThanEqualGreaterThan
            | T::Caret
            | T::CaretEqual
            | T::MinusEqual
            | T::QuestionQuestion
            | T::QuestionQuestionEqual
            | T::AsteriskEqual
            | T::Colon
            | T::Comma
            | T::MinusMinus
            | T::SlashEqual
            | T::Dot
            | T::DotEqual
            | T::EqualGreaterThan
            | T::ColonColon
            | T::EqualEqual
            | T::DotDotDot
            | T::Equal
            | T::GreaterThan
            | T::GreaterThanEqual
            | T::PlusPlus
            | T::LeftBracket
            | T::LeftParenthesis
            | T::LeftShift
            | T::LeftShiftEqual
            | T::RightShift
            | T::RightShiftEqual
            | T::LessThan
            | T::LessThanEqual
            | T::Minus
            | T::NamespaceSeparator
            | T::Percent
            | T::PercentEqual
            | T::Pipe
            | T::PipeEqual
            | T::Plus
            | T::PlusEqual
            | T::AsteriskAsterisk
            | T::AsteriskAsteriskEqual
            | T::Question
            | T::RightBracket
            | T::RightParenthesis
            | T::Semicolon
            | T::Slash
            | T::EqualEqualEqual
            | T::Tilde
            | T::PipePipe
            | T::PipeGreaterThan
    )
}

/// Whether `source` holds a `<?php` (any case) followed by anything but whitespace or the end.
fn has_glued_php_tag(source: &[u8]) -> bool {
    source.windows(2).enumerate().any(|(at, w)| {
        let rest = &source[at..];
        w == b"<?"
            && rest.len() >= 5
            && rest[2..5].eq_ignore_ascii_case(b"php")
            && !matches!(rest.get(5), None | Some(b' ' | b'\t' | b'\r' | b'\n'))
    })
}

#[cfg(test)]
mod tests {
    use crate::ast::DynamismKind;
    use crate::tree::SourceTree;

    use super::*;

    fn is_retried(src: &str) -> bool {
        retry_is_sound(src.as_bytes(), FileId::new(b"<steins>"))
    }

    /// One source per way the lowering records a dam site, with the tokens a bare region
    /// would hold. A new [`DynamismKind`] variant fails to compile until it names a snippet.
    fn snippet_of(kind: &DynamismKind) -> &'static str {
        match kind {
            DynamismKind::Eval => "eval($c);",
            DynamismKind::Include(_) => "include $f;",
            DynamismKind::ClassAlias => "class_alias($a, $b);",
            DynamismKind::DefineDynamic => "define($n, 1);",
            DynamismKind::ExtensionLoad => "dl('x');",
        }
    }

    #[test]
    fn every_dam_site_the_lowering_records_declines_the_retry() {
        let keywords =
            ["eval($c);", "include $f;", "include_once $f;", "require $f;", "require_once $f;"];
        for keyword in keywords {
            let tree = SourceTree::parse(&format!("<?php {keyword}"));
            assert!(!tree.dynamism_sites().is_empty(), "{keyword}");
            assert!(!is_retried(&format!("<? {keyword} ?>\n")), "{keyword}");
        }
        let all = "<?php eval($c); include $f; class_alias($a, $b); define($n, 1); dl('x');";
        for site in SourceTree::parse(all).dynamism_sites() {
            let snippet = snippet_of(&site.kind);
            assert!(!is_retried(&format!("<? {snippet} ?>\n")), "{snippet}");
        }
        // Compile-time names mint an edge or a declaration instead of a dam site; the call
        // still declines.
        let literal =
            ["class_alias('A', 'B');", "define('N', 1);", "\\define('N', 1);", "DL('x');"];
        for snippet in literal {
            assert!(!is_retried(&format!("<? {snippet} ?>\n")), "{snippet}");
        }
    }

    #[test]
    fn a_region_that_can_cut_out_code_is_not_retried() {
        for region in [
            "use Lib\\Bar;",
            "namespace App;",
            "if (function_exists('f')):",
            "if (false):",
            "endif",
            "else:",
            "switch (1):",
            "__halt_compiler();",
            "CLASS Foo {}",
            "/* ?><?php f() ?>*/",
            "// note",
            "# note",
            "$x = 1;",
            "(int) 1;",
            "} ",
            "$s = \"?>\";",
            "$s = \"a <? b\";",
            "$s = <<<EOT\nx\nEOT;\n",
            "#[A]",
        ] {
            assert!(!is_retried(&format!("<?php echo 1; ?>\n<? {region} ?>\n")), "{region}");
        }
    }

    #[test]
    fn the_shapes_the_retry_exists_for_are_retried() {
        for src in [
            "<?php echo 1; ?>\n<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<root/>\n",
            "<?php echo 1; ?>\n<?xml version='1.0'?>\n",
            "<?php return; ?>\na:1:{s:4:\"type\";s:14:\"array<?string>\";}",
            "<?php return; ?>\nlist<?int>,array<?string>\n",
            "<?php echo 1; ?>\n<? 'unterminated <? ?>",
            "<?php echo 1; ?>\n<? null false true mixed void never object iterable callable ?>\n",
            "<?php echo 1; ?>\n<? string int float bool array 1 2.5 'a' \"b\" + - * / ?>\n",
        ] {
            assert!(is_retried(src), "{src}");
        }
    }

    #[test]
    fn a_close_tag_inside_a_string_does_not_end_the_region() {
        let src = "<?php echo 1; ?>\n<? $s = \"?>\"; ?>\n";
        assert!(!is_retried(src));
    }
}
