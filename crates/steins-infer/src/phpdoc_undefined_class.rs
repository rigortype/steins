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
//! above anything but a class-like, nor one in a comment that is no docblock to PHP
//! (`/**@mixin X */` and a `/***` banner are none, as no white space follows the `/**`). An
//! ordinary comment between the docblock and the class-like changes nothing, as PHP keeps the
//! docblock; one after an attribute or a modifier (`#[A] // …`, then `class`) leaves the tag unread.
//!
//! # Which spellings name a class
//!
//! | written | verdict |
//! | --- | --- |
//! | a name, a generic's base, the `Foo` of `Foo::BAR` and `Foo::*` | judged |
//! | the same inside `?`, `\|`, `&`, `[]`, generic arguments, a shape's values, a callable's signature, a conditional | judged |
//! | a name PHPStan takes for a possible global constant, its last segment all capitals (`PHP_INT_MAX`) | silent, but judged as the whole target of `@mixin`, a generic's base, or the `FOO` of `FOO::BAR` |
//! | type vocabulary of PHPStan in any case and of Psalm in the case it reads, `self`, `static`, `parent`, `$this`, any name with a `-` | silent |
//! | `min` and `max` as an argument of vocabulary (`int<0, max>`) | silent |
//! | a template of the docblock or of one stacked before it, the `@method`'s own `<T>`, a template declared inside the type | silent |
//! | a type alias this or any earlier docblock of the file declares or imports, whether or not its body reads | silent |
//! | literals, shape keys, a callable's parameter names and its own identifier | not a name |
//! | `namespace\Foo` | silent: no phpdoc reader gives it one meaning |
//!
//! Templates and aliases are read under every tag spelling PHPStan or Psalm reads
//! ([`scan_shadowing_names`]). Psalm keeps the aliases of a docblock for the rest of the file,
//! whatever the docblock stands above. Both are matched without case and only by a bare name,
//! as the `@template` shadow is ([`crate::contract::template_names_of`]).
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
//! A missing class whose name is all capitals (`@property PDF $p`) is taken for a constant and
//! missed: constants are not resolved. A class of an extension the analysing PHP lacks is
//! reported unless the class catalog has it, as `class.undefined` does. An alias declared
//! outside the file's docblocks (PHPStan's `typeAliases` configuration) and a stub file another
//! tool is configured with read as absent classes, as they do to `class.undefined`.
//!
//! [`scan_member_tag_types`]: steins_phpdoc::scan_member_tag_types
//! [`scan_shadowing_names`]: steins_phpdoc::scan_shadowing_names

use steins_phpdoc::ast::{ConstExpr, Type as PType, TypeKind as PKind};
use steins_phpdoc::{MagicTagKind, MemberTagTypes};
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

/// Vocabulary with no hyphen that the lowering tables hold no entry for, so
/// `is_type_vocabulary` answers for a class of that name. PHPStan reads its names in any case
/// (`TypeNodeResolver`).
const UNMODELED_VOCABULARY: &[&str] = &[
    "empty", "new", "__benevolent", "__stringandstringable", "__stringnotstringable",
    "__recursion", "__recursive",
];

/// The same of Psalm (`TypeTokenizer::PSALM_RESERVED_WORDS` and `TypeParser::isFalsyKeyword`),
/// which reads these in lower case alone: `Time` is a class to it.
const LOWERCASE_VOCABULARY: &[&str] = &["real", "pure", "impure", "io", "time", "falsy"];

/// A class-like one docblock tag names.
pub(crate) struct DocblockClassName {
    /// File offset of the tag's `@`.
    offset: u32,
    /// The tag as a message spells it, `@mixin`.
    tag: &'static str,
    pub(crate) fqn: String,
    /// Where the statement the docblock stands above starts. A dead region starts there, past
    /// the docblock.
    documented_at: u32,
}

/// The file's findings, called once per file beside the `class.undefined` pass.
pub(crate) fn phpdoc_undefined_class(
    cx: &Cx,
    folder: &mut dyn Folder,
    dead_spans: &[Span],
    out: &mut Vec<Diagnostic>,
) {
    for named in docblock_class_names(cx.tree()) {
        let DocblockClassName { offset, tag, fqn, documented_at } = named;
        if in_dead(dead_spans, documented_at) {
            continue;
        }
        let Some(evidence) = undefined_class_evidence(cx, folder, &fqn) else { continue };
        let message = format!("`{tag}` names undefined class {fqn} — {evidence}");
        out.push(hygiene_diag(cx, PHPDOC_UNDEFINED_CLASS_ID, offset, message));
    }
}

