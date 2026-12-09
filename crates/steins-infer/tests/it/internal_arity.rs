//! Issue #937 (slice S5 of #1051): arity of calls to INTERNAL functions, to engine
//! class methods and constructors, and of callbacks handed to invoking builtins.
//!
//! One test per row of the tables in `crates/steins-infer/src/arity/internal.rs` and
//! `arity/callbacks.rs`. Every PHP verdict was run on 8.5.11. Each case runs against a
//! **mock** folder whose signatures were read off `ReflectionFunction` on that
//! engine, and — where a `php` answers — against the **live** sidecar, so the table
//! cannot drift from the engine. Each case is also run on the sound subset
//! (`NoFold`), where it must be silent: the finding exists only because the engine
//! was asked.

use steins_infer::{
    CALL_TOO_FEW_ARGUMENTS_ID as TOO_FEW, CALL_TOO_MANY_ARGUMENTS_ID as TOO_MANY,
    CALL_UNKNOWN_NAMED_ARGUMENT_ID as UNKNOWN_NAMED, Diagnostic, Folder, NoFold, SidecarFolder,
    check_with,
};
use steins_db::{PhpTarget, PhpTargetSource};
use steins_sidecar::{
    BuiltinParam, ClassReflection, ReflectedClass, ReflectedClassKind, ReflectedMethod,
    Visibility,
};
use steins_syntax::{ArgValue, SourceTree};

// ---------------------------------------------------------------------------
// The mock engine
// ---------------------------------------------------------------------------

/// `"r:string o:flags v:rest"` as the wire carries a parameter list.
fn sig(spec: &str) -> Vec<BuiltinParam> {
    spec.split_whitespace()
        .map(|p| {
            let (kind, name) = p.split_once(':').expect("kind:name");
            BuiltinParam {
                name: name.to_owned(),
                ty: None,
                by_ref: false,
                variadic: kind == "v",
                optional: kind != "r",
            }
        })
        .collect()
}

/// The functions the fixtures touch, signatures as `ReflectionFunction` reports them.
fn functions() -> Vec<(&'static str, Vec<BuiltinParam>)> {
    [
        ("strlen", "r:string"),
        ("intdiv", "r:num1 r:num2"),
        ("str_replace", "r:search r:replace r:subject o:count"),
        ("max", "r:value v:values"),
        ("compact", "r:var_name v:var_names"),
        ("mktime", "r:hour o:minute o:second o:month o:day o:year"),
        ("var_dump", "r:value v:values"),
        ("array_keys", "r:array o:filter_value o:strict"),
        ("session_id", "o:id"),
        ("date_create", "o:datetime o:timezone"),
        ("array_merge", "v:arrays"),
        ("sprintf", "r:format v:values"),
        ("rand", "o:min o:max"),
        ("array_map", "r:callback r:array v:arrays"),
        ("array_filter", "r:array o:callback o:mode"),
        ("usort", "r:array r:callback"),
        ("uasort", "r:array r:callback"),
        ("uksort", "r:array r:callback"),
        ("array_walk", "r:array r:callback o:arg"),
        ("array_reduce", "r:array r:callback o:initial"),
        ("call_user_func", "r:callback v:args"),
        ("str_repeat", "r:string r:times"),
        ("str_pad", "r:string r:length o:pad_string o:pad_type"),
        ("preg_replace_callback", "r:pattern r:callback r:subject o:limit o:count o:flags"),
        ("strtoupper", "r:string"),
        ("gnupg_getprotocol", ""),
        ("implode", "r:separator o:array"),
        ("openssl_seal", "r:data r:sealed_data r:encrypted_keys r:public_key o:cipher_algo o:iv"),
    ]
    .into_iter()
    .map(|(n, s)| (n, sig(s)))
    .collect()
}

