//! Issues #1184 and #1154: `override.no-parent-member`, a member carrying PHP's own
//! `#[\Override]` that overrides nothing. Every row was run with `php -n` on PHP
//! 8.2.33, 8.3.33, 8.4.25, 8.5.10 and 8.6.0; the comment on each fixture quotes what
//! the newest of them says.
//!
//! The analysis floor is the run's: a folder that reports a minor stands in for a run
//! with a live engine and no declared target, and the sound subset (`NoFold`, no
//! minor) is the run whose floor is unknown, which is silent. Engine ancestors come
//! from a mock reflection table shaped as `ReflectionClass` reports them.

use steins_infer::{Diagnostic, Folder, NoFold, OVERRIDE_NO_PARENT_MEMBER_ID, check_with};
use steins_sidecar::{
    ClassReflection, ReflectedClass, ReflectedClassKind, ReflectedConst, ReflectedMethod,
    ReflectedProperty, Visibility,
};
use steins_syntax::{ArgValue, SourceTree};

fn method(name: &str, visibility: Visibility) -> ReflectedMethod {
    ReflectedMethod {
        name: name.to_owned(),
        is_static: false,
        is_abstract: false,
        is_final: false,
        visibility,
        params_total: 0,
        params_required: 0,
        return_type: None,
        return_type_tentative: false,
        no_discard: false,
    }
}

fn reflected(name: &str, kind: ReflectedClassKind, methods: Vec<ReflectedMethod>) -> ReflectedClass {
    ReflectedClass {
        name: name.to_owned(),
        kind,
        internal: true,
        extension: Some("Core".to_owned()),
        is_final: false,
        is_abstract: false,
        parent: None,
        interfaces: vec![],
        methods,
        constants: vec![],
        properties: vec![],
    }
}

/// The slice of PHP 8.6's engine the fixtures touch.
fn table() -> Vec<ReflectedClass> {
    use ReflectedClassKind::{Class, Interface};
    let mut array_iterator = reflected("ArrayIterator", Class, vec![method("count", Visibility::Public)]);
    array_iterator.interfaces = vec!["Countable".to_owned()];
    array_iterator.constants =
        vec![ReflectedConst { name: "STD_PROP_LIST".to_owned(), visibility: Visibility::Public }];
    let mut exception = reflected(
        "Exception",
        Class,
        vec![method("__construct", Visibility::Public), method("getMessage", Visibility::Public)],
    );
    exception.properties = vec![
        ReflectedProperty { name: "message".to_owned(), is_static: false, visibility: Visibility::Protected },
        ReflectedProperty { name: "previous".to_owned(), is_static: false, visibility: Visibility::Private },
    ];
    let mut countable = reflected("Countable", Interface, vec![method("count", Visibility::Public)]);
    countable.methods[0].is_abstract = true;
    vec![array_iterator, exception, countable]
}

/// A folder at a fixed minor that answers reflection from [`table`] when `engine` is set.
struct Mock {
    minor: Option<(u16, u16)>,
    engine: bool,
}

impl Folder for Mock {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn php_minor(&mut self) -> Option<(u16, u16)> {
        self.minor
    }
    fn absence_family_available(&mut self) -> bool {
        self.engine
    }
    fn reflected_class(&mut self, fqn: &str) -> Option<ClassReflection> {
        if !self.engine {
            return None;
        }
        let declaration = table().into_iter().find(|c| c.name.eq_ignore_ascii_case(fqn));
        Some(ClassReflection { target: fqn.to_owned(), declaration })
    }
}

fn run(src: &str, folder: &mut dyn Folder) -> Vec<Diagnostic> {
    let src = format!("<?php\n{src}\n");
    check_with(&SourceTree::parse(&src), &[], "t.php", folder)
        .into_iter()
        .filter(|d| d.id == OVERRIDE_NO_PARENT_MEMBER_ID)
        .collect()
}

fn at(src: &str, minor: (u16, u16)) -> Vec<Diagnostic> {
    run(src, &mut Mock { minor: Some(minor), engine: true })
}

