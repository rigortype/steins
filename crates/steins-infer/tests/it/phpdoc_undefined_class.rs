//! `phpdoc.undefined-class` (ADR-0078, issue #542): a class-like a member tag's type names
//! that provably does not exist. The rows follow the tables of the module's own doc:
//! which positions, which spellings, and what the ladder answers.

use steins_infer::{
    CALL_UNDEFINED_METHOD_ID, CLASS_UNDEFINED_ID, Diagnostic, Folder, PHPDOC_UNDEFINED_CLASS_ID,
    check_with,
};
use steins_syntax::{ArgValue, SourceTree};

struct Boot {
    available: bool,
    /// What the boot surface answers for a class; `None` is a failed question.
    exists: Option<&'static str>,
}

const READY: Boot = Boot { available: true, exists: Some("") };

impl Folder for Boot {
    fn fold(&mut self, _: &str, _: &[ArgValue], _: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        self.available
    }
    fn boot_surface_class_like(&mut self, fqn: &str) -> Option<bool> {
        self.exists.map(|name| name.eq_ignore_ascii_case(fqn))
    }
    fn boot_surface_label(&mut self) -> Option<String> {
        Some("PHP 8.6.0 (32 extensions)".to_owned())
    }
}

fn run(src: &str, mut boot: Boot) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(src), &[], "test.php", &mut boot)
}

fn of(src: &str, id: &str, boot: Boot) -> Vec<Diagnostic> {
    run(src, boot).into_iter().filter(|d| d.id == id).collect()
}

/// The class names the file's findings report, in order.
fn names(src: &str) -> Vec<String> {
    of(src, PHPDOC_UNDEFINED_CLASS_ID, READY)
        .iter()
        .map(|d| {
            let (_, rest) = d.message.split_once("undefined class ").expect(&d.message);
            rest.split_once(" — ").expect(&d.message).0.to_owned()
        })
        .collect()
}

/// `tag` above a class that has `Known`, `Suit` and `Box` beside it.
fn tagged(tag: &str) -> Vec<String> {
    names(&format!(
        "<?php\nclass Known {{}}\nenum Suit {{ case Hearts; }}\nclass Box {{}}\n\
         /**\n * {tag}\n */\nclass Subject {{}}\n"
    ))
}

