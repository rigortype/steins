//! The per-builtin fact tables that are neither effects nor the fold
//! allowlist: the class hierarchy and display casing mined from php-src
//! ([`builtin_class_supers`], [`builtin_class_display`], ADR-0043), the
//! curated throw facts ([`builtin_throws`], and [`method_throws`] for engine
//! constructors) and failure-arm causes
//! ([`failure_arms`], ADR-0042), the callback invocation shapes
//! ([`invocation_shape`], ADR-0033), the return ladder's catalog rungs
//! ([`return_fact`], [`resource_return`], [`declared_return`] and its
//! `Class::method`-keyed twin [`declared_method_return`], ADR-0056 and
//! ADR-0069), and the engine's own per-parameter facts ([`param_facts`],
//! issue #382).
//!
//! The generated tables (`*_generated.rs`) are declared in `lib.rs` and read
//! only from here.

use crate::{
    class_aliases_generated, class_since_generated, declared_method_returns_generated, declared_returns_generated, display_names_generated,
    hierarchy_generated, migrated_resource_classes_generated, param_facts_generated,
    resource_params_generated, resource_returns_generated, return_facts_generated,
};

/// The **direct supertypes** of a builtin class / interface, for the trinary
/// is-a oracle (ADR-0043): `Some(list)` of immediate parents/interfaces (a
/// root returns empty), `None` for an *unknown* external (→ `Unknown`, never
/// `No`; FP-safe).
///
/// The **single source of truth** for the builtin hierarchy: the production
/// classes + interfaces mined from the php-src stubs at the pinned tag,
/// generated into `hierarchy_generated::HIERARCHY`. Subsumes the
/// SPL/engine `Throwable` tree, which the throw lane walks (ADR-0040), and the
/// enum interface roots.
///
/// Matching is case-insensitive; namespaced builtins (`Random\…`, `FFI\…`)
/// **are** resolved, and a class's second name answers as the class does
/// ([`builtin_class_alias`]: `Dom\DOMException` is `DOMException`).
/// **Builtin enums are deliberately absent** (→ `Unknown`):
/// the mining data omits an enum's implicit `UnitEnum`/`BackedEnum`
/// interfaces, so a `No` verdict would be unsound (ADR-0043 §3).
#[must_use]
pub fn builtin_class_supers(name: &str) -> Option<Vec<&'static str>> {
    let key = canonical_key(name);
    hierarchy_generated::HIERARCHY
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| hierarchy_generated::HIERARCHY[i].1.to_vec())
}

/// The class a builtin's **second name** denotes, in the casing php-src declares it
/// (`Dom\DOMException` → `DOMException`), or `None` when `name` is no second name.
///
/// A stub's class-level `@alias` gives one class entry two names, so
/// `ReflectionClass::getName()` of either answers the declared one, and an instance of
/// the class satisfies a type or a `catch` spelled with either (issue #917). The mined
/// set at the pinned tag is that one pair; every other builtin class answers `None`,
/// the declared name itself included. Matching is case-insensitive, backslash stripped,
/// as in the other lookups. This is identity, not display: a consumer that compares two
/// class names resolves both through it before it decides.
#[must_use]
pub fn builtin_class_alias(name: &str) -> Option<&'static str> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    class_aliases_generated::CLASS_ALIASES
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| class_aliases_generated::CLASS_ALIASES[i].1)
}

/// The first minor of the verified window (`WINDOW_FLOOR_PHP` to `PINNED_PHP`) whose
/// php-src stubs declare a builtin class, interface or enum, or `None` when every window
/// minor declares it, and when the name is no builtin at all.
///
/// `Some((8, 6))` for `Io\IoException`: an 8.5 engine has no such class, so a project
/// may declare its own of that name, and a verdict that walked the catalog's row is a
/// claim about 8.6 only (issue #1160). Mined per window tag and merged by
/// `merge_hierarchy.py`. Matching is case-insensitive, backslash stripped, and a second
/// name answers as its class does ([`builtin_class_alias`]).
#[must_use]
pub fn builtin_class_since(name: &str) -> Option<(u16, u16)> {
    let key = canonical_key(name);
    class_since_generated::CLASS_SINCE
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| class_since_generated::CLASS_SINCE[i].1)
}

/// The lowercase table key `name` is answered under: the declared class's when `name`
/// is a second name ([`builtin_class_alias`]), else its own.
fn canonical_key(name: &str) -> String {
    builtin_class_alias(name).unwrap_or_else(|| name.trim_start_matches('\\')).to_ascii_lowercase()
}

/// The number of rows in the generated hierarchy table (ADR-0054 §9.6
/// freshness context). A named accessor keeps the generated module private.
#[must_use]
pub fn hierarchy_entry_count() -> usize {
    hierarchy_generated::HIERARCHY.len()
}

/// The casing php-src **declares** a builtin class/interface/enum with (`gmp` →
/// `GMP`), or `None` when the mining data doesn't declare it — mined from the
/// same `hierarchy.toml` pin as [`builtin_class_supers`].
///
/// **Display fidelity only.** `ContractTy::Class` case-folds on the way in, so
/// a class name reaching a rendering surface has lost its source casing; this
/// closes that gap (ADR-0069 third-amendment residual). No judgment may
/// consult it — everything downstream compares case-insensitively.
///
/// Matching is case-insensitive, backslash stripped, namespaced builtins
/// resolved as in [`builtin_class_supers`]; a second name answers the declared class's
/// casing ([`builtin_class_alias`]: `Dom\DOMException` → `DOMException`, the name
/// `ReflectionClass::getName()` reports). **Enums are present here** even
/// though the hierarchy table skips them, since a display name has no
/// soundness gate to guard.
#[must_use]
pub fn builtin_class_display(name: &str) -> Option<&'static str> {
    let key = canonical_key(name);
    display_names_generated::DISPLAY_NAMES
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| display_names_generated::DISPLAY_NAMES[i].1)
}

/// Every class-like the mined hierarchy declares (enums included) as `(key, declared
/// name)`: the lowercased FQN [`builtin_class_supers`] and [`builtin_class_display`] are
/// keyed by, and the casing php-src declares. For a tripwire that asks a live engine
/// whether each key names what it is stored as (issue #871); no judgment reads it.
pub fn engine_class_declarations() -> impl Iterator<Item = (&'static str, &'static str)> {
    display_names_generated::DISPLAY_NAMES.iter().copied()
}

/// The **measured/curated** throw facts of a builtin call (ADR-0040 source
/// #2): the global class names a builtin provably raises. Deliberately tiny
/// and hand-verified; uncatalogued contributes no throw fact (widen, never a
/// false positive). An empty list means catalogued-but-throwless.
#[must_use]
pub fn builtin_throws(name: &str) -> Option<&'static [&'static str]> {
    // intdiv has TWO input-determined arms (math.c:1502/1507): `divisor == 0`
    // → DivisionByZeroError, `PHP_INT_MIN / -1` overflow → ArithmeticError.
    // Both is-a `Error` → unchecked (ADR-0007).
    const INTDIV: &[&str] = &["DivisionByZeroError", "ArithmeticError"];
    const JSON: &[&str] = &["JsonException"];
    // Input-determined `ValueError` throws mined from php-src C (throws.toml):
    // PHP 8 turned argument-value misuses from `false`-returns into
    // `ValueError`. Method-shaped constructor throws are deferred.
    const VALUE_ERROR: &[&str] = &["ValueError"];
    const TYPE_ERROR: &[&str] = &["TypeError"];
    const ERROR: &[&str] = &["Error"];
    // `date_create_from_format`'s NUL byte, and the uninitialised `DateTimeZone`
    // subclass `date_create` raises an `Error` for (see below).
    const VALUE_ERROR_AND_ERROR: &[&str] = &["ValueError", "Error"];
    // `sprintf` has two input-determined arms on its FORMAT string alone: an
    // unknown conversion specifier is a `ValueError`, and a placeholder with no
    // argument behind it is an `ArgumentCountError` — the one arity error PHP
    // raises from inside a call rather than at its boundary.
    const SPRINTF: &[&str] = &["ValueError", "ArgumentCountError"];
    match name.to_ascii_lowercase().as_str() {
        "intdiv" => Some(INTDIV),
        "preg_match" | "file_get_contents" | "fread" | "fgets" | "file" | "scandir"
        | "stream_get_contents" | "stream_socket_client" | "unserialize" | "json_decode"
        | "iconv" | "mb_convert_encoding" | "hash" | "hash_hmac" | "hash_init" | "hash_file"
        | "random_int" | "random_bytes" | "proc_open" | "shmop_open" | "socket_create" => {
            Some(VALUE_ERROR)
        }
        // The fold allowlist's `ValueError` arms (issue #320's review): each of
        // these is catalogued pure — pure GIVEN arguments it accepts — and each
        // has a value of an accepted type it refuses with a throw. A negative
        // `$times`/`$count`, a zero `$step` or one wider than the range, an empty
        // `$pad_string`/`$separator`, a zero `$length`, an offset past the end,
        // an unknown rounding mode or `$operator`, an out-of-range `$mode`, a
        // `$min` above `$max`, and the string-arithmetic pair's empty or
        // non-alphanumeric subject. Every arm was reproduced by probe on PHP
        // 8.5.10 (throws.toml carries the rows), and `sizeof` rides `count`'s.
        "str_repeat" | "array_fill" | "range" | "str_pad" | "str_split" | "explode"
        | "str_increment" | "str_decrement" | "round" | "strpos" | "stripos" | "strrpos"
        | "version_compare" | "count" | "sizeof" | "mt_rand" => Some(VALUE_ERROR),
        // The `ValueError` arms the throwless audit found on the way (issue #864,
        // `crate::throws_of`): each name is NOT throwless, so it carries a row
        // rather than a place on that table. Every arm was reproduced by a
        // 12,000-tuple argument fuzz on PHP 8.5.11, and its condition is the
        // parameter-value check its message names: `dirname`'s `$levels < 1`,
        // `max`/`min` of an empty array, `substr_count`'s offset or length outside the
        // haystack, `array_chunk`'s `$length < 1`, `array_combine`'s unequal
        // key and value counts, `array_pad`'s size past the engine's limit,
        // `array_rand`'s `$num` outside `1..=count`, `parse_url`'s unknown
        // `$component`, the `$length < 0` of `strncmp`/`strncasecmp`,
        // `str_word_count`'s unknown `$format`, `wordwrap`'s empty `$break` (or a
        // zero `$width` with `$cut_long_words`), `strpbrk`'s empty `$characters`,
        // `substr_compare`'s offset outside the haystack, `vsprintf`'s missing
        // conversion specifier or too short argument array, `log`'s `$base` of
        // zero or below, and `strripos`'s offset outside the haystack (its
        // siblings `strpos`, `stripos` and `strrpos` carry the row above).
        "dirname" | "max" | "min" | "substr_count" | "array_chunk" | "array_combine"
        | "array_pad" | "array_rand" | "parse_url" | "strncmp" | "strncasecmp"
        | "str_word_count" | "wordwrap" | "strpbrk" | "substr_compare" | "vsprintf" | "log"
        | "strripos" => {
            Some(VALUE_ERROR)
        }
        // The path family (issue #864): a `p` parameter refuses a path with a NUL
        // byte with a `ValueError` (PHP 8.0+), and the stream openers refuse an
        // empty one the same way (`file_put_contents('', …)`: "Path must not be
        // empty"). The rest of each name's failures are warnings and a `false`
        // return, so the row is the whole of what it raises. Beside them,
        // `putenv`'s assignment without a valid syntax, `flock`'s `$operation`
        // outside `LOCK_*`, `trigger_error`'s unknown `$error_level`, a negative
        // `sleep`/`usleep`, and the NUL byte of `escapeshellarg`/`escapeshellcmd`
        // and `clearstatcache`'s `$filename`, and the NUL byte of the two
        // `date_create*_from_format` spellings' `$datetime`. Reproduced by a
        // 6,000-tuple fuzz on
        // PHP 8.5.11 for every name but `chdir`, `chmod`, `sleep` and `usleep`,
        // which the fuzz left out (a changed working directory, a changed mode, a
        // sleep) and which follow the documented parameter kinds.
        "unlink" | "mkdir" | "rmdir" | "touch" | "copy" | "rename" | "symlink" | "readlink"
        | "tempnam" | "file_put_contents" | "realpath" | "fopen" | "glob" | "chdir" | "chmod"
        | "putenv" | "flock" | "trigger_error" | "sleep" | "usleep" | "escapeshellarg"
        | "escapeshellcmd" | "clearstatcache" => Some(VALUE_ERROR),
        // PHP 8.6.0 moved these stat names and `getenv` onto the path parameter
        // (`Z_PARAM_PATH*`), so a NUL byte is a `ValueError` where 8.5 answered `false`
        // (witnessed on both, and by the re-pin's throwless audit and fuzz). A row is
        // the pin's: a target below it reads the wider row.
        "file_exists" | "filemtime" | "filesize" | "getenv" | "is_dir" | "is_executable"
        | "is_file" | "is_link" | "is_readable" | "is_writable" => Some(VALUE_ERROR),
        // The two `*_from_format` spellings take the same `DateTimeZone` as
        // `date_create` and raise its `Error` for an uninitialised subclass
        // (witnessed on 8.5.11), beside the NUL byte of `$datetime`.
        "date_create_from_format" | "date_create_immutable_from_format" => {
            Some(VALUE_ERROR_AND_ERROR)
        }
        // The `Error` arms the throwless re-audit found (issue #881,
        // `docs/research/phpsrc-mining/throwless_audit.md`): each name is NOT
        // throwless, so it carries a row and has left that table. A comparison of
        // two distinct arrays that contain themselves by reference is an `Error`
        // ("Nesting level too deep - recursive dependency?"), and `in_array`,
        // `array_search`, `array_keys` (with a search value), `array_unique` under
        // `SORT_REGULAR` and the `SORT_REGULAR` sorts `sort`, `rsort`, `asort` and
        // `arsort` all compare their elements; `array_replace_recursive` and
        // `array_walk_recursive` raise `Error` "Recursion detected" for such an
        // array; and `date_create` and `date_create_immutable` raise `Error` for a
        // user subclass of `DateTimeZone` whose constructor never called the
        // parent's; and `boolval` and `array_filter` (without a callback) raise
        // `Error` "SimpleXMLElement is not properly initialized" for a
        // `SimpleXMLElement` subclass instance made without its constructor
        // (`ReflectionClass::newInstanceWithoutConstructor`), directly or as an
        // element: the boolean cast reads the node. An `array`, a `mixed` or a
        // `DateTimeZone` parameter admits each of these values, so it is not
        // argument checking. Every arm was reproduced on PHP 8.5.11, and the two
        // fuzzes under `docs/research/phpsrc-mining/` (`fuzz_throwless_*.php`:
        // recursive arrays, and an uninitialised instance of every extensible
        // internal class at every position the reach table calls `Inert`) found no
        // other non-argument throw on the table.
        "in_array" | "array_search" | "array_keys" | "array_unique" | "sort" | "rsort" | "asort"
        | "arsort" | "array_replace_recursive" | "array_walk_recursive" | "date_create"
        | "date_create_immutable" | "boolval" => Some(ERROR),
        // The raises PHP 8.6.0 added to a name the rows above did not cover (the re-pin's
        // throwless audit, `throwless_audit.md`): `array_filter`'s `$mode` outside the
        // `ARRAY_FILTER_USE_*` constants is a `ValueError` beside the `SimpleXMLElement`
        // `Error` above, and `pathinfo`'s `$flags` outside the `PATHINFO_*` constants, or
        // naming two of them, is a `ValueError` (`pathinfo('/a/b.c', 3)`). 8.5 accepted
        // both; a row is the pin's, so a target below it reads the wider row.
        "array_filter" => Some(VALUE_ERROR_AND_ERROR),
        "pathinfo" => Some(VALUE_ERROR),
        // `array_column`'s value-dependent `TypeError` (issue #864's review): a row
        // value that is an array or an object is no usable key, so the column or
        // index it names raises "Cannot access offset of type array on array"
        // (`array_column([['a' => [1], 'b' => 1]], 'b', 'a')`). Not argument
        // checking, which names a parameter; reproduced on PHP 8.5.11.
        "array_column" => Some(TYPE_ERROR),
        "sprintf" => Some(SPRINTF),
        // `json_decode`/`json_encode` throw JsonException only under
        // JSON_THROW_ON_ERROR; without flag inspection this key stays synthetic.
        "json_decode_throwing" | "json_encode_throwing" => Some(JSON),
        _ => None,
    }
}

