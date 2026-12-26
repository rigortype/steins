//! Computed method, property and variable names (issue #1190, D26):
//! `call.non-string-method-name`, `string.non-stringable` and `string.array-conversion`.
//!
//! Each row is a function body, its parameters, and the arguments a call that reaches the
//! name passes; beside it stands what PHP 8.6.1 does with that call (`-` where it raises
//! nothing about the name). A silent row whose PHP column raises is a limit, or evidence that
//! is not proof, and says which.

use steins_infer::{
    CALL_NON_STRING_METHOD_NAME_ID as METHOD, Diagnostic, Folder, RuntimePostures,
    STRING_ARRAY_CONVERSION_ID as ARRAY, STRING_NON_STRINGABLE_ID as OBJECT, check_full,
};
use steins_syntax::{ArgValue, SourceTree};

/// A live sidecar with nothing resident: what the `__toString` ladder asks.
struct Boot;

impl Folder for Boot {
    fn fold(&mut self, _name: &str, _args: &[ArgValue], _strict: bool) -> Option<ArgValue> {
        None
    }
    fn absence_family_available(&mut self) -> bool {
        true
    }
    fn boot_surface_class_like(&mut self, _fqn: &str) -> Option<bool> {
        Some(false)
    }
}

const PRELUDE: &str = r"
enum E: string { case A = 'id'; case B = 'sid'; }
interface I {}
final class Name implements \Stringable { public function __toString(): string { return 'id'; } }
final class Not implements I {}
final class Other implements I {}
class Open implements I {}
class Named extends Open { public function __toString(): string { return 'id'; } }
#[AllowDynamicProperties] final class T {
    public int $id = 1; public ?T $next = null;
    public function id(mixed ...$a): mixed { return 1; }
    public static function make(): static { return new static(); }
}
final class M {
    public function __call(string $n, array $a): mixed { return 1; }
    public function __get(string $n): mixed { return 1; }
    public function __isset(string $n): bool { return true; }
}
final class K { const O = E::A; const A = ['x']; const S = 'id'; }
const OBJ = E::A;
abstract class Abs {}
final class Short { public function __construct(int $a) {} }
if (rand() < 0) { class Cd {} }
final class P {
    public string $s = '';
    public function hold(mixed &$x): void { $x = 'a'; $this->s = &$x; }
    public function __call(string $n, array $a): mixed { return 1; }
    public function __get(string $n): mixed { return 1; }
}
function eat(mixed ...$a): void {}
function rebind(mixed &$a): void { $a = 'id'; }
";

const THROWS: &str = "Method name must be a string";
const CONVERT: &str = "could not be converted to string";
const WARNS: &str = "Array to string conversion";
const FINE: &str = "-";

