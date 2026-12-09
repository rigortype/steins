//! The class universe a `where.extends` matcher reads (ADR-0023, issue #15 slice B).
//!
//! One handle for both arms of a run: the class index and the trees it was built over.
//! A warm run hands back the index it merged for the walk and its lazily decoded trees; a
//! cold run builds the index from its parsed trees on the first ancestry question. A `where`
//! without `extends` never asks, so it builds nothing and decodes nothing.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use steins_infer::{ClassIndex, FileUnit, Subject, Supertypes, supertype_names};
use steins_syntax::{EnclosingClass, SourceTree};

/// Where the class index comes from.
enum Classes<'a> {
    /// The merged index the warm run's walk read.
    Kept(&'a ClassIndex),
    /// Built from the units on first use: the cold arm.
    Lazy(Box<OnceCell<ClassIndex>>),
}

/// The files of a run, in slot order, and their class index.
pub(crate) struct Lineage<'a> {
    units: Vec<FileUnit<'a>>,
    classes: Classes<'a>,
    /// Per class-like (file path, start of the declaration), its supertypes: asked once.
    memo: RefCell<HashMap<(String, u32), Rc<Supertypes>>>,
}

impl<'a> Lineage<'a> {
    /// The warm arm: `classes` is the index the run merged over `units`.
    pub(crate) fn kept(units: Vec<FileUnit<'a>>, classes: &'a ClassIndex) -> Self {
        Self { units, classes: Classes::Kept(classes), memo: RefCell::default() }
    }

    /// The cold arm: the index is built from `units` when first asked.
    pub(crate) fn cold(units: Vec<FileUnit<'a>>) -> Self {
        Self { units, classes: Classes::Lazy(Box::default()), memo: RefCell::default() }
    }

    /// No file: every ancestry ends at its first name.
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::cold(Vec::new())
    }

    /// The supertypes of the class-like `class`, written in `tree` (the file at `path`).
    pub(crate) fn supertypes(
        &self,
        path: &str,
        tree: &SourceTree,
        class: EnclosingClass<'_>,
    ) -> Rc<Supertypes> {
        let (key, subject) = match class {
            EnclosingClass::Named(cd) => (cd.span.start, Subject::Declared(tree, cd)),
            EnclosingClass::Anonymous(edge) => (edge.span.start, Subject::Anonymous(tree, edge)),
        };
        let key = (path.to_owned(), key);
        if let Some(known) = self.memo.borrow().get(&key) {
            return Rc::clone(known);
        }
        let classes = match &self.classes {
            Classes::Kept(classes) => classes,
            Classes::Lazy(cell) => cell.get_or_init(|| ClassIndex::from_units(&self.units)),
        };
        let found = Rc::new(supertype_names(classes, &self.units, subject));
        self.memo.borrow_mut().insert(key, Rc::clone(&found));
        found
    }
}