/// One finding on PHP 8.6 naming `needle`, and silence on the sound subset.
fn fires(src: &str, needle: &str) -> Diagnostic {
    assert!(run(src, &mut NoFold).is_empty(), "silent with no floor:\n{src}");
    let ds = at(src, (8, 6));
    assert_eq!(ds.len(), 1, "expected one finding for:\n{src}\ngot {ds:?}");
    assert!(ds[0].message.contains(needle), "{:?} lacks `{needle}`", ds[0].message);
    ds.into_iter().next().unwrap()
}

fn silent(src: &str) {
    let ds = at(src, (8, 6));
    assert!(ds.is_empty(), "expected silence for:\n{src}\ngot {ds:?}");
}

// ---------------------------------------------------------------------------
// Methods (PHP 8.3)
// ---------------------------------------------------------------------------

#[test]
fn a_method_no_parent_declares_fires() {
    // C::m() has #[\Override] attribute, but no matching parent method exists
    let d = fires(
        "class P {}\nclass C extends P {\n    #[\\Override] public function m(): void {}\n}",
        "method C::m() carries #[\\Override]",
    );
    assert_eq!(d.line, 4, "{d:?}");
    assert!(d.message.contains("fatal when the class is loaded"), "{}", d.message);
}

#[test]
fn a_root_class_method_fires() {
    fires("class C { #[\\Override] public function m(): void {} }", "C::m()");
}

#[test]
fn a_constructor_with_no_parent_fires() {
    // C::__construct() has #[\Override] attribute, but no matching parent method exists
    fires("class C { #[\\Override] public function __construct() {} }", "C::__construct()");
}

#[test]
fn a_constructor_over_a_concrete_parent_constructor_fires() {
    // C::__construct() has #[\Override] attribute, but no matching parent method exists:
    // a constructor overrides only an abstract or interface one
    fires(
        "class P { public function __construct() {} }\nclass C extends P { #[\\Override] public function __construct() {} }",
        "C::__construct()",
    );
    // Q::__construct() has #[\Override] attribute, but no matching parent method exists
    fires(
        "class Q extends Exception { #[\\Override] public function __construct() {} }",
        "Q::__construct()",
    );
}

#[test]
fn the_message_names_the_concrete_parent_constructor() {
    // inherited through a class that declares none (k07)
    let d = fires(
        "class G { public function __construct() {} }\nclass P extends G {}\nclass C extends P { #[\\Override] public function __construct() {} }",
        "the concrete G::__construct()",
    );
    assert!(!d.message.contains("no parent class or interface"), "{}", d.message);
    // an engine one reached through a project class (k10)
    fires(
        "class P extends Exception {}\nclass C extends P { #[\\Override] public function __construct() {} }",
        "the concrete Exception::__construct()",
    );
    // with no parent constructor at all, the plain sentence
    fires("class C { #[\\Override] public function __construct() {} }", "no parent class or interface");
}

#[test]
fn a_final_parent_constructor_is_left_to_override_final() {
    // Cannot override final method P::__construct() (k06): `override.final` reports it
    silent("class P { final public function __construct() {} }\nclass C extends P { #[\\Override] public function __construct() {} }");
    silent("class G { final public function __construct() {} }\nclass P extends G {}\nclass C extends P { #[\\Override] public function __construct() {} }");
}

#[test]
fn a_constructor_over_an_abstract_or_interface_constructor_is_silent() {
    silent("abstract class R { abstract public function __construct(); }\nclass S extends R { #[\\Override] public function __construct() {} }");
    silent("interface I { public function __construct(); }\nclass T implements I { #[\\Override] public function __construct() {} }");
}

#[test]
fn a_method_over_a_private_parent_method_fires() {
    // a private method is not inherited: the same fatal
    fires(
        "class P { private function m(): void {} }\nclass C extends P { #[\\Override] public function m(): void {} }",
        "C::m()",
    );
}

#[test]
fn a_method_the_parent_declares_is_silent() {
    silent("class P { public function m(): void {} }\nclass C extends P { #[\\Override] public function m(): void {} }");
    silent("class P { protected static function m(): void {} }\nclass C extends P { #[\\Override] protected static function m(): void {} }");
    silent("abstract class P { abstract public function m(): void; }\nclass C extends P { #[\\Override] public function m(): void {} }");
    silent("class G { public function m(): void {} }\nclass P extends G {}\nclass C extends P { #[\\Override] public function m(): void {} }");
}