type Row = (&'static str, &'static str, &'static str, &'static [&'static str], &'static str);

fn check(src: &str, abort: bool) -> Vec<Diagnostic> {
    check_full(&SourceTree::parse(src), "test.php", &mut Boot, abort)
        .into_iter()
        .filter(|d| [METHOD, OBJECT, ARRAY].contains(&d.id))
        .collect()
}

fn judge(rows: &[Row]) {
    let mut wrong = Vec::new();
    for strict in ["declare(strict_types=1);", ""] {
        for (params, _args, body, expected, _php) in rows {
            let src = format!("<?php {strict}{PRELUDE}function f({params}) {{ {body} }}\n");
            let found = check(&src, true);
            let ids: Vec<_> = found.iter().map(|d| d.id).collect();
            if ids != *expected {
                wrong.push(format!("f({params}) {{ {body} }}\n  want {expected:?}\n  got  {found:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every value but a string, by every kind of evidence.
#[test]
fn a_method_name_that_is_no_string() {
    judge(&[
        // Native parameter types.
        ("T $o, Not $n", "new T, new Not", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, Name $n", "new T, new Name", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, Name $n", "new T, new Name", "$o->$n();", &[METHOD], THROWS),
        ("T $o, Open $n", "new T, new Named", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, I $n", "new T, new Not", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, \\Stringable $n", "new T, new Name", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, I&\\Stringable $n", "new T, new class implements I, \\Stringable { function __toString(): string { return ''; } }", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, Not|Other $n", "new T, new Not", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, Not|int|null $n", "new T, null", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, ?Not $n", "new T, null", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, ?Not $n = null", "new T", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, E $n", "new T, E::A", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, \\Closure $n", "new T, fn() => 1", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, int $n", "new T, 1", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, int|float $n", "new T, 1", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, ?bool $n", "new T, true", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, array $n", "new T, ['id']", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, ?array $n", "new T, null", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, object $n", "new T, new Name", "$o->{$n}();", &[METHOD], THROWS),
        // Proven values.
        ("T $o", "new T", "$n = new Not; $o->{$n}();", &[METHOD], THROWS),
        ("T $o", "new T", "$n = E::A; $o->{$n}();", &[METHOD], THROWS),
        ("T $o", "new T", "$n = fn() => 'id'; $o->{$n}();", &[METHOD], THROWS),
        ("T $o", "new T", "$n = ['id']; $o->{$n}();", &[METHOD], THROWS),
        ("T $o", "new T", "$n = null; $o->{$n}();", &[METHOD], THROWS),
        ("T $o, bool $c", "new T, true", "$n = $c ? 1 : null; $o->{$n}();", &[METHOD], THROWS),
        ("T $o", "new T", "$o->{new Not}();", &[METHOD], THROWS),
        ("T $o", "new T", "$o->{K::A}();", &[METHOD], THROWS), // As it compiles.
        // Limit: no constant is read to an enum case.
        ("T $o", "new T", "$o->{K::O}();", &[], THROWS),
        ("T $o", "new T", "$o->{OBJ}();", &[], THROWS),
        // A copy, and what narrowing leaves.
        ("T $o, Not $n", "new T, new Not", "$m = $n; $o->{$m}();", &[METHOD], THROWS),
        ("T $o, string|Not $n", "new T, new Not", "if ($n instanceof Not) { $o->{$n}(); }", &[METHOD], THROWS),
        ("T $o, string|int $n", "new T, 1", "if (is_int($n)) { $o->{$n}(); }", &[METHOD], THROWS),
        // A docblock that says less than the hint takes nothing away.
        ("T $o, int $n", "new T, 1", "/** @var positive-int $q */ $q = 1; $o->{$n}();", &[METHOD], THROWS),
    ]);
}

#[test]
fn a_method_name_that_may_be_a_string() {
    judge(&[
        ("T $o, string $n", "new T, 'id'", "$o->{$n}();", &[], FINE),
        ("T $o, string|Not $n", "new T, 'id'", "$o->{$n}();", &[], FINE),
        ("T $o, ?string $n", "new T, 'id'", "$o->{$n}();", &[], FINE),
        ("T $o, mixed $n", "new T, 'id'", "$o->{$n}();", &[], FINE),
        ("T $o, $n", "new T, 'id'", "$o->{$n}();", &[], FINE),
        ("T $o, callable $n", "new T, 'strlen'", "if ($n === 'id') { $o->{$n}(); }", &[], FINE),
        ("T $o", "new T", "$o->{'id'}();", &[], FINE),
        ("T $o", "new T", "$o->{K::S}();", &[], FINE),
        ("T $o", "new T", "$o->{$n = 'id'}();", &[], FINE),
        ("T $o, Name $n", "new T, new Name", "$o->{(string) $n}();", &[], FINE),
        ("T $o, Name $n", "new T, new Name", "$n = (string) $n; $o->{$n}();", &[], FINE),
        ("T $o, bool $c", "new T, true", "$n = $c ? 'id' : 1; $o->{$n}();", &[], FINE),
        ("T $o, string|Not $n", "new T, 'id'", "if ($n instanceof Not) { return; } $o->{$n}();", &[], FINE),
        ("T $o, string|int $n", "new T, 'id'", "if (is_int($n)) { return; } $o->{$n}();", &[], FINE),
        // By reference: the hint holds at entry only.
        ("T $o, Not &$n", "new T, $GLOBALS['v']", "eat(); $n = 'id'; $o->{$n}();", &[], FINE),
        // Limits: an unrefined type of two kinds, and evidence off a call or a property.
        ("T $o, iterable $n", "new T, []", "$o->{$n}();", &[], THROWS),
        ("T $o, array|Not $n", "new T, []", "$o->{$n}();", &[], THROWS),
        ("T $o", "new T", "$o->{$o->next}();", &[], THROWS),
    ]);
}

#[test]
fn a_docblock_is_no_proof() {
    for doc in ["@param Not $n", "@param int $n", "@param Not|Other $n", "@param array<int> $n"] {
        for hint in ["", "mixed ", "string|Not|int "] {
            let src = format!(
                "<?php{PRELUDE}/** {doc} */ function f(T $o, {hint}$n) {{ $o->{{$n}}(); $o->{{$n}}; }}"
            );
            assert!(check(&src, true).is_empty(), "{doc} over `{hint}`");
        }
    }
    // Under a hint every arm of which is refused, whatever the docblock says of it.
    for (doc, hint) in [("@param Not $n", "object"), ("@param positive-int $n", "int"), ("@param Not $n", "Not|int")] {
        let src = format!("<?php{PRELUDE}/** {doc} */ function f(T $o, {hint} $n) {{ $o->{{$n}}(); }}");
        assert_eq!(check(&src, true).len(), 1, "{doc} over `{hint}`");
    }
}

/// Every form of call, and what the operand on the left must be for PHP to reach the name.
#[test]
fn the_forms_of_a_method_call() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "$o->{$n}(...);", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}(1, 2);", &[METHOD], THROWS),
        ("M $o, Name $n", "new M, new Name", "$o->{$n}();", &[METHOD], THROWS),
        ("Not $n", "new Not", "T::{$n}();", &[METHOD], THROWS),
        ("Not $n", "new Not", "T::$n();", &[METHOD], THROWS),
        ("Not $n", "new Not", "return T::{$n}(...);", &[METHOD], THROWS),
        // `null->{$n}()` fails on the name; `null?->{$n}()` never looks at it.
        ("Not $n", "new Not", "$o = null; $o->{$n}();", &[METHOD], THROWS),
        ("Not $n", "new Not", "$o = null; $o?->{$n}();", &[], FINE),
        ("?T $o, Not $n", "null, new Not", "$o->{$n}();", &[METHOD], THROWS),
        ("$o, Not $n", "null, new Not", "$o->{$n}();", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "$o?->{$n}();", &[METHOD], THROWS),
        ("Not $n", "new Not", "$o = 1; $o?->{$n}();", &[METHOD], THROWS),
        ("?T $o, Not $n", "null, new Not", "$o?->{$n}();", &[], FINE),
        ("$o, Not $n", "null, new Not", "$o?->{$n}();", &[], FINE),
        ("?T $o, Not $n", "null, new Not", "$o?->next->{$n}();", &[], FINE),
        ("?T $o, Not $n", "new T, new Not", "if ($o !== null) { $o?->{$n}(); }", &[METHOD], THROWS),
        // PHP resolves the class first.
        ("Not $n", "new Not", "Missing::{$n}();", &[], "Class \"Missing\" not found"),
        ("$c, Not $n", "null, new Not", "$c::{$n}();", &[], "Class name must be a valid object or a string"),
        // `??` and `isset` do not excuse a call.
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}() ?? 1;", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return isset($o->{$n}()->id);", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "@$o->{$n}();", &[METHOD], THROWS),
    ]);
}

/// A property name is converted, so only what has no conversion is refused.
#[test]
fn a_property_name() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return $o->$n;", &[OBJECT], CONVERT),
        ("T $o, E $n", "new T, E::A", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, \\Closure $n", "new T, fn() => 1", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, Not|Other $n", "new T, new Not", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, Not|E $n", "new T, E::A", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, ?Not $n", "new T, new Not", "if ($n !== null) { return $o->{$n}; }", &[OBJECT], CONVERT),
        ("T $o", "new T", "$n = new Not; return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o", "new T", "$n = new Open; return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o", "new T", "$n = E::A; return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o", "new T", "$n = fn() => 1; return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o", "new T", "return $o->{E::A};", &[OBJECT], CONVERT),
        ("T $o", "new T", "return $o->{K::O};", &[], CONVERT), // Limit, as for a method.
        ("T $o, array $n", "new T, ['id']", "return $o->{$n};", &[ARRAY], WARNS),
        ("T $o", "new T", "$n = ['id']; return $o->{$n};", &[ARRAY], WARNS),
        ("T $o", "new T", "return $o->{K::A};", &[ARRAY], WARNS),
        // Converted.
        ("T $o, Name $n", "new T, new Name", "return $o->{$n};", &[], FINE),
        ("T $o, Open $n", "new T, new Named", "return $o->{$n};", &[], FINE),
        ("T $o, I $n", "new T, new class implements I { function __toString(): string { return 'id'; } }", "return $o->{$n};", &[], FINE),
        ("T $o, object $n", "new T, new Name", "return $o->{$n};", &[], FINE),
        ("T $o, Name|Not $n", "new T, new Name", "return $o->{$n};", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "return $o->{$n};", &[], FINE),
        ("T $o, int $n", "new T, 1", "return $o->{$n};", &[], FINE),
        ("T $o, ?array $n", "new T, null", "return $o->{$n};", &[], FINE),
        ("T $o", "new T", "$n = new Named; return $o->{$n};", &[], FINE),
        ("T $o", "new T", "$n = null; return $o->{$n};", &[], FINE),
    ]);
}

