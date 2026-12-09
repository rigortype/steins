//! The declaration a byte offset sits in (ADR-0023, issue #15): what the policy `where`
//! matchers read off the lowered tree at a finding's own position.

use crate::SourceTree;
use crate::ast::{AnonClassEdge, ClassDecl, MethodDecl};

/// The innermost class-like containing a position.
#[derive(Debug, Clone, Copy)]
pub enum EnclosingClass<'a> {
    /// A class, interface, trait or enum.
    Named(&'a ClassDecl),
    /// A `new class { … }`: its own class-like, with no name and no lowered methods.
    Anonymous(&'a AnonClassEdge),
}

/// The class-like and method a position is written in. See [`SourceTree::enclosing`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Enclosing<'a> {
    pub class: Option<EnclosingClass<'a>>,
    pub method: Option<&'a MethodDecl>,
}

impl SourceTree {
    /// The innermost class-like whose extent contains `offset`, and the method **of that
    /// class-like** whose extent contains it. Extents nest, so the class-like is the one
    /// with the greatest start; closures, arrow functions and nested named functions are
    /// transparent, and a free function or top-level code has neither.
    ///
    /// An anonymous class has no lowered methods, so `method` is `None` inside one — even
    /// when the construct itself sits in a method.
    #[must_use]
    pub fn enclosing(&self, offset: u32) -> Enclosing<'_> {
        let named = self.classes().iter().map(|c| (c.extent, EnclosingClass::Named(c)));
        let anonymous =
            self.anonymous_class_edges().iter().map(|e| (e.span, EnclosingClass::Anonymous(e)));
        let mut best: Option<(u32, EnclosingClass<'_>)> = None;
        for (extent, class) in named.chain(anonymous) {
            let inside = extent.start <= offset && offset < extent.end;
            if inside && best.as_ref().is_none_or(|(start, _)| extent.start > *start) {
                best = Some((extent.start, class));
            }
        }
        let class = best.map(|(_, class)| class);
        let method = match class {
            Some(EnclosingClass::Named(c)) => {
                c.methods.iter().find(|m| m.extent.start <= offset && offset < m.extent.end)
            }
            _ => None,
        };
        Enclosing { class, method }
    }
}
