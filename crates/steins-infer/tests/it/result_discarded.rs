//! Issue #1185: `statement.result-discarded`, a statement-position call whose target
//! carries PHP 8.5's `#[\NoDiscard]`. Every row was run with `php -n` on PHP 8.2.33,
//! 8.3.33, 8.4.25, 8.5.10 and 8.6.0; the comment on a fixture quotes what 8.6 says.
//!
//! The analysis floor is the run's: a folder that reports a minor stands in for a run
//! with a live engine and no declared target, and the sound subset (`NoFold`) is a run
//! whose floor is unknown, which is silent. The engine's `DateTimeImmutable` comes from
//! a mock reflection table shaped as `ReflectionClass` reports it on 8.6.

use steins_infer::{
    Diagnostic, Folder, NoFold, STATEMENT_RESULT_DISCARDED_ID, check_full, check_with,
};
use steins_sidecar::{ClassReflection, ReflectedClass, ReflectedClassKind, ReflectedMethod, Visibility};
use steins_syntax::{ArgValue, SourceTree};

fn method(name: &str, no_discard: bool) -> ReflectedMethod {
    ReflectedMethod {
        name: name.to_owned(),
        is_static: false,
        is_abstract: false,
        is_final: false,
        visibility: Visibility::Public,
        params_total: 1,
        params_required: 1,
        return_type: Some("DateTimeImmutable".to_owned()),
        return_type_tentative: true,
        no_discard,
    }
}

fn table() -> Vec<ReflectedClass> {
    vec![ReflectedClass {
        name: "DateTimeImmutable".to_owned(),
        kind: ReflectedClassKind::Class,
        internal: true,
        extension: Some("date".to_owned()),
        is_final: false,
        is_abstract: false,
        parent: None,
        interfaces: vec!["DateTimeInterface".to_owned()],
        methods: vec![method("modify", true), method("format", false)],
        constants: vec![],
        properties: vec![],
    }]
}

/// A folder at a fixed minor whose engine answers from [`table`].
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

fn only(ds: Vec<Diagnostic>) -> Vec<Diagnostic> {
    ds.into_iter().filter(|d| d.id == STATEMENT_RESULT_DISCARDED_ID).collect()
}