#[test]
fn the_method_name_matches_case_insensitively() {
    silent("class P { public function M(): void {} }\nclass C extends P { #[\\override] public function m(): void {} }");
}

#[test]
fn a_method_an_interface_declares_is_silent() {
    silent("interface I { public function m(): void; }\nclass C implements I { #[\\Override] public function m(): void {} }");
    silent("interface J { public function m(): void; }\ninterface I extends J {}\nclass C implements I { #[\\Override] public function m(): void {} }");
    silent("interface I { public function m(): void; }\nclass P implements I { public function m(): void {} }\nclass C extends P { #[\\Override] public function m(): void {} }");
}

#[test]
fn a_method_a_parent_holds_through_a_trait_is_silent() {
    silent("trait T { public function m(): void {} }\nclass P { use T; }\nclass C extends P { #[\\Override] public function m(): void {} }");
}

#[test]
fn a_subject_that_uses_a_trait_declines() {
    // An abstract trait method satisfies it (loads clean), and a trait's own
    // `#[\Override]` is judged at the importer.
    silent("trait T { abstract public function m(): void; }\nclass C { use T; #[\\Override] public function m(): void {} }");
    silent("trait T { public function x(): void {} }\nclass C { use T; #[\\Override] public function m(): void {} }");
}

#[test]
fn to_string_declines() {
    // PHP adds `Stringable` to a class declaring `__toString`, so this loads.
    silent("class C { #[\\Override] public function __toString(): string { return ''; } }");
}

#[test]
fn an_enum_method_follows_its_interfaces() {
    // E::m() has #[\Override] attribute, but no matching parent method exists
    fires("enum E { case A; #[\\Override] public function m(): void {} }", "method E::m()");
    silent("interface I { public function m(): void; }\nenum E implements I { case A; #[\\Override] public function m(): void {} }");
}

#[test]
fn the_attribute_name_resolves_like_a_class_name() {
    // namespaced and unimported: `N\Override`, no check (loads clean)
    silent("namespace N;\nclass C { #[Override] public function m(): void {} }");
    // imported: the engine's attribute
    fires("namespace N;\nuse Override;\nclass C { #[Override] public function m(): void {} }", "N\\C::m()");
    // aliased
    fires("namespace N;\nuse Override as Ov;\nclass C { #[Ov] public function m(): void {} }", "N\\C::m()");
    // one of several attributes in a group
    fires("class C { #[\\Deprecated, \\Override] public function m(): void {} }", "C::m()");
}

#[test]
fn a_project_class_named_override_does_not_stand_in_the_way() {
    // PHP 8.3+ refuses to declare it ("Cannot redeclare class Override"), so wherever
    // the check runs the attribute is the engine's: a polyfill stub changes nothing
    fires("#[Attribute] class Override {}\nclass C { #[\\Override] public function m(): void {} }", "C::m()");
    fires(
        "if (PHP_VERSION_ID < 80300) { #[Attribute] final class Override {} }\nclass C { #[\\Override] public function m(): void {} }",
        "C::m()",
    );
}

#[test]
fn interface_and_trait_subjects_are_not_judged() {
    silent("interface J { #[\\Override] public function m(): void; }");
    silent("trait T { #[\\Override] public function m(): void {} }");
}

#[test]
fn an_anonymous_class_is_not_judged() {
    silent("$o = new class { #[\\Override] public function m(): void {} };");
}

#[test]
fn an_unknown_ancestor_declines() {
    // the parent may declare it
    silent("class C extends Missing { #[\\Override] public function m(): void {} }");
    // so may an interface nothing declares — dropped by the requirement walks, an
    // obstacle here
    silent("class C implements MissingI { #[\\Override] public function m(): void {} }");
    // two declarations of the parent
    silent("class P {}\nclass P {}\nclass C extends P { #[\\Override] public function m(): void {} }");
}