/// Every access mode, and the receivers under which PHP does not look at the name.
#[test]
fn the_access_modes_of_a_property() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "$o->{$n} = 1;", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} .= 'a';", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$o->{$n}++;", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$o->{$n}['k'] = 1;", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$x = &$o->{$n};", &[], CONVERT), // Limit: `&` poisons the scope.
        ("T $o, Not $n", "new T, new Not", "[$o->{$n}] = [1];", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "unset($o->{$n});", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return isset($o->{$n});", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return empty($o->{$n});", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return isset($o->{$n}['k']);", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n} ?? 1;", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} ??= 1;", &[OBJECT], CONVERT),
        ("M $o, Not $n", "new M, new Not", "return $o->{$n};", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "eat($o->{$n});", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return @$o->{$n};", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return \"{$o->{$n}}\";", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "if ($o->{$n}) { return 1; }", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "while ($o->{$n}) { return 1; }", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "foreach ($o->{$n} as $v) {}", &[OBJECT], CONVERT),
        ("T $o, array $n", "new T, ['id']", "return isset($o->{$n});", &[ARRAY], WARNS),
        ("T $o, array $n", "new T, ['id']", "$o->{$n} = 1;", &[ARRAY], WARNS),
        ("T $o, array $n", "new T, ['id']", "unset($o->{$n});", &[ARRAY], WARNS),
        // `@` silences the warning.
        ("T $o, array $n", "new T, ['id']", "return @$o->{$n};", &[], WARNS),
        // A read of `null->{$n}` fails on the name.
        ("?T $o, Not $n", "null, new Not", "return $o->{$n};", &[OBJECT], CONVERT),
        ("$o, Not $n", "null, new Not", "return $o->{$n};", &[OBJECT], CONVERT),
        ("?T $o, Not $n", "null, new Not", "return $o?->{$n};", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o?->{$n};", &[OBJECT], CONVERT),
        // These look at the name on an object alone.
        ("?T $o, Not $n", "null, new Not", "return isset($o->{$n});", &[], FINE),
        ("$o, Not $n", "null, new Not", "return $o->{$n} ?? 1;", &[], FINE),
        ("$o, Not $n", "null, new Not", "return empty($o->{$n});", &[], FINE),
        ("$o, array $n", "null, []", "return isset($o->{$n});", &[], FINE),
        ("$o, Not $n", "null, new Not", "unset($o->{$n});", &[], FINE),
        ("Not $n", "new Not", "$o = 1; return isset($o->{$n});", &[], FINE),
        ("Not $n", "new Not", "$o = 1; return isset($o?->{$n});", &[], FINE),
        // The property itself, under any of them.
        ("T $o, string $n", "new T, 'id'", "unset($o->{$n}); return isset($o->{$n});", &[], FINE),
    ]);
}

