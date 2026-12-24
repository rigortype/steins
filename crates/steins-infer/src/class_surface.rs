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

/// The class imports in force at `offset`, in a stable order.
fn imports(tree: &SourceTree, offset: u32, out: &mut String) {
    let imports: BTreeMap<&String, &String> = tree.ctx_at(offset).class_imports.iter().collect();
    for (alias, target) in imports {
        let _ = write!(out, "{alias}={target}\0");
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