/// The class-likes the file's docblocks name at a position this id reads, resolved, each once
/// per tag. What a file's answers here depend on, so its footprint too ([`crate::affected`]).
pub(crate) fn docblock_class_names(tree: &SourceTree) -> Vec<DocblockClassName> {
    let mut out = Vec::new();
    let mut aliases = Vec::new();
    for (at, comment) in tree.comments().iter().enumerate() {
        if comment.kind != CommentKind::DocBlock {
            continue;
        }
        // Psalm keeps the aliases of every docblock it has passed for the rest of the file.
        aliases.extend(steins_phpdoc::scan_shadowing_names(&comment.text).aliases);
        if !is_docblock_to_php(&comment.text) {
            continue;
        }
        let tags = steins_phpdoc::scan_member_tag_types(&comment.text);
        let documented_at = tree.code_after_docblock(comment.span.end);
        if tags.is_empty() || !tree.docblock_heads_a_class_like(documented_at) {
            continue;
        }
        let templates = stacked_template_names(tree, at);
        for tag in &tags {
            tag_class_names(tree, comment, tag, [&aliases, &templates], documented_at, &mut out);
        }
    }
    out
}

/// Whether PHP takes the comment for a docblock: white space has to follow the `/**`, so
/// `/**@mixin X */` and a `/***` banner are ordinary comments and `getDocComment()` is false.
fn is_docblock_to_php(text: &str) -> bool {
    text.strip_prefix("/**").is_some_and(|rest| rest.starts_with([' ', '\t', '\r', '\n']))
}

/// The templates of the comment at index `at` and of each docblock stacked before it above the
/// same class-like, nothing but comments, attributes and modifiers between them.
fn stacked_template_names(tree: &SourceTree, at: usize) -> Vec<String> {
    let comments = tree.comments();
    let mut names = Vec::new();
    for i in (0..=at).rev() {
        if comments[i].kind == CommentKind::DocBlock {
            names.extend(steins_phpdoc::scan_shadowing_names(&comments[i].text).templates);
        }
        let Some(before) = i.checked_sub(1).map(|b| &comments[b]) else { break };
        let gap = tree.source_slice(Span { start: before.span.end, end: comments[i].span.start });
        // A statement or a body ends in one of these.
        if gap.is_none_or(|gap| gap.contains([';', '{', '}'])) {
            break;
        }
    }
    names
}

/// The class-likes one tag names, each once.
fn tag_class_names(
    tree: &SourceTree,
    comment: &Comment,
    tag: &MemberTagTypes,
    declared: [&Vec<String>; 2],
    documented_at: u32,
    out: &mut Vec<DocblockClassName>,
) {
    let first = out.len();
    let offset = comment.span.start + tag.at_offset;
    for ty in &tag.types {
        let mut names = Vec::new();
        let mut inner = Vec::new();
        spelled_names(ty, &mut names, &mut inner);
        // The whole target of a `@mixin` is a class or nothing.
        let class_only = tag.kind == MagicTagKind::Mixin && matches!(ty.kind, PKind::Identifier(_));
        for SpelledName { name, constant_can_stand } in names {
            let is_declared = declared
                .into_iter()
                .chain([&tag.template_names, &inner])
                .any(|d| d.iter().any(|d| d.eq_ignore_ascii_case(&name)));
            if is_declared || (constant_can_stand && !class_only && might_be_constant(&name)) {
                continue;
            }
            let Some(fqn) = class_fqn(tree, offset, &name) else { continue };
            if out[first..].iter().all(|n| !n.fqn.eq_ignore_ascii_case(&fqn)) {
                out.push(DocblockClassName { offset, tag: tag.kind.label(), fqn, documented_at });
            }
        }
    }
}

/// PHPStan's `TypeNodeResolver::mightBeConstant`, `(?:^|\\)[A-Z_][A-Z0-9_]*$`: a name it looks
/// up as a global constant once no class has it.
fn might_be_constant(name: &str) -> bool {
    let last = name.rsplit('\\').next().unwrap_or(name);
    !last.is_empty()
        && !last.as_bytes()[0].is_ascii_digit()
        && last.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A name a type spells.
struct SpelledName {
    name: String,
    /// Whether a global constant may stand at the position: not as a generic's base, nor as
    /// the class of `Foo::BAR`.
    constant_can_stand: bool,
}

/// The names `ty` spells where a class may stand, and the template names it declares itself.
fn spelled_names(ty: &PType, names: &mut Vec<SpelledName>, declared: &mut Vec<String>) {
    let mut spell = |name: &String, constant_can_stand| {
        names.push(SpelledName { name: name.clone(), constant_can_stand });
    };
    let mut vocabulary = false;
    match &ty.kind {
        PKind::Identifier(name) => spell(name, true),
        PKind::Generic { base, .. } => {
            vocabulary = steins_contract::is_type_vocabulary(base);
            spell(base, false);
        }
        PKind::Const(ConstExpr::Fetch { class, .. }) => spell(class, false),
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
        || LOWERCASE_VOCABULARY.contains(&raw)
    {
        return None;
    }
    Some(resolve_class_name_in(tree, offset, name))
}