fn method(name: &str, total: u32, required: u32, is_static: bool) -> ReflectedMethod {
    ReflectedMethod {
        name: name.to_owned(),
        is_static,
        is_abstract: false,
        is_final: false,
        visibility: Visibility::Public,
        params_total: total,
        params_required: required,
        return_type: None,
        return_type_tentative: false,
        no_discard: false,
    }
}

fn class(
    name: &str,
    kind: ReflectedClassKind,
    is_abstract: bool,
    methods: Vec<ReflectedMethod>,
) -> ReflectedClass {
    ReflectedClass {
        name: name.to_owned(),
        kind,
        internal: true,
        extension: Some("date".to_owned()),
        is_final: false,
        is_abstract,
        parent: None,
        interfaces: vec![],
        methods,
        constants: vec![],
        properties: vec![],
    }
}

/// A class of the named extension.
fn ext_class(name: &str, extension: &str, methods: Vec<ReflectedMethod>) -> ReflectedClass {
    ReflectedClass {
        extension: Some(extension.to_owned()),
        ..class(name, ReflectedClassKind::Class, false, methods)
    }
}

fn classes() -> Vec<ReflectedClass> {
    use ReflectedClassKind::{Class, Interface};
    let mut private_ctor = method("__construct", 0, 0, false);
    private_ctor.visibility = Visibility::Private;
    vec![
        class(
            "DateTime",
            Class,
            false,
            vec![
                method("__construct", 2, 0, false),
                method("format", 1, 1, false),
                method("createFromFormat", 3, 2, true),
            ],
        ),
        class("DateTimeZone", Class, false, vec![method("__construct", 1, 1, false)]),
        ext_class("gnupg", "gnupg", vec![method("addsignkey", 2, 2, false)]),
        ext_class("PharData", "Phar", vec![method("setStub", 3, 1, false)]),
        class("DatePeriod", Class, false, vec![method("__construct", 4, 1, false)]),
        class("Exception", Class, false, vec![method("__construct", 3, 0, false)]),
        class("Sealed", Class, false, vec![private_ctor]),
        class("AbstractThing", Class, true, vec![method("__construct", 1, 1, false)]),
        class("Countable", Interface, false, vec![]),
    ]
}

/// A folder answering reflection from the tables above; every other query is the
/// sound default. `available` is the absence-family gate: off, no reflection answers.
struct Mock {
    available: bool,
    /// The declared target is exactly the runtime's minor (`arity_target_exact`).
    exact: bool,
}