#[track_caller]
fn rows(rows: &[(&str, &[&str])]) {
    let wrong: Vec<String> = rows
        .iter()
        .map(|(tag, expected)| (tag, expected, tagged(tag)))
        .filter(|(_, expected, got)| got != *expected)
        .map(|(tag, expected, got)| format!("{tag}\n  expected {expected:?}, got {got:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn each_member_tag_is_judged() {
    rows(&[
        ("@mixin Missing", &["Missing"]),
        ("@property Missing $p", &["Missing"]),
        ("@property-read Missing $p", &["Missing"]),
        ("@property-write Missing $p", &["Missing"]),
        ("@method Missing m()", &["Missing"]),
        ("@method void m(Missing $x)", &["Missing"]),
        ("@phpstan-mixin Missing", &["Missing"]),
        ("@psalm-property-read Missing $p", &["Missing"]),
        ("@phpstan-method Missing m()", &["Missing"]),
        ("@mixin Known", &[]),
        ("@property Known $p", &[]),
        ("@property int $p", &[]),
        ("@method Known m(Known $x)", &[]),
        // The other docblock positions are not read yet.
        ("@param Missing $x", &[]),
        ("@template T of Missing", &[]),
        ("@extends Box<Missing>", &[]),
        ("@see Missing", &[]),
    ]);
}

#[test]
fn a_finding_names_the_tag_and_stands_at_its_at_sign() {
    let src = "<?php\n/**\n * Prose.\n *\n * @property-read ?Missing $p The Prose here.\n */\nclass A {}\n";
    let d = of(src, PHPDOC_UNDEFINED_CLASS_ID, READY);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!((d[0].line, d[0].column), (5, 4));
    assert_eq!(
        d[0].message,
        "`@property-read` names undefined class Missing — not defined in the project, \
         not on PHP 8.6.0 (32 extensions)"
    );
    // On one line with the class, too.
    let d = of("<?php\n/** @mixin Missing */ class A {}\n", PHPDOC_UNDEFINED_CLASS_ID, READY);
    assert_eq!(d.iter().map(|d| (d.line, d.column)).collect::<Vec<_>>(), [(2, 5)]);
}

#[test]
fn a_name_is_reported_once_per_tag() {
    rows(&[
        ("@method Missing m(Missing $a, ?MISSING $b, Other $c)", &["Missing", "Other"]),
        ("@property Missing|list<Missing>|Other $p", &["Missing", "Other"]),
        ("@property Missing $a\n * @property Missing $b", &["Missing", "Missing"]),
    ]);
}

#[test]
fn a_name_is_judged_wherever_the_type_holds_one() {
    rows(&[
        ("@property ?Missing $p", &["Missing"]),
        ("@property Missing[] $p", &["Missing"]),
        ("@property Known|Missing|null $p", &["Missing"]),
        ("@property Known&Missing $p", &["Missing"]),
        ("@property array<string, Missing> $p", &["Missing"]),
        ("@property Missing<int> $p", &["Missing"]),
        ("@property Box<Missing> $p", &["Missing"]),
        ("@property class-string<Missing> $p", &["Missing"]),
        ("@property array{Known: Missing} $p", &["Missing"]),
        ("@property callable(Missing $other): Known $p", &["Missing"]),
        ("@property (Missing is Known ? int : Other) $p", &["Missing", "Other"]),
        ("@property Missing::A_* $p", &["Missing"]),
        ("@property Missing::A $p", &["Missing"]),
        ("@property int-mask-of<Missing::*> $p", &["Missing"]),
        ("@mixin Missing<Known> Some Prose", &["Missing"]),
    ]);
}

#[test]
fn a_spelling_that_names_no_class_is_silent() {
    rows(&[
        ("@property int<0, max>|int<min, 0>|int-range<min, max> $p", &[]),
        ("@property non-empty-string|numeric|scalar|callable|resource|list $p", &[]),
        ("@property boolean|integer|double|number|array-key|never|void $p", &[]),
        ("@property class-string|empty|positive-int|no-such-vocabulary $p", &[]),
        ("@property key-of<Known>|value-of<Suit>|new<Known>|__benevolent<int> $p", &[]),
        ("@property __stringAndStringable $p", &[]),
        ("@property 'Missing'|\"Other\"|1|1.5|true|null $p", &[]),
        ("@property array{Missing: int, 'Other'?: int, Known::A: int} $p", &[]),
        ("@property object{missing: int} $p", &[]),
        ("@property callable(int $missing): void $p", &[]),
        ("@property Suit::Hearts $p", &[]),
        // The class of a constant is judged, the constant is not.
        ("@property Known::NO_SUCH|Known::NONE_* $p", &[]),
        ("@method self::ERROR_FAILED getCode()", &[]),
        ("@property static::A|parent::B|self::* $p", &[]),
        ("@property self|static|parent|$this $p", &[]),
        ("@mixin self", &[]),
        ("@property namespace\\Missing $p", &[]),
        ("@property \\int $p", &[]),
    ]);
}

#[test]
fn a_template_in_scope_is_silent() {
    rows(&[
        ("@template T\n * @mixin T", &[]),
        ("@template-covariant T of object\n * @property T $p", &[]),
        ("@phpstan-template T\n * @method T m(list<T> $x)", &[]),
        ("@psalm-template T\n * @method T m()", &[]),
        ("@phan-template Item\n * @property Item $p", &[]),
        ("@psalm-purity-template Item, Other <= io\n * @method Item m(Other $x)", &[]),
        // Declared after its use, and spelled in another case.
        ("@method Missing m()\n * @template missing", &[]),
        ("@method U m<U>(U $x, list<U> $y)", &[]),
        ("@method U m<U of Known, V>(V $x)", &[]),
        ("@property callable<U>(U): U $p", &[]),
        ("@property array<K of string, list<K>> $p", &[]),
        // The template hides the bare name alone, and only its own declarer's.
        ("@template Missing\n * @mixin \\Missing", &["Missing"]),
        ("@method Item a<Item>()\n * @method Item b()", &["Item"]),
    ]);
    // A template of another class-like is a class here.
    assert_eq!(
        names("<?php\n/** @template Item */\nclass Base {}\n/** @property Item $p */\nclass A extends Base {}\n"),
        ["Item"]
    );
}

/// PHPStan looks an all-capitals name up as a global constant once no class has it, so such
/// a name is silent wherever a constant may stand. Constants are not resolved.
#[test]
fn a_name_that_might_be_a_constant_is_silent_where_one_may_stand() {
    rows(&[
        ("@property int<0, PHP_INT_MAX> $p", &[]),
        ("@property M_PI|INF $p", &[]),
        ("@property LOCAL $p", &[]),
        ("@property \\M_PI|Sub\\LOCAL|_X1|T $p", &[]),
        ("@property ?FOO|list<BAR>|array{a: BAZ} $p", &[]),
        ("@property int-mask<FOO, BAR>|int-mask-of<FOO> $p", &[]),
        ("@method FOO m(BAR $x = BAZ)", &[]),
        ("@mixin FOO|Missing", &["Missing"]),
        ("@mixin Box<FOO>", &[]),
        // No constant may stand here.
        ("@mixin MISSING", &["MISSING"]),
        ("@mixin \\Sub\\MISSING", &["Sub\\MISSING"]),
        ("@property MISSING<int> $p", &["MISSING"]),
        ("@property MISSING::A|MISSING2::A_* $p", &["MISSING", "MISSING2"]),
        // Not all capitals in the last segment.
        ("@property MISSINg|FOO\\Bar $p", &["MISSINg", "FOO\\Bar"]),
        ("@property \u{c9}TAT $p", &["\u{c9}TAT"]),
    ]);
}

/// The type words of PHPStan and Psalm, from their sources, in lower, upper and mixed case.
#[test]
fn the_vocabulary_of_both_tools_is_silent_in_the_case_each_reads() {
    // PHPStan `TypeNodeResolver`, the identifier and the generic switches: any case.
    let phpstan = "__recursion __recursive int integer positive-int negative-int non-positive-int \
        non-negative-int positive-float negative-float non-positive-float non-negative-float \
        finite-float non-zero-int string decimal-int-string non-decimal-int-string \
        lowercase-string uppercase-string literal-string class-string interface-string \
        trait-string enum-string callable-string array-key scalar empty-scalar non-empty-scalar \
        number numeric numeric-string non-empty-string non-empty-lowercase-string \
        non-empty-uppercase-string truthy-string non-falsy-string non-empty-literal-string bool \
        boolean true false null float double array associative-array non-empty-array iterable \
        callable pure-callable pure-closure static-closure static-pure-closure resource \
        open-resource closed-resource mixed non-empty-mixed void object callable-object \
        callable-array never noreturn never-return never-returns no-return list non-empty-list \
        empty __stringandstringable __stringnotstringable self static parent class-string-map \
        key-of value-of int-mask-of int-mask __benevolent template-type new";
    // Psalm `TypeTokenizer::PSALM_RESERVED_WORDS`, `fixScalarTerms`, `isFalsyKeyword` and the
    // names PHPStan has not: as written, but for the thirteen `fixScalarTerms` lowers, which
    // PHPStan's list holds.
    let psalm = "callable-list stringable-object pure-Closure impure-callable impure-Closure pure \
        impure read-props write-this-props write-props read-globals write-globals write-refs io \
        time literal-int real properties-of public-properties-of protected-properties-of \
        private-properties-of non-empty-countable arraylike-object falsy";
    let mixed = |word: &str| -> String {
        word.char_indices().map(|(i, c)| if i % 2 == 0 { c.to_ascii_uppercase() } else { c }).collect()
    };
    let mut wrong = Vec::new();
    let mut check = |word: String, judged: bool| {
        for tag in [format!("@property {word} $p"), format!("@property {word}<Known> $p")] {
            if tagged(&tag).is_empty() == judged {
                wrong.push(tag);
            }
        }
    };
    for word in phpstan.split_whitespace() {
        check(word.to_owned(), false);
        check(word.to_ascii_uppercase(), false);
        check(mixed(word), false);
    }
    for word in psalm.split_whitespace() {
        check(word.to_owned(), false);
        // A hyphen names no class in any case; without one the other spelling is a class.
        check(mixed(word), !word.contains('-'));
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // The upper case is all capitals: a possible constant, but no generic's base.
    rows(&[("@property REAL|TIME $p", &[]), ("@property REAL<int> $p", &["REAL"])]);
}

#[test]
fn a_docblock_stacked_before_the_class_like_declares_names_too() {
    let judged = |src: &str| names(&format!("<?php\n{src}\n"));
    let used = "/** @property Item $p */\nclass A {}";
    for (before, shadowed) in [
        ("/** @template Item */", true),
        ("/** @phan-template Item */ // c\n/* c */", true),
        ("/** @template Item */\n/** Prose. */", true),
        ("/** @template Item */\n#[Attr]", true),
        ("/** @psalm-type Item = int */", true),
        ("/** @phan-type Item = int */", true),
        ("/** @psalm-import-type Row from Known as Item */", true),
        ("/** @psalm-import-type Item from Known as Row */", false),
        // A template is its own declaration's.
        ("/** @template Item */\nclass B {}", false),
        ("/** @template Item */\nfunction f() {}", false),
        ("/** @template Item */\n$x = 1;", false),
        // Psalm keeps an alias for the rest of the file.
        ("/** @psalm-type Item = int */\nclass B {}", true),
        ("/** @psalm-type Item = int */\n$x = 1;", true),
        ("class B { /** @psalm-type Item = int */ public $q; }", true),
    ] {
        let expected: &[&str] = if shadowed { &[] } else { &["Item"] };
        assert_eq!(judged(&format!("{before}\n{used}")), expected, "{before}");
    }
    assert_eq!(judged(&format!("{used}\n/** @psalm-type Item = int */\nclass B {{}}")), ["Item"]);
}

#[test]
fn an_alias_of_the_docblock_is_silent() {
    rows(&[
        ("@phpstan-type Missing array{a: int}\n * @property Missing $p", &[]),
        ("@psalm-type Missing = int\n * @method Missing m(Missing $x)", &[]),
        ("@phan-type Missing = int\n * @property Missing $p", &[]),
        ("@phpstan-import-type Missing from Known\n * @property Missing $p", &[]),
        ("@phpstan-import-type Row from Known as Missing\n * @property Missing $p", &[]),
        ("@psalm-import-type Missing from Known\n * @property list<Missing> $p", &[]),
        // An alias whose own declaration does not read still names no class.
        ("@phpstan-type Missing array{\n * @property Missing $p", &[]),
        ("@phpstan-import-type Missing\n * @property Missing $p", &[]),
        ("@phpstan-type Pair<A> array{A, A}\n * @property Pair<Missing> $p", &["Missing"]),
        // The name an `as` renames is not the alias.
        ("@phpstan-import-type Row from Known as R\n * @property Row $p", &["Row"]),
    ]);
}

#[test]
fn a_method_tag_reads_as_the_reference_reads_it() {
    rows(&[
        // `static` is the modifier where a type and a name follow, the type otherwise.
        ("@method static Missing make()", &["Missing"]),
        ("@method static static make()", &[]),
        ("@method static make(Missing $x)", &["Missing"]),
        ("@method static (int|Missing) make()", &["Missing"]),
        // No return type: the name is no type.
        ("@method missing()", &[]),
        ("@method static missing()", &[]),
        ("@method missing($a, Other $b)", &["Other"]),
        ("@method Missing m ( int $a )", &["Missing"]),
        ("@method Known m(Missing &$a, Other ...$b)", &["Missing", "Other"]),
        ("@method Known m(array $a = [1, Other::B], Missing $b = null)", &["Missing"]),
        ("@method Known m($a = foo(1, 2), $b = 'x)', Missing $c = -1)", &["Missing"]),
        ("@method Known m(array{message: string, context?: mixed[]}|string $a)", &[]),
        ("@method Known m() Missing in Prose, and Other $x", &[]),
        ("@method Missing m(): Other", &["Missing"]),
        // The reference rejects each of these, so none names anything.
        ("@method missing(): Other", &[]),
        ("@method Missing", &[]),
        ("@method Missing m", &[]),
        ("@method Missing m(", &[]),
        ("@method Missing m(Other)", &[]),
        ("@method Missing m(int $a", &[]),
        ("@method Missing m($a = [1)", &[]),
        ("@method public Missing m()", &[]),
        ("@method Missing::m()", &[]),
    ]);
}

#[test]
fn a_tag_that_does_not_read_whole_is_silent() {
    rows(&[
        ("@property $p Missing", &[]),
        ("@property Missing", &[]),
        ("@property Missing the prose", &[]),
        ("@property Missing| $p", &[]),
        ("@property array{a: Missing", &[]),
        ("@property array{\n *   a: Missing,\n * } $p", &[]),
        ("@mixin", &[]),
        ("@mixin Missing, Other", &[]),
        ("@mixin Missing->p", &[]),
        ("@properties Missing $p", &[]),
        ("@method", &[]),
    ]);
}

#[test]
fn only_the_docblock_of_a_class_like_is_read() {
    for head in [
        "class", "final class", "abstract class", "readonly class", "interface", "trait", "enum",
        "#[Attr]\nclass",
    ] {
        let src = format!("<?php\n/** @mixin Missing */\n{head} A {{}}\n");
        assert_eq!(names(&src), ["Missing"], "{head}");
    }
    // PHP keeps a docblock across ordinary comments.
    for between in [
        " // c", "\n# c", " /* c */", " /**/", "\n/**@mixin Other */", "\n/*** Banner. ***/", "\n// one\n// two\n/* c */\n#[Attr]", " // c\r",
    ] {
        let src = format!("<?php\n/** @mixin Missing */{between}\nfinal class A {{}}\n");
        assert_eq!(names(&src), ["Missing"], "{between:?}");
        let src = format!(
            "<?php\nif (class_exists('Missing')) {{\n/** @mixin Missing */{between}\nclass A {{}}\n}}\n"
        );
        assert!(names(&src).is_empty(), "a dead region, {between:?}");
    }
    for src in [
        "// @property Missing $p\nclass A {}",
        "# @mixin Missing\nclass A {}",
        "/* @mixin Missing */\nclass A {}",
        "/** @mixin Missing */\nfunction f() {}",
        "/** @mixin Missing */\n$x = 1;",
        "class A { /** @property Missing $p */ public $q; }",
        "class A { /** @method Missing m() */ public function n() {} }",
        "/** @mixin Missing */\n/** The one PHP keeps. */\nclass A {}",
        "/** @mixin Missing */ // c\n/** The one PHP keeps. */\nclass A {}",
        "/** @mixin Missing */ // c\nfunction f() {}",
        "/** @mixin Missing */ // c ?>\nclass A {}\n<?php",
        "/** @mixin Missing */ /* class A {}",
        // PHP takes a comment for a docblock only where white space follows the `/**`.
        "/**@mixin Missing */\nclass A {}",
        "/*** @mixin Missing */\nclass A {}",
        "/**@mixin Missing\n * @property Missing $p\n */\nclass A {}",
        "/** @mixin Missing */ // class A {}",
    ] {
        assert!(names(&format!("<?php\n{src}\n")).is_empty(), "{src}");
    }
}

#[test]
fn a_name_resolves_in_the_file_as_a_class_reference_does() {
    let src = |tag: &str| {
        format!(
            "<?php\nnamespace App;\nuse Lib\\Thing;\nuse Lib\\Other as Renamed;\n\
             class Known {{}}\n/** @mixin {tag} */\nclass A {{}}\n"
        )
    };
    for (tag, expected) in [
        ("Missing", Some("App\\Missing")),
        ("\\Missing", Some("Missing")),
        ("Sub\\Missing", Some("App\\Sub\\Missing")),
        ("Thing", Some("Lib\\Thing")),
        ("Thing\\Sub", Some("Lib\\Thing\\Sub")),
        ("Renamed", Some("Lib\\Other")),
        ("Known", None),
        ("\\App\\Known", None),
        // PHP has no global fallback for a class.
        ("DateTime", Some("App\\DateTime")),
        ("\\DateTime", None),
    ] {
        assert_eq!(names(&src(tag)).first().map(String::as_str), expected, "{tag}");
    }
}

/// Every leg that silences `class.undefined` silences its twin: each row holds the tag and
/// a `new` of the same name, and the two ids answer alike.
#[test]
fn the_ladder_is_the_one_class_undefined_runs() {
    let both = |prelude: &str, boot: fn() -> Boot| {
        let src = format!("<?php\n{prelude}\n/** @mixin Widget */\nclass A {{}}\nnew Widget();\n");
        let count = |id| of(&src, id, boot()).len();
        (count(PHPDOC_UNDEFINED_CLASS_ID), count(CLASS_UNDEFINED_ID))
    };
    let ready = || READY;
    assert_eq!(both("", ready), (1, 1), "an absent class, a missing dependency included");
    for declared in [
        "class Widget {}",
        "interface Widget {}",
        "trait Widget {}",
        "enum Widget {}",
        "class WIDGET {}",
        "class Real {}\nclass_alias('Real', 'Widget');",
        "if (mt_rand()) { class Widget {} }",
        "if (!class_exists('Widget')) { class Widget {} }",
        "if (mt_rand()) { class Widget {} } else { class Widget { public $p; } }",
        "eval($argv[1]);",
        "include $argv[1];",
    ] {
        assert_eq!(both(declared, ready), (0, 0), "{declared}");
    }
    assert_eq!(both("", || Boot { available: false, exists: Some("") }), (0, 0), "no sidecar");
    assert_eq!(both("", || Boot { available: true, exists: None }), (0, 0), "no answer");
    assert_eq!(both("", || Boot { available: true, exists: Some("widget") }), (0, 0), "loaded");
    // A class of the catalog is silent though this PHP lacks its extension.
    assert!(names("<?php\n/** @property \\mysqli|\\DOMDocument $p */\nclass A {}\n").is_empty());
}

/// A `class_exists` guard is what it is to `class.undefined`: the region it proves dead is
/// skipped, and a guard elsewhere in the file vouches for nothing.
#[test]
fn a_guard_answers_as_it_does_for_class_undefined() {
    let count = |src: &str| {
        let src = format!("<?php\n{src}\n");
        let of = |id| of(&src, id, READY).len();
        (of(PHPDOC_UNDEFINED_CLASS_ID), of(CLASS_UNDEFINED_ID))
    };
    let pair = "/** @mixin Widget */\nclass A extends Widget {}";
    assert_eq!(count(&format!("if (class_exists('Widget')) {{ {pair} }}")), (0, 0));
    assert_eq!(count(&format!("if (class_exists('Widget')) {{ echo 1; {pair} }}")), (0, 0));
    assert_eq!(count(&format!("if (!class_exists('Widget')) {{ return; }}\n{pair}")), (0, 0));
    assert_eq!(count(&format!("if (class_exists('Widget')) {{ echo 1; }}\n{pair}")), (1, 1));
    assert_eq!(count(&format!("function f() {{ return class_exists('Widget'); }}\n{pair}")), (1, 1));
}

/// The tag stays the obstacle it was, its type found or not: `A` may have the member.
#[test]
fn the_subject_still_silences_the_absence_family() {
    let of_call = |doc: &str| {
        of(&format!("<?php\n{doc}class A {{}}\n(new A())->m();\n"), CALL_UNDEFINED_METHOD_ID, READY)
            .len()
    };
    assert_eq!(of_call(""), 1);
    for tag in ["@mixin Missing", "@property Missing $p", "@method Missing other()"] {
        assert_eq!(of_call(&format!("/** {tag} */\n")), 0, "{tag}");
    }
}