/// **Method-shaped throw rows**: the global class names a call to `method` on
/// the *builtin* class `class` provably raises, or `None` for uncatalogued.
/// The class-world twin of [`builtin_throws`], under the same contract, and
/// keyed the way [`crate::method_effect_labels`] is: global class names, both
/// keys case-insensitive, a project class shadowing the row entirely.
///
/// # Membership (issue #849)
///
/// Only `__construct` rows, which `new C(...)` and a subclass's
/// `parent::__construct(...)` run, each probed on PHP 8.5:
///
/// * `new PDO(...)` throws `PDOException` whenever the connection fails,
///   whatever `PDO::ATTR_ERRMODE` says, an unusable DSN included.
/// * `new SplFixedArray($n)` refuses a negative size with a `ValueError`;
///   `ArrayObject` and `ArrayIterator` refuse an enum or an object with
///   overloaded properties with an `InvalidArgumentException`, and
///   `ArrayObject` an `$iteratorClass` that is not an `ArrayIterator` with a
///   `TypeError`.
/// * `FiberError` refuses to be constructed at all, with an `Error`.
/// * `new SoapFault($code, ...)` raises a `ValueError` for a `$code` that is not a
///   fault code (`['a']`, `''`), and
///   `new Uri\WhatWg\InvalidUrlException($m, $errors)` one for an `$errors` array
///   holding anything but `UrlValidationError`s. Both are checks on an admitted
///   argument's *value*, which ADR-0099 §3.3 gives a row.
/// * Every other engine `Throwable`'s constructor only stores its arguments. That
///   holds for the constructors that are `Exception`'s or `Error`'s own, and was
///   audited, with `ReflectionClass::getConstructor()` and a probe of each, for the
///   four whose constructor is not: `ErrorException` (nothing raises, whatever the
///   severity, file or line), `FiberError`, `SoapFault` and `InvalidUrlException`.
///   A Throwable added with a constructor of its own needs the same audit.
/// * `stdClass`, the SPL lists, heaps and `SplObjectStorage`, and `WeakMap`
///   declare no constructor, so nothing runs.
///
/// A parameter-type `TypeError` is no row's business, as it is no builtin
/// function's. Deliberately absent: `DateTime`, `DateTimeImmutable` and
/// `DateInterval`. They throw only for an argument that does not parse, so
/// `new DateTimeImmutable()` never does, and what they throw is `Exception`
/// before PHP 8.3 and a `DateMalformed*Exception` from 8.3 on. Either class,
/// argument-blind, would be a checked throw manufactured at sites that cannot
/// raise it, the guess the `json_decode` placeholder above declines too. Any
/// other engine class stays uncatalogued.
#[must_use]
pub fn method_throws(class: &str, method: &str) -> Option<&'static [&'static str]> {
    const EMPTY: &[&str] = &[];
    match (class.to_ascii_lowercase().as_str(), method.to_ascii_lowercase().as_str()) {
        ("pdo", "__construct") => Some(&["PDOException"]),
        ("splfixedarray", "__construct") => Some(&["ValueError"]),
        ("arrayobject", "__construct") => Some(&["InvalidArgumentException", "TypeError"]),
        ("arrayiterator", "__construct") => Some(&["InvalidArgumentException"]),
        ("fibererror", "__construct") => Some(&["Error"]),
        ("soapfault" | "uri\\whatwg\\invalidurlexception", "__construct") => {
            Some(&["ValueError"])
        }
        (
            "stdclass" | "spldoublylinkedlist" | "splstack" | "splqueue" | "splobjectstorage"
            | "splpriorityqueue" | "splminheap" | "splmaxheap" | "weakmap",
            "__construct",
        ) => Some(EMPTY),
        (_, "__construct") if crate::effects::is_builtin_throwable(class) => Some(EMPTY),
        _ => None,
    }
}

/// The **cause** of a builtin's `false`/`null` failure arm (ADR-0042): a fact
/// the catalog can state, never a probability. Maps to a `failure.*`
/// value-provenance label ([`known_labels`]) for boundary-profile must-check
/// policy (default exempts [`Resource`], includes [`Environment`]; strict
/// includes both), replacing ADR-0030's erased benevolent union.
///
/// [`Resource`]: FailureCause::Resource
/// [`Environment`]: FailureCause::Environment
///
/// [`known_labels`]: crate::known_labels
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureCause {
    /// Allocation/handle exhaustion (`curl_init`, `imagecreate*`): statically
    /// irrefutable, unrecoverable in practice. Default profile exempts it.
    Resource,
    /// Filesystem/network/external-state failure (`fopen`, `fsockopen`): a
    /// normal outcome; both profiles require the check.
    Environment,
    /// Argument-value-determined failure (`preg_match` malformed pattern):
    /// statically refutable with proven args, the fallback for unproven ones.
    Input,
}

impl FailureCause {
    /// The `failure.*` registry dot-path this cause attaches to the arm's value.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            FailureCause::Resource => "failure.resource",
            FailureCause::Environment => "failure.environment",
            FailureCause::Input => "failure.input",
        }
    }
}

/// The failure-arm classification of a builtin (ADR-0042), mined from php-src
/// C (`docs/research/phpsrc-mining/failure_arms.toml`):
///
/// * `Some(Causes(&[…]))` — the `false`/`null` arm is a real failure, carrying
///   the [`FailureCause`]s traced (`curl_init` is `[Resource, Input]`).
/// * `Some(Sentinel)` — the `false`/`null` return is a **legitimate
///   non-failure result** (`strpos` "not present"): must NOT be labeled.
/// * `None` — **unclassified**: the catalog states nothing.
///
/// Behavior-neutral until consumed by ADR-0037 boundary profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureArms {
    /// The distinct failure causes the arm(s) were traced to, in recorded order.
    Causes(&'static [FailureCause]),
    /// A legitimate result, never `failure.*`-labeled.
    Sentinel,
}

/// The [`FailureArms`] classification of a builtin `name` (ADR-0042), or `None`
/// when unclassified. Matching is case-insensitive. Method-shaped rows
/// (`DateTime::createFromFormat`) are deferred — the API is function-keyed.
/// See `docs/research/phpsrc-mining/failure_arms.toml` for per-arm C evidence.
#[must_use]
pub fn failure_arms(name: &str) -> Option<FailureArms> {
    use FailureCause::{Environment, Input, Resource};
    const RESOURCE: &[FailureCause] = &[Resource];
    const ENVIRONMENT: &[FailureCause] = &[Environment];
    const INPUT: &[FailureCause] = &[Input];
    const RESOURCE_INPUT: &[FailureCause] = &[Resource, Input];
    const INPUT_ENVIRONMENT: &[FailureCause] = &[Input, Environment];

    let arms = |c| Some(FailureArms::Causes(c));
    match name.to_ascii_lowercase().as_str() {
        "curl_init" => arms(RESOURCE_INPUT),
        "curl_exec" => arms(ENVIRONMENT),
        "curl_setopt" => arms(INPUT),
        "fopen" | "file_get_contents" | "file_put_contents" | "file" | "readfile" | "fread"
        | "fwrite" | "fgets" | "fscanf" | "tmpfile" | "mkdir" | "unlink" | "rename" | "copy"
        | "scandir" => arms(ENVIRONMENT),
        "fsockopen" | "pfsockopen" | "stream_socket_client" | "stream_get_contents" => {
            arms(ENVIRONMENT)
        }
        "preg_match" | "preg_match_all" | "preg_replace" | "preg_split" => arms(INPUT),
        "json_decode" | "json_encode" | "unserialize" | "strtotime" | "date_create" | "iconv"
        | "mb_convert_encoding" => arms(INPUT),
        // hash_file straddles but reads primarily environmental.
        "hash_file" => arms(ENVIRONMENT),
        "getenv" => arms(ENVIRONMENT),
        "proc_open" => arms(INPUT_ENVIRONMENT),
        "sem_get" | "shmop_open" => arms(ENVIRONMENT),
        "socket_create" => arms(RESOURCE),
        // NOT-A-FAILURE SENTINELS: `false`/`null` is legitimate, must stay
        // distinct from unclassified (`None`). The failure_arms.toml
        // `[[sentinel]]` set.
        "array_search" | "strpos" | "array_key_first" | "next" | "current" | "prev" | "end"
        | "reset" => Some(FailureArms::Sentinel),
        _ => None,
    }
}