impl Folder for Mock {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        self.available
    }
    fn arity_target_exact(&mut self) -> bool {
        self.available && self.exact
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
    fn boot_surface_function(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
    fn builtin_param_types(&mut self, name: &str) -> Option<Vec<BuiltinParam>> {
        if !self.available {
            return None;
        }
        functions().into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, p)| p)
    }
    fn builtin_function_extension(&mut self, name: &str) -> Option<String> {
        self.available.then(|| {
            // The PECL wrapper is the one function of the table outside php-src.
            if name.starts_with("gnupg_") { "gnupg" } else { "standard" }.to_owned()
        })
    }
    fn reflected_class(&mut self, fqn: &str) -> Option<ClassReflection> {
        let declaration = classes().into_iter().find(|c| c.name.eq_ignore_ascii_case(fqn));
        Some(ClassReflection { target: fqn.to_owned(), declaration })
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// A target of the given range, as `composer.json` would resolve it.
fn target(raw: &str, floor: (u16, u16), ceiling: Option<(u16, u16)>) -> PhpTarget {
    PhpTarget { floor, ceiling, source: PhpTargetSource::Require, raw: raw.to_owned() }
}

/// A live sidecar, when a `php` answers, declared to target exactly its own minor.
fn live_exact() -> Option<SidecarFolder> {
    let mut live = SidecarFolder::enabled();
    let minor = live.php_minor()?;
    live.set_php_target(Some(target("exact", minor, Some(minor))));
    (live.builtin_param_types("strlen").is_some() && live.arity_target_exact()).then_some(live)
}

/// Live sidecars declared to target a RANGE (or another minor): `^7.4 || ^8.0`,
/// `>=8.1`, and the minor below the runtime's. None may judge a thing.
fn live_ranges() -> Vec<(&'static str, SidecarFolder)> {
    let mut out = Vec::new();
    let Some(minor) = SidecarFolder::enabled().php_minor() else { return out };
    let below = (minor.0, minor.1.saturating_sub(1));
    let ranges: [(&'static str, PhpTarget); 4] = [
        ("^7.4 || ^8.0", target("^7.4 || ^8.0", (7, 4), Some((8, u16::MAX)))),
        (">=7.4", target(">=7.4", (7, 4), None)),
        (">=8.1", target(">=8.1", (8, 1), None)),
        ("the minor below", target("below", below, Some(below))),
    ];
    for (name, t) in ranges {
        let mut live = SidecarFolder::enabled();
        live.set_php_target(Some(t));
        out.push((name, live));
    }
    out
}

fn run_with(src: &str, folder: &mut dyn Folder) -> Vec<Diagnostic> {
    check_with(&SourceTree::parse(src), &[], "t.php", folder)
        .into_iter()
        .filter(|d| [TOO_FEW, TOO_MANY, UNKNOWN_NAMED].contains(&d.id))
        .collect()
}

/// The mock run, plus the live run when a `php` answers; both must agree.
fn engines(src: &str) -> Vec<(&'static str, Vec<Diagnostic>)> {
    let mut out = vec![("mock", run_with(src, &mut Mock { available: true, exact: true }))];
    if let Some(mut live) = live_exact() {
        out.push(("live", run_with(src, &mut live)));
    }
    out
}

/// The fixture fires exactly `id` once on every engine, with `needle` in the message,
/// and is silent on the sound subset and on a mock whose family gate is closed.
fn fires(src: &str, id: &str, needle: &str) {
    let src = format!("<?php\n{src}\n");
    assert!(run_with(&src, &mut NoFold).is_empty(), "silent without an engine:\n{src}");
    assert!(
        run_with(&src, &mut Mock { available: false, exact: true }).is_empty(),
        "gate closed:\n{src}"
    );
    assert!(
        run_with(&src, &mut Mock { available: true, exact: false }).is_empty(),
        "a range target:\n{src}"
    );
    for (which, mut live) in live_ranges() {
        assert!(run_with(&src, &mut live).is_empty(), "live, {which}:\n{src}");
    }
    for (which, ds) in engines(&src) {
        assert_eq!(ds.len(), 1, "{which}: expected one finding for:\n{src}\ngot {ds:?}");
        assert_eq!(ds[0].id, id, "{which}: {ds:?}");
        assert!(ds[0].message.contains(needle), "{which}: {:?} lacks `{needle}`", ds[0].message);
    }
}

fn too_few(src: &str, needle: &str) {
    fires(src, TOO_FEW, needle);
}

fn silent(src: &str) {
    let src = format!("<?php\n{src}\n");
    for (which, ds) in engines(&src) {
        assert!(ds.is_empty(), "{which}: expected silence for:\n{src}\ngot {ds:?}");
    }
}

// ---------------------------------------------------------------------------
// Internal functions: too few
// ---------------------------------------------------------------------------

#[test]
fn too_few_to_internal_functions() {
    too_few("strlen();", "strlen(): 0 passed, 1 required");
    too_few("intdiv(1);", "intdiv(): 1 passed, 2 required");
    too_few("str_replace('a', 'b');", "str_replace(): 2 passed, 3 required");
    too_few("max();", "max(): 0 passed, 1 required");
    too_few("compact();", "compact(): 0 passed, 1 required");
    too_few("mktime();", "mktime(): 0 passed, 1 required");
    too_few("var_dump();", "var_dump(): 0 passed, 1 required");
}

#[test]
fn a_named_argument_covers_a_required_parameter() {
    silent("intdiv(num1: 1, num2: 2);");
    too_few("intdiv(num1: 1);", "intdiv(): 1 passed, 2 required");
}

#[test]
fn a_missing_parameter_is_named_as_php_names_it() {
    too_few(
        "implode(array: [1]);",
        "implode(): 1 passed, 1 required; argument #1 ($separator) not passed",
    );
}

#[test]
fn the_global_function_is_judged_from_a_namespace_and_by_its_root_spelling() {
    too_few("namespace App;\nstrlen();", "strlen()");
    too_few("namespace App;\n\\strlen();", "strlen()");
}

// ---------------------------------------------------------------------------
// Internal functions: too many
// ---------------------------------------------------------------------------

#[test]
fn too_many_to_non_variadic_internal_functions() {
    fires("strlen('a', 'b');", TOO_MANY, "strlen(): 2 passed, at most 1 accepted");
    fires("array_keys([1], 1, true, 4);", TOO_MANY, "array_keys(): 4 passed, at most 3");
    fires("session_id(1, 2);", TOO_MANY, "session_id(): 2 passed, at most 1");
    fires("date_create('now', null, 1);", TOO_MANY, "date_create(): 3 passed, at most 2");
}

#[test]
fn a_variadic_takes_any_surplus_and_a_full_list_is_fine() {
    silent("array_merge();");
    silent("array_merge([1], [2], [3]);");
    silent("sprintf('x', 1, 2, 3);");
    silent("str_pad('a', 3);");
    silent("str_pad('a', 3, ' ', 1);");
}

#[test]
fn a_userland_function_keeps_the_userland_rule() {
    // Extras to a project function run clean, even one named like a builtin.
    silent("function strlen($a) {}\nstrlen('a', 'b');");
    silent("function two($a) {}\ntwo(1, 2, 3);");
}

#[test]
fn a_function_whose_reflected_arity_is_not_the_enforced_one_declines() {
    // The `gnupg` procedural wrappers reflect a maximum below what they take.
    silent("gnupg_getprotocol(1, 2);");
}

#[test]
fn rand_with_one_argument_is_a_known_false_negative() {
    // PHP throws; reflection says 0 required of 2, so the engine cannot say so.
    silent("rand(1);");
}

#[test]
fn argument_unpacking_and_a_first_class_callable_are_not_counted() {
    silent("$xs = [];\nstrlen(...$xs);");
    silent("$f = strlen(...);");
}

// ---------------------------------------------------------------------------
// Internal functions: named arguments
// ---------------------------------------------------------------------------

#[test]
fn an_unknown_named_argument_to_a_non_variadic_internal_function_is_an_error() {
    fires("strlen(str: 'a');", UNKNOWN_NAMED, "unknown named argument $str to strlen()");
}

#[test]
fn an_unknown_named_argument_to_a_variadic_declines() {
    // `call_user_func` forwards named extras; the family cannot tell them apart.
    silent("sprintf(format: 'x', foo: 1);");
    silent("call_user_func('strlen', string: 'a');");
}

#[test]
fn a_named_argument_over_a_positional_declines() {
    silent("strlen('a', string: 'b');");
}

// ---------------------------------------------------------------------------
// Engine methods and constructors
// ---------------------------------------------------------------------------

#[test]
fn too_few_to_an_engine_method() {
    too_few("$d = new DateTime();\n$d->format();", "DateTime::format(): 0 passed, 1 required");
    too_few("(new DateTime())->format();", "DateTime::format()");
    too_few("DateTime::createFromFormat('Y');", "DateTime::createFromFormat(): 1 passed, 2");
}

#[test]
fn too_few_to_an_engine_constructor() {
    too_few("new DateTimeZone();", "DateTimeZone::__construct(): 0 passed, 1 required");
}

#[test]
fn a_surplus_argument_to_an_engine_method_is_not_judged() {
    // `ReflectedMethod` carries no variadic flag, so the maximum is unknown.
    silent("new DateTime('now', null, 3);");
    silent("$d = new DateTime();\n$d->format('Y', 1);");
}

#[test]
fn an_engine_method_that_asks_nothing_is_fine() {
    silent("new DateTime();");
    silent("new Exception();");
    silent("$d = new DateTime();\n$d->format('Y');");
}

#[test]
fn engine_method_declines() {
    // A static call to a non-static method is its own Error, ahead of the count.
    silent("DateTime::format();");
    // A class the engine marks abstract or an interface cannot be instantiated.
    silent("new AbstractThing();");
    silent("new Countable();");
    // A non-public constructor is a visibility Error.
    silent("new Sealed(1);");
    // A project subclass belongs to the project arm; a declared parameter is a lower
    // bound that a subclass may widen.
    silent("class P extends DateTime {}\n$p = new P();\n$p->format();");
    silent("function f(DateTime $d) { $d->format(); }");
    // A PECL class's arginfo is not trusted: `gnupg::addsignkey()` takes one argument.
    silent("$g = new gnupg();\n$g->addsignkey('x');");
    // `PharData::setStub()` throws `UnexpectedValueException` on a plain archive.
    silent("$p = new PharData('x');\n$p->setStub();");
    // `DatePeriod` parses its overloaded constructor by hand: a `TypeError`, not the count.
    silent("new DatePeriod();");
    // A class the analysing PHP does not have.
    silent("new NoSuchEngineClass();");
}

// ---------------------------------------------------------------------------
// Callbacks
// ---------------------------------------------------------------------------

#[test]
fn array_map_passes_one_argument_per_array() {
    too_few("array_map(fn($a, $b) => 1, [1]);", "closure() as a callback: array_map() passes 1, 2");
    too_few(
        "array_map(function ($a, $b, $c) { return 1; }, [1], [2]);",
        "array_map() passes 2, 3 required",
    );
    silent("array_map(fn($a, $b) => 1, [1], [2]);");
}

#[test]
fn a_callback_with_fewer_parameters_defaults_or_a_variadic_is_fine() {
    silent("array_map(fn() => 1, [1]);");
    silent("array_map(fn($a) => 1, [1]);");
    silent("array_map(fn($a, $b = 1) => 1, [1]);");
    silent("array_map(fn($a, ...$rest) => 1, [1]);");
}

#[test]
fn a_callback_that_may_never_run_is_not_judged() {
    silent("array_map(fn($a, $b) => 1, []);");
    silent("array_filter([], fn($a, $b) => 1);");
    silent("$xs = unknown();\narray_map(fn($a, $b) => 1, $xs);");
    silent("$xs = [1];\n$xs[] = unknown();\n$xs = unknown();\narray_map(fn($a, $b) => 1, $xs);");
}

#[test]
fn array_filter_passes_by_its_mode() {
    too_few("array_filter([1], fn($a, $b) => 1);", "array_filter() passes 1, 2");
    too_few("array_filter([1], fn($a, $b) => 1, 2);", "array_filter() passes 1, 2");
    too_few("array_filter([1], fn($a, $b) => 1, ARRAY_FILTER_USE_KEY);", "passes 1, 2");
    silent("array_filter([1], fn($a, $b) => 1, 1);");
    silent("array_filter([1], fn($a, $b) => 1, ARRAY_FILTER_USE_BOTH);");
    // The mode is not a literal: the invoker argument count is unknown.
    silent("function mode() { return 1; }\narray_filter([1], fn($a, $b) => 1, mode());");
}

#[test]
fn call_user_func_always_runs_its_callback() {
    too_few("call_user_func(fn($a, $b) => 1, 1);", "call_user_func() passes 1, 2");
    too_few("call_user_func(fn($a) => 1);", "call_user_func() passes 0, 1");
    silent("call_user_func(fn($a, $b) => 1, 1, 2);");
    silent("call_user_func(fn($a, $b = 2) => 1, 1);");
}

#[test]
fn sorts_pass_two_arguments_and_need_two_elements() {
    too_few("$xs = [3, 1, 2];\nusort($xs, fn($a, $b, $c) => 0);", "usort() passes 2, 3");
    too_few("$xs = [3, 1];\nuasort($xs, fn($a, $b, $c) => 0);", "uasort() passes 2, 3");
    too_few("$xs = [3, 1];\nuksort($xs, fn($a, $b, $c) => 0);", "uksort() passes 2, 3");
    silent("$xs = [3];\nusort($xs, fn($a, $b, $c) => 0);");
    silent("$xs = [3, 1];\nusort($xs, fn($a, $b) => 0);");
}

#[test]
fn array_walk_passes_the_value_and_key_and_the_extra_argument() {
    too_few("$xs = [1];\narray_walk($xs, fn($v, $k, $extra) => 1);", "array_walk() passes 2, 3");
    silent("$xs = [1];\narray_walk($xs, fn($v, $k, $extra) => 1, 'x');");
    silent("$xs = [];\narray_walk($xs, fn($v, $k, $extra) => 1);");
}

#[test]
fn array_reduce_passes_two_arguments() {
    too_few("array_reduce([1], fn($c, $i, $x) => 1, 0);", "array_reduce() passes 2, 3");
    silent("array_reduce([1], fn($c, $i) => 1, 0);");
}

#[test]
fn preg_replace_callback_runs_the_callback_only_on_a_match() {
    // Whether the pattern matches is the project's own PCRE's to say: declined.
    silent("preg_replace_callback('/a/', fn($m, $n) => 'x', 'a');");
}

#[test]
fn a_callback_held_by_a_variable_is_judged_like_one_written_in_place() {
    too_few("$f = fn($a, $b) => 1;\narray_map($f, [1]);", "closure() as a callback");
    silent("$f = fn($a, $b) => 1;\n$f = unknown();\narray_map($f, [1]);");
}

#[test]
fn a_string_or_first_class_callable_names_a_function() {
    let add = "function add(int $a, int $b) { return $a + $b; }\n";
    too_few(&format!("{add}array_map('add', [1, 2, 3]);"), "add() as a callback");
    too_few(&format!("{add}array_map(add(...), [1]);"), "add() as a callback");
    too_few(&format!("{add}$f = 'add';\narray_map($f, [1]);"), "add() as a callback");
    silent(&format!("{add}array_map('add', [1], [2]);"));
    silent("function one(int $a) {}\narray_map('one', [1]);");
}

#[test]
fn an_internal_function_as_a_callback_is_judged_by_its_reflected_signature() {
    too_few("array_map('str_repeat', ['a']);", "str_repeat() as a callback: array_map() passes 1, 2");
    silent("array_map('strtoupper', ['a']);");
    // Too MANY arguments to an internal callee are not judged here.
    silent("$xs = ['a', 'b'];\narray_walk($xs, 'strtoupper');");
}

#[test]
fn callables_the_family_cannot_prove_decline() {
    silent("array_map([new DateTime(), 'format'], [1]);");
    silent("array_map('Foo::bar', [1]);");
    silent("array_map('no_such_function', [1]);");
    silent("array_map(null, [1], [2]);");
    silent("$cb = unknown();\narray_map($cb, [1]);");
}

#[test]
fn a_project_twin_of_the_invoker_is_not_the_engines_function() {
    silent("function array_map($cb, $xs) {}\narray_map(fn($a, $b) => 1, [1]);");
}

// ---------------------------------------------------------------------------
// Version-dependent regions: a branch that runs on another PHP is not judged by 8.5
// ---------------------------------------------------------------------------

#[test]
fn a_branch_guarded_by_the_php_version_is_not_judged_by_the_analysing_php() {
    silent("if (PHP_VERSION_ID < 80000) {\n    mktime();\n}");
    silent("if (\\PHP_VERSION_ID < 80000) {\n    mktime();\n} else {\n    time();\n}");
    silent("if (version_compare(PHP_VERSION, '8.0.0', '<')) {\n    mktime();\n}");
    silent("if (PHP_MAJOR_VERSION < 8) {\n    mktime();\n}");
    silent("if (PHP_VERSION_ID >= 80000) {\n    time();\n} else {\n    mktime();\n}");
    // The openssl_seal() shape: the old arity in the old branch.
    silent(
        "function seal($d, $k) {\n    if (\\PHP_VERSION_ID < 80000) {\n        openssl_seal($d, $s, $e, [$k]);\n    } else {\n        openssl_seal($d, $s, $e, [$k], 'aes-256-cbc', $iv);\n    }\n}",
    );
    // A closure written inside the region is in it.
    silent("if (PHP_VERSION_ID < 80000) {\n    $f = function () { return mktime(); };\n}");
    // A callback judged inside the region too.
    silent("if (PHP_VERSION_ID < 80000) {\n    call_user_func(fn($a, $b) => 1, 1);\n}");
}

// ---------------------------------------------------------------------------
// Expression-level version regions: one row per construct of the table on
// `version_region::in_version_dependent_region`
// ---------------------------------------------------------------------------

#[test]
fn a_ternary_on_the_php_version_is_not_judged_in_either_arm() {
    silent("$t = PHP_VERSION_ID < 80000 ? mktime() : time();");
    silent("$t = PHP_VERSION_ID >= 80000 ? time() : mktime();");
    silent("$t = version_compare(PHP_VERSION, '8.0.0', '<') ?: mktime();");
}

#[test]
fn a_short_circuit_on_the_php_version_is_not_judged_in_its_right_operand() {
    silent("PHP_VERSION_ID < 80000 && openssl_seal($d, $s, $e, [$k]);");
    silent("PHP_VERSION_ID >= 80000 || mktime();");
    silent("PHP_VERSION_ID < 80000 and mktime();");
    silent("PHP_VERSION_ID >= 80000 or mktime();");
    silent("if (PHP_VERSION_ID < 80000 && mktime()) {\n    time();\n}");
}

#[test]
fn a_match_or_switch_on_true_is_not_judged_in_the_arms_after_a_version_label() {
    silent("$t = match (true) { PHP_VERSION_ID < 80000 => mktime(), default => time() };");
    silent("$t = match (true) { PHP_VERSION_ID >= 80000 => time(), default => mktime() };");
    silent("switch (true) {\n    case PHP_VERSION_ID < 80000:\n        mktime();\n        break;\n}");
}

#[test]
fn a_closure_written_in_a_version_expression_is_in_the_region() {
    silent("$f = PHP_VERSION_ID < 80000 ? function () { return mktime(); } : null;");
}

#[test]
fn a_file_that_reads_the_version_is_not_judged_even_outside_the_branch() {
    silent("if (PHP_VERSION_ID < 80000) {\n    time();\n}\nmktime();");
    silent("$t = PHP_VERSION_ID < 80000 ? 1 : 2;\nmktime();");
    silent("mktime();\n$v = phpversion();");
    // A file that never reads it is judged (the other tests of this file).
    too_few("mktime();\n$t = 'PHP_VER' . 'SION_ID';", "mktime()");
}

// ---------------------------------------------------------------------------
// The target gate: arity is judged only where the declared target is exactly the
// runtime's minor. The shapes below run clean on PHP 8.5 and 7.4 and were once
// reported through indirection no region model sees.
// ---------------------------------------------------------------------------

const INDIRECT_SHAPES: [&str; 9] = [
    "function f(): int {\n    if (PHP_VERSION_ID >= 80000) {\n        return time();\n    }\n    return mktime();\n}",
    "function f(): int {\n    if (PHP_VERSION_ID >= 80000) {\n        throw new LogicException('x');\n    }\n    return mktime();\n}",
    "function f(): int {\n    $old = PHP_VERSION_ID < 80000;\n    if ($old) {\n        return mktime();\n    }\n    return 0;\n}",
    "function isLegacy(): bool { return PHP_VERSION_ID < 80000; }\nfunction f(): int {\n    if (isLegacy()) {\n        return mktime();\n    }\n    return 0;\n}",
    "final class Compat { const LEGACY = PHP_VERSION_ID < 80000; }\nfunction f(): int {\n    if (Compat::LEGACY) {\n        return mktime();\n    }\n    return 0;\n}",
    "function f(): int {\n    while (PHP_VERSION_ID < 80000) {\n        return mktime();\n    }\n    return 0;\n}",
    "if (\\PHP_VERSION_ID >= 80000) {\n    return;\n}\nfunction legacy_now(): int { return mktime(); }",
    "function f(): int {\n    $old = PHP_VERSION_ID < 80000;\n    $old && mktime();\n    return 0;\n}",
    "function f(): int {\n    $x = ((PHP_VERSION_ID) < (80000)) ? (mktime()) : (time());\n    return $x;\n}",
];

fn live_findings(src: &str, folder: &mut SidecarFolder, t: PhpTarget) -> Vec<Diagnostic> {
    use steins_db::{GoverningRoot, Project, ProjectLayout, SourceFile, SteinsDatabase};
    folder.set_php_target(Some(t.clone()));
    let root = GoverningRoot::new(
        std::path::PathBuf::from("/proj/composer.json"),
        std::path::PathBuf::from("/proj"),
        vec![std::path::PathBuf::from("/proj/vendor")],
        vec![],
    )
    .with_php_target(Some(t));
    let layout = ProjectLayout::new(std::path::PathBuf::from("/proj"), vec![root]);
    let db = SteinsDatabase::default();
    let file = SourceFile::new(&db, "/proj/t.php".to_owned(), format!("<?php\n{src}\n").into());
    let project = Project::new(&db, vec![file], layout, steins_db::PluginFacts::none());
    steins_infer::check_project_with_runtime(&db, project, folder, true)
        .into_iter()
        .filter(|d| [TOO_FEW, TOO_MANY, UNKNOWN_NAMED].contains(&d.id))
        .collect()
}

#[test]
fn version_indirection_is_silent_under_a_range_target_and_an_exact_one() {
    let Some(minor) = SidecarFolder::enabled().php_minor() else { return };
    let below = (minor.0, minor.1.saturating_sub(1));
    let targets = [
        target("^7.4 || ^8.0", (7, 4), Some((8, u16::MAX))),
        target(">=7.4", (7, 4), None),
        target(">=8.1", (8, 1), None),
        target("below", below, Some(below)),
        // The only target that judges: the runtime's own minor. The branches below are
        // dead on it, so a finding there would claim a throw PHP never reaches.
        target("exact", minor, Some(minor)),
    ];
    for src in INDIRECT_SHAPES {
        for t in &targets {
            let mut live = SidecarFolder::enabled();
            let ds = live_findings(src, &mut live, t.clone());
            assert!(ds.is_empty(), "target {}: {ds:?}\n{src}", t.raw);
        }
    }
}

#[test]
fn a_file_loaded_only_behind_a_version_check_is_silent_without_an_exact_target() {
    // `if (PHP_VERSION_ID < 80000) require 'legacy.php';` loads this file on 7.x only.
    let legacy = "echo mktime(), \"\\n\";";
    let Some(minor) = SidecarFolder::enabled().php_minor() else { return };
    for t in [
        target("^7.4 || ^8.0", (7, 4), Some((8, u16::MAX))),
        target(">=8.1", (8, 1), None),
    ] {
        let mut live = SidecarFolder::enabled();
        let ds = live_findings(legacy, &mut live, t.clone());
        assert!(ds.is_empty(), "target {}: {ds:?}", t.raw);
    }
    // And the engine's own exact minor does judge a plain call (the gate is open).
    let mut live = SidecarFolder::enabled();
    let ds = live_findings(legacy, &mut live, target("exact", minor, Some(minor)));
    assert_eq!(ds.len(), 1, "{ds:?}");
}
