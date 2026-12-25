//! `phpdoc.undefined-class` (ADR-0078, issue #542): a class-like a phpdoc type names that
//! provably does not exist. The contract twin of `class.undefined`: the same ladder
//! ([`undefined_class_evidence`]), at a position nothing breaks at run time.
//!
//! # Which positions are read
//!
//! The member tags of a class-like's own docblock, on a class, interface, trait or enum and
//! under the `@phpstan-` and `@psalm-` prefixes. The other type positions (`@param`,
//! `@return`, `@var`, `@throws`, the `@template` bounds) are for a later slice.
//!
//! | tag | types judged |
//! | --- | --- |
//! | `@mixin T` | `T` |
//! | `@property`, `-read`, `-write` `T $name` | `T` |
//! | `@method [static] R name(P $p, …)` | `R` and each `P`, never a default value |
//!
//! A tag [`scan_member_tag_types`] cannot read whole makes no claim, and neither does a tag
//! above anything but a class-like, nor one in a comment that is no docblock. An ordinary
//! comment between the docblock and the class-like changes nothing, as PHP keeps the docblock;
//! one after an attribute or a modifier (`#[A] // …`, then `class`) leaves the tag unread.
//!
//! # Which spellings name a class
//!
//! | written | verdict |
//! | --- | --- |
//! | a name, a generic's base, the `Foo` of `Foo::BAR` and `Foo::*` | judged |
//! | the same inside `?`, `\|`, `&`, `[]`, generic arguments, a shape's values, a callable's signature, a conditional | judged |
//! | type vocabulary, `self`, `static`, `parent`, `$this`, any name with a `-` | silent |
//! | `min` and `max` as an argument of vocabulary (`int<0, max>`) | silent |
//! | a `@template` of the docblock, the `@method`'s own `<T>`, a template declared inside the type | silent |
//! | a type alias the docblock declares or imports, whether or not its body reads | silent |
//! | literals, shape keys, a callable's parameter names and its own identifier | not a name |
//! | `namespace\Foo` | silent: no phpdoc reader gives it one meaning |
//!
//! A template and an alias are matched without case and only by a bare name, as the
//! `@template` shadow is ([`crate::contract::template_names_of`]).
//!
//! # What the ladder answers for a judged name
//!
//! Resolved in the file's namespace and imports, as a class reference is.
//!
//! | the name | verdict |
//! | --- | --- |
//! | declared once, by an alias, under a condition, or several times | silent |
//! | in the class catalog, or on the analysing PHP | silent |
//! | absent, under a standing `eval` or dynamic `include` anywhere | silent |
//! | absent, with no sidecar or a runtime-redefinition extension | silent |
//! | absent, the class-like it documents standing in a proven-dead region | silent |
//! | absent otherwise, a dependency not installed included | reported |
//!
//! One finding per name per tag, at the tag's `@`.
//!
//! # What it does not know
//!
//! An alias declared outside the docblock (PHPStan's `typeAliases` configuration) and a stub
//! file another tool is configured with read as absent classes, as they do to
//! `class.undefined`.
//!
//! [`scan_member_tag_types`]: steins_phpdoc::scan_member_tag_types

use steins_phpdoc::ast::{ConstExpr, Type as PType, TypeKind as PKind};
use steins_syntax::{Comment, CommentKind, SourceTree, Span};

use crate::PHPDOC_UNDEFINED_CLASS_ID;
use crate::absence::undefined_class_evidence;
use crate::contract::for_each_child_type;
use crate::cx::Cx;
use crate::docblock_hygiene::hygiene_diag;
use crate::fold::Folder;
use crate::project::Diagnostic;
use crate::throws::resolve_class_name_in;
use crate::walk::in_dead;

/// Vocabulary of PHPStan and Psalm with no hyphen that the lowering tables hold no entry
/// for, so `is_type_vocabulary` answers for a class of that name. PHP reserves the first
/// two, and no class can take the third as either tool writes it.
const UNMODELED_VOCABULARY: &[&str] = &["empty", "new", "__stringandstringable"];

/// A class-like one docblock tag names.
pub(crate) struct DocblockClassName {
    /// File offset of the tag's `@`.
    offset: u32,
    /// The tag as a message spells it, `@mixin`.
    tag: &'static str,
    pub(crate) fqn: String,
}