/// When a higher-order builtin invokes its callback (ADR-0033 point 3). Both
/// arms join the callback's effect/throw sets into the caller's; the
/// distinction is only *when* — a `Deferred` invoker claims nothing about
/// timing, so no value-level fold is attempted through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invocation {
    /// Runs during the call (`array_map`, `usort`, …); fold may be attempted.
    Immediate,
    /// Runs at some unspecified later point (`register_shutdown_function`); no
    /// timing or value is claimed.
    Deferred,
}

/// Where a higher-order builtin draws the callback's arguments from (ADR-0033),
/// reserved for value-level folding; effects/throws joining uses only
/// [`InvocationShape::callback_param`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgSource {
    /// The callback receives the *elements* of the array at this positional index
    /// (`array_map`'s cb over param 1's elements, `array_filter`'s over param 0).
    ElementsOf(usize),
    /// The argument source is not modeled (variadic following args, an array of
    /// call args, by-ref accumulation, …). Effects still join; no fold.
    None,
}

/// How a higher-order builtin *calls* its callback (ADR-0033 point 3): the
/// positional index of the callback parameter, whether the invocation is
/// immediate or deferred, and where the callback's arguments come from. This is
/// the invocation-shape metadata that lets the effects/throws passes treat
/// `array_map($cb, $xs)` as *callback-effects ∪ own-effects* instead of an opaque
/// taint, as required by ADR-0005.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvocationShape {
    /// The positional index (0-based) of the callback argument.
    pub callback_param: usize,
    /// Immediate vs. deferred invocation.
    pub invocation: Invocation,
    /// Where the callback's arguments are drawn from (fold path only).
    pub arg_source: ArgSource,
}

/// The [`InvocationShape`] of a higher-order builtin, or `None` when not a
/// known higher-order invoker (its callback argument, if any, stays an opaque
/// taint — FP-safe). Matching is case-insensitive; rows follow ADR-0033.
///
/// Argument-order quirks make this a table rather than a rule: `array_filter`
/// is **reversed** (array first, callback at 1); `array_walk`'s callback's
/// first parameter is by-ref (modeled as `ElementsOf(0)`, by-ref handling
/// lives in the consumer); comparator-style callbacks (`usort`, `array_reduce`)
/// have non-element-shaped args, so `arg_source` is `None`.
///
/// # Immediately invoked rows (ADR-0063 P1)
///
/// A row asserts the named position is invoked *during* the call, because PHP
/// evaluates the callback before returning. `array_find`/`array_find_key`/
/// `array_any`/`array_all` (PHP 8.4) and `array_walk_recursive` (whose
/// callback sees nested *leaves*, not param 0's elements, so `arg_source` is
/// `None`) and `iterator_apply` are all immediate.
///
/// # Deliberate exclusions
///
/// A builtin taking a callable but **not** given a row contributes no callback
/// effects: `set_error_handler`/`set_exception_handler`/
/// `spl_autoload_register`/`register_tick_function`/
/// `header_register_callback`/`ob_start` store their callable for later
/// invocation, without even a `Deferred` row; `preg_replace_callback_array`'s
/// callables sit *inside* an associative array, not a positional argument; the
/// `array_u*diff`/`array_u*intersect` family's comparator(s) sit in the
/// **last** variadic position, which a fixed `callback_param` index cannot
/// express.
#[must_use]
pub fn invocation_shape(name: &str) -> Option<InvocationShape> {
    use ArgSource::{ElementsOf, None as NoSrc};
    use Invocation::{Deferred, Immediate};
    let shape = |callback_param, invocation, arg_source| {
        Some(InvocationShape { callback_param, invocation, arg_source })
    };
    match name.to_ascii_lowercase().as_str() {
        "array_map" => shape(0, Immediate, ElementsOf(1)),
        "array_filter" => shape(1, Immediate, ElementsOf(0)),
        "array_walk" => shape(1, Immediate, ElementsOf(0)),
        "usort" | "uasort" | "uksort" => shape(1, Immediate, NoSrc),
        "array_reduce" => shape(1, Immediate, NoSrc),
        "call_user_func" | "call_user_func_array" => shape(0, Immediate, NoSrc),
        "register_shutdown_function" => shape(0, Deferred, NoSrc),
        "preg_replace_callback" => shape(1, Immediate, NoSrc),
        "array_find" | "array_find_key" | "array_any" | "array_all" => {
            shape(1, Immediate, ElementsOf(0))
        }
        "array_walk_recursive" => shape(1, Immediate, NoSrc),
        "iterator_apply" => shape(1, Immediate, NoSrc),
        _ => None,
    }
}

/// The **curated return-fact refinement** of a builtin `name` (ADR-0056 §1.2):
/// a phpdoc type string (`"int<0, max>"`, `"non-empty-string"`) narrowing
/// strictly within the reflected return envelope, or `None` when no row
/// curates it (the common case).
///
/// Only a *refinement proposal*: steins-infer admits it only after confirming
/// it is an extensional subset of the reflected envelope AND the project PHP
/// minor equals [`PINNED_PHP`] (ADR-0056 §2). A stale row loses precision,
/// never manufactures a wrong premise.
///
/// Generated from `return_facts.toml`. The bool-predicate family has no rows
/// since its reflected envelope is already `bool`. Case-insensitive.
///
/// [`PINNED_PHP`]: crate::PINNED_PHP
#[must_use]
pub fn return_fact(name: &str) -> Option<&'static str> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    return_facts_generated::RETURN_FACTS
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| return_facts_generated::RETURN_FACTS[i].1)
}

/// The **kind** of a legacy PHP resource handle (ADR-0097 §2.1): the one
/// refinement beside its state. Spelled as `get_debug_type()` spells it where
/// PHP has a spelling, and as Steins' own `dir` where PHP reports a directory
/// handle as a `stream` and then refuses to `fclose()` it — the distinction the
/// closing table needs is one the runtime keeps private. Never reaches a
/// docblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    /// `resource (stream)` — `fopen`, `tmpfile`, `popen`, the socket producers,
    /// `gzopen`, `bzopen`, `socket_export_stream`.
    Stream,
    /// `resource (persistent stream)` — `pfsockopen`. `fclose()` closes the
    /// handle (probed at 8.5.10: `gettype()` reads `resource (closed)` after it)
    /// while the underlying connection lives on for the next `pfsockopen()`.
    PersistentStream,
    /// An `opendir()` handle: a `stream` to `get_debug_type()`, but one
    /// `fclose()`, `gzclose()` and `bzclose()` warn over and leave open.
    Dir,
    /// `resource (process)` — `proc_open`.
    Process,
    /// `resource (stream-context)` — the `stream_context_*` producers.
    StreamContext,
    /// `resource (stream filter)` — `stream_filter_append`/`_prepend`.
    StreamFilter,
}

impl ResourceKind {
    /// The `kind` spelling `resource_returns.toml` uses, for a diagnostic to name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ResourceKind::Stream => "stream",
            ResourceKind::PersistentStream => "persistent-stream",
            ResourceKind::Dir => "dir",
            ResourceKind::Process => "process",
            ResourceKind::StreamContext => "stream-context",
            ResourceKind::StreamFilter => "stream-filter",
        }
    }
}

/// One resource-producer row (ADR-0056 §8, ADR-0097 §2.1): what
/// [`resource_return`] answers for a builtin the pinned stubs say returns a
/// resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceReturn {
    /// Whether the stub's `@return` carries a `false` failure arm
    /// (`resource|false`) beside the resource.
    pub may_be_false: bool,
    /// The kind of handle the producer returns.
    pub kind: ResourceKind,
}

/// The resource-producer row of the builtin `name` (ADR-0056 §8): whether its
/// return carries a `false` failure arm, and the kind of handle it returns
/// (ADR-0097 §2.1). `None` for a name the pinned stubs do not say returns a
/// resource — every migrated producer included.
///
/// `resource` is the one type PHP cannot spell in a declaration, so the
/// reflected envelope anchoring every other return fact is structurally
/// unavailable; this row is condition 1 of §7's gate. steins-infer supplies
/// two more before seeding: **the tripwire** (the analyzing engine must
/// declare NO return type — PHP 8 migrated most resources to objects, and an
/// engine answering `CurlHandle|false` has disowned the row, self-switching
/// it off) and **the minor pin** ([`PINNED_PHP`]).
///
/// [`PINNED_PHP`]: crate::PINNED_PHP
#[must_use]
pub fn resource_return(name: &str) -> Option<ResourceReturn> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    resource_returns_generated::RESOURCE_RETURNS
        .binary_search_by(|(n, _, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| {
            let (_, may_be_false, kind) = resource_returns_generated::RESOURCE_RETURNS[i];
            ResourceReturn { may_be_false, kind }
        })
}

pub use resource_params_generated::ResourceParam;

/// What the builtin `name` demands at its 0-based position `index` when the
/// php-src stub at the pin says `@param resource` there — the consumer twin of
/// [`resource_return`] (ADR-0097 §2.5). `None` where the stub says anything else,
/// unions included (`resource|null`, `resource|string` are declined at mining
/// time and judged by the ordinary relation once their arms lower).
///
/// Condition 1 of the gate, exactly as for the producers: steins-infer supplies
/// the other two before a row is consumed — **the tripwire** (the analyzing
/// engine must report no declared type at the position: the day `fwrite`
/// declares `Stream $stream`, the engine speaks and the row is disowned) and
/// **the minor pin** ([`PINNED_PHP`]). Case-insensitive, leading `\` stripped.
///
/// [`PINNED_PHP`]: crate::PINNED_PHP
#[must_use]
pub fn resource_param(name: &str, index: usize) -> Option<ResourceParam> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    resource_params_generated::RESOURCE_PARAMS
        .binary_search_by(|(n, i, _)| (*n, *i).cmp(&(key.as_str(), index)))
        .ok()
        .map(|i| resource_params_generated::RESOURCE_PARAMS[i].2)
}

/// Whether `fqn` names a class PHP **migrated a resource into** (ADR-0097 §2.6):
/// a class the pinned engine declares as the return of a function whose
/// functionMap row still says `resource` — `CurlHandle`, `GdImage`,
/// `LDAP\Connection`, `PgSql\Result`, `Socket`, `finfo`, ….
///
/// The set is the extension of "a class a `@param resource` may legitimately be
/// handed": the docblock predates the migration and the value is what PHP 8
/// returns now. The contract relation keeps `Maybe` for exactly these classes
/// (ADR-0056 §8.5's channel, made finite) and answers `No` for every other
/// object — `new \stdClass()` against `@param resource` is a genuine docblock
/// violation. Derived by `cargo xtask mine-function-map --migrated` from the
/// countersign's own disagreement, off the base functionMap so it is per class
/// rather than per row; it grows with each migration and shrinks when PHPStan
/// drops the PHP that returned the resource. Never hand-listed.
///
/// Case-insensitive, leading `\` stripped — the normalization a resolved
/// `ContractTy::Class` name carries — and the whole FQN compares, so a project
/// `App\CurlHandle` is not `CurlHandle`.
#[must_use]
pub fn is_migrated_resource_class(fqn: &str) -> bool {
    let key = fqn.trim_start_matches('\\').to_ascii_lowercase();
    migrated_resource_classes_generated::MIGRATED_RESOURCE_CLASSES
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .is_ok()
}

/// The **declared return type** of a builtin `name` (ADR-0069, issues #73/#79):
/// the canonical phpdoc spelling the builtin declares (`"string"`,
/// `"string|false"`), or `None` when no row covers it — the bottom rung of the
/// return ladder, for runs where every other rung is engine-gated.
///
/// Three load-bearing properties, each enforced elsewhere: **Asserted, never
/// Verified** (seeded at the `Asserted` stratum, so a wrong row can mislead a
/// dump but never mint a finding); **any engine answer wins, per name** (fires
/// only where the sidecar-backed reflected envelope is `None`); **never an
/// existence answer** (the absence family reads the boot surface, not this
/// table).
///
/// Rows are mined from PHPStan's `resources/functionMap.php` at a pinned
/// commit (inherited from Phan; see the root `NOTICE`), countersigned arm-wise
/// against the pinned engine's own reflection. Case-insensitive, leading `\`
/// stripped. Values may use the full scalar-arm vocabulary; every value stays
/// Asserted, never a proof premise.
#[must_use]
pub fn declared_return(name: &str) -> Option<&'static str> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    declared_returns_generated::DECLARED_RETURNS
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| declared_returns_generated::DECLARED_RETURNS[i].1)
}