#[test]
fn a_duplicate_subject_declines() {
    silent("class C { #[\\Override] public function m(): void {} }\nclass C {}");
}

#[test]
fn the_method_form_needs_php_8_3() {
    let src = "class C { #[\\Override] public function m(): void {} }";
    // 8.2 ignores the attribute and runs clean
    assert!(at(src, (8, 2)).is_empty());
    assert_eq!(at(src, (8, 3)).len(), 1);
    assert_eq!(at(src, (8, 5)).len(), 1);
}

// ---------------------------------------------------------------------------
// Engine ancestors
// ---------------------------------------------------------------------------

#[test]
fn an_engine_parent_answers() {
    // C::nope() has #[\Override] attribute, but no matching parent method exists
    fires("class C extends ArrayIterator { #[\\Override] public function nope(): int { return 0; } }", "C::nope()");
    silent("class C extends ArrayIterator { #[\\Override] public function count(): int { return 0; } }");
    silent("class C implements Countable { #[\\Override] public function count(): int { return 0; } }");
}

#[test]
fn an_engine_ancestor_with_no_engine_declines() {
    let src = "class C extends ArrayIterator { #[\\Override] public function nope(): int { return 0; } }";
    assert!(run(src, &mut Mock { minor: Some((8, 6)), engine: false }).is_empty());
    let src = "class C implements Countable { #[\\Override] public function nope(): int { return 0; } }";
    assert!(run(src, &mut Mock { minor: Some((8, 6)), engine: false }).is_empty());
}

// ---------------------------------------------------------------------------
// Properties (PHP 8.5)
// ---------------------------------------------------------------------------

#[test]
fn a_property_no_parent_declares_fires() {
    // C::$x has #[\Override] attribute, but no matching parent property exists
    fires("class P {}\nclass C extends P { #[\\Override] public int $x = 1; }", "property C::$x");
    fires("class C { #[\\Override] public int $x = 1; }", "C::$x");
    // promoted
    fires("class C { public function __construct(#[\\Override] public int $x) {} }", "C::$x");
    // over a private parent property
    fires("class P { private int $x = 0; }\nclass C extends P { #[\\Override] public int $x = 1; }", "C::$x");
    // C::$y: the attribute applies to every item
    fires("class P { public int $x = 0; }\nclass C extends P { #[\\Override] public int $x = 1, $y = 2; }", "C::$y");
}

#[test]
fn a_property_the_parent_declares_is_silent() {
    silent("class P { public int $x = 0; }\nclass C extends P { #[\\Override] public int $x = 1; }");
    silent("class P { protected int $x = 0; }\nclass C extends P { #[\\Override] public int $x = 1; }");
    silent("class P { public static int $x = 0; }\nclass C extends P { #[\\Override] public static int $x = 1; }");
    silent("class P { public $x; }\nclass C extends P { #[\\Override] public $x; }");
    silent("class P { public int $x = 0; }\nclass C extends P { public function __construct(#[\\Override] public int $x) {} }");
    silent("class P { public function __construct(public int $x) {} }\nclass C extends P { #[\\Override] public int $x = 1; }");
}

#[test]
fn a_hooked_or_interface_property_is_a_parent() {
    silent("interface I { public int $x { get; } }\nclass C implements I { #[\\Override] public int $x = 1; }");
    silent("abstract class P { abstract public int $x { get; } }\nclass C extends P { #[\\Override] public int $x = 1; }");
}

#[test]
fn a_property_over_a_trait_using_ancestor_declines() {
    silent("trait T { public int $x { get => 1; } }\nclass P { use T; }\nclass C extends P { #[\\Override] public int $y = 1; }");
}

#[test]
fn an_engine_parent_property_answers() {
    silent("class C extends Exception { #[\\Override] protected $message = 'a'; }");
    fires("class C extends Exception { #[\\Override] public $nope = 1; }", "C::$nope");
    // a private engine property is not inherited
    fires("class C extends Exception { #[\\Override] public $previous = null; }", "C::$previous");
}

#[test]
fn the_property_form_needs_php_8_5() {
    let src = "class C { #[\\Override] public int $x = 1; }";
    // 8.3 and 8.4 refuse the target with a different fatal
    assert!(at(src, (8, 4)).is_empty());
    assert_eq!(at(src, (8, 5)).len(), 1);
}

