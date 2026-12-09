//! The extents of class-likes and methods, and the declaration a position sits in
//! (ADR-0023, issue #15).

use steins_syntax::{Enclosing, EnclosingClass, SourceTree};

const SRC: &str = r#"<?php
namespace App\Tests;

/** The doc. */
#[Attr]
final class DocTest {
    /**
     * @param int $missing
     */
    #[Data]
    public
    static
    function test_split(int $x) { return fn(int $w) => $w; }

    abstract function declared();

    public $prop;

    public function other() {
        return new class {
            public function inner() { return 1; }
        };
    }
}

trait Helps { public function helper() {} }
interface Marker { public function mark(); }
enum Suit: string { case A = 'a'; public function label(): string { return 'x'; } }

function free_one() { return 1; }
echo 1;
"#;

fn at(needle: &str) -> u32 {
    SRC.find(needle).unwrap_or_else(|| panic!("{needle:?} in the fixture")) as u32
}

type Who = (Option<String>, Option<String>);

fn names(e: Enclosing<'_>) -> Who {
    let class = e.class.map(|c| match c {
        EnclosingClass::Named(c) => c.name.clone(),
        EnclosingClass::Anonymous(_) => "<anon>".to_owned(),
    });
    (class, e.method.map(|m| m.name.clone()))
}

fn who(tree: &SourceTree, needle: &str) -> Who {
    names(tree.enclosing(at(needle)))
}

fn some(class: &str, method: Option<&str>) -> Who {
    (Some(class.to_owned()), method.map(str::to_owned))
}

#[test]
fn an_extent_starts_at_the_docblock_and_ends_at_the_closing_brace() {
    let tree = SourceTree::parse(SRC);
    let class = &tree.classes()[0];
    assert_eq!(class.extent.start, at("/** The doc."));
    assert_eq!(class.extent.end, at("}\n\ntrait") + 1);
    let split = class.methods.iter().find(|m| m.name == "test_split").unwrap();
    assert_eq!(split.extent.start, at("/**\n     * @param"));
    assert_eq!(split.extent.end, split.body_span.unwrap().end);
    let decl = class.methods.iter().find(|m| m.name == "declared").unwrap();
    assert!(decl.body_span.is_none());
    let text = &SRC[decl.extent.start as usize..decl.extent.end as usize];
    assert_eq!(text, "abstract function declared();");
}

#[test]
fn an_extent_without_a_docblock_starts_at_the_first_attribute() {
    let src = "<?php\nclass C {\n    #[A]\n    final public function m() {}\n}\n";
    let tree = SourceTree::parse(src);
    let m = &tree.classes()[0].methods[0];
    assert_eq!(m.extent.start as usize, src.find("#[A]").unwrap());
}

#[test]
fn a_method_is_found_from_its_docblock_attribute_modifier_and_body() {
    let tree = SourceTree::parse(SRC);
    for needle in
        ["@param int $missing", "#[Data]", "static\n", "function test_split", "fn(int $w)", "$w;"]
    {
        assert_eq!(who(&tree, needle), some("DocTest", Some("test_split")), "{needle}");
    }
}

#[test]
fn a_member_that_is_no_method_has_a_class_only() {
    let tree = SourceTree::parse(SRC);
    assert_eq!(who(&tree, "public $prop"), some("DocTest", None));
    assert_eq!(who(&tree, "DocTest {"), some("DocTest", None));
    assert_eq!(who(&tree, "The doc"), some("DocTest", None));
    assert_eq!(who(&tree, "abstract function declared"), some("DocTest", Some("declared")));
}

#[test]
fn trait_interface_and_enum_members_are_judged_on_their_own_class_like() {
    let tree = SourceTree::parse(SRC);
    assert_eq!(who(&tree, "function helper"), some("Helps", Some("helper")));
    assert_eq!(who(&tree, "function mark"), some("Marker", Some("mark")));
    assert_eq!(who(&tree, "function label"), some("Suit", Some("label")));
    assert_eq!(who(&tree, "case A"), some("Suit", None));
}

#[test]
fn an_anonymous_class_is_its_own_class_like_with_no_method() {
    let tree = SourceTree::parse(SRC);
    assert_eq!(who(&tree, "return 1; }\n        };"), some("<anon>", None));
    assert_eq!(who(&tree, "function inner"), some("<anon>", None));
    assert_eq!(who(&tree, "return new class"), some("DocTest", Some("other")));
}

#[test]
fn a_free_function_and_top_level_code_have_neither() {
    let tree = SourceTree::parse(SRC);
    assert_eq!(who(&tree, "return 1; }\necho"), (None, None));
    assert_eq!(who(&tree, "echo 1"), (None, None));
    assert_eq!(who(&tree, "<?php"), (None, None));
}

#[test]
fn position_and_offset_at_are_inverse() {
    let src = "<?php\nécho 'é€';\r\n\nlast";
    let tree = SourceTree::parse(src);
    for (offset, _) in src.char_indices().chain([(src.len(), ' ')]) {
        let p = tree.position(offset as u32);
        assert_eq!(tree.offset_at(p.line, p.column), Some(offset as u32), "offset {offset}");
    }
    assert_eq!(tree.offset_at(0, 1), None);
    assert_eq!(tree.offset_at(1, 0), None);
    assert_eq!(tree.offset_at(9, 1), None);
    assert_eq!(tree.offset_at(1, 7), None, "past the end of `<?php`");
    assert_eq!(tree.offset_at(1, 6), Some(5), "the end of the line itself");
}