pub use crate::constants_generated::{ConstRow, ConstValue};

/// One **engine constant's** mined row (ADR-0094 §2, issue #598), or `None` when
/// the table has no such name.
///
/// `None` is the answer for four different things, and the caller treats them
/// alike because each of them means "Steins states no value here":
///
/// * a constant of an extension the mining build did not have;
/// * a name that is not a constant at all;
/// * a constant ADR-0094 §3 answers **by class** — `PHP_EOL`, `PHP_INT_MAX`,
///   `PHP_VERSION_ID`. Those are the resolver's own roster, and a mined row
///   would be the analysis machine's answer to a question about the deployment
///   target;
/// * a constant whose value is not a property of PHP at all — a linked library's
///   version, a signal number, a parser-generated token ordinal.
///
/// **A row never says the constant EXISTS, and never says it does not.**
/// Existence is a boot-surface fact and the absence family's business
/// (ADR-0094 §5); this table says what the value is *if* the name resolves.
/// `since` is what the value lane gates on against the project's declared
/// `PhpTarget`; `until` is RECORDED and read by nobody — a value-less row is a
/// departure the mined engines witnessed, not an absence oracle.
///
/// The key is PHP's own identity for a constant: a leading `\` is not part of
/// the name, namespace segments are case-insensitive, and the final segment is
/// not (`define('Foo', 1)` leaves `defined('FOO')` false).
#[must_use]
pub fn engine_constant(name: &str) -> Option<ConstRow> {
    let name = name.trim_start_matches('\\');
    let key = match name.rfind('\\') {
        Some(pos) => format!("{}{}", name[..=pos].to_ascii_lowercase(), &name[pos + 1..]),
        None => name.to_owned(),
    };
    crate::constants_generated::ENGINE_CONSTANTS
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| crate::constants_generated::ENGINE_CONSTANTS[i].1)
}

/// How many engine constants the table carries — for the completeness tests, which
/// would otherwise read an empty table as agreement.
#[must_use]
pub fn engine_constant_count() -> usize {
    crate::constants_generated::ENGINE_CONSTANTS.len()
}

pub use param_facts_generated::ParamFacts;

/// One builtin's per-parameter facts as the **engine's arginfo** reports them
/// (issue #382), or `None` when the mining build had no such internal function.
///
/// This is a second, independent witness, and that is its whole point.
/// [`out_params`] and [`invocation_shape`] were transcribed from php-src's stubs
/// by hand and nothing checked them; the check that was attempted could not
/// work, because [`by_value_arg`] falls back to `out_params`, so a name with no
/// row answers "by value" everywhere and a loop keyed on it skips exactly the
/// omission it is hunting. Reading arginfo instead of the stubs a second time is
/// what makes disagreement possible at all.
///
/// **A `None` is not "no parameters".** It means the mining build did not have
/// the name — an extension it was not built with, or a name that does not exist.
/// Use [`param_facts_mined`] to tell those apart: a name that was mined and
/// carries nothing answers `true` there and `None` here only if it is absent.
///
/// [`out_params`]: crate::out_params
/// [`by_value_arg`]: crate::by_value_arg
#[must_use]
pub fn param_facts(name: &str) -> Option<&'static ParamFacts> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    param_facts_generated::PARAM_FACTS
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| &param_facts_generated::PARAM_FACTS[i].1)
}

/// Whether the mining build had this internal function at all.
///
/// The negative is the useful half: a completeness test that reads an absent
/// name as agreement is the vacuity issue #382 was opened about, so every such
/// test asks this first and fails on `false` rather than passing quietly. Every
/// mined name has a row — an EMPTY row is the recorded fact "carries nothing" —
/// so this is exactly "[`param_facts`] answers".
#[must_use]
pub fn param_facts_mined(name: &str) -> bool {
    param_facts(name).is_some()
}

/// The minor at which a builtin's declared **return type** last moved across
/// the supported 8.x line, or `None` when it never did (ADR-0069 §3, A11-shaped
/// version discipline). A `Some((8, 2))` means the row is only known good at or
/// above 8.2; an undeclared target still admits it since the row is Asserted.
///
/// Deliberately **independent** of [`declared_return`]: a name can be
/// version-sensitive without an admitted row.
#[must_use]
pub fn declared_return_changed_at(name: &str) -> Option<(u16, u16)> {
    let key = name.trim_start_matches('\\').to_ascii_lowercase();
    declared_returns_generated::RETURN_VERSION_SENSITIVE
        .binary_search_by(|(n, _)| (*n).cmp(key.as_str()))
        .ok()
        .map(|i| declared_returns_generated::RETURN_VERSION_SENSITIVE[i].1)
}

/// The **declared return type** of a builtin `class::method` (ADR-0069 as
/// widened by issue #673): the canonical phpdoc spelling and whether the pinned
/// engine declares the method `static`, or `None` when no row covers the pair.
///
/// This is the function floor's method twin and carries the same three
/// load-bearing properties: **Asserted, never Verified**; **any engine answer
/// wins**; **never an existence answer**. One further property is its own —
/// an object-returning row is representable at all only under ADR-0093 §3.1,
/// which lets an object arm into the contract lane when it is sourced from a
/// declaration, and a mined declared return is one.
///
/// **Exact key, no hierarchy.** The lookup answers for the class the row is
/// keyed on and no other; walking the builtin hierarchy so that a parent's row
/// answers for a child receiver is the *consumer's* job
/// ([`builtin_class_supers`] is the walk), because it is a soundness argument
/// about return covariance (ADR-0049 A16) rather than a table property.
///
/// Rows are mined from PHPStan's `resources/functionMap.php` at a pinned commit
/// (inherited from Phan; see the root `NOTICE`) and countersigned arm-wise
/// against the pinned engine's `reflect_class`. Both halves of the key are
/// case-insensitive; a leading `\` on the class is stripped.
#[must_use]
pub fn declared_method_return(class: &str, method: &str) -> Option<(&'static str, bool)> {
    let class = class.trim_start_matches('\\');
    declared_method_returns_generated::DECLARED_METHOD_RETURNS
        .binary_search_by(|(k, _, _)| cmp_member_key(k, class, method))
        .ok()
        .map(|i| {
            let row = &declared_method_returns_generated::DECLARED_METHOD_RETURNS[i];
            (row.1, row.2)
        })
}

/// Whether a builtin `class::method` key is a **shadow**: one functionMap states
/// and the miner dropped or refused, on a class some ancestor of which carries an
/// admitted row for the same method (issue #673, review finding 2).
///
/// [`declared_method_return`] answers per key and says nothing about the walk, so
/// the consumer reading a parent's row for a child receiver needs a second
/// question: *did the source have something to say about the child, that this
/// table could not carry?* A `true` here means yes, and the walk must answer
/// nothing rather than inherit — the map's own row for the child is evidence that
/// the nearest declaration is not the ancestor's, whatever this table failed to
/// admit about it. `PDOException::getCode` is the witness: functionMap states it
/// (as `['']`, which is unparseable), `Exception::getCode` is `final` and untyped,
/// and PHP returns the string `"HY000"`.
///
/// Disjoint from [`declared_method_return`] by construction: the generator refuses
/// a key that is in both tables. Both halves of the key are case-insensitive; a
/// leading `\` on the class is stripped.
#[must_use]
pub fn declared_method_return_blocked(class: &str, method: &str) -> bool {
    let class = class.trim_start_matches('\\');
    declared_method_returns_generated::BLOCKED_METHOD_KEYS
        .binary_search_by(|k| cmp_member_key(k, class, method))
        .is_ok()
}

/// The minor at which a builtin **method's** declared return type last moved
/// across the supported 8.x line, or `None` when it never did — the A11-shaped
/// oracle of [`declared_return_changed_at`], one key grammar over.
///
/// Deliberately **independent** of [`declared_method_return`]: a key can be
/// version-sensitive without an admitted row.
#[must_use]
pub fn declared_method_return_changed_at(class: &str, method: &str) -> Option<(u16, u16)> {
    let class = class.trim_start_matches('\\');
    declared_method_returns_generated::METHOD_RETURN_VERSION_SENSITIVE
        .binary_search_by(|(k, _)| cmp_member_key(k, class, method))
        .ok()
        .map(|i| declared_method_returns_generated::METHOD_RETURN_VERSION_SENSITIVE[i].1)
}

/// Order a stored `class::method` key against a `(class, method)` pair, ASCII
/// case-insensitively — the comparator the two member tables binary-search with.
///
/// Comparing the halves in place rather than formatting a lookup key keeps the
/// accessors allocation-free on a path the return ladder takes at every method
/// call. The stored keys are lowercased whole and sorted as such, so comparing
/// each half case-insensitively and breaking the tie on `::` reproduces exactly
/// the generator's `BTreeMap` order: `::` (0x3a) sorts below every character a
/// lowercased PHP identifier can hold, so a class that is a prefix of another
/// orders first, which is what a plain byte comparison of the whole key does too.
fn cmp_member_key(key: &str, class: &str, method: &str) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let Some((kclass, kmethod)) = key.split_once("::") else {
        // A key without `::` cannot come out of the generator (it rejects one),
        // so this is unreachable; ordering it below every pair keeps the
        // comparator total rather than panicking on impossible data.
        return Ordering::Less;
    };
    match cmp_ascii_lower(kclass, class) {
        Ordering::Equal => cmp_ascii_lower(kmethod, method),
        other => other,
    }
}

/// ASCII-case-insensitive byte order over two identifiers.
fn cmp_ascii_lower(a: &str, b: &str) -> core::cmp::Ordering {
    let a = a.bytes().map(|c| c.to_ascii_lowercase());
    let b = b.bytes().map(|c| c.to_ascii_lowercase());
    a.cmp(b)
}

#[cfg(test)]
mod tests {
    use crate::{ConstValue, engine_constant, engine_constant_count, is_known_label, subsumes};

    /// The table is keyed for binary search, and a table that is not sorted
    /// answers `None` for rows it holds — the failure that looks like an absent
    /// constant rather than like a broken lookup.
    #[test]
    fn engine_constants_are_sorted_and_populated() {
        let rows = crate::constants_generated::ENGINE_CONSTANTS;
        assert!(rows.len() > 2000, "mined table looks truncated: {} rows", rows.len());
        assert_eq!(rows.len(), engine_constant_count());
        assert!(rows.windows(2).all(|w| w[0].0 < w[1].0), "ENGINE_CONSTANTS must be sorted");
    }

    /// A spec-fixed row of each value shape, and the identity rule for the key.
    #[test]
    fn engine_constant_rows_answer_by_value() {
        assert_eq!(engine_constant("SORT_REGULAR").and_then(|r| r.value), Some(ConstValue::Int(0)));
        assert_eq!(
            engine_constant("JSON_THROW_ON_ERROR").and_then(|r| r.value),
            Some(ConstValue::Int(4_194_304))
        );
        assert_eq!(engine_constant("M_PI").and_then(|r| r.value), Some(ConstValue::Float(std::f64::consts::PI)));
        assert_eq!(engine_constant("DATE_ATOM").and_then(|r| r.value), Some(ConstValue::Str("Y-m-d\\TH:i:sP")));
        // A leading `\` is not part of the name; the final segment is case-SENSITIVE.
        assert_eq!(engine_constant("\\SORT_REGULAR").and_then(|r| r.value), Some(ConstValue::Int(0)));
        assert_eq!(engine_constant("sort_regular"), None);
    }

    /// The classes ADR-0094 §3 keeps out of the mined table. Each is answered
    /// elsewhere (or not at all), and a row appearing here would be the mining
    /// machine's own build reported as a fact about the target.
    #[test]
    fn engine_constants_exclude_the_classes_adr_0094_refuses() {
        // §3 host sets, §3.1 width, §3 engine version: the resolver's roster.
        for name in ["PHP_EOL", "DIRECTORY_SEPARATOR", "PHP_OS_FAMILY", "PHP_INT_MAX", "PHP_VERSION_ID"] {
            assert_eq!(engine_constant(name), None, "{name} must not be mined");
        }
        // Build-dependent: a linked library's version, an installation path.
        for name in ["LIBXML_VERSION", "PHP_EXTENSION_DIR", "OPENSSL_VERSION_NUMBER", "E_ALL"] {
            assert_eq!(engine_constant(name), None, "{name} must not be mined");
        }
        // Whole families whose numbers are the C library's or the parser generator's.
        for name in ["SIGCHLD", "SO_REUSEPORT", "T_STRING", "POSIX_F_OK"] {
            assert_eq!(engine_constant(name), None, "{name} must not be mined");
        }
    }