#[test]
fn a_variable_variable() {
    judge(&[
        ("Not $n", "new Not", "return $$n;", &[OBJECT], CONVERT),
        ("Not $n", "new Not", "return ${$n};", &[OBJECT], CONVERT),
        ("Not $n", "new Not", "$$n = 1;", &[OBJECT], CONVERT),
        ("Not $n", "new Not", "unset($$n);", &[OBJECT], CONVERT),
        ("Not $n", "new Not", "return isset($$n);", &[OBJECT], CONVERT),
        ("Not $n", "new Not", "return $$n ?? 1;", &[OBJECT], CONVERT),
        ("E $n", "E::A", "return $$n;", &[OBJECT], CONVERT),
        ("\\Closure $n", "fn() => 1", "return $$n;", &[OBJECT], CONVERT),
        ("array $n", "['id']", "return $$n;", &[ARRAY], WARNS),
        ("array $n", "['id']", "return isset($$n);", &[ARRAY], WARNS),
        ("", "", "return ${new Not};", &[OBJECT], CONVERT),
        ("", "", "return ${E::A};", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "$id = 'x'; if ($o->id) { return $$n; }", &[OBJECT], CONVERT),
        ("Name $n", "new Name", "$id = 1; return $$n;", &[], FINE),
        ("Open $n", "new Named", "$id = 1; return $$n;", &[], FINE),
        ("int $n", "1", "return isset($$n);", &[], FINE),
        ("mixed $n", "'id'", "$id = 1; return $$n;", &[], FINE),
        // What an earlier opaque construct did to `$n` is not known.
        ("string $m, Not $n", "'n', new Not", "$id = 1; $$m = 'id'; return $$n;", &[], FINE),
        ("array $a, Not $n", "['n' => 'id'], new Not", "$id = 1; extract($a); return $$n;", &[], FINE),
        ("Not $n", "new Not", "$n = 'id'; $id = 1; return $$n;", &[], FINE),
        ("Not $n", "new Not", "rebind($n); $id = 1; return $$n;", &[], FINE),
        ("string $m, Not $n", "'n', new Not", "$id = 1; for ($i = 0; $i < 2; $i++) { if ($i) { return $$n; } $$m = 'id'; }", &[], FINE),
        ("string $m, Not $n", "'n', new Not", "$id = 1; $i = 0; a: if ($i) { return $$n; } $$m = 'id'; $i++; goto a;", &[], FINE),
        // Limit: a frame that holds one binds no value.
        ("", "", "$n = new Not; return $$n;", &[], CONVERT),
        // `"${n}"` is `$n`.
        ("string $n", "'a'", "return \"${n}\";", &[], FINE),
    ]);
}

