//! The **class surface** of a file: what a reader of a class it names, but does not walk,
//! can see of it (issue #1312).
//!
//! A file that asks about the classes below `Base` judges each of them by its whole chain,
//! through a parent or a trait outside `Base`'s hierarchy. So an edit to that parent has
//! to walk the files naming `Base`, two edges away from the edit, and a parent half the
//! project imports would walk half the project whenever a line of it moved. What the
//! question reads there is the declarations and never a method's body: which members a
//! class-like has, with their modifiers, hints and docblocks, what it extends, implements
//! and imports, and whether it is declared under a condition. An edit that moves none of
//! it moves no answer read off declarations. One question reads bodies too: the clone
//! window (`clone_window.rs`) follows a `__clone` into every method body it names, by
//! method name over the whole project. A class-like that declares a `__clone` counts whole
//! here, which covers an edit to that class-like only; a body the window reaches in another
//! one is cut like any other, and an edit to it can leave a stale answer (issue #1315).
//!
//! [`class_surface`] is that, as one hash: the source text of every other class-like with
//! its methods' bodies cut out, of every anonymous class whole (its members are not lowered,
//! so nothing says which part of it is a body), and the namespace and imports each is read
//! under. Text rather than the lowered declaration, because a lowered one carries
//! positions, which any line added above it moves, and because a field added to it later
//! is then in the hash already. The error is one-sided: a comment or a blank line between
//! two members moves the hash and moves no answer.
//!
//! `affected.rs` (*What moves a question over descendants*) says where it is read.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use steins_syntax::{SourceTree, Span};

use crate::facts::key_hash;

/// The class surface of `tree`, hashed; the same value for every file that declares no
/// class-like, named or anonymous.
pub(crate) fn class_surface(tree: &SourceTree) -> u64 {
    let mut out = String::new();
    for class in tree.classes() {
        // The declaration's own name says the namespace; the flag says what the text
        // around it does.
        let _ = write!(out, "\0class {} {}\0", class.fqn, class.conditional);
        imports(tree, class.span.start, &mut out);
        let mut at = class.extent.start;
        let clones = class.methods.iter().any(|m| m.name.eq_ignore_ascii_case("__clone"));
        let mut bodies: Vec<Span> = class.methods.iter().filter_map(|m| m.body_span).collect();
        bodies.sort_by_key(|body| body.start);
        if clones {
            bodies.clear();
        }
        for body in bodies {
            text(tree, Span { start: at, end: body.start }, &mut out);
            at = body.end;
        }
        text(tree, Span { start: at, end: class.extent.end }, &mut out);
    }
    // One inside a method's body was cut with it; the edges list every one.
    for class in tree.anonymous_class_edges() {
        let _ = write!(out, "\0anonymous {}\0", tree.ctx_at(class.span.start).namespace);
        imports(tree, class.span.start, &mut out);
        text(tree, class.span, &mut out);
    }
    key_hash(&out)
}

/// What the file declares outside its class-likes and a file that only comes to it through
/// another can read, hashed (issue #1316): every function's docblock, parameters, return
/// type and flags, and every global constant with its value where it is a literal, which is
/// where one is read. A function's body is not in it.
///
/// What a file writes once for all its bodies is: `strict_types`, which decides how each
/// of them passes an argument and returns a value, and with every declaration the
/// namespace and the imports it stands under.
pub(crate) fn signatures(tree: &SourceTree) -> u64 {
    let mut out = format!("{}\0", tree.has_strict_types());
    for f in tree.functions() {
        let envelope = f.effect_envelope.as_ref().map(|envelope| &envelope.labels);
        let _ = write!(
            out,
            "\0function {} {} {} {envelope:?}\0{}\0",
            f.fqn,
            f.conditional,
            f.no_discard,
            f.docblock.as_deref().unwrap_or_default(),
        );
        imports(tree, f.span.start, &mut out);
        text(tree, Span { start: f.span.start, end: f.body_span.start }, &mut out);
    }
    for constant in tree.global_const_decls() {
        let (fqn, value) = (&constant.fqn, &constant.value);
        let _ = write!(out, "\0const {fqn} {} {value:?}\0", constant.conditional);
        imports(tree, constant.span.start, &mut out);
        text(tree, constant.span, &mut out);
    }
    key_hash(&out)
}

/// The class, function and constant imports in force at `offset`, in a stable order.
fn imports(tree: &SourceTree, offset: u32, out: &mut String) {
    let ctx = tree.ctx_at(offset);
    for imports in [&ctx.class_imports, &ctx.fn_imports, &ctx.const_imports] {
        let imports: BTreeMap<&String, &String> = imports.iter().collect();
        for (alias, target) in imports {
            let _ = write!(out, "{alias}={target}\0");
        }
        out.push('\0');
    }
}