    /// A row the mined engines' presence proved arrived inside the window, and one
    /// they could say nothing about. Both are load-bearing: the second is the
    /// common case, and reading it as "eternal" rather than as "unobserved" is the
    /// mistake the `None` spelling exists to prevent.
    #[test]
    fn engine_constant_rows_carry_the_range_the_engines_proved() {
        assert_eq!(engine_constant("FILTER_THROW_ON_FAILURE").and_then(|r| r.since), Some((8, 5)));
        assert_eq!(engine_constant("SORT_REGULAR").and_then(|r| r.since), None);
    }

    /// **The value-less rows** (issue #718): `until` and nothing else. The
    /// invariant is the pairing, and it holds in both directions — a name the top
    /// engine still has cannot have left, and a row that records a departure has
    /// no value to record.
    #[test]
    fn a_row_that_records_a_departure_carries_no_value() {
        let row = engine_constant("MYSQLI_SET_CHARSET_DIR").expect("a mined departure");
        assert_eq!(row.until, Some((8, 3)));
        assert_eq!(row.value, None);
        for (name, r) in crate::constants_generated::ENGINE_CONSTANTS {
            assert_eq!(
                r.until.is_some(),
                r.value.is_none(),
                "{name}: `until` and a missing value are the same fact"
            );
        }
        // …and it is not a blanket property: the ordinary row keeps its value and
        // states no departure.
        let row = engine_constant("SORT_REGULAR").expect("a mined literal");
        assert_eq!((row.until, row.value), (None, Some(ConstValue::Int(0))));
    }