/// A name in the braces of another one: PHP stops at the inner.
#[test]
fn a_nested_name() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "return $o->{$o->{$n}}();", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return $o->{$o->{$n}()};", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}->{$o->id};", &[OBJECT], CONVERT),
        // The interpolation's own error, which reads no declared type.
        ("T $o, Not $n", "new T, new Not", "return $o->{\"a$n\"};", &[], CONVERT),
        ("T $o", "new T", "$n = new Not; return $o->{\"a$n\"};", &[OBJECT], CONVERT),
    ]);
}

/// The name is read before the arguments and after the operand on the left; a name the
/// statement rebinds, and a dead or a conditional extent, are not judged.
#[test]
fn what_runs_before_the_name() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "$o->{$n}(print('x'));", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "eat($o->{$n}());", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "$n = $o->{$n}();", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "($n = 'id') && $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} = ($n = 'id');", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "rebind($n); $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "[rebind($n), $o->{$n}()];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "if (false) { $o->{$n}(); }", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return; $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return false ? $o->{$n}() : 1;", &[], FINE),
        ("T $o, int $n", "new T, 1", "if (is_string($n)) { $o->{$n}(); }", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "if (is_string($n)) { $o->{$n}(); }", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return is_string($n) && $o->{$n}();", &[], FINE),
        // Limit: the position is conditional.
        ("T $o, Not $n, bool $c", "new T, new Not, true", "return $c ? $o->{$n}() : 1;", &[], THROWS),
        ("T $o, Not $n, bool $c", "new T, new Not, true", "if ($c) { $o->{$n}(); }", &[METHOD], THROWS),
        // Flow goes on: the second statement is judged too, though PHP does not reach it.
        ("T $o, Not $n", "new T, new Not", "$x = $o->{$n}; $o->{$n}();", &[OBJECT, METHOD], CONVERT),
    ]);
}