/// The file's findings, called once per file beside the `class.undefined` pass.
pub(crate) fn phpdoc_undefined_class(
    cx: &Cx,
    folder: &mut dyn Folder,
    dead_spans: &[Span],
    out: &mut Vec<Diagnostic>,
) {
    for comment in cx.tree().comments() {
        for named in docblock_class_names(cx.tree(), comment) {
            // A dead region starts at a statement, past the docblock above it.
            if in_dead(dead_spans, cx.tree().code_after_docblock(comment.span.end)) {
                break;
            }
            let DocblockClassName { offset, tag, fqn } = named;
            let Some(evidence) = undefined_class_evidence(cx, folder, &fqn) else { continue };
            let message = format!("`{tag}` names undefined class {fqn} — {evidence}");
            out.push(hygiene_diag(cx, PHPDOC_UNDEFINED_CLASS_ID, offset, message));
        }
    }
}

/// The class-likes `comment` names at a position this id reads, resolved, each once per
/// tag. What a file's answers here depend on, so its footprint too ([`crate::affected`]).
pub(crate) fn docblock_class_names(tree: &SourceTree, comment: &Comment) -> Vec<DocblockClassName> {
    if comment.kind != CommentKind::DocBlock {
        return Vec::new();
    }
    let tags = steins_phpdoc::scan_member_tag_types(&comment.text);
    if tags.is_empty() || !heads_a_class_like(tree, comment) {
        return Vec::new();
    }
    let mut declared: Vec<String> = steins_phpdoc::scan_template_names(&comment.text);
    declared.extend(steins_phpdoc::scan_type_aliases(&comment.text).into_iter().map(|a| a.name));
    let mut out: Vec<DocblockClassName> = Vec::new();
    for tag in tags {
        let first = out.len();
        let offset = comment.span.start + tag.at_offset;
        for ty in &tag.types {
            let mut names = Vec::new();
            let mut inner = Vec::new();
            spelled_names(ty, &mut names, &mut inner);
            for name in names {
                let is_declared = [&declared, &tag.template_names, &inner]
                    .iter()
                    .any(|d| d.iter().any(|d| d.eq_ignore_ascii_case(&name)));
                if is_declared {
                    continue;
                }
                let Some(fqn) = class_fqn(tree, offset, &name) else { continue };
                if out[first..].iter().all(|n| !n.fqn.eq_ignore_ascii_case(&fqn)) {
                    out.push(DocblockClassName { offset, tag: tag.kind.label(), fqn });
                }
            }
        }
    }
    out
}

/// Whether `comment` is the docblock of a class-like, ordinary comments after it or not.
fn heads_a_class_like(tree: &SourceTree, comment: &Comment) -> bool {
    tree.docblock_heads_a_class_like(tree.code_after_docblock(comment.span.end))
}

/// The names `ty` spells where a class may stand, and the template names it declares itself.
fn spelled_names(ty: &PType, names: &mut Vec<String>, declared: &mut Vec<String>) {
    let mut vocabulary = false;
    match &ty.kind {
        PKind::Identifier(name) => names.push(name.clone()),
        PKind::Generic { base, .. } => {
            vocabulary = steins_contract::is_type_vocabulary(base);
            names.push(base.clone());
        }
        PKind::Const(ConstExpr::Fetch { class, .. }) => names.push(class.clone()),
        PKind::Callable(c) => declared.extend(c.templates.iter().map(|t| t.name.clone())),
        PKind::TemplateDeclaration { name, .. } => declared.push(name.clone()),
        _ => {}
    }
    for_each_child_type(ty, &mut |child| {
        let bound = matches!(&child.kind, PKind::Identifier(n)
            if n.eq_ignore_ascii_case("min") || n.eq_ignore_ascii_case("max"));
        if !(vocabulary && bound) {
            spelled_names(child, names, declared);
        }
    });
}

/// The class `name` refers to at `offset`, or `None` where it names none for certain.
fn class_fqn(tree: &SourceTree, offset: u32, name: &str) -> Option<String> {
    let raw = name.trim_start_matches('\\');
    let relative = raw.len() > 10 && raw.as_bytes()[..10].eq_ignore_ascii_case(b"namespace\\");
    if raw.is_empty()
        || relative
        || steins_contract::is_type_vocabulary(name)
        || UNMODELED_VOCABULARY.iter().any(|v| raw.eq_ignore_ascii_case(v))
    {
        return None;
    }
    Some(resolve_class_name_in(tree, offset, name))
}