    #[test]
    fn return_facts_r3_r4_rows() {
        assert_eq!(super::return_fact("is_int"), None);
        assert_eq!(super::return_fact("some_unknown_fn"), None);
        for name in ["count", "sizeof", "strlen", "mb_strlen", "substr_count", "func_num_args", "array_push", "array_unshift"] {
            assert_eq!(super::return_fact(name), Some("int<0, max>"), "{name} must curate int<0, max>");
        }
        for name in ["sha1", "md5", "uniqid", "get_debug_type", "spl_object_hash"] {
            assert_eq!(super::return_fact(name), Some("non-falsy-string"), "{name} must curate non-falsy-string");
        }
        for name in
            ["abs", "bin2hex", "trim", "strtoupper", "preg_match_all", "str_word_count", "sha1_file", "dirname"]
        {
            assert_eq!(super::return_fact(name), None, "{name} is a refused row — no curated fact");
        }
        assert_eq!(super::return_fact("COUNT"), Some("int<0, max>"));
        assert_eq!(super::return_fact("\\sha1"), Some("non-falsy-string"));
        let t = super::return_facts_generated::RETURN_FACTS;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "RETURN_FACTS must be strictly sorted by key");
    }

    #[test]
    fn return_facts_dr4_refined_string_rows() {
        // Two `non-falsy-string` rows that passed the three-leg probe gate at PHP
        // 8.5.8, each with a single `string` reflected envelope.
        //
        // `spl_object_hash` — a fixed 32-character lowercase hex digest
        // (5000-object sweep: none falsy). Its `object` parameter makes the
        // bin2hex empty-in/empty-out trap structurally unreachable.
        assert_eq!(super::return_fact("spl_object_hash"), Some("non-falsy-string"));
        // `get_debug_type` — every return is a type keyword (>= 3 chars) or a
        // class/enum name; PHP's label grammar forbids a leading digit, so no
        // class can be named "0".
        assert_eq!(super::return_fact("get_debug_type"), Some("non-falsy-string"));
        // Both honour the shared lookup contract.
        assert_eq!(super::return_fact("SPL_OBJECT_HASH"), Some("non-falsy-string"));
        assert_eq!(super::return_fact("\\get_debug_type"), Some("non-falsy-string"));
    }

    #[test]
    fn return_facts_dirname_stays_refused() {
        // Probes refute `dirname(): non-falsy-string` twice: (a) NOT non-falsy —
        // `dirname("0/x") === "0"`, a FALSY string; (b) NOT non-empty either —
        // `dirname("") === ""`, the bin2hex empty-in/empty-out shape. Neither
        // refinement holds for all arguments, so the reflected `string` envelope
        // stands alone.
        assert_eq!(super::return_fact("dirname"), None);
        assert_eq!(super::return_fact("DIRNAME"), None);
        assert_eq!(super::return_fact("\\dirname"), None);
    }

    #[test]
    fn resource_returns_carry_the_stub_reading_and_the_kind() {
        use super::{ResourceKind, ResourceReturn};
        let row = |may_be_false, kind| Some(ResourceReturn { may_be_false, kind });
        assert_eq!(super::resource_return("fopen"), row(true, ResourceKind::Stream));
        assert_eq!(super::resource_return("tmpfile"), row(true, ResourceKind::Stream));
        assert_eq!(super::resource_return("opendir"), row(true, ResourceKind::Dir));
        assert_eq!(super::resource_return("proc_open"), row(true, ResourceKind::Process));
        assert_eq!(super::resource_return("pfsockopen"), row(true, ResourceKind::PersistentStream));
        assert_eq!(
            super::resource_return("stream_filter_append"),
            row(true, ResourceKind::StreamFilter),
        );
        assert_eq!(
            super::resource_return("stream_context_create"),
            row(false, ResourceKind::StreamContext),
        );
        assert_eq!(
            super::resource_return("stream_context_get_default"),
            row(false, ResourceKind::StreamContext),
        );
        assert_eq!(
            super::resource_return("stream_context_set_default"),
            row(false, ResourceKind::StreamContext),
        );
        for migrated in ["curl_init", "imagecreate", "finfo_open", "ldap_connect", "odbc_connect"] {
            assert_eq!(
                super::resource_return(migrated),
                None,
                "{migrated} returns an object on PHP 8 — it must not be a resource row",
            );
        }
        assert_eq!(super::resource_return("stream_socket_pair"), None);
        assert_eq!(super::resource_return("get_resources"), None);
        assert_eq!(super::resource_return("FOPEN"), row(true, ResourceKind::Stream));
        assert_eq!(super::resource_return("\\fopen"), row(true, ResourceKind::Stream));
        let t = super::resource_returns_generated::RESOURCE_RETURNS;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "RESOURCE_RETURNS must be sorted by key");
        assert!(!t.is_empty(), "the table is the whole point; an empty one is a generation bug");
    }

    #[test]
    fn resource_params_carry_the_stub_reading_and_the_probed_bits() {
        let fwrite = super::resource_param("fwrite", 0).expect("fwrite's $stream is a row");
        assert_eq!(fwrite.name, "stream");
        assert!(!fwrite.accepts_closed);
        assert!(!fwrite.closes);
        assert_eq!(fwrite.kind, Some("stream"));
        // The second position of `fwrite` is a native `string`, not a resource.
        assert_eq!(super::resource_param("fwrite", 1), None);
        // A probed closer, and a probed any-state position.
        assert!(super::resource_param("fclose", 0).expect("row").closes);
        assert!(super::resource_param("get_resource_id", 0).expect("row").accepts_closed);
        assert_eq!(super::resource_param("proc_close", 0).expect("row").kind, Some("process"));
        // A position further along than the first.
        assert_eq!(super::resource_param("hash_update_stream", 1).expect("row").name, "stream");
        assert_eq!(super::resource_param("hash_update_stream", 0), None);
        // Unions are declined at mining time: `resource|null`, `resource|string|null`.
        assert_eq!(super::resource_param("closedir", 0), None);
        assert_eq!(super::resource_param("imagepng", 1), None);
        assert_eq!(super::resource_param("fopen", 3), None);
        // Migrated families never had a resource position to begin with.
        assert_eq!(super::resource_param("curl_setopt", 0), None);
        assert_eq!(super::resource_param("imagedestroy", 0), None);
        // The shared lookup contract.
        assert_eq!(super::resource_param("FWRITE", 0).map(|r| r.name), Some("stream"));
        assert_eq!(super::resource_param("\\fwrite", 0).map(|r| r.name), Some("stream"));
        let t = super::resource_params_generated::RESOURCE_PARAMS;
        assert!(
            t.windows(2).all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1)),
            "RESOURCE_PARAMS must be sorted by (function, index)"
        );
        assert!(t.iter().all(|(_, _, r)| r.kind.is_none_or(|k| ["stream", "dir", "process", "stream-context", "stream-filter"].contains(&k))));
        assert!(t.len() >= 90, "the table is the whole point; {} rows is a generation bug", t.len());
    }

    /// The migrated-class table (ADR-0097 §2.6) is the OTHER half of the resource
    /// rows above: the very names `resource_return` refuses because the engine
    /// declares a class are the names whose class this table holds. It compares
    /// whole FQNs, so a project class that borrows a migrated name in its own
    /// namespace is not the migrated one.
    #[test]
    fn the_migrated_class_table_names_php_8s_handle_classes_and_nothing_else() {
        for class in ["CurlHandle", "curlhandle", "\\CurlHandle", "GdImage", "\\GdImage", "finfo", "LDAP\\Result", "\\ldap\\result", "PgSql\\Connection", "Socket", "XMLParser"] {
            assert!(super::is_migrated_resource_class(class), "{class} replaced a resource on PHP 8");
        }
        for class in ["stdClass", "stdclass", "App\\CurlHandle", "Curl", "CurlHandle\\Sub", "SplFileObject", "mysqli", ""] {
            assert!(!super::is_migrated_resource_class(class), "{class} never replaced a resource");
        }
        let t = super::migrated_resource_classes_generated::MIGRATED_RESOURCE_CLASSES;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "MIGRATED_RESOURCE_CLASSES must be sorted by key");
        assert!(!t.is_empty(), "the table is the whole point; an empty one is a generation bug");
        for &(key, name) in t {
            assert_eq!(key, name.to_ascii_lowercase(), "the key is the casing, lowercased");
            assert!(!name.starts_with('\\'), "`{name}`: the engine spells no leading backslash");
        }
    }

    /// Spellings treated as single-base envelopes when partitioning generated rows.
    const ENVELOPE_SPELLINGS: &[&str] = &[
        "bool",
        "int",
        "float",
        "string",
        "bool|null",
        "int|null",
        "float|null",
        "string|null",
    ];

    /// **The lower minors' veto** (issue #714). A row the top engine countersigns
    /// and a SUPPORTED minor contradicts is false on that minor, so it is refused.
    /// These five are what the 8.2.33 / 8.3.33 / 8.4.25 / 8.5.10 run caught, all of
    /// one shape: the map says `bool` (or `array`) where 8.2 declares `?bool` (or
    /// `?array`), and a row that drops the engine's null arm is exactly what the
    /// arm-wise countersign exists to refuse (ADR-0069 §3).
    ///
    /// Delete the veto pass in `mine-function-map` and every one of these comes
    /// back at the next mining run, carrying a claim no 8.2 target may premise.
    #[test]
    fn a_row_a_lower_minor_contradicts_is_not_in_the_table() {
        assert_eq!(super::declared_return("datefmt_set_timezone"), None);
        for key in [
            "IntlBreakIterator::setText",
            "IntlDateFormatter::setTimezone",
            "IntlRuleBasedBreakIterator::setText",
            "ReflectionClass::getStaticProperties",
        ] {
            let (class, method) = key.split_once("::").expect("a method key");
            assert_eq!(super::declared_method_return(class, method), None, "{key}");
        }
        // …and the veto is not a blanket refusal of the families it touched: the
        // same classes keep every row the lower minors agree with.
        assert_eq!(
            super::declared_method_return("IntlDateFormatter", "setPattern"),
            Some(("bool", false))
        );
    }

    #[test]
    fn declared_return_rows_and_their_shape() {
        assert_eq!(super::declared_return("str_repeat"), Some("string"));
        assert_eq!(super::declared_return("str_pad"), Some("string"));
        assert_eq!(super::declared_return("array_key_exists"), Some("bool"));
        assert_eq!(super::declared_return("acos"), Some("float"));
        assert_eq!(super::declared_return("curl_multi_getcontent"), Some("string|null"));
        // Rows may preserve functionMap types richer than a base envelope.
        assert_eq!(super::declared_return("strstr"), Some("string|false"));
        assert_eq!(super::declared_return("strrchr"), Some("string|false"));
        assert_eq!(super::declared_return("file_get_contents"), Some("string|false"));
        assert_eq!(super::declared_return("array_search"), Some("int|string|false"));
        assert_eq!(super::declared_return("preg_match"), Some("0|1|false"));
        assert_eq!(super::declared_return("ctype_alpha"), Some("bool"));
        // A row the pinned phpstan map states wrongly and the miner corrects at the source
        // (`SOURCE_CORRECTIONS` in `xtask/src/mine_function_map.rs`): the float attributes
        // (`ROUNDING_INCREMENT`) come back as a float on 7.4, 8.4 and 8.5. A reader that takes a
        // declared return as proof of "no float" (ADR-0101 §3.8) must not read it as `int|false`.
        assert_eq!(super::declared_return("numfmt_get_attribute"), Some("int|float|false"));
        // Scalar refinement reflection cannot state.
        assert_eq!(super::declared_return("mb_strtoupper"), Some("uppercase-string"));
        // ADR-0071 permits a bare array, list, keyed map, and full shape.
        assert_eq!(super::declared_return("array_merge"), Some("array"));
        assert_eq!(super::declared_return("str_split"), Some("list<string>"));
        assert_eq!(super::declared_return("array_count_values"), Some("array<int<1, max>>"));
        assert_eq!(
            super::declared_return("imagecolorsforindex"),
            Some("array{alpha: int<0, 127>, blue: int<0, 255>, green: int<0, 255>, red: int<0, 255>}")
        );
        assert_eq!(super::declared_return("scandir"), Some("false|list<string>"));
        // Class rows keep functionMap's own casing (`ContractTy::Class` case-folds).
        assert_eq!(super::declared_return("gmp_init"), Some("GMP"));
        assert_eq!(super::declared_return("date_diff"), Some("DateInterval"));
        assert_eq!(super::declared_return("hash_init"), Some("HashContext"));
        assert_eq!(super::declared_return("collator_create"), Some("?Collator"));
        assert_eq!(super::declared_return("simplexml_load_string"), Some("SimpleXMLElement|false"));
        // A PECL extension's rows need an engine that loads it: the 8.6 engine the pin was
        // mined with loads no `ast`, so `ast\parse_code` is no row (issue #1153).
        assert_eq!(super::declared_return("ast\\parse_code"), None);
        assert_eq!(super::declared_return("curl_init"), Some("__benevolent<CurlHandle|false>"));
        assert_eq!(super::declared_return("STRSTR"), Some("string|false"));
        assert_eq!(super::declared_return("\\str_repeat"), Some("string"));
        assert_eq!(super::declared_return("some_unknown_fn"), None);

        let t = super::declared_returns_generated::DECLARED_RETURNS;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "DECLARED_RETURNS must be strictly sorted by key");
        for (name, ty) in t {
            assert!(!ty.is_empty(), "{name} carries an empty spelling");
        }
        let rich = t.iter().filter(|(_, ty)| !ENVELOPE_SPELLINGS.contains(ty)).count();
        // 28 fewer than at the 8.5 pin: the `ast\*` and `gnupg_*` rows, whose PECL
        // extensions the 8.6 engine does not load (issue #1153).
        assert_eq!(t.len(), 1682, "admitted rows at this pin");
        assert_eq!(t.len() - rich, 906, "the #73 envelope population must be preserved exactly");
        assert_eq!(rich, 776, "the #79, ADR-0071, object-slice and class-string (#236) rich admissions");
    }

    #[test]
    fn declared_return_excludes_what_the_engine_disowns() {
        // ADR-0069 §3 reflection cross-check: functionMap says `string`, the
        // engine says `void`/`?string`/`int`.
        for name in ["sodium_add", "sodium_increment", "xml_error_string", "pg_port", "imageinterlace"] {
            assert_eq!(super::declared_return(name), None, "{name} must stay excluded");
        }
        for name in ["intlcal_get", "socket_cmsg_space", "ldap_compare", "pg_last_notice"] {
            assert_eq!(super::declared_return(name), None, "{name}: the row drops an engine arm");
        }
        for name in ["imageloadfont", "pow", "rewinddir", "substr_compare", "fpassthru"] {
            assert_eq!(super::declared_return(name), None, "{name}: an #79 candidate the engine disowns");
        }
        for name in [
            "ftp_raw",
            "mysqli_fetch_row",
            "locale_get_keywords",
            "odbc_data_source",
            "str_word_count",
            "fscanf",
            "ob_list_handlers",
            "socket_addrinfo_lookup",
        ] {
            assert_eq!(super::declared_return(name), None, "{name}: an ADR-0071 candidate the engine disowns");
        }
        for name in [
            "stream_bucket_make_writeable",
            "intlcal_create_instance",
            "intltz_create_time_zone",
            "msgfmt_create",
            "numfmt_create",
            "tidy_get_root",
            "tidy_get_body",
            "datefmt_create",
            "dom_import_simplexml",
            "xmlwriter_open_uri",
            "mysqli_get_charset",
        ] {
            assert_eq!(super::declared_return(name), None, "{name}: a class candidate the engine disowns");
        }
        for name in ["json_last_error", "session_status"] {
            assert_eq!(super::declared_return(name), None, "{name}: constants are not class names");
        }
        for name in ["base64_decode", "phpversion", "getenv"] {
            assert_eq!(super::declared_return(name), None, "{name} has disagreeing alternates");
        }
    }

    #[test]
    fn declared_return_version_sensitivity_is_recorded() {
        assert_eq!(super::declared_return_changed_at("str_split"), Some((8, 2)));
        assert_eq!(super::declared_return_changed_at("gc_status"), Some((8, 3)));
        assert_eq!(super::declared_return_changed_at("session_get_cookie_params"), Some((8, 5)));
        // #1221: the 8.6 `crypto` keys are declared optional instead, so a target below 8.6
        // keeps the row and its true offset findings.
        assert_eq!(super::declared_return_changed_at("stream_get_meta_data"), None);
        let shape = super::declared_return("stream_get_meta_data").expect("the row is mined");
        for key in ["session_reused?: bool", "early_data?: 'accepted'|'not_sent'|'rejected'"] {
            assert!(shape.contains(key), "`{key}` missing from {shape}");
        }
        assert_eq!(super::declared_return_changed_at("STR_SPLIT"), Some((8, 2)));
        assert_eq!(super::declared_return_changed_at("str_repeat"), None);
        assert_eq!(super::declared_return_changed_at("some_unknown_fn"), None);
        let t = super::declared_returns_generated::RETURN_VERSION_SENSITIVE;
        assert!(!t.is_empty(), "the change oracle must not be silently empty");
        assert!(
            t.windows(2).all(|w| w[0].0 < w[1].0),
            "RETURN_VERSION_SENSITIVE must be strictly sorted by key"
        );
        // ADR-0071's array widening now makes these tables INTERSECT; the
        // end-to-end fixture lives in steins-infer's `declared_return_floor.rs`.
        for (name, _) in t {
            assert!(
                super::declared_return(name).is_some(),
                "{name}: a version-sensitive name must carry a row for the gate to decide"
            );
        }
    }

    /// The rows ADR-0007's checked/unchecked split rests on: the throw lane
    /// walks this hierarchy to decide `Error` and `LogicException` membership.
    #[test]
    fn builtin_class_supers_carries_the_throw_families() {
        use super::builtin_class_supers as s;
        assert_eq!(s("Error"), Some(vec!["Throwable"]));
        assert_eq!(s("LogicException"), Some(vec!["Exception"]));
        assert_eq!(s("JsonException"), Some(vec!["Exception"]));
        assert_eq!(s("ErrorException"), Some(vec!["Exception"]));
        assert_eq!(s("InvalidArgumentException"), Some(vec!["LogicException"]));
        assert_eq!(s("OutOfRangeException"), Some(vec!["LogicException"]));
        assert_eq!(s("OutOfBoundsException"), Some(vec!["RuntimeException"]));
        assert_eq!(s("DivisionByZeroError"), Some(vec!["ArithmeticError"]));
        assert_eq!(s("ArithmeticError"), Some(vec!["Error"]));
        assert_eq!(s("UnhandledMatchError"), Some(vec!["Error"]));
        assert_eq!(s("ArgumentCountError"), Some(vec!["TypeError"]));
        assert_eq!(s("PDOException"), Some(vec!["RuntimeException"]));
        // Leading backslash tolerated; case-insensitive.
        assert_eq!(s("\\runtimeexception"), Some(vec!["Exception"]));
        assert_eq!(s("App\\Exception"), None);
    }

    #[test]
    fn builtin_throws_curated() {
        assert_eq!(
            super::builtin_throws("intdiv"),
            Some(&["DivisionByZeroError", "ArithmeticError"][..])
        );
        assert_eq!(super::builtin_throws("preg_match"), Some(&["ValueError"][..]));
        assert_eq!(super::builtin_throws("random_int"), Some(&["ValueError"][..]));
        assert_eq!(super::builtin_throws("HASH"), Some(&["ValueError"][..]));
        assert_eq!(super::builtin_throws("json_decode_throwing"), Some(&["JsonException"][..]));
        assert_eq!(super::builtin_throws("strlen"), None);
    }

    #[test]
    fn constructor_throw_rows_cover_the_connection_the_stores_and_every_throwable() {
        use super::method_throws as t;
        assert_eq!(t("PDO", "__construct"), Some(&["PDOException"][..]));
        assert_eq!(t("pdo", "__CONSTRUCT"), Some(&["PDOException"][..]));
        assert_eq!(t("SplFixedArray", "__construct"), Some(&["ValueError"][..]));
        assert_eq!(t("ArrayIterator", "__construct"), Some(&["InvalidArgumentException"][..]));
        assert_eq!(t("FiberError", "__construct"), Some(&["Error"][..]));
        let throwless = ["stdClass", "SplObjectStorage", "WeakMap", "Exception", "ErrorException"];
        for class in throwless {
            assert_eq!(t(class, "__construct"), Some(&[][..]), "{class}");
        }
        // Argument-conditional and version-split: deliberately uncatalogued.
        let unknown = ["DateTime", "DateTimeImmutable", "DateInterval", "SplFileObject", "App\\E"];
        for class in unknown {
            assert_eq!(t(class, "__construct"), None, "{class}");
        }
        // A constructor row says nothing about the class's other methods.
        assert_eq!(t("PDO", "query"), None);
        // The mined hierarchy places `PDOException` under `RuntimeException`, so the
        // `PDO` row's throw is checked (#852 retired the frozen projection).
        assert_eq!(super::builtin_class_supers("PDOException"), Some(vec!["RuntimeException"]));
    }

    /// Issue #871: a namespaced engine `Throwable` is rowed as the global ones are.
    #[test]
    fn a_namespaced_engine_throwable_is_rowed_like_a_global_one() {
        for class in ["Random\\RandomException", "Random\\BrokenRandomEngineError"] {
            assert_eq!(super::method_throws(class, "__construct"), Some(&[][..]), "{class}");
        }
        // The constructors that are not `Exception`'s or `Error`'s own check an argument's
        // value, and raise: `new InvalidUrlException('x', [1])` is a `ValueError`.
        for class in ["Uri\\WhatWg\\InvalidUrlException", "SoapFault"] {
            let row = super::method_throws(class, "__construct");
            assert_eq!(row, Some(&["ValueError"][..]), "{class}");
        }
        for class in [
            "Random\\RandomException",
            "Random\\BrokenRandomEngineError",
            "Uri\\WhatWg\\InvalidUrlException",
        ] {
            let ctor = crate::method_effect_labels(class, "__construct");
            assert_eq!(ctor, Some(&[][..]), "{class}");
            let get = crate::method_effect_labels(class, "getMessage");
            assert_eq!(get, Some(&[][..]), "{class}");
            let code = crate::final_method_effect_labels(class, "getCode");
            assert_eq!(code, Some(&[][..]), "{class}");
        }
        // The class is the engine's by its FQN: a user namespace's twin is not.
        let twin = "App\\Random\\RandomException";
        assert_eq!(super::method_throws(twin, "__construct"), None);
        assert_eq!(crate::method_effect_labels(twin, "__construct"), None);
        // A namespaced engine class with no row stays blind, as a global one does.
        assert_eq!(crate::method_effect_labels("Random\\Randomizer", "getInt"), None);
        assert_eq!(crate::method_effect_labels("Dom\\Element", "__construct"), None);
    }

    /// Issue #871: the hierarchy is the pinned release's, so a row is a class the tag
    /// declares. `php-8.5.11` declared none of the first six and `php-8.6.0` declares
    /// them all, so the re-pin (issue #1153) made them rows; a name no stub declares
    /// stays none.
    #[test]
    fn a_row_is_a_class_the_tag_declares() {
        for class in [
            "Io\\Poll\\PollException",
            "\\io\\ioexception",
            "StreamException",
            "Uri\\Rfc3986\\UriBuilder",
            "Openssl\\OpensslException",
            "SortDirection",
        ] {
            assert!(super::builtin_class_display(class).is_some(), "{class}");
        }
        for class in ["Io\\Poll\\Selector", "StreamExceptionInterface"] {
            assert_eq!(super::builtin_class_display(class), None, "{class}");
            assert_eq!(super::builtin_class_supers(class), None, "{class}");
        }
        // Declared by the release, whatever extensions a build has loaded.
        for class in ["EnchantBroker", "com_exception", "SNMPException", "Pdo\\Firebird"] {
            assert!(super::builtin_class_display(class).is_some(), "{class}");
        }
    }

    /// Issue #871's converse: every namespaced class a PHP 8.6.0 build declares
    /// from php-src (`get_declared_classes()` and its siblings, each one
    /// `ReflectionClass::isInternal()` and named as listed; `ast\*` and
    /// `Brotli\*` are PECL, and `Dom\DOMException` is an alias of the global
    /// class) is a hierarchy row under its FQN. The live half, that each row
    /// resolves, is `steins-infer`'s `engine_hierarchy_keys`.
    #[test]
    fn every_namespaced_class_php_src_declares_is_keyed_by_fqn() {
        const NAMESPACED: &[&str] = &[
            "BcMath\\Number", "Dba\\Connection", "Dom\\AdjacentPosition", "Dom\\Attr",
            "Dom\\CDATASection", "Dom\\CharacterData", "Dom\\ChildNode", "Dom\\Comment",
            "Dom\\Document", "Dom\\DocumentFragment", "Dom\\DocumentType",
            "Dom\\DtdNamedNodeMap", "Dom\\Element", "Dom\\Entity", "Dom\\EntityReference",
            "Dom\\HTMLCollection", "Dom\\HTMLDocument", "Dom\\HTMLElement",
            "Dom\\Implementation", "Dom\\NamedNodeMap", "Dom\\NamespaceInfo", "Dom\\Node",
            "Dom\\NodeList", "Dom\\Notation", "Dom\\ParentNode", "Dom\\ProcessingInstruction",
            "Dom\\Text", "Dom\\TokenList", "Dom\\XMLDocument", "Dom\\XPath", "FFI\\CData",
            "FFI\\CType", "FFI\\Exception", "FFI\\ParserException", "FTP\\Connection",
            "Filter\\FilterException", "Filter\\FilterFailedException", "LDAP\\Connection",
            "Io\\IoException", "Io\\Poll\\Backend", "Io\\Poll\\BackendUnavailableException",
            "Io\\Poll\\Context", "Io\\Poll\\Event",
            "Io\\Poll\\FailedContextInitializationException",
            "Io\\Poll\\FailedHandleAddException", "Io\\Poll\\FailedPollOperationException",
            "Io\\Poll\\FailedPollWaitException", "Io\\Poll\\FailedWatcherModificationException",
            "Io\\Poll\\Handle", "Io\\Poll\\HandleAlreadyWatchedException",
            "Io\\Poll\\InactiveWatcherException", "Io\\Poll\\InvalidHandleException",
            "Io\\Poll\\PollException", "Io\\Poll\\Watcher",
            "LDAP\\Result", "LDAP\\ResultEntry", "Odbc\\Connection", "Odbc\\Result",
            "Openssl\\OpensslException", "Openssl\\Psk", "Openssl\\Session",
            "Pcntl\\QosClass", "Pdo\\Dblib", "Pdo\\Mysql", "Pdo\\Odbc", "Pdo\\Pgsql",
            "Pdo\\Sqlite", "PgSql\\Connection", "PgSql\\Lob", "PgSql\\Result",
            "Random\\BrokenRandomEngineError", "Random\\CryptoSafeEngine", "Random\\Engine",
            "Random\\Engine\\Mt19937", "Random\\Engine\\PcgOneseq128XslRr64",
            "Random\\Engine\\Secure", "Random\\Engine\\Xoshiro256StarStar",
            "Random\\IntervalBoundary", "Random\\RandomError", "Random\\RandomException",
            "Random\\Randomizer", "Snmp\\Mib", "Snmp\\OidOutput", "Snmp\\Output",
            "Snmp\\StringOutput", "Soap\\Sdl", "Soap\\Url", "Time\\Duration",
            "Time\\TimeException", "Uri\\InvalidUriException", "Uri\\Rfc3986\\Uri",
            "Uri\\Rfc3986\\UriBuilder", "Uri\\Rfc3986\\UriHostType", "Uri\\Rfc3986\\UriType",
            "Uri\\UriComparisonMode", "Uri\\UriError", "Uri\\UriException",
            "Uri\\WhatWg\\InvalidUrlException", "Uri\\WhatWg\\Url", "Uri\\WhatWg\\UrlBuilder",
            "Uri\\WhatWg\\UrlHostType", "Uri\\WhatWg\\UrlPercentEncodingMode",
            "Uri\\WhatWg\\UrlValidationError", "Uri\\WhatWg\\UrlValidationErrorType",
        ];
        for class in NAMESPACED {
            let key = class.to_ascii_lowercase();
            assert_eq!(super::builtin_class_display(&key), Some(*class), "{class}");
        }
        // Not a row of its own: the second name is the global class's (it answers that
        // class's casing, not a `Dom\DOMException` of its own), and PECL is not php-src.
        assert_eq!(super::builtin_class_display("dom\\domexception"), Some("DOMException"));
        assert_eq!(super::builtin_class_display("ast\\node"), None);
    }

    /// Issue #917: php-src's one class-level `@alias` is a second name of the same
    /// class, and the lookups answer through it rather than as an unknown external.
    #[test]
    fn a_stub_alias_is_the_same_class() {
        use super::{builtin_class_alias as alias, builtin_class_supers as supers};
        assert_eq!(alias("Dom\\DOMException"), Some("DOMException"));
        assert_eq!(alias("\\dom\\domexception"), Some("DOMException"));
        // The declared name is not its own alias, nor is any other class.
        assert_eq!(alias("DOMException"), None);
        assert_eq!(alias("Dom\\Element"), None);
        assert_eq!(alias("Exception"), None);
        assert_eq!(supers("Dom\\DOMException"), supers("DOMException"));
        assert_eq!(supers("Dom\\DOMException"), Some(vec!["Exception"]));
        assert_eq!(
            super::builtin_class_display("\\DOM\\domexception"),
            super::builtin_class_display("domexception")
        );
    }

    /// The alias table is sorted for its binary search, and a second name is no row of
    /// the tables it answers through: the pair would have two identities.
    #[test]
    fn the_alias_table_is_sorted_and_names_declared_classes() {
        let t = super::class_aliases_generated::CLASS_ALIASES;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "CLASS_ALIASES must be strictly sorted");
        for &(second, declared) in t {
            assert_eq!(second, second.to_ascii_lowercase(), "key must be lowercase");
            let declared_key = declared.to_ascii_lowercase();
            assert!(
                super::hierarchy_generated::HIERARCHY.iter().any(|(k, _)| *k == declared_key)
                    || super::display_names_generated::DISPLAY_NAMES
                        .iter()
                        .any(|(k, _)| *k == declared_key),
                "`{second}` names `{declared}`, which is no declared class"
            );
            assert!(
                !super::display_names_generated::DISPLAY_NAMES.iter().any(|(k, _)| *k == second),
                "`{second}` is both a second name and a declared class"
            );
        }
    }

    #[test]
    fn builtin_class_supers_tree() {
        use super::builtin_class_supers as s;
        assert_eq!(s("Throwable"), Some(vec!["Stringable"]));
        assert_eq!(s("UnitEnum"), Some(vec![]));
        assert_eq!(s("Stringable"), Some(vec![]));
        assert_eq!(s("BackedEnum"), Some(vec!["UnitEnum"]));
        assert_eq!(s("Exception"), Some(vec!["Throwable"]));
        assert_eq!(s("RuntimeException"), Some(vec!["Exception"]));
        assert_eq!(s("TypeError"), Some(vec!["Error"]));
        assert_eq!(s("\\backedenum"), Some(vec!["UnitEnum"]));
        assert_eq!(s("MyCustomThing"), None);
        assert_eq!(s("App\\Suit"), None);
    }

    /// `since` is presence across the window's tags (issue #1162): a class 8.6 added,
    /// one 8.5 added, an enum 8.5 added, and classes every window minor declares.
    #[test]
    fn builtin_class_since_names_the_first_window_minor_that_declares_a_class() {
        use super::builtin_class_since as since;
        assert_eq!(since("Io\\IoException"), Some((8, 6)));
        assert_eq!(since("\\io\\poll\\pollexception"), Some((8, 6)));
        assert_eq!(since("NoDiscard"), Some((8, 5)));
        assert_eq!(since("Uri\\UriComparisonMode"), Some((8, 5)));
        assert_eq!(since("Exception"), None);
        assert_eq!(since("Dom\\HTMLDocument"), None, "8.4 added it, the window's floor");
        assert_eq!(since("Dom\\DOMException"), None, "a second name answers as its class");
        assert_eq!(since("MyCustomThing"), None);
        let rows = super::class_since_generated::CLASS_SINCE;
        assert!(rows.windows(2).all(|w| w[0].0 < w[1].0), "CLASS_SINCE must be strictly sorted");
        for &(key, minor) in rows {
            assert!(super::builtin_class_display(key).is_some(), "`{key}` is no hierarchy row");
            assert!(crate::WINDOW_FLOOR_PHP < minor && minor <= crate::PINNED_PHP, "`{key}`: {minor:?}");
        }
    }

    /// The window's one range test (issue #1160): the floor must be a window minor, a
    /// ceiling above the pin is clamped to it (D1), and a runtime is a one-minor range.
    #[test]
    fn a_range_is_inside_the_window_when_its_floor_is_a_window_minor() {
        use crate::in_verified_window as w;
        assert!(w((8, 4), Some((8, 4))));
        assert!(w((8, 5), Some((8, 5))));
        assert!(w((8, 6), Some((8, 6))));
        assert!(w((8, 5), Some((8, u16::MAX))), "`^8.5` reads as 8.5 to 8.6");
        assert!(w((8, 4), None), "`>=8.4` reads as 8.4 to 8.6");
        assert!(w((8, 4), Some((8, 5))));
        assert!(!w((8, 3), Some((8, 3))), "below the floor");
        assert!(!w((8, 1), Some((8, u16::MAX))), "`^8.1` stays skewed until a lower floor (D3)");
        assert!(!w((8, 7), Some((8, 7))), "above the pin: no table read it");
        assert!(!w((8, 7), None));
        assert!(!w((9, 0), Some((9, 0))));
    }

    #[test]
    fn builtin_class_supers_from_mined_hierarchy() {
        use super::builtin_class_supers as s;
        assert_eq!(
            s("ArrayObject"),
            Some(vec!["IteratorAggregate", "ArrayAccess", "Serializable", "Countable"])
        );
        assert_eq!(s("IteratorAggregate"), Some(vec!["Traversable"]));
        assert_eq!(s("FFI\\Exception"), Some(vec!["Error"]));
        // A relative parent resolves in the declaring namespace.
        assert_eq!(s("\\FFI\\ParserException"), Some(vec!["FFI\\Exception"]));
        // Builtin enums are deliberately ABSENT: incomplete implicit-interface /
        // backing data → Unknown, never a spurious No.
        assert_eq!(s("RoundingMode"), None);
        assert_eq!(s("Random\\IntervalBoundary"), None);
    }

    /// Issue #871: every class is keyed by its FQN. The miner once read only a
    /// `namespace X {` with its brace on the same line, so `random.stub.php` and
    /// `php_dom.stub.php` put their classes in the global namespace: `Random\RandomException`
    /// was `randomexception` and `Dom\Text` was `text`.
    #[test]
    fn namespaced_classes_are_keyed_by_fqn() {
        use super::builtin_class_supers as s;
        assert_eq!(s("Random\\RandomException"), Some(vec!["Exception"]));
        assert_eq!(s("Random\\BrokenRandomEngineError"), Some(vec!["Random\\RandomError"]));
        assert_eq!(s("Random\\RandomError"), Some(vec!["Error"]));
        assert_eq!(s("Random\\CryptoSafeEngine"), Some(vec!["Random\\Engine"]));
        assert_eq!(s("Random\\Engine\\Secure"), Some(vec!["Random\\CryptoSafeEngine"]));
        assert_eq!(
            s("Uri\\WhatWg\\InvalidUrlException"),
            Some(vec!["Uri\\InvalidUriException"])
        );
        assert_eq!(s("Dom\\Text"), Some(vec!["Dom\\CharacterData"]));
        assert_eq!(
            s("Dom\\Element"),
            Some(vec!["Dom\\Node", "Dom\\ParentNode", "Dom\\ChildNode"])
        );
        assert_eq!(s("BcMath\\Number"), Some(vec!["Stringable"]));
        // The bare spellings the miner used to emit name no engine class.
        let stale = ["randomexception", "randomerror", "engine", "secure", "text", "node"];
        for stale in stale {
            assert_eq!(s(stale), None, "`{stale}` is no global engine class");
            assert_eq!(super::builtin_class_display(stale), None, "`{stale}`");
        }
        // A relative parent that the miner once left bare: `FFI\ParserException` is an
        // `Error` (through `FFI\Exception`), not an `Exception`, and
        // `Filter\FilterFailedException` has a parent, which makes it a `Throwable`.
        assert_eq!(s("Filter\\FilterFailedException"), Some(vec!["Filter\\FilterException"]));
    }

    #[test]
    fn hierarchy_table_is_sorted_for_binary_search() {
        let t = super::hierarchy_generated::HIERARCHY;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "HIERARCHY must be strictly sorted by key");
    }

    #[test]
    fn display_names_answer_the_declared_casing() {
        use super::builtin_class_display as d;
        assert_eq!(d("gmp"), Some("GMP"));
        assert_eq!(d("hashcontext"), Some("HashContext"));
        assert_eq!(d("xmlparser"), Some("XMLParser"));
        assert_eq!(d("dateinterval"), Some("DateInterval"));
        assert_eq!(d("GMP"), Some("GMP"));
        assert_eq!(d("\\DateInterval"), Some("DateInterval"));
        assert_eq!(d("ffi\\cdata"), Some("FFI\\CData"));
        assert_eq!(d("com"), Some("com"));
        // Enums ARE here, even though `builtin_class_supers` skips them: that
        // exclusion guards the is-a oracle, not the display surface.
        assert_eq!(d("roundingmode"), Some("RoundingMode"));
        assert_eq!(super::builtin_class_supers("roundingmode"), None);
        assert_eq!(d("App\\GMP"), None);
        assert_eq!(d("nosuchclass"), None);
    }

    #[test]
    fn display_name_table_is_sorted_and_self_consistent() {
        let t = super::display_names_generated::DISPLAY_NAMES;
        assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "DISPLAY_NAMES must be strictly sorted");
        for &(key, name) in t {
            assert_eq!(key, name.to_ascii_lowercase(), "key must be the lowercased value");
        }
        for &(key, _) in super::hierarchy_generated::HIERARCHY {
            assert!(
                super::builtin_class_display(key).is_some(),
                "hierarchy key `{key}` has no display row"
            );
        }
    }

    use super::{failure_arms, FailureArms, FailureCause};

    #[test]
    fn failure_arms_classifies_by_cause() {
        use FailureCause::{Environment, Input, Resource};
        assert_eq!(failure_arms("curl_init"), Some(FailureArms::Causes(&[Resource, Input])));
        assert_eq!(failure_arms("proc_open"), Some(FailureArms::Causes(&[Input, Environment])));
        assert_eq!(failure_arms("fopen"), Some(FailureArms::Causes(&[Environment])));
        assert_eq!(failure_arms("preg_match"), Some(FailureArms::Causes(&[Input])));
        assert_eq!(failure_arms("socket_create"), Some(FailureArms::Causes(&[Resource])));
        assert_eq!(failure_arms("FOPEN"), Some(FailureArms::Causes(&[Environment])));
    }

    #[test]
    fn failure_arms_sentinels_are_not_failures() {
        for name in ["array_search", "strpos", "array_key_first", "next", "current", "reset"] {
            assert_eq!(failure_arms(name), Some(FailureArms::Sentinel), "{name} is a sentinel");
        }
        assert_eq!(failure_arms("strlen"), None);
        assert_eq!(failure_arms("some_unknown_fn"), None);
    }

    #[test]
    fn failure_cause_labels_are_registered_dot_paths() {
        assert_eq!(FailureCause::Resource.label(), "failure.resource");
        assert_eq!(FailureCause::Environment.label(), "failure.environment");
        assert_eq!(FailureCause::Input.label(), "failure.input");
        for c in [FailureCause::Resource, FailureCause::Environment, FailureCause::Input] {
            assert!(is_known_label(c.label()), "{} should be known", c.label());
            assert!(subsumes("failure", c.label()), "failure.* subsumes {}", c.label());
        }
    }

    use super::{invocation_shape, ArgSource, Invocation};

    #[test]
    fn invocation_shapes_of_the_starter_set() {
        let s = |n| invocation_shape(n).expect("known invoker");
        assert_eq!(s("array_map").callback_param, 0);
        assert_eq!(s("array_map").invocation, Invocation::Immediate);
        assert_eq!(s("array_map").arg_source, ArgSource::ElementsOf(1));
        // array_filter: REVERSED — array first, cb at 1.
        assert_eq!(s("array_filter").callback_param, 1);
        assert_eq!(s("array_filter").arg_source, ArgSource::ElementsOf(0));
        assert_eq!(s("array_walk").callback_param, 1);
        assert_eq!(s("array_walk").arg_source, ArgSource::ElementsOf(0));
        for n in ["usort", "uasort", "uksort", "array_reduce"] {
            assert_eq!(s(n).callback_param, 1, "{n}");
            assert_eq!(s(n).arg_source, ArgSource::None, "{n}");
            assert_eq!(s(n).invocation, Invocation::Immediate, "{n}");
        }
        assert_eq!(s("call_user_func").callback_param, 0);
        assert_eq!(s("call_user_func_array").callback_param, 0);
        assert_eq!(s("register_shutdown_function").callback_param, 0);
        assert_eq!(s("register_shutdown_function").invocation, Invocation::Deferred);
        assert_eq!(s("preg_replace_callback").callback_param, 1);
    }

    #[test]
    fn adr0063_p1_immediately_invoked_rows() {
        let s = |n| invocation_shape(n).expect("known invoker");
        for n in ["array_find", "array_find_key", "array_any", "array_all"] {
            assert_eq!(s(n).callback_param, 1, "{n}");
            assert_eq!(s(n).invocation, Invocation::Immediate, "{n}");
            assert_eq!(s(n).arg_source, ArgSource::ElementsOf(0), "{n}");
        }
        // array_walk_recursive's callback sees leaves, so unmodeled.
        assert_eq!(s("array_walk_recursive").callback_param, 1);
        assert_eq!(s("array_walk_recursive").invocation, Invocation::Immediate);
        assert_eq!(s("array_walk_recursive").arg_source, ArgSource::None);
        assert_eq!(s("iterator_apply").callback_param, 1);
        assert_eq!(s("iterator_apply").invocation, Invocation::Immediate);
    }

    #[test]
    fn adr0063_p1_exclusions_carry_no_shape() {
        for n in [
            "set_error_handler",
            "set_exception_handler",
            "spl_autoload_register",
            "register_tick_function",
            "header_register_callback",
            "ob_start",
            "preg_replace_callback_array",
            "array_udiff",
            "array_uintersect",
            "array_udiff_assoc",
            "array_diff_ukey",
            "array_intersect_ukey",
            "array_udiff_uassoc",
            "array_uintersect_uassoc",
        ] {
            assert_eq!(invocation_shape(n), None, "{n} must stay excluded");
        }
        assert_eq!(
            invocation_shape("register_shutdown_function").map(|s| s.invocation),
            Some(Invocation::Deferred)
        );
    }

    #[test]
    fn invocation_shape_is_case_insensitive_and_none_for_others() {
        assert!(invocation_shape("ARRAY_MAP").is_some());
        assert!(invocation_shape("Array_Filter").is_some());
        // Non-invokers and plain builtins carry no shape.
        for n in ["strtolower", "count", "array_merge", "some_unknown_fn"] {
            assert_eq!(invocation_shape(n), None, "{n}");
        }
    }

    // -----------------------------------------------------------------------
    // The `Class::method` declared-return table (issue #673).
    // -----------------------------------------------------------------------

    /// The witnesses issue #673 names, read straight off the table — instance,
    /// static, object-returning, and inherited-from-a-parent alike.
    #[test]
    fn declared_method_return_answers_the_issues_witnesses() {
        use super::declared_method_return as m;
        assert_eq!(m("SplFileObject", "fgets"), Some(("string", false)));
        assert_eq!(m("SplFileInfo", "getPath"), Some(("string", false)));
        assert_eq!(m("DateTime", "format"), Some(("string", false)));
        assert_eq!(m("DOMDocument", "getElementById"), Some(("DOMElement|null", false)));
        assert_eq!(m("PDO", "query"), Some(("PDOStatement|false", false)));
        assert_eq!(m("PDO", "getAvailableDrivers"), Some(("array", true)));
        // Case-insensitive in both halves, and a leading `\` on the class is
        // stripped — the spellings a call site can actually produce.
        assert_eq!(m("splfileobject", "FGETS"), Some(("string", false)));
        assert_eq!(m("\\SplFileObject", "fgets"), Some(("string", false)));
        // An unadmitted pair, an unknown class and an unknown method all decline.
        assert_eq!(m("SplFileObject", "fgetcsv"), None, "refused by the countersign");
        assert_eq!(m("NoSuchBuiltin", "fgets"), None);
        assert_eq!(m("SplFileObject", "noSuchMethod"), None);
    }

    /// The exclusions worth naming, because each is a *stated* refusal rather
    /// than an omission: a keyword the arm lane cannot carry, a row the engine
    /// contradicts, and a name functionMap simply has no row for.
    #[test]
    fn declared_method_return_states_its_refusals() {
        use super::declared_method_return as m;
        // `Closure` and `static` are KNOWN_UNENFORCED keywords that lower to an
        // opaque arm, not a class one, so neither can be carried or
        // countersigned (ADR-0069 §5's residual, ADR-0049 A19 for `static`).
        assert_eq!(m("Closure", "bind"), None);
        assert_eq!(m("DateInterval", "createFromDateString"), None);
        // functionMap says `int` where the engine declares `int|false`: the row
        // drops an arm, which is the silent rot ADR-0069 §3's countersign exists
        // to catch, one key grammar over from `ftp_raw`.
        assert_eq!(m("Collator", "getLocale"), None);
        // The map has no row at all for this one; the table never invents one.
        assert_eq!(m("PDO", "connect"), None);
    }

    /// The comparator is what makes the two-part key binary-searchable without
    /// building a lookup string, so it must reproduce the generator's own byte
    /// order over the whole key — including the case where one class name is a
    /// prefix of another.
    #[test]
    fn the_member_comparator_reproduces_the_generators_order() {
        let table = super::declared_method_returns_generated::DECLARED_METHOD_RETURNS;
        assert!(table.windows(2).all(|w| w[0].0 < w[1].0), "the table must be sorted by key");
        // Every row must be findable by the comparator the accessors use.
        for (key, ty, is_static) in table {
            let (class, method) = key.split_once("::").expect("a `class::method` key");
            assert_eq!(
                super::declared_method_return(class, method),
                Some((*ty, *is_static)),
                "{key} is in the table but the comparator cannot find it"
            );
        }
        // `SplFileInfo` is a strict prefix of `SplFileInfoNotAClass`, and `::`
        // sorts below every character an identifier can hold — the property the
        // comparator's tie-break relies on.
        assert!("splfileinfo::getpath" < "splfileinfox::a");
    }

    /// The version oracle is keyed the same way and is independent of the table.
    #[test]
    fn the_method_version_oracle_is_independent_of_the_table() {
        use super::{declared_method_return, declared_method_return_changed_at as changed};
        assert_eq!(changed("DateInterval", "createFromDateString"), Some((8, 3)));
        // …and that key has no admitted row, which is the independence.
        assert_eq!(declared_method_return("DateInterval", "createFromDateString"), None);
        assert_eq!(changed("SplFileObject", "fgets"), None);
        let oracle = super::declared_method_returns_generated::METHOD_RETURN_VERSION_SENSITIVE;
        assert!(oracle.windows(2).all(|w| w[0].0 < w[1].0), "the oracle must be sorted by key");
    }
}