/// A hint speaks for a parameter only while it holds what the caller passed.
#[test]
fn a_parameter_written_since() {
    judge(&[
        ("T $o, E|string $n", "new T, E::A", "if ($n instanceof E) { $n = $n->value; } $o->{$n}();", &[], FINE),
        ("T $o, E $n", "new T, E::A", "$n = $n->value; $o->{$n}();", &[], FINE),
        ("T $o, E $n", "new T, E::A", "if ($n instanceof E) { $n = $n->value; } $o->{$n}();", &[], FINE),
        ("T $o, ?int $n", "new T, null", "$n ??= 'id'; if (!is_int($n)) { $o->{$n}(); }", &[], FINE),
        ("T $o, int $n", "new T, 1", "$n .= 'd'; $n = substr('id', 0, 2); $o->{$n}();", &[], FINE),
        ("T $o, int $n", "new T, 1", "settype($n, 'string'); $n = 'id'; $o->{$n}();", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "[$n] = ['id']; $o->{$n}();", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "foreach (['id'] as $n) { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "foreach (['id' => 1] as $n => $v) { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "foreach ([1, 2] as $i) { if ($i === 2) { $o->{$n}(); } $n = 'id'; }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "for ($i = 0; $i < 2; $i++, $n = 'id') { if ($i) { $o->{$n}(); } }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "$i = 0; while (true) { if ($i) { return $o->{$n}(); } $i = 1; $n = 'id'; }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "$i = 0; do { if ($i) { return $o->{$n}(); } $i = 1; $n = 'id'; } while (true);", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "try { $n = 'id'; eat(); } finally { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "try { $n = 'id'; throw new \\Exception; } catch (\\Exception) { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "$f = function () use (&$n) { $n = 'id'; }; $f(); $o->{$n}();", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "switch (1) { case 1: $n = 'id'; default: $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "match (true) { default => $n = 'id' }; $o->{$n}();", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "if (($n = 'id') === 'id') { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "$n = $n ?: 'id'; if ($n === 'id') { $o->{$n}(); }", &[], FINE),
        ("T $o, ?Not $n", "new T, null", "$r = &$n; $r = 'id'; $o->{$n}();", &[], FINE),
    ]);
}

/// An assignment is worth what its target holds, and a reference to a typed property
/// converts it; no sign of the reference need be in the function.
#[test]
fn an_assignment_as_the_name() {
    judge(&[
        ("P $p", "new P", "$n = 'z'; $p->hold($n); $p->{$n = 5}();", &[], FINE),
        ("P $p, &$n", "$q = new P, $q->s", "$p->{$n = 5}();", &[], FINE),
        ("P $p, &$n", "$q = new P, $q->s", "return $p->{$n = new Name};", &[], FINE),
        // Limits.
        ("T $o", "new T", "$o->{$n = new Not}();", &[], THROWS),
        ("T $o", "new T", "return $o->{$n = new Not};", &[], CONVERT),
        ("T $o", "new T", "return ${$n = new Not};", &[], CONVERT),
    ]);
}

/// What PHP may not evaluate, one row a construct. The rows with a finding are evaluated
/// whatever the operand before them is.
#[test]
fn an_operand_php_may_not_evaluate() {
    judge(&[
        ("T $o, Not $n", "new T, new Not", "return isset($o->next, $o->{$n});", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return isset($o->next, $o->{$n}->z);", &[], FINE),
        ("T $o, Name $n", "new T, new Name", "return isset($o->next, $o->{$n}()->z);", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return isset($z, $o->a[$o->{$n}()]);", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return isset($z, $$n);", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return isset($o->{$n}, $o->id);", &[OBJECT], CONVERT),
        ("T $o, Not $n", "new T, new Not", "return isset($z[$o->{$n}()], $o->id);", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return false && $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return true || $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$x = false and $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$x = true or $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return (true xor $o->{$n}());", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return $o->id ? 1 : $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->id ?: $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->id ?? $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$o->id ??= $o->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->next?->id($o->{$n}());", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->next?->a[$o->{$n}()];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->next?->next->{$n};", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return [throw new \\Exception, $o->{$n}()];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return (throw new \\Exception)->{$n}();", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} = throw new \\Exception;", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} = $o->id(throw new \\Exception);", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$$n = throw new \\Exception;", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$o->{$n}()->id = throw new \\Exception;", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "$o->{$n} = exit;", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return [exit, $o->{$n}()];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return [$o->{$n}(), throw new \\Exception];", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "throw new \\Exception((string) $o->{$n}());", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "return @[exit, $o->{$n}()];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}[throw new \\Exception];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}->{throw new \\Exception};", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return isset($o->{$n}[throw new \\Exception]);", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $$n[throw new \\Exception];", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return $o->{$n}()[throw new \\Exception];", &[METHOD], THROWS),
        // A `throw` in an arm leaves the operand after the arm evaluated.
        ("T $o, Not $n", "new T, new Not", "return [$o->id ?: throw new \\Exception, $o->{$n}()];", &[METHOD], THROWS),
        // The headers.
        ("T $o, Not $n", "new T, new Not", "switch (1) { case 1: return; case $o->{$n}(): return; }", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return match (1) { 1, $o->{$n}() => 1 };", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "return match (1) { 1 => 1, $o->{$n}() => 2 };", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "for ($i = 0; $i < 1; $i++, $o->{$n}()) { return; }", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "for ($i = 0; $i < 1, $o->{$n}(); ) { return; }", &[METHOD], THROWS),
        ("T $o, Not $n", "new T, new Not", "do { return; } while ($o->{$n}());", &[], FINE),
        ("T $o, Not $n", "new T, new Not", "$f = fn($p = 1) => 1; $f();", &[], FINE),
    ]);
    // `call.on-null` reads the same positions.
    for (body, expected) in [
        ("isset($u['k'], $u[$x->m()])", 0),
        ("isset($u[$x->m()], $u['k'])", 1),
        ("[throw new \\Exception, $x->m()]", 0),
        ("[$x->m(), throw new \\Exception]", 1),
        ("[exit(1), $x->m()]", 0),
    ] {
        let src = format!("<?php\nfunction f(array $u) {{ $x = null; return {body}; }}\n");
        let all = check_full(&SourceTree::parse(&src), "test.php", &mut Boot, true);
        assert_eq!(all.iter().filter(|d| d.id == "call.on-null").count(), expected, "{body}");
    }
}

/// PHP throws in each, but not about the name.
#[test]
fn another_error_comes_first() {
    judge(&[
        ("T $o", "new T", "$o->{new Abs}();", &[], "Cannot instantiate abstract class Abs"),
        ("T $o", "new T", "$o->{new I}();", &[], "Cannot instantiate interface I"),
        ("T $o", "new T", "return $o->{new E};", &[], "Cannot instantiate enum E"),
        ("T $o", "new T", "return $o->{new Short};", &[], "Too few arguments"),
        ("T $o, Not $n", "new T, new Not", "Cd::{$n}();", &[], "Class \"Cd\" not found"),
        // A limit where the constructor returns.
        ("T $o", "new T", "$o->{new Short(1)}();", &[], THROWS),
    ]);
    let src = format!("<?php{PRELUDE}class U {{ function f(Not $n) {{ parent::{{$n}}(); }} }}\nclass W extends U {{ function f(Not $n) {{ parent::{{$n}}(); }} }}\n");
    assert_eq!(check(&src, true).len(), 1, "only a class with a parent has a `parent`");
}

/// One runtime error, one finding: nothing else speaks of the call or the property.
#[test]
fn nothing_else_reports_the_same_site() {
    for body in ["$o = null; $o->{$n}();", "$o = 1; $o->{$n}();", "$o = null; return $o->{$n};", "$o = new T; $o->{$n}(1);", "T::{$n}();"] {
        let src = format!("<?php{PRELUDE}function f(Not $n) {{ {body} }}\n");
        let mut all = check_full(&SourceTree::parse(&src), "test.php", &mut Boot, true);
        all.retain(|d| !d.id.starts_with("untyped."));
        assert_eq!(all.len(), 1, "{body}: {all:#?}");
    }
}

#[test]
fn every_kind_of_scope() {
    for (src, id) in [
        ("$f = function (T $o, Not $n) { $o->{$n}(); };", METHOD),
        ("$f = static fn(T $o, Not $n) => $o->{$n}();", METHOD),
        ("$f = fn(T $o, E $n) => $o->{$n};", OBJECT),
        ("trait U { function f(Not $n) { $this->{$n}(); } }", METHOD),
        ("trait U { function f(Not $n) { return isset($this->{$n}); } }", OBJECT),
        ("trait U { static function f(Not $n) { static::{$n}(); } }", METHOD),
        ("class U { static function f(Not $n) { self::{$n}(); } }", METHOD),
        ("class U { function f(Not $n) { return $this?->{$n}(); } }", METHOD),
        ("class U { function f(T $o) { return $o->{$this}(); } }", METHOD),
        ("final class U { function f(T $o) { return $o->{$this}; } }", OBJECT),
        ("class U { public int $p { get => $this->{E::A}; } }", OBJECT),
        ("$o = new T; $n = new Not; $o->{$n}();", METHOD),
        ("$o = new T; $n = new Not; echo $o->{$n};", OBJECT),
        ("function g(T $o, Not $n) { return match ($o->{$n}()) { 1 => 2, default => 3 }; }", METHOD),
        ("function g(T $o, Not $n, int $i) { return match ($i) { 1 => $o->{$n}(), default => 3 }; }", METHOD),
        ("function g(T $o, Not $n) { yield $o->{$n}(); }", METHOD),
        ("function g(T $o, Not $n) { throw $o->{$n}(); }", METHOD),
        ("function g(T $o, Not $n) { return 1 |> $o->{$n}(...); }", METHOD),
    ] {
        let found = check(&format!("<?php{PRELUDE}{src}\n"), true);
        assert_eq!(found.iter().map(|d| d.id).collect::<Vec<_>>(), [id], "{src}: {found:#?}");
    }
}

/// `isset` looks at the name on an object alone, and these bodies may have no `$this`; a
/// closure may have no class either.
#[test]
fn a_scope_without_a_receiver() {
    for src in [
        "class U { static function f(Not $n) { return isset($this->{$n}); } }",
        "trait U { static function f(Not $n) { return isset($this->{$n}); } }",
        "class U { static function f() { return function (Not $n) { return isset($this->{$n}); }; } }",
        "$f = function (Not $n) { return isset($this->{$n}); };",
        "$f = function (Not $n) { return static::{$n}(); };",
        "trait U { static function f(Not $n) { return parent::{$n}(); } }",
    ] {
        let found = check(&format!("<?php{PRELUDE}{src}\n"), true);
        assert!(found.is_empty(), "{src}: {found:#?}");
    }
}

#[test]
fn a_class_whose_to_string_is_not_known_is_silent() {
    for class in [
        "final class C extends \\Vendor\\Base {}",
        "final class C { use Gone; }",
        "/** @method string __toString() */ final class C {}",
        "final class C extends Named {}",
        "trait S { public function __toString(): string { return ''; } } final class C { use S; }",
        "final class C {} eval($argv[1]); if (rand()) { final class C2 {} }",
    ] {
        let src = format!("<?php{PRELUDE}{class}\nfunction f(T $o, C $n) {{ $o->{{$n}}; }}\n");
        let want = usize::from(class.starts_with("final class C {} "));
        assert_eq!(check(&src, true).len(), want, "{class}");
        let call = format!("<?php{PRELUDE}{class}\nfunction f(T $o, C $n) {{ $o->{{$n}}(); }}\n");
        assert_eq!(check(&call, true).len(), 1, "an object is no method name: {class}");
    }
}

#[test]
fn the_postures() {
    let src = |body: &str| format!("<?php{PRELUDE}function f(T $o, array $a, Not $n) {{ {body} }}\n");
    assert!(check(&src("return $o->{$a};"), false).is_empty(), "a tolerated warning");
    assert_eq!(check(&src("return $o->{$n};"), false).len(), 1, "an Error is not one");
    assert_eq!(check(&src("$o->{$a}();"), false).len(), 1, "nor is a refused method name");
    assert_eq!(RuntimePostures::default().final_keyword, steins_contract::normalize::FinalKeyword::Enforced);
}

#[test]
fn the_messages_name_the_position() {
    let one = |params: &str, body: &str| {
        let found = check(&format!("<?php{PRELUDE}function f({params}) {{\n    {body}\n}}\n"), true);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        (found[0].column, found[0].message.clone())
    };
    assert_eq!(
        one("T $o, Not $n", "$o->{$n};"),
        (10, "object of class Not in a dynamic property name — hierarchy fully enumerated (Not), \
              no __toString, not Stringable: PHP raises \"Error: Object of class Not could not be \
              converted to string\"".to_owned())
    );
    assert_eq!(
        one("T $o, E $n", "$o->{$n};").1,
        "object of class E in a dynamic property name — an enum cannot have a __toString: PHP raises \
         \"Error: Object of class E could not be converted to string\""
    );
    assert!(one("array $n", "$$n;").1.starts_with("array in a variable-variable name — "));
    assert_eq!(
        one("T $o, Name|int|null $n", "$o->{$n}();"),
        (10, "dynamic method name is proven Name|int|null, not a string — proven Error (Method name \
              must be a string; a Stringable is not converted)".to_owned())
    );
    // A class nothing declares, as the hint spells it.
    assert!(one("T $o, \\Q\\H $n", "$o->{$n}();").1.starts_with("dynamic method name is proven Q\\H, "));
}
