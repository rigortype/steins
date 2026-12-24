//! What PHP reads of a declaration that no lowered declaration carries: the docblock its
//! reflection finds where the adoption rule (ADR-0029) takes none, every docblock of an
//! anonymous class, and the class of `new self`, `new static` and `new parent`.
//!
//! ```text
//! the last docblock standing                          adopted   reflected
//! --------------------------------------------------- --------- ---------
//! before the first token, white space between         yes       yes
//! before the first token, another comment between     no        yes
//! after an attribute or a modifier, before a          no        yes
//!   function's name, a closure's `(`, a class's `{`
//! after a function's name, or in its parameters       no        no
//! ```

use mago_span::HasSpan;
use mago_syntax::cst::{ArrowFunction, ClassLikeMember, Closure, Method, Node};

use crate::ast::{KeywordNew, ReflectedDoc, ReflectedOf, StaticClass};
use crate::lower_decl::DocIndex;
use crate::lower_expr::trace_static_class;
use crate::tree::Lowered;
use crate::{bytes_to_string, to_span};

/// Record what `node` itself gives, for one call at each node of the file.
pub(crate) fn collect(node: &Node<'_, '_>, docs: &DocIndex<'_>, out: &mut Lowered) {
    let mut add = |of: ReflectedOf, first: u32, upto: u32, at: u32| {
        let Some((text, adopted)) = docs.reflected(first, upto) else { return };
        if !adopted || of != ReflectedOf::Declaration {
            out.reflected_docs.push(ReflectedDoc { at, of, text: text.to_owned() });
        }
    };
    let mut named = |node: &dyn HasSpan, brace: mago_span::Span, name: mago_span::Span| {
        let at = to_span(name).start;
        add(ReflectedOf::Declaration, to_span(node.span()).start, to_span(brace).start, at);
    };
    match node {
        Node::Function(f) => named(*f, f.name.span, f.name.span),
        Node::Class(c) => named(*c, c.left_brace, c.name.span),
        Node::Interface(i) => named(*i, i.left_brace, i.name.span),
        Node::Trait(t) => named(*t, t.left_brace, t.name.span),
        Node::Enum(e) => named(*e, e.left_brace, e.name.span),
        Node::AnonymousClass(ac) => {
            let class = to_span(ac.class.span()).start;
            let first = to_span(ac.new.span()).end;
            add(ReflectedOf::AnonymousClass, first, class, class);
        }
        Node::Closure(cl) => closure(cl, &mut add),
        Node::ArrowFunction(af) => arrow(af, &mut add),
        Node::Instantiation(inst) => {
            if let Some(class) = trace_static_class(inst.class)
                && !matches!(class, StaticClass::Named(_))
            {
                out.keyword_news.push(KeywordNew { class, span: to_span(inst.span()) });
            }
            return;
        }
        _ => return,
    }
    let members = match node {
        Node::Class(c) => &c.members,
        Node::Interface(i) => &i.members,
        Node::Trait(t) => &t.members,
        Node::Enum(e) => &e.members,
        Node::AnonymousClass(ac) => &ac.members,
        _ => return,
    };
    for member in members.iter() {
        let ClassLikeMember::Method(m) = member else { continue };
        let of = match node {
            Node::AnonymousClass(_) => {
                ReflectedOf::AnonymousMethod(bytes_to_string(m.name.value))
            }
            _ => ReflectedOf::Declaration,
        };
        method(m, of, &mut add);
    }
}

fn method(m: &Method<'_>, of: ReflectedOf, add: &mut impl FnMut(ReflectedOf, u32, u32, u32)) {
    let name = to_span(m.name.span).start;
    add(of, to_span(m.span()).start, name, name);
}

fn closure(cl: &Closure<'_>, add: &mut impl FnMut(ReflectedOf, u32, u32, u32)) {
    let (first, list) = (to_span(cl.span()).start, to_span(cl.parameter_list.span()).start);
    add(ReflectedOf::Declaration, first, list, to_span(cl.function.span()).start);
}

fn arrow(af: &ArrowFunction<'_>, add: &mut impl FnMut(ReflectedOf, u32, u32, u32)) {
    let (first, list) = (to_span(af.span()).start, to_span(af.parameter_list.span()).start);
    add(ReflectedOf::Declaration, first, list, to_span(af.r#fn.span()).start);
}