fn run(src: &str, folder: &mut dyn Folder) -> Vec<Diagnostic> {
    only(check_with(&SourceTree::parse(&format!("<?php\n{src}\n")), &[], "t.php", folder))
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

const F: &str = "#[\\NoDiscard] function mint(): int { return 1; }\nfunction plain(): int { return 1; }\n";

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

#[test]
fn a_discarded_function_result_warns() {
    // The return value of function mint() should either be used or intentionally
    // ignored by casting it as (void)
    let d = fires(&format!("{F}mint();"), "function mint()");
    assert_eq!(d.line, 4, "{d:?}");
    assert!(d.message.contains("#[\\NoDiscard]"), "{}", d.message);
    // inside a function body too
    fires(&format!("{F}function g(): void {{ mint(); }}"), "function mint()");
}

#[test]
fn a_used_or_cast_result_is_silent() {
    for used in [
        "$x = mint();",
        "echo mint();",
        "function g(): int { return mint(); }",
        "plain(mint());",
        "(void) mint();",
        "@mint();",
        "plain();",
    ] {
        silent(&format!("{F}{used}"));
    }
}

#[test]
fn a_result_an_enclosing_construct_uses_is_silent() {
    // `$c ? mint() : 0;`, `true && mint();` and a `match` arm load and run clean: the
    // construct takes the value.
    for used in [
        "$c = (bool) rand(0, 1); $c ? mint() : 0;",
        "$c = (bool) rand(0, 1); $c && mint();",
        "$c = (bool) rand(0, 1); $c || mint();",
        "$n = rand(0, 1) ? null : 1; $n ?? mint();",
        "mint() ?: 0;",
        "match (true) { default => mint() };",
        "$f = fn() => mint();",
    ] {
        silent(&format!("{F}{used}"));
    }
}

#[test]
fn the_attribute_name_resolves_like_a_class_name() {
    // namespaced and unimported: `N\NoDiscard`, no warning
    silent("namespace N;\n#[NoDiscard] function mint(): int { return 1; }\nmint();");
    fires("namespace N;\nuse NoDiscard;\n#[NoDiscard] function mint(): int { return 1; }\nmint();", "mint()");
}

#[test]
fn a_conditional_or_duplicate_function_declines() {
    silent("if (rand(0, 1)) { #[\\NoDiscard] function mint(): int { return 1; } }\nmint();");
    silent("#[\\NoDiscard] function mint(): int { return 1; }\nfunction mint(): int { return 2; }\nmint();");
}

#[test]
fn a_set_hook_arrow_body_stores_its_value() {
    // `set => f($value)` stores f's result: PHP runs it clean
    silent("#[\\NoDiscard] function f(int $v): int { return $v + 1; }\nclass C { public int $x { set => f($value); } }");
    silent("final class K { #[\\NoDiscard] public static function norm(int $v): int { return $v * 2; } }\nclass C {\n  public int $x { set => K::norm($value); }\n  public function __construct(public int $y = 0 { set => K::norm($value); }) {}\n}");
    // a block body's statement is a statement: the same warning as anywhere
    fires("#[\\NoDiscard] function f(int $v): int { return $v + 1; }\nclass C { public int $x { set(int $v) { f($v); $this->x = $v; } } }", "function f()");
}

#[test]
fn a_void_or_never_declaration_does_not_compile_and_declines() {
    // A void function does not return a value, but #[\NoDiscard] requires a return value
    silent("#[\\NoDiscard] function f(): void { }\nf();");
    silent("#[\\NoDiscard] function f(): never { exit(0); }\nf();");
    silent("final class D { #[\\NoDiscard] public static function s(): void {} }\nD::s();");
}

#[test]
fn the_message_names_the_namespace() {
    // The return value of function N\f() should either be used …
    fires("namespace N;\n#[\\NoDiscard] function f(): int { return 1; }\nf();", "function N\\f()");
    fires("namespace N;\nclass D { #[\\NoDiscard] public static function s(): int { return 1; } }\nD::s();", "method N\\D::s()");
}

#[test]
fn the_warning_needs_php_8_5() {
    let src = format!("{F}mint();");
    // 8.2 to 8.4 ignore the attribute
    assert!(at(&src, (8, 4)).is_empty());
    assert_eq!(at(&src, (8, 5)).len(), 1);
}

#[test]
fn a_null_warning_handler_is_silent() {
    let src = format!("<?php\n{F}mint();\n");
    let tree = SourceTree::parse(&src);
    let mut abort = Mock { minor: Some((8, 6)), engine: true };
    assert_eq!(only(check_full(&tree, "t.php", &mut abort, true)).len(), 1);
    let mut null = Mock { minor: Some((8, 6)), engine: true };
    assert!(only(check_full(&tree, "t.php", &mut null, false)).is_empty());
}

// ---------------------------------------------------------------------------
// Project methods
// ---------------------------------------------------------------------------

const C: &str = "class D {\n    #[\\NoDiscard] public function m(): int { return 1; }\n    #[\\NoDiscard] public static function s(): int { return 1; }\n    public function plain(): int { return 1; }\n}\n";

#[test]
fn a_static_call_warns() {
    // The return value of method D::s() should either be used or intentionally
    // ignored by casting it as (void)
    fires(&format!("{C}D::s();"), "method D::s()");
}

#[test]
fn an_exact_receiver_warns() {
    fires(&format!("{C}(new D)->m();"), "method D::m()");
    fires(&format!("{C}$d = new D();\n$d->m();"), "method D::m()");
    silent(&format!("{C}$d = new D();\n$d->plain();\n$x = $d->m();\n(void) $d->m();"));
}

#[test]
fn an_override_without_the_attribute_is_silent() {
    // the attribute is not inherited
    silent("class P { #[\\NoDiscard] public function m(): int { return 1; } }\nclass C extends P { public function m(): int { return 2; } }\n(new C)->m();");
    // inherited unchanged, it still warns: method P::m()
    fires("class P { #[\\NoDiscard] public function m(): int { return 1; } }\nclass C extends P {}\n(new C)->m();", "method P::m()");
    // an interface's attribute does not reach an implementation without it
    silent("interface I { #[\\NoDiscard] public function m(): int; }\nclass C implements I { public function m(): int { return 2; } }\n(new C)->m();");
}

#[test]
fn a_receiver_that_may_be_a_subclass_declines() {
    silent(&format!("{C}function g(D $d): void {{ $d->m(); }}"));
    silent(&format!("{C}class E extends D {{ public function h(): void {{ $this->m(); self::s(); static::s(); }} }}"));
    // …unless nothing can override the method
    fires("final class D { #[\\NoDiscard] public function m(): int { return 1; } }\nfunction g(D $d): void { $d->m(); }", "D::m()");
}

#[test]
fn a_nullsafe_call_declines() {
    // PHP warns here too; `?->` is outside the exact-receiver walk
    silent(&format!("{C}$d = new D();\n$d?->m();"));
}

// ---------------------------------------------------------------------------
// Engine methods
// ---------------------------------------------------------------------------

#[test]
fn an_engine_method_with_the_attribute_warns() {
    // The return value of method DateTimeImmutable::modify() should either be used or
    // intentionally ignored by casting it as (void), as DateTimeImmutable::modify()
    // does not modify the object itself
    fires("$d = new DateTimeImmutable();\n$d->modify('+1 day');", "method DateTimeImmutable::modify()");
    silent("$d = new DateTimeImmutable();\n$d->format('Y');\n$e = $d->modify('+1 day');");
}

#[test]
fn an_engine_method_needs_a_live_engine_in_the_witnessed_window() {
    let src = "$d = new DateTimeImmutable();\n$d->modify('+1 day');";
    assert!(run(src, &mut Mock { minor: Some((8, 6)), engine: false }).is_empty());
    assert!(at(src, (8, 7)).is_empty(), "a runtime past the witnessed window declines");
    assert_eq!(at(src, (8, 5)).len(), 1);
    // a declared receiver may be a subclass that overrides `modify` without it
    silent("function g(DateTimeImmutable $d): void { $d->modify('+1 day'); }");
}

// ---------------------------------------------------------------------------
// The conformance fixture (php-typing-conformance)
// ---------------------------------------------------------------------------

#[test]
fn directives_nodiscard_return() {
    let src = r"namespace Conformance\Tests\DirectivesNodiscardReturn;
#[\NoDiscard]
function mintId(): int
{
    echo 'side-effect';
    return 1;
}
function ordinaryId(): int
{
    echo 'side-effect';
    return 1;
}
mintId();
echo mintId();
(void) mintId();
ordinaryId();
";
    let ds = at(src, (8, 6));
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].line, 14, "{ds:?}");
}