/// The source text at `span`, delimited. A span the text cannot give stands as itself, so
/// that nothing is ever left out in silence.
fn text(tree: &SourceTree, span: Span, out: &mut String) {
    match tree.text_at(span) {
        Some(text) => out.push_str(text),
        None => {
            let _ = write!(out, "{}..{}", span.start, span.end);
        }
    }
    out.push('\0');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(src: &str) -> u64 {
        class_surface(&SourceTree::parse(src))
    }

    /// What a class declares, inherits, imports or is declared under moves the surface.
    #[test]
    fn a_declaration_moves_the_surface() {
        let base = "<?php\nnamespace A;\nuse B\\C;\nclass K extends P {\n  /** @method void m() */\n  public int $p = 1;\n  function f(C $c): int { return 1; }\n}\n";
        for (from, to) in [
            ("namespace A;", "namespace Z;"),
            ("use B\\C;", "use D\\C;"),
            ("class K", "final class K"),
            ("extends P", "extends Q"),
            ("extends P", "implements P"),
            ("@method void m()", "@method void n()"),
            ("$p = 1", "$p = 2"),
            ("$p = 1", "$q = 1"),
            ("function f", "function g"),
            ("function f", "protected function f"),
            ("C $c", "?C $c"),
            ("{ return 1; }", "{ return 1; } function h(): void {}"),
            ("{ return 1; }", "{ return 1; } use T;"),
        ] {
            let edited = base.replacen(from, to, 1);
            assert_ne!(edited, base, "{from} is in the fixture");
            assert_ne!(surface(&edited), surface(base), "{from} -> {to}");
        }
        assert_ne!(
            surface("<?php class K {}"),
            surface("<?php if (PHP_VERSION_ID > 1) { class K {} }"),
        );
    }

    /// A method's body, a function and a line above the class do not.
    #[test]
    fn a_body_does_not_move_the_surface() {
        let base = "<?php\nclass K {\n  function f(): int { return 1; }\n  abstract function g();\n}\nfunction h() {}\n";
        for (from, to) in [
            ("return 1;", "$x = 2;\n\n // note\n return $x;"),
            ("<?php\n", "<?php\n// a note\n\n"),
            ("function h() {}", "function h() { return 2; }\n// x"),
        ] {
            let edited = base.replacen(from, to, 1);
            assert_ne!(edited, base, "{from} is in the fixture");
            assert_eq!(surface(&edited), surface(base), "{from} -> {to}");
        }
        assert_eq!(surface("<?php function f() {}"), surface("<?php echo 1;"));
    }

    /// A function's declaration and a constant's value move the signatures; a body, a
    /// comment and a class do not.
    #[test]
    fn a_function_moves_the_signatures_and_its_body_does_not() {
        let of = |src: &str| signatures(&SourceTree::parse(src));
        let base = "<?php\nnamespace A;\nuse B\\C;\n/** @return C */\nfunction f(C $c): int { return 1; }\nconst K = 1;\ndefine('L', 1);\nclass P {}\n";
        for (from, to) in [
            ("namespace A;", "namespace Z;"),
            ("use B\\C;", "use D\\C;"),
            ("use B\\C;", "use B\\C; use function B\\g;"),
            ("use B\\C;", "use B\\C; use const B\\V;"),
            ("<?php", "<?php declare(strict_types=1);"),
            ("@return C", "@return ?C"),
            ("function f", "function g"),
            ("C $c", "?C $c"),
            ("C $c", "C $c = null"),
            ("): int", "): ?int"),
            ("): int", ")"),
            ("const K = 1", "const K = 2"),
            ("'L', 1", "'L', 2"),
            ("/** @return C */", "/** @return C */ #[\\NoDiscard]"),
        ] {
            let edited = base.replacen(from, to, 1);
            assert_ne!(edited, base, "{from} is in the fixture");
            assert_ne!(of(&edited), of(base), "{from} -> {to}");
        }
        for (from, to) in [
            ("return 1;", "\n// note\n return 2;"),
            ("class P {}\n", "class P { public $p; }\n// x\n"),
        ] {
            let edited = base.replacen(from, to, 1);
            assert_ne!(edited, base, "{from} is in the fixture");
            assert_eq!(of(&edited), of(base), "{from} -> {to}");
        }
    }

    /// An anonymous class counts whole, wherever it is written, and so does a class-like
    /// declared in a method's body.
    #[test]
    fn a_class_in_a_body_moves_the_surface() {
        let shell = |body: &str| surface(&format!("<?php class K {{ function f() {{ {body} }} }}"));
        assert_ne!(shell("return new class {};"), shell("return new class extends P {};"));
        assert_ne!(
            shell("return new class extends P { function a() {} };"),
            shell("return new class extends P { function b() {} };"),
        );
        assert_ne!(shell("class In extends P {}"), shell("class In extends Q {}"));
        let cloned = |body: &str| {
            surface(&format!("<?php trait T {{ function __clone() {{ {body} }} }}"))
        };
        assert_ne!(cloned("$this->a = 1;"), cloned("$this->b = 1;"));
    }
}