// ---------------------------------------------------------------------------
// Class constants and enum cases (PHP 8.6, #1154)
// ---------------------------------------------------------------------------

#[test]
fn a_constant_no_parent_declares_fires() {
    // C::A has #[\Override] attribute, but no matching parent constant exists
    fires("class C { #[\\Override] const A = 1; }", "constant C::A");
    fires("class P { private const A = 0; }\nclass C extends P { #[\\Override] const A = 1; }", "C::A");
    fires("class P { const A = 0; }\nclass C extends P { #[\\Override] const A = 1, B = 2; }", "C::B");
    fires("enum E { case A; #[\\Override] const B = 1; }", "constant E::B");
    fires("class C extends ArrayIterator { #[\\Override] const NOPE = 1; }", "C::NOPE");
}

#[test]
fn a_constant_a_parent_or_interface_declares_is_silent() {
    silent("class P { const A = 0; }\nclass C extends P { #[\\Override] const A = 1; }");
    silent("class P { protected const A = 0; }\nclass C extends P { #[\\Override] protected const A = 1; }");
    silent("interface I { const A = 0; }\nclass C implements I { #[\\Override] const A = 1; }");
    silent("trait T { const A = 0; }\nclass P { use T; }\nclass C extends P { #[\\Override] const A = 1; }");
    silent("class C extends ArrayIterator { #[\\Override] const STD_PROP_LIST = 1; }");
}

#[test]
fn an_enum_case_follows_its_interfaces() {
    // E::A has #[\Override] attribute, but no matching parent constant exists
    fires("enum E { #[\\Override] case A; }", "enum case E::A");
    fires("enum E: string { #[\\Override] case A = 'a'; }", "enum case E::A");
    silent("interface I { const A = null; }\nenum E implements I { #[\\Override] case A; }");
}

#[test]
fn the_constant_form_needs_php_8_6() {
    let src = "class C { #[\\Override] const A = 1; }";
    // 8.3 to 8.5 refuse the target with a different fatal
    assert!(at(src, (8, 5)).is_empty());
    assert_eq!(at(src, (8, 6)).len(), 1);
}

// ---------------------------------------------------------------------------
// The conformance fixtures (php-typing-conformance)
// ---------------------------------------------------------------------------

#[test]
fn properties_override_attribute() {
    let src = r"namespace Conformance\Tests\PropertiesOverrideAttribute;
class ParentBox { public int $value = 1; public function label(): string { return 'parent'; } }
class MatchingProperty extends ParentBox { #[\Override] public int $value = 2; }
class MatchingMethod extends ParentBox { #[\Override] public function label(): string { return 'child'; } }
class MissingParentProperty extends ParentBox { #[\Override] public int $other = 3; }
";
    let ds = at(src, (8, 6));
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert!(ds[0].message.contains("MissingParentProperty::$other"), "{}", ds[0].message);
}

#[test]
fn constants_override_attribute() {
    let src = r"namespace Conformance\Tests\ConstantsOverrideAttribute;
interface HasCode { public const string CODE = 'base'; public const FLAG = null; }
class ValidConstantOverride implements HasCode { #[\Override] public const string CODE = 'child'; }
class MissingParentConstant implements HasCode { #[\Override] public const string OTHER = 'x'; }
enum ValidEnumCaseOverride implements HasCode { #[\Override] case FLAG; }
enum MissingEnumCaseOverride implements HasCode { #[\Override] case UNKNOWN; }
";
    let ds = at(src, (8, 6));
    let mut msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
    msgs.sort_unstable();
    assert_eq!(ds.len(), 2, "{ds:?}");
    assert!(msgs[0].contains("MissingParentConstant::OTHER"), "{msgs:?}");
    assert!(msgs[1].contains("MissingEnumCaseOverride::UNKNOWN"), "{msgs:?}");
}

#[test]
fn a_dead_declaration_is_skipped() {
    silent("if (false) { class C { #[\\Override] public function m(): void {} } }");
}
