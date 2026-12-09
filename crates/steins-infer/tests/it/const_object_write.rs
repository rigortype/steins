//! Writes through an object held in a constant (issue #1216, #1154's C2): `CONST->p = v;`
//! is judged like `$s = new C(); $s->p = v;` where the constant is shown to hold one `new`.
//! Every row is witness table C of the #1154 design, each run on PHP 8.6.0 (PHP 8.5 refuses
//! the syntax at compile time); `None` is a program PHP runs clean or a shape declined.

use steins_db::{PluginFacts, Project, ProjectLayout, SourceFile, SteinsDatabase};
use steins_infer::{Diagnostic, Folder, NoFold, check_project};

/// An engine that answers `defined` for `E_ALL` alone (the boot surface of a run with PHP),
/// so a project name is shown free.
struct Boot;

impl Folder for Boot {
    fn fold(
        &mut self,
        _n: &str,
        _a: &[steins_syntax::ArgValue],
        _strict: bool,
    ) -> Option<steins_syntax::ArgValue> {
        None
    }
    fn boot_surface_constant(&mut self, name: &str) -> Option<bool> {
        Some(name == "E_ALL")
    }
}

/// The shared declarations: one line each, so the row's statement is on line 12.
const PRELUDE: &str = "<?php
declare(strict_types=1);
final class Settings { public int $timeout = 10; public readonly int $id; public ?Settings $next = null; public array $tags = []; public function __construct() { $this->id = 1; } }
const DEFAULT_SETTINGS = new Settings();
final class Holder { public const Settings DEFAULTS = DEFAULT_SETTINGS; }
final class Lazy { public readonly int $v; public function __construct() { unset($this->v); } public function __set(string $n, mixed $x): void { echo \"set\\n\"; } }
final class Uninit { public readonly int $v; public int $typed; }
final class PubSet { public public(set) readonly int $v; }
class Open { public int $n = 0; }
class Sub extends Open { public int $n { set(int|string $v) { $this->n = (int) $v; } } }
const LAZY = new Lazy(); const UNINIT = new Uninit(); const PUBSET = new PubSet(); const OPEN = new Sub();
";

fn findings(body: &str) -> Vec<Diagnostic> {
    let src = format!("{PRELUDE}{body}\n");
    let db = SteinsDatabase::default();
    let input = SourceFile::new(&db, "/proj/main.php".to_owned(), src.into());
    let project = Project::new(&db, vec![input], ProjectLayout::fallback(), PluginFacts::none());
    check_project(&db, project, &mut Boot)
        .into_iter()
        .filter(|d| !d.id.starts_with("untyped."))
        .collect()
}

/// Rows of the table: the id, the statement after the prelude, and the one finding it owes.
const ROWS: &[(&str, &str, Option<&str>)] = &[
    ("c01", r#"Holder::DEFAULTS->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c02", r#"DEFAULT_SETTINGS->id = 2;"#, Some("readonly.reassigned")),
    ("c04", r#"DEFAULT_SETTINGS->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c06", r#"Holder::DEFAULTS->id = 2;"#, Some("readonly.reassigned")),
    ("c18", r#"DEFAULT_SETTINGS->next = 5;"#, Some("type.property-mismatch")),
    ("c24", r#"function f(): void { DEFAULT_SETTINGS->timeout = "bad"; } f();"#, Some("type.property-mismatch")),
    ("c25", r#"final class K { const Settings S = DEFAULT_SETTINGS; function m(): void { self::S->timeout = "bad"; } } (new K)->m();"#, Some("type.property-mismatch")),
    ("c29", r#"interface I { const Settings S = DEFAULT_SETTINGS; } final class Impl implements I {} Impl::S->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c32", r#"const F = 1.5; DEFAULT_SETTINGS->timeout = F;"#, Some("type.property-mismatch")),
    ("c33", r#"(DEFAULT_SETTINGS)->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c36", r#"\DEFAULT_SETTINGS->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c44", r#"UNINIT->typed = "s";"#, Some("type.property-mismatch")),
    // The type of a `public(set) readonly` property would report (PHP's TypeError precedes the
    // readonly rule), but the lowering keeps no `public(set)` flag and the property of a trait
    // is `protected(set)` whatever it spells: a false negative until a follow-up lowers the flag.
    ("c48", r#"PUBSET->v = "s";"#, None),
    ("c51", r#"function f(): void { \DEFAULT_SETTINGS->id = 9; } f();"#, Some("readonly.reassigned")),
    ("c52", r#"DEFAULT_SETTINGS->timeout = "5";"#, Some("type.property-mismatch")),
    // The `$var` twin (`$s = new Settings(); $s->tags = "x";`) is silent for an `array`
    // property too: the engine lowers no native type for it.
    ("c53", r#"Holder::DEFAULTS->tags = "x";"#, None),
    ("c03", r#"Holder::DEFAULTS->timeout = 5;"#, None),
    ("c05", r#"DEFAULT_SETTINGS->timeout = 5; echo DEFAULT_SETTINGS->timeout, "\n";"#, None),
    ("c13", r#"DEFAULT_SETTINGS->timeout += 1;"#, None),
    ("c15", r#"DEFAULT_SETTINGS->timeout++;"#, None),
    ("c16", r#"DEFAULT_SETTINGS->tags[] = "a";"#, None),
    ("c19", r#"unset(DEFAULT_SETTINGS->timeout);"#, None),
    ("c26", r#"const O = new stdClass(); O->anything = "x"; O->n = 1;"#, None),
    ("c41", r#"PUBSET->v = 1;"#, None),
    ("c43", r#"LAZY->v = 1;"#, None),
    ("c45", r#"UNINIT->typed = 1;"#, None),
    ("c46", r#"final class T { const Open O = OPEN; } T::O->n = "5";"#, None),
    ("c54", r#"Holder::DEFAULTS->next = DEFAULT_SETTINGS;"#, None),
    ("c55", r#"Holder::DEFAULTS->next = null;"#, None),
    ("c56", r#"Holder::DEFAULTS->timeout = PHP_INT_SIZE;"#, None),
    ("c58", r#"final class In { public readonly int $v; public function __construct() { IN_SELF->v = 1; } } const IN_SELF = new stdClass(); new In();"#, None),
    ("c59", r#"final class Late { public readonly int $v; public static function init(): void { LATE->v = 1; } } const LATE = new Late(); Late::init();"#, None),
    ("c31", r#"class Base2 { const object S = DEFAULT_SETTINGS; } const OTHER = new stdClass(); class Sub2 extends Base2 { const object S = OTHER; } function w(Base2 $b): void { $b::S->timeout = "str"; } w(new Sub2); Sub2::S->timeout = "str";"#, None),
    ("c49", r#"const OTHER = new stdClass(); class W { const object S = DEFAULT_SETTINGS; public function m(): void { static::S->timeout = "bad"; } } class W2 extends W { const object S = OTHER; } (new W2)->m();"#, None),
    ("c62", r#"if (PHP_VERSION_ID > 1) { define("COND", new stdClass()); } else { define("COND", new Settings()); } COND->timeout = "x";"#, None),
    ("c63", r#"final class Arr { const array A = [DEFAULT_SETTINGS]; const ?Settings N = DEFAULT_SETTINGS ?? null; } Arr::A[0]->timeout = 5; Arr::N->timeout = 6;"#, None),
    ("c64", r#"class Wide { public int|string $n = 0; } const WIDE = new Wide(); WIDE->n = "s"; WIDE->n = 1;"#, None),
    ("c65", r#"#[\AllowDynamicProperties] class Dyn { private int $hidden = 0; } const DYNO = new Dyn(); DYNO->hidden2 = "s";"#, None),
    ("c57", r#"if (false) { DEFAULT_SETTINGS->id = 2; }"#, None),
    ("c12", r#"DEFAULT_SETTINGS->nope = 1;"#, None),
    ("c14", r#"DEFAULT_SETTINGS->timeout .= "x";"#, None),
    ("c17", r#"DEFAULT_SETTINGS->next = new Settings(); DEFAULT_SETTINGS->next->timeout = "bad";"#, None),
    ("c20", r#"const N = 5; N->x = 1;"#, None),
    ("c22", r#"enum E { case A; const X = self::A; } E::X->name = "z";"#, None),
    ("c27", r#"define("DYN", new Settings()); DYN->timeout = "bad";"#, None),
    ("c35", r#"$r = &DEFAULT_SETTINGS->timeout; $r = "bad";"#, None),
    ("c40", r#"UNINIT->v = 1;"#, None),
    ("c42", r#"PUBSET->v = 1; PUBSET->v = 2;"#, None),
    ("c47", r#"final class T { const Open O = OPEN; } T::O->n = [];"#, None),
    ("c60", r#"final class Late { public readonly int $v; public static function init(): void { LATE->v = 1; LATE->v = 2; } } const LATE = new Late(); Late::init();"#, None),
    ("c23", r#"const ARR = ["a" => 1]; ARR["a"] = 2;"#, None),
    ("c07", r#"$s = new Settings(); $s->timeout = "bad";"#, Some("type.property-mismatch")),
    ("c08", r#"$s = new Settings(); $s->id = 2;"#, Some("readonly.reassigned")),
    ("c28", r#"if (PHP_VERSION_ID > 1) { define("MAYBE", new stdClass()); } else { define("MAYBE", new Settings()); } MAYBE->timeout = "ok";"#, None),
    ("c61", r#"function f(Open $s): void { $s->n = "5"; } f(new Sub);"#, None),
];

#[test]
fn every_row_of_witness_table_c() {
    let mut wrong = Vec::new();
    for (id, body, want) in ROWS {
        let got = findings(body);
        let ids: Vec<&str> = got.iter().map(|d| d.id).collect();
        let ok = match want {
            Some(want) => ids == [*want] && got[0].line == 12,
            None => ids.is_empty(),
        };
        if !ok {
            wrong.push(format!("{id}: want {want:?}, got {ids:?} for `{body}`"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A chain of class constants reaches the `new` through every alias, from any scope the
/// visibility admits; a link the walk cannot follow declines.
#[test]
fn a_constant_chain_is_followed_and_a_broken_link_declines() {
    let chain = "final class A { const Settings X = DEFAULT_SETTINGS; }\n\
        final class B { const Settings Y = A::X; function m(): void { self::Y->timeout = 'x'; } }\n\
        B::Y->timeout = 'x';";
    let mut ids: Vec<(&str, u32)> = findings(chain).iter().map(|d| (d.id, d.line)).collect();
    ids.sort_unstable_by_key(|&(_, line)| line);
    assert_eq!(ids, [("type.property-mismatch", 13), ("type.property-mismatch", 14)]);
    // A private constant read from outside its class is `class-const.inaccessible`'s, and
    // no property finding.
    let private = "final class P { private const Settings X = DEFAULT_SETTINGS; }\nP::X->timeout = 'x';";
    let ids: Vec<&str> = findings(private).iter().map(|d| d.id).collect();
    assert_eq!(ids, ["class-const.inaccessible"]);
    // A name no file declares, and an initializer that is not exactly one constant.
    assert!(findings("NOPE->timeout = 'x';").is_empty());
    let sum = "final class S { const array X = [DEFAULT_SETTINGS]; }\nS::X->timeout = 'x';";
    assert!(findings(sum).is_empty());
}

/// The write is judged on a scratch object: a second write through the constant is not
/// remembered, and a value the walk held before the write is forgotten after it, as the
/// barrier it replaced forgot it.
#[test]
fn the_write_judges_a_scratch_object_and_then_clears_the_walk() {
    // Known before the write: a proven `$x` reaches an int parameter.
    let before = "function takes(int $i): void {}\n$x = 'a';\ntakes($x);";
    assert_eq!(findings(before).len(), 1);
    let after = "function takes(int $i): void {}\n$x = 'a';\nDEFAULT_SETTINGS->timeout = 5;\ntakes($x);";
    assert!(findings(after).is_empty());
    // Not remembered: the bad write after a good one still reports, once, and the good one
    // leaves no fact behind to be contradicted.
    let two = "DEFAULT_SETTINGS->timeout = 5;\nDEFAULT_SETTINGS->timeout = 'x';";
    assert_eq!(findings(two).len(), 1);
}

/// A write whose class is not shown exact stays silent: the constant of a class a subclass
/// may redeclare, read through `static::` (c49), and a conditional `const` has no `new` to
/// follow.
#[test]
fn a_constant_that_may_be_redeclared_is_not_followed() {
    let src = "class W { const object S = DEFAULT_SETTINGS; function m(): void { static::S->timeout = 'x'; } }\n\
        final class F { const object S = DEFAULT_SETTINGS; function m(): void { static::S->timeout = 'x'; } }";
    let lines: Vec<u32> = findings(src).iter().map(|d| d.line).collect();
    assert_eq!(lines, [13]);
}

/// c61: a receiver known only as a lower bound whose subclass widens the `set` hook is
/// #1219's rule, not this slice's; it stays silent (the const's class is exact, so the rule
/// does not apply there).
#[test]
fn a_lower_bound_receiver_with_a_widening_hook_subclass_stays_silent() {
    assert!(findings("function f(Open $s): void { $s->n = '5'; } f(new Sub);").is_empty());
}

/// An initialised readonly slot throws the readonly `Error` before the type is looked at
/// (p08, p08b, k12b): the write reports `readonly.reassigned` alone, and a readonly slot the
/// constructor left empty, which another path may have written, reports nothing.
#[test]
fn a_readonly_slot_answers_with_the_readonly_rule_alone() {
    let ids = |src: &str| -> Vec<&'static str> { findings(src).iter().map(|d| d.id).collect() };
    assert_eq!(ids(r#"DEFAULT_SETTINGS->id = "s";"#), ["readonly.reassigned"]);
    assert_eq!(ids(r#"UNINIT->typed = "s";"#), ["type.property-mismatch"]);
    let late = "final class R { public readonly int $v; }\nconst RO = new R();\nRO->v = 's';";
    assert!(ids(late).is_empty());
}

/// A top-level write before the `const` statement runs before the constant exists (k05b);
/// a write in a body, or after the declaration, is judged.
#[test]
fn a_top_level_write_must_follow_the_const_statement() {
    let early = "DEFERRED->timeout = 'x';\nconst DEFERRED = new Settings();";
    assert!(findings(early).is_empty());
    let late = "const AFTER = new Settings();\nAFTER->timeout = 'x';";
    assert_eq!(findings(late).len(), 1);
    let body = "function f(): void { LATER->timeout = 'x'; }\nconst LATER = new Settings();\nf();";
    assert_eq!(findings(body).len(), 1);
}

/// An unqualified constant in a namespace reads the global one until the namespaced one is
/// defined (h03e), so it is judged only where no global constant of the name exists; a
/// namespaced reference with its own declaration still is (h03, h03d).
#[test]
fn a_namespaced_name_with_a_global_twin_declines() {
    let src = |body: &str| {
        let src = format!("<?php\ndeclare(strict_types=1);\n{body}\n");
        let db = SteinsDatabase::default();
        let input = SourceFile::new(&db, "/proj/main.php".to_owned(), src.into());
        let project =
            Project::new(&db, vec![input], ProjectLayout::fallback(), PluginFacts::none());
        check_project(&db, project, &mut Boot)
            .into_iter()
            .filter(|d| d.id == "type.property-mismatch")
            .count()
    };
    let wd = "namespace {\nfinal class Wd { public int|string $t = 10; }\nconst G = new Wd();\n}\n";
    let s = "final class S { public int $t = 10; }\n";
    let h03e = format!(
        "{wd}namespace B {{\n{s}function f(): void {{ G->t = 'bad'; }}\nf();\nconst G = new S();\n}}"
    );
    assert_eq!(src(&h03e), 0);
    let h03 = format!("namespace A {{\n{s}const G = new S();\n}}\nnamespace A {{\nG->t = 'bad';\n}}");
    assert_eq!(src(&h03), 1);
    let h03d = format!("namespace A {{\n{s}const G = new S();\n}}\nnamespace B {{\n\\A\\G->t = 'bad';\n}}");
    assert_eq!(src(&h03d), 1);
}

/// A closure defined at top level before the `const` throws `Undefined constant` when it is
/// called before it (h02b, h02c) and is declined when it is called after (h02, a miss); one
/// defined after the `const`, or inside a function, is judged like the body it sits in.
#[test]
fn a_top_level_closure_must_be_defined_after_the_const() {
    let s = "final class S { public int $t = 10; }\n";
    let early = format!("{s}$f = function (): void {{ G->t = 'bad'; }};\n$f();\nconst G = new S();");
    assert!(findings(&early).is_empty());
    let iife = format!("{s}(function (): void {{ G->t = 'bad'; }})();\nconst G = new S();");
    assert!(findings(&iife).is_empty());
    let after_call = format!("{s}$f = function (): void {{ G->t = 'bad'; }};\nconst G = new S();\n$f();");
    assert!(findings(&after_call).is_empty());
    let defined_after = format!("{s}const G = new S();\n$f = function (): void {{ G->t = 'bad'; }};\n$f();");
    assert_eq!(findings(&defined_after).len(), 1);
    let in_body = format!(
        "{s}function f(): void {{ $g = function (): void {{ G->t = 'bad'; }}; $g(); }}\nconst G = new S();\nf();"
    );
    assert_eq!(findings(&in_body).len(), 1);
}

fn findings_in(files: &[(&str, &str)]) -> Vec<(String, &'static str)> {
    findings_under(files, &mut Boot)
}

fn findings_under(
    files: &[(&str, &str)],
    folder: &mut dyn Folder,
) -> Vec<(String, &'static str)> {
    let db = SteinsDatabase::default();
    let inputs = files
        .iter()
        .map(|(path, src)| SourceFile::new(&db, (*path).to_owned(), (*src).into()))
        .collect();
    let project = Project::new(&db, inputs, ProjectLayout::fallback(), PluginFacts::none());
    check_project(&db, project, folder)
        .into_iter()
        .filter(|d| d.id == "type.property-mismatch")
        .map(|d| (d.path.rsplit('/').next().unwrap_or_default().to_owned(), d.id))
        .collect()
}

/// PHP keeps the first declaration of a constant and only warns at a second, so a constant
/// two files declare is not shown to hold either object (i08, i09, i11); one file's own
/// declaration is judged as before.
#[test]
fn a_constant_two_files_declare_is_declined() {
    let wd = "<?php\nfinal class Wd { public int|string $t = 10; }\nconst G = new Wd();\n";
    let s = "final class S { public int $t = 10; }\nconst G = new S();\n";
    let i08 = format!("<?php\n{s}G->t = 'bad';\n");
    assert!(findings_in(&[("/proj/o.php", wd), ("/proj/x.php", &i08)]).is_empty());
    let i09 = format!("<?php\n{s}function f(): void {{ G->t = 'bad'; }}\n");
    assert!(findings_in(&[("/proj/o.php", wd), ("/proj/x.php", &i09)]).is_empty());
    let wd_ns = "<?php\nnamespace B;\nfinal class Wd { public int|string $t = 10; }\nconst G = new Wd();\n";
    let i11 = format!("<?php\nnamespace B;\n{s}\\B\\G->t = 'bad';\n");
    assert!(findings_in(&[("/proj/o.php", wd_ns), ("/proj/x.php", &i11)]).is_empty());
    let alone = findings_in(&[("/proj/x.php", &i08)]);
    assert_eq!(alone.len(), 1);
}

/// An engine constant is the global twin of a namespaced name (e03): `B\f()` called before
/// `const E_ALL` reads the engine's integer.
#[test]
fn an_engine_defined_twin_declines_the_namespaced_name() {
    let src = "namespace B;\nfinal class S { public int $t = 10; }\n\
        function f(): void { E_ALL->t = 'bad'; }\nf();\nconst E_ALL = new S();\n";
    assert!(findings_in(&[("/proj/main.php", &format!("<?php\n{src}"))]).is_empty());
}

/// Without an engine to say the global name is free, a namespaced unqualified name declines
/// (a run with `--no-php`); a qualified one is judged either way.
#[test]
fn a_namespaced_name_needs_an_engine_to_clear_its_global_twin() {
    let src = "<?php\nnamespace A;\nfinal class S { public int $t = 10; }\nconst G = new S();\nG->t = 'bad';\n\\A\\G->t = 'bad';\n";
    assert_eq!(findings_under(&[("/proj/main.php", src)], &mut NoFold).len(), 1);
    assert_eq!(findings_under(&[("/proj/main.php", src)], &mut Boot).len(), 2);
}

/// A global `const` of a name the engine defines keeps the engine's value (g_E_ALL,
/// g_SODIUM_LIBRARY_VERSION); a plain user name is judged with an engine, and declined
/// without one, which cannot show the name free.
#[test]
fn a_global_const_of_an_engine_name_is_declined() {
    let src = |name: &str| {
        format!(
            "<?php\nfinal class S {{ public int $t = 10; }}\nconst {name} = new S();\n{name}->t = 'bad';\n"
        )
    };
    for name in ["E_ALL", "SODIUM_LIBRARY_VERSION", "PHP_EOL", "SORT_STRING"] {
        let text = src(name);
        let file = [("/proj/main.php", text.as_str())];
        assert!(findings_under(&file, &mut BootAll).is_empty(), "{name}");
    }
    let user = src("SETTINGS");
    let file = [("/proj/main.php", user.as_str())];
    assert_eq!(findings_under(&file, &mut BootAll).len(), 1);
    assert!(findings_under(&file, &mut NoFold).is_empty());
}

/// An engine that defines the names above and nothing else.
struct BootAll;

impl Folder for BootAll {
    fn fold(
        &mut self,
        _n: &str,
        _a: &[steins_syntax::ArgValue],
        _strict: bool,
    ) -> Option<steins_syntax::ArgValue> {
        None
    }
    fn boot_surface_constant(&mut self, name: &str) -> Option<bool> {
        Some(["E_ALL", "SODIUM_LIBRARY_VERSION"].contains(&name))
    }
}
