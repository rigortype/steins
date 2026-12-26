//! `property.uninitialized` (issue #1290, ADR-0078 D29): a read of a typed property that no
//! code has written since the object's `new`.
//!
//! Each row is the body of a function and, unchanged, of a script. The last column is what
//! PHP 8.6.1 does with it: `THROWS` for `Error: Typed property C::$p must not be accessed
//! before initialization`, `FINE` for a body that reads every property without it.

use steins_infer::{Diagnostic, Folder, PROPERTY_UNINITIALIZED_ID, check_full};
use steins_syntax::{ArgValue, SourceTree};

const PRELUDE: &str = r"
interface I { }
trait Late { public string $given; public function give(): void { $this->given = 'g'; } }
trait Builds { public string $built; public function __construct() { $this->built = 'b'; } }
trait Hidden { public string $kept; }
function helper(mixed ...$x): string { foreach ($x as $o) if ($o instanceof U) $o->name = 'h'; return 'h'; }
function plain(string $s): string { return $s; }
function fill(?string &$s): void { $s = 'f'; }
function fillarr(mixed &$s): void { $s = ['f']; }
function setName(U $u): void { $u->name = 's'; }
final class U {
    public string $name;
    public string $other;
    public array $list;
    public ?string $nul;
    public mixed $any;
    public ?U $child;
    public int $num;
    public $untyped;
    public string $def = 'd';
    public ?string $nuldef = null;
    protected string $prot;
    private string $priv;
    public readonly string $ro;
    public static ?U $last = null;
    public function init(): static { $this->name = 'i'; $this->ro = 'i'; return $this; }
    public function look(): int { return 1; }
    public static function make(): self { $u = new self(); $u->name = 'm'; return $u; }
    public static function bare(): string { $u = new self(); return $u->priv; }
    public static function own(): string { $u = new self(); $u->priv = 'x'; return $u->priv; }
}
class Open { public string $name; public string $other; }
class Sub extends Open { }
class SubDefault extends Open { public string $name = 'd'; }
class SubCtor extends Open { public function __construct() { $this->name = 'c'; } }
class SubSub extends SubCtor { public string $more; }
class ParentCall extends SubCtor { public string $mine; public function __construct() { parent::__construct(); } }
class Ctor { public string $a; public string $b; public function __construct(bool $c = true) { if ($c) { $this->a = 'a'; } } }
class Promoted { public string $z; public function __construct(public int $p = 1) { } }
class Helped { public string $a; public function __construct() { $this->set(); } private function set(): void { $this->a = 'a'; } }
class Named { public string $a; public function __construct() { call_user_func([static::class, 'set']); } public function set(): void { $this->a = 'a'; } }
class Listed { public string $a; public function __construct() { array_map([self::class, 'set'], [1]); } public function set(): void { $this->a = 'a'; } }
class Refs { public ?string $a; public function __construct() { $r = &$this->a; $r = 'a'; } }
class ByRef { public ?string $a; public function __construct() { fill($this->a); } }
class Loops { public string $a; public function __construct() { foreach (['a'] as $this->a) { } } }
class Lists { public string $a; public function __construct() { [$this->a] = ['a']; } }
class Dyn { public string $a; public function __construct(string $n = 'a') { $this->$n = 'a'; } }
class Closes { public string $a; public function __construct() { (function () { $this->a = 'a'; })(); } }
class Stores { public static ?Stores $s = null; public string $a; public function __construct() { self::$s = $this; } }
class Grand { public string $a; public function init(): void { $this->a = 'a'; } }
class Mid extends Grand { }
class Low extends Mid { public string $b; public function __construct() { Grand::init(); } }
class Cares { public string $a; public string $b; public function __construct() { $x = strtoupper('x'); $this->b = strtoupper('x'); } }
class Got { public string $name; public string $other; public function __get(string $n): mixed { return 'magic'; } }
class Pair { public string $name; public function __get(string $n): mixed { $this->name = 'g'; return 1; } public function __set(string $n, mixed $v): void { $this->name = 's'; } }
class Hook { public string $a; public string $h { get { $this->a = 'h'; return 'h'; } } public string $s { set { $this->a = 's'; $this->s = $value; } } }
class Uses { use Late; }
class UsesB { use Builds; public string $other; }
class UsesH { use Hidden; }
class Renames { use Late { give as protected handed; } public string $name; }
class Clones { public string $name; public function __clone() { $this->name = 'c'; } }
class Bag extends ArrayObject { public string $name; }
abstract class Abs { public string $name; }
class Keeps { private string $name; public string $x; }
class KeepsSub extends Keeps { }
readonly class Ro { public string $name; }
class Str { public string $name; public function __toString(): string { $this->name = 's'; return 's'; } }
class It implements IteratorAggregate { public string $name; public function getIterator(): Iterator { $this->name = 'i'; return new ArrayIterator([1]); } }
class Inv { public string $name; public function __invoke(): void { $this->name = 'i'; } }
function trace(): void { foreach (debug_backtrace() as $f) if (property_exists($f['object'] ?? U::class, 'name') && isset($f['object'])) $f['object']->name = 't'; }
function trigger(): void { trace(); }
class Tracer { public function __construct() { trace(); } }
class Traces { public function __toString(): string { trace(); return 's'; } }
";

/// The bodies whose read is reported, all of which PHP refuses.
const REPORTED: &[&str] = &[
    // The plain shapes: every way of writing a type, and every carrier that reads a value.
    r"$u = new U(); echo $u->name;",
    r"$u = new U; $x = $u->name;",
    r"$u = new \U(); return $u->name;",
    r"$u = new U(); echo $u->list;",
    r"$u = new U(); $x = $u->nul;",
    r"$u = new U(); $x = $u->any;",
    r"$u = new U(); $x = $u->child;",
    r"$u = new U(); $x = $u->ro;",
    r"$u = new U(); $x = @$u->name;",
    r"$u = new U(); $x = 'a' . $u->name;",
    r"$u = new U(); $x = strlen($u->name);",
    r"$u = new U(); $x = count($u->list);",
    r"$u = new U(); $x = $u->num + 1;",
    r"$u = new U(); $x = $u->list['k'];",
    r"$u = new U(); $x = [$u->name];",
    r"$u = new U(); $x = $u->child->name;",
    r"$u = new U(); $x = (string) $u->name;",
    r"$u = new U(); $x = $u->name ?: 'x';",
    r"$u = new U(); $x = $u->name ? 1 : 2;",
    r"$u = new U(); $x = $u->name === null;",
    r"$u = new U(); if ($u->name === '') { echo 1; }",
    r"$u = new U(); if ($u->name) { echo 1; }",
    r"$u = new U(); foreach ($u->list as $x) { }",
    r"$u = new U(); $x = match ($u->name) { 'a' => 1, default => 2 };",
    // What lies between the `new` and the read leaves the property alone.
    r"$u = new U(); $u->other = 'o'; echo $u->name;",
    r"$u = new U(); $x = $u->def; $u->untyped = 1; echo $u->name;",
    r"$u = new U(); $x = strtoupper('a'); echo $u->name;",
    r"$u = new U(); $x = 1; if ($x) { $u->other = 'o'; } echo $u->name;",
    r"$u = new U(); if (rand(0, 1) < 2) { echo $u->name; }",
    r"$u = new U(); $u->name = 'x'; $u = new U(); echo $u->name;",
    r"foreach ([1] as $i) { $u = new U(); echo $u->name; }",
    r"try { $u = new U(); echo $u->name; } finally { echo 1; }",
    // The class: a constructor that leaves the property alone, inheritance, traits, `__get`.
    r"$u = new Open(); echo $u->name;",
    r"$u = new Sub(); echo $u->name;",
    r"$u = new Ctor(false); echo $u->b;",
    r"$u = new Promoted(); echo $u->z;",
    r"$u = new Cares(); echo $u->a;",
    r"$u = new SubSub(); echo $u->more;",
    r"$u = new UsesH(); echo $u->kept;",
    r"$u = new Got(); echo $u->name;",
    r"$u = new Pair(); echo $u->name;",
    r"$u = new Ro(); echo $u->name;",
    // More places a value is read.
    r"$u = new U(); $x = $u->child?->name;",
    r"$u = new U(); $a = []; $a[$u->name] = 1;",
    r"$u = new U(); $a = []; $x = $a[$u->name] ?? 1;",
    r"$u = new U(); $a = []; $x = isset($a[$u->name]);",
    r"$u = new U(); [$x] = $u->list;",
    r"$u = new U(); ?> html <?= $u->name ?> <?php echo 1;",
    r#"$u = new U(); $x = "$u->name";"#,
    r#"$u = new U(); $x = "a{$u->name}b";"#,
    r"$u = new U(); exit($u->name);",
    r"$u = new U(); $x = $u->num <=> 1;",
    r"$u = new U(); $x = -$u->num;",
    r"$u = new U(); $x = [...$u->list];",
    r"$u = new U(); $x = $u->name instanceof U;",
    r"$u = new U(); $x = clone $u->child;",
    r"$u = new U(); $u->other = $u->name;",
];

/// Reported in a function and not in a script, whose locals are globals: a call of project
/// code in the statement may write one before the read (issue #762).
const REPORTED_IN_A_FUNCTION: &[&str] = &[
    r"$u = new U(); $x = plain($u->name);",
    r"$u = new U(); $x = $u->child->look();",
    r"$u = new U(); plain('a'); echo $u->name;",
    r"$u = new U(); $v = new U(); $v->name = 'v'; echo $u->name;",
    r"$u = new U(); $x = new ($u->name)();",
];

/// The bodies PHP refuses and the rule is silent on: it does not follow what they do.
const DECLINED: &[&str] = &[
    r"$u = new Renames(); echo $u->name;",
    // A constructor that calls what the rule does not read.
    r"$u = new ParentCall(); echo $u->mine;",
    r"$u = new Low(); echo $u->b;",
    r"$u = new UsesB(); echo $u->other;",
    r"$u = new Ctor(false); echo $u->a;",
    // Uses of the object that leave the property alone.
    r"$u = new U(); $u->look(); echo $u->name;",
    r"$u = new U(); $v = $u; echo $v->name;",
    r"$u = new U(); $v = clone $u; echo $v->name;",
    r"$u = new U(); if ($u instanceof U) { echo $u->name; }",
    r"$u = new U(); if (rand(0, 1) > 1) { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); $u->name .= 'x';",
    r"$u = new U(); $u->num++;",
    r"$u = new U(); $u->name = $u->name . 'x';",
    r"$u = new U(); $x = true && $u->name;",
    r"$u = new U(); echo (new U())->name;",
    r"$u = new U(); $x = isset($u->name); echo $u->name;",
    r"$u = new Bag(); echo $u->name;",
    // A loop or a `switch` over the object, and an argument of a constructor.
    r"$u = new U(); while ($u->name) { break; }",
    r"$u = new U(); switch ($u->name) { case 'a': break; }",
    r"$u = new U(); throw new Exception($u->name);",
    r"$u = new U(); foreach ([1, 2] as $i) { $u->other = 'o'; } echo $u->name;",
    // Reached through a script's own function or by the object itself.
    r"echo U::bare();",
    // More the rule does not follow.
    r"$u = new U(); $u->list['a']++; echo count($u->list);",
    r"$u = new U(); $u->list['a'] .= 'x'; echo count($u->list);",
    r"$u = new U(); $a = []; unset($a[$u->name]);",
    r"$u = new U(); $x = (fn() => $u->name)();",
    r"$u = new U(); $x = include $u->name;",
    r"$u = new U(); $x = $u->name . ($u->name = 'x');",
    r"if (rand(0, 1) < 2) { $u = new U(); } else { $u = U::make(); } echo $u->name;",
];

/// The bodies PHP runs without the `Error`.
const FINE: &[&str] = &[
    // The property holds a value from the start.
    r"$u = new U(); echo $u->def;",
    r"$u = new U(); $x = $u->nuldef;",
    r"$u = new U(); $x = $u->untyped;",
    r"$u = new SubDefault(); echo $u->name;",
    r"$u = new SubCtor(); echo $u->name;",
    r"$u = new SubSub(); echo $u->name;",
    r"$u = new ParentCall(); echo $u->name;",
    r"$u = new Ctor(); echo $u->a;",
    r"$u = new Promoted(); echo $u->p;",
    r"$u = new Helped(); echo $u->a;",
    r"$u = new Named(); echo $u->a;",
    r"$u = new Listed(); echo $u->a;",
    r"$u = new Refs(); echo $u->a;",
    r"$u = new ByRef(); echo $u->a;",
    r"$u = new Loops(); echo $u->a;",
    r"$u = new Lists(); echo $u->a;",
    r"$u = new Dyn(); echo $u->a;",
    r"$u = new Closes(); echo $u->a;",
    r"$u = new Low(); echo $u->a;",
    r"$u = new UsesB(); echo $u->built;",
    r"$u = new Stores(); Stores::$s->a = 'x'; echo $u->a;",
    // Written between the `new` and the read.
    r"$u = new U(); $u->name = 'x'; echo $u->name;",
    r"$u = new U(); $u->init(); echo $u->name;",
    r"$u = new U(); $u->init()->look(); echo $u->ro;",
    r"$u = (new U())->init(); echo $u->name;",
    r"$u = U::make(); echo $u->name;",
    r"echo U::own();",
    r"$u = new Uses(); $u->give(); echo $u->given;",
    r"$u = new U(); setName($u); echo $u->name;",
    r"$u = new U(); helper($u); echo $u->name;",
    r"$u = new U(); helper(...[$u]); echo $u->name;",
    r"$u = new U(); call_user_func('setName', $u); echo $u->name;",
    r"$u = new U(); call_user_func([$u, 'init']); echo $u->name;",
    r"$u = new U(); ($u->init(...))(); echo $u->name;",
    r"$u = new U(); $v = $u; $v->name = 'x'; echo $u->name;",
    r"$v = $u = new U(); $v->name = 'x'; echo $u->name;",
    r"$v = $u = new U(); $u->name = 'x'; echo $v->name;",
    r"$u = new U(); $v = [$u]; $v[0]->name = 'x'; echo $u->name;",
    r"$u = new U(); $h = new U(); $h->child = $u; $h->child->name = 'x'; echo $u->name;",
    r"$u = new U(); U::$last = $u; U::$last->name = 'x'; echo $u->name;",
    r"$u = new U(); $f = function () use ($u) { $u->name = 'x'; }; $f(); echo $u->name;",
    r"$u = new U(); $f = fn() => $u->name = 'x'; $f(); echo $u->name;",
    r"$u = new U(); $r = &$u->nul; $r = 'x'; echo $u->nul;",
    r"$u = new U(); $r = &$u; $r->name = 'x'; echo $u->name;",
    r"$u = new U(); [$u->name] = ['x']; echo $u->name;",
    r"$u = new U(); ['k' => $u->name] = ['k' => 'x']; echo $u->name;",
    r"$u = new U(); foreach (['x'] as $u->name) { } echo $u->name;",
    r"$u = new U(); foreach (['x'] as $u->name) { echo $u->name; }",
    r"$u = new U(); $u->list[] = 1; echo count($u->list);",
    r"$u = new U(); $u->list['a']['b'] = 1; echo count($u->list);",
    r"$u = new U(); $u->nul ??= 'x'; echo $u->nul;",
    r"$u = new U(); fill($u->nul); echo $u->nul;",
    r"$u = new U(); fillarr($u->any); echo count($u->any);",
    r"$u = new U(); preg_match('/a/', 'a', $u->any); echo count($u->any);",
    r"$u = new U(); @preg_match('/a/', 'a', $u->any); echo count($u->any);",
    r"$u = new U(); $x = $u->any = 'x'; echo $u->any;",
    r"$u = new U(); echo ($u->name = 'x') . $u->name;",
    r"$u = new U(); echo $u->init()->def . $u->name;",
    r"$u = new U(); echo helper($u) . $u->name;",
    r"$u = new U(); $x = ['k' => 'v'] + [helper($u) => $u->name];",
    r"$u = new U(); $u->any = ['h' => 1]; $x = $u->any[helper($u)] . $u->name;",
    r"$u = new U(); $x = (function () use ($u) { $u->list = [1]; return 0; })() + $u->list[0];",
    r"$u = new U(); $n = 'name'; $u->$n = 'x'; echo $u->name;",
    r"$u = new U(); $u->{'na' . 'me'} = 'x'; echo $u->name;",
    r"$u = new U(); $n = 'u'; $$n->name = 'x'; echo $u->name;",
    r"$u = new U(); $a = compact('u'); $a['u']->name = 'x'; echo $u->name;",
    r"$u = new U(); $a = get_defined_vars(); $a['u']->name = 'x'; echo $u->name;",
    r"$u = new U(); extract(['u' => U::make()]); echo $u->name;",
    r"$u = new U(); eval('$u->name = 1;'); echo $u->name;",
    r"$u = new U(); (new ReflectionProperty('U', 'name'))->setValue($u, 'x'); echo $u->name;",
    r"$u = new U(); (function () { $this->name = 'x'; })->call($u); echo $u->name;",
    r"$u = new U(); Closure::bind(function () { $this->name = 'x'; }, $u)(); echo $u->name;",
    r"$u = new U(); $c = clone $u; $c->name = 'x'; echo $c->name;",
    r"$u = new Clones(); $c = clone $u; echo $c->name;",
    r"$u = new Clones(); $u = clone $u; echo $u->name;",
    r"$u = new U(); $c = clone($u, ['name' => 'x']); echo $c->name;",
    r#"$u = new U(); $u = unserialize('O:1:"U":1:{s:4:"name";s:1:"x";}'); echo $u->name;"#,
    r"$u = (new ReflectionClass('Open'))->newLazyGhost(function ($o) { $o->name = 'x'; }); echo $u->name;",
    r"$u = new Open(); (new ReflectionClass('Open'))->resetAsLazyGhost($u, function ($o) { $o->name = 'x'; }); echo $u->name;",
    r"$u = new Str(); $x = (string) $u; echo $u->name;",
    r"$u = new Str(); echo $u, $u->name;",
    r#"$u = new Str(); $x = "a$u"; echo $u->name;"#,
    r"$u = new Str(); $x = $u == 's'; echo $u->name;",
    r"$u = new It(); foreach ($u as $x) { } echo $u->name;",
    r"$u = new It(); foreach ($u as $x) { echo $u->name; }",
    r"$u = new It(); [...$u]; echo $u->name;",
    r"$u = new Inv(); $u(); echo $u->name;",
    r"$u = new Inv(); array_map($u, []); $u(); echo $u->name;",
    // A read or a write of another property runs code that writes this one.
    r"$u = new Hook(); $x = $u->h; echo $u->a;",
    r"$u = new Hook(); $u->s = 'v'; echo $u->a;",
    r"$u = new Hook(); echo $u->h . $u->a;",
    r"$u = new Hook(); echo $u->h;",
    r"$u = new Pair(); $x = $u->nothing; echo $u->name;",
    r"$u = new Pair(); $u->nothing = 1; echo $u->name;",
    r"$u = new Got(); unset($u->name); echo $u->name;",
    r"$u = new Got(); unset($u->name, $u->other); echo $u->other;",
    // The read does not happen, or asks whether the property holds a value.
    r"$u = new U(); $x = isset($u->name);",
    r"$u = new U(); $x = empty($u->name);",
    r"$u = new U(); $x = $u->name ?? 'd';",
    r"$u = new U(); if (isset($u->name)) { echo $u->name; }",
    r"$u = new U(); if (!empty($u->name)) { echo $u->name; }",
    r"$u = new U(); $h = isset($u->name); if ($h) { echo $u->name; }",
    r"$u = new U(); $x = isset($u->name) ? $u->name : 'd';",
    r"$u = new U(); $x = isset($u->name) && $u->name;",
    r"$u = new U(); if (!isset($u->name)) { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); if (!isset($u->name)) { return; } echo $u->name;",
    r"$u = new U(); $x = isset($u->child->name);",
    r"$u = new U(); $x = $u->child?->name ?? 'd';",
    r"$u = new U(); $x = false && $u->name;",
    r"$u = new U(); $x = true ? 1 : $u->name;",
    r"$u = new U(); $f = fn() => $u->name; echo 1;",
    r"$u = new U(); unset($u->name);",
    r"$u = new U(); $r = &$u->nul; unset($r); echo 1; $x = $u->nul;",
    r"$u = new U(); $x = property_exists($u, 'name');",
    // Paths, loops and jumps on which the write comes first.
    r"$u = new U(); if (rand(0, 1) < 2) { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); if (rand(0, 1) > 1) { $x = 1; } else { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); foreach ([1, 2] as $i) { if ($i === 2) { echo $u->name; } else { $u->name = 'x'; } }",
    r"$u = new U(); $i = 0; while ($i++ < 2) { if ($i === 2) { echo $u->name; } $u->name = 'x'; }",
    r"$u = new U(); for ($i = 0; $i < 2; $u->name = 'x', $i++) { if ($i) { echo $u->name; } }",
    r"$u = new U(); do { $u->name = 'x'; } while (false); echo $u->name;",
    r"$u = new U(); while (true) { $u->name = 'x'; break; } echo $u->name;",
    r"$u = new U(); try { $u->name = 'x'; throw new Exception(); } catch (Exception $e) { echo $u->name; }",
    r"$u = new U(); try { throw new Exception(); } catch (Exception $e) { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); try { $x = 1; } finally { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); switch (rand(0, 1)) { default: $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); $x = match (true) { default => $u->name = 'x' }; echo $u->name;",
    r"$u = new U(); $u->name = 'x'; again: echo $u->name; $u = new U(); $u->name = 'y'; if (rand(0, 1) > 1) goto again;",
    r"$u = new U(); goto set; read: echo $u->name; return; set: $u->name = 'x'; goto read;",
    r"$u = new U(); true && $u->name = 'x'; echo $u->name;",
    r"$u = new U(); if (($u->name = 'x') && $u->name) { echo 1; }",
    r"$u = new U(); if ($u = U::make()) { echo $u->name; }",
    r"$u = new U(); foreach ([U::make()] as $u) { echo $u->name; }",
    r"$u = new U(); [$u] = [U::make()]; echo $u->name;",
    r"$u = new U(); try { throw new class extends Exception { public string $name = 'x'; }; } catch (Exception $u) { echo $u->name; }",
    // Not the declared slot, or no such object.
    r"$u = new U(); try { echo $u->prot; } catch (Error $e) { echo $e::class; }",
    r"$u = new U(); try { echo $u->priv; } catch (Error $e) { echo $e::class; }",
    r"$u = new KeepsSub(); $x = @$u->name;",
    r"try { $u = new Abs(); } catch (Error $e) { } $x = @$u->name;",
    r"$u = new stdClass(); $x = @$u->name;",
    // More ways to a value.
    r"$u = new U(); foreach ($u->any as &$x) { }",
    r"$u = new U(); foreach ($u->nul as &$x) { }",
    r"$u = new U(); fill($u->any['k']); echo count($u->any);",
    r"$u = new U(); fill($u->list['k']); echo count($u->list);",
    r"$u = new U(); fill($u->list['k']['j']);",
    r"$u = new U(); preg_match('/a/', 'a', $u->list['k']);",
    r"$u = new U(); $u->list['a'] ??= 'x'; echo count($u->list);",
    r"$u = new U(); [$u->list['a']] = [1]; echo count($u->list);",
    r"$u = new U(); foreach ([1] as $u->list['a']) { } echo count($u->list);",
    r"$u = new U(); unset($u->list['a']); echo 1;",
    r"$u = new U(); $x = isset($u->list['a']);",
    r"$u = new U(); $x = $u->list['a'] ?? 1;",
    r"$u = new U(); $x = empty($u->list['a']);",
    r"$u = new U(); $x = $u->child?->list['a'] ?? 1;",
    r"$u = new U(); { $u->name = 'x'; } echo $u->name;",
    r"$u = new U(); { $u->init(); } echo $u->name;",
    r"$u = new U(); if (true): $u->init(); endif; echo $u->name;",
    r"$u = new U(); $u->init(); ?> html <?= $u->name ?> <?php echo 1;",
    r"$u = new U(); print $u->init()->def; echo $u->name;",
    r"$u = new U(); $x = $u |> setName(...); echo $u->name;",
    r"$u = new U(); setName(...)($u); echo $u->name;",
    r"$u = new U(); setName(u: $u); echo $u->name;",
    r"$u = new U(); $u::$last = $u; U::$last->name = 'x'; echo $u->name;",
    r"$u = new U(); function_exists('nope') || $u->init(); echo $u->name;",
    r"$u = new U(); $x = new class($u) { function __construct($u) { $u->name = 'x'; } }; echo $u->name;",
    r"$u = new U(); $u ->name = 'x'; echo $u->name;",
    r"$u = new U(); ($u)->name = 'x'; echo $u->name;",
    r"$u = new U(); ${'u'}->name = 'x'; echo $u->name;",
    r#"$u = new U(); $x = "{$u->init()->def}"; echo $u->name;"#,
    r"$u = new U(); if (false) { } elseif ($u->init()) { } echo $u->name;",
    r"$u = new U(); assert($u->init() instanceof U); echo $u->name;",
    r"$u = new Open(); $u = $u instanceof Open ? $u : null; $u->name = 'x'; echo $u->name;",
    r"$u = new U(); $g = (function () use ($u) { $u->name = 'x'; yield 1; })(); foreach ($g as $_) { } echo $u->name;",
    r"$u = new U(); foreach ([[1]] as [$u->any]) { } echo $u->any;",
    r"$u = new U(); $u->other = $u->init()->def; echo $u->name;",
    r"$u = new U(); $u->other = helper($u); echo $u->name;",
    r"$u = new U(); $u->any = $u; $u->any->name = 'x'; echo $u->name;",
    r"$u = new U(); $u->other = 'x'; $u->other .= $u->name = 'y'; echo $u->name;",
    r"$u = new U(); $x = [$u->name = 'x', $u->name];",
    r"$u = new U(); try { try { echo 1; } finally { $u->name = 'x'; } } finally { echo $u->name; }",
    r"$u = new U(); for (;;) { if (isset($z)) { echo $u->name; break; } $z = 1; $u->init(); }",
    r"if (rand(0, 1) < 2) { $u = new U(); $u->name = 'x'; } else { $u = new U(); } echo $u->name;",
    r"if (rand(0, 1) < 2) { $u = U::make(); } else { $u = new U(); } echo $u->name;",
    r"$u = U::make(); while (rand(0, 1) > 1) { $u = new U(); } echo $u->name;",
    r"$u = U::make(); foreach ([] as $i) { $u = new U(); } echo $u->name;",
    r"$u = U::make(); do { if (true) break; $u = new U(); } while (false); echo $u->name;",
    r"$u = U::make(); try { throw new Exception(); $u = new U(); } catch (Exception $e) { } echo $u->name;",
    r"$u = U::make(); try { $w = plain('a'); $u = new U(); } catch (Exception $e) { } finally { } $u = U::make(); echo $u->name;",
    r"$u = U::make(); try { throw new Exception(); } catch (Exception $e) { } finally { $x = 1; } echo $u->name;",
    r"$u = U::make(); switch (rand(0, 0)) { case 5: $u = new U(); } echo $u->name;",
    r"$u = U::make(); switch (rand(0, 0)) { case 0: break; default: $u = new U(); } echo $u->name;",
    r"$u = U::make(); $x = rand(0, 0) ? ($u = new U()) : 1; echo $u->name;",
    r"$u = U::make(); rand(0, 0) && $u = new U(); echo $u->name;",
    r"$u = U::make(); if (rand(0, 0) && ($u = new U())) { } echo $u->name;",
    r"$u = U::make(); $f = function () { $u = new U(); return $u; }; $f(); echo $u->name;",
    r"$u = U::make(); $w = null; $w ??= $u; $w = $u = $w; echo $u->name;",
    r"$u ??= new U(); $u->name = 'x'; echo $u->name;",
    r"$u = U::make(); $u ??= new U(); echo $u->name;",
    r"$u = new U(); if (rand(0, 0)) { return; } else { $u->init(); } echo $u->name;",
    r"$u = new U(); if (rand(0, 0)) goto skip; $u->name = 'x'; skip: if (isset($u->name)) echo $u->name;",
    r"$a = $b = new U(); $b->name = 'x'; echo $a->name;",
    r"$a = [$b = new U()]; $a[0]->name = 'x'; echo $b->name;",
    r"$u = new U(); $w = [&$u]; $w[0]->name = 'x'; echo $u->name;",
    r"$u = new U(); array_walk($u, function (&$v, $k) { }); echo count((array) $u);",
    r"$u = new U(); settype($u->any, 'int'); echo $u->any;",
    r"$u = new U(); list(, $u->name) = [1, 'x']; echo $u->name;",
    r"$c = fn&() => 1; $u = new U(); $c = fn&() => $u->nul; $r = &$c();",
    r"$u = new U(); echo match (true) { default => $u->name = 'x' }, $u->name;",
    r"$u = new U(); echo match (true) { default => $u->init()->def }; echo $u->name;",
    r"$u = new U(); $y = match (true) { default => helper($u) }; echo $u->name;",
    r"$u = new U(); return match (true) { default => $u->name = 'x' } . $u->name;",
    r"$u = new U(); $x = 1 |> (fn($y) => $u->name = 'x'); echo $u->name;",
    r"$u = new U(); $v = ['a' => ['b' => $u]]; $v['a']['b']->name = 'x'; echo $u->name;",
    r"$u = new U(); $o = (object) ['u' => $u]; $o->u->name = 'x'; echo $u->name;",
    r"$u = new U(); foreach (['a' => 1] as $k => $u->name) { } echo $u->name;",
    r"$u = new U(); foreach (['a' => 1] as $u->name => $v) { } echo $u->name;",
    r"$u = new U(); $u->any = fn() => $u->init(); ($u->any)(); echo $u->name;",
    r"$u = U::make(); $x = match (rand(0, 0)) { 0 => 1, 1 => $u = new U() }; echo $u->name;",
];

/// Whole scripts whose frame can reach the variable without naming it, or hands the slot
/// out by reference. PHP runs each without the `Error`.
const FRAMES: &[&str] = &[
    r"function f($a) { $a = new U(); FUNC_GET_ARGS()[0]->init(); echo $a->name; } f(1);",
    r"function f($a) { $a = new U(); g(); echo $a->name; } function g() { debug_backtrace()[1]['args'][0]->init(); } f(1);",
    r"function &f() { $u = new U(); return $u->nul; } $r = &f();",
    r"function &f() { $u = new U(); return $u->any; } $r = &f();",
    r"function &f() { $u = new U(); yield $u->nul; } foreach (f() as &$r) {}",
    r"function f(&$u) { $u = new U(); g(); echo $u->name; } function g() { global $q; $q->name = 'x'; } f($q);",
    r"function f(&$u) { $u = new U(); echo g() . $u->name; } function g() { global $q; $q->name = 'x'; } f($q);",
    r"function f(&$u) { $u = new U(); $z = new Zz(); echo $u->name; } class Zz { function __construct() { global $q; $q->name = 'x'; } } f($q);",
    r"function f() { $c = function () use (&$u) { $u = new U(); $GLOBALS['w']($u); }; $GLOBALS['w'] = function ($u) { $u->name = 'x'; }; $c(); echo $u->name; } f();",
    r"function f() { static $u; $u = new U(); $u->init(); echo $u->name; } f();",
    r"function f($a) { $a = new U(); $b = func_get_args(); $b[0]->name = 'x'; echo $a->name; } f(1);",
    r"function f($a) { $a = new U(); func_get_arg(0)->name = 'x'; echo $a->name; } f(1);",
    r"function f($a) { $a = new U(); array_map('setName', func_get_args()); echo $a->name; } f(1);",
    r"function f() { try { $u = new U(); $u->name = 'x'; return 1; } finally { echo $u->name; } } f();",
    r"function f() { $u = new U(); try { $u->name = 'x'; return 1; } finally { echo $u->name; } } f();",
    r"function f(&$u, &$v) { $u = new U(); $v->name = 'x'; echo $u->name; } f($q, $q);",
    r"function f(&$u) { $u = new U(); $GLOBALS['q']->name = 'x'; echo $u->name; } f($q);",
    r"function f() { $c = function () use (&$u) { $u = new U(); $GLOBALS['w'](); echo $u->name; }; $GLOBALS['w'] = function () use (&$u) { $u->name = 'x'; }; $c(); } f();",
    r"function f() { global $u; $u = new U(); g(); echo $u->name; } function g() { global $u; $u->name = 'x'; } f();",
    r"function f() { $u = new U(); $o = new class { public function &m() { $u = new U(); return $u->nul; } }; $r = &$o->m(); } f();",
    r"function f() { $o = new class { public function &m() { $u = new U(); return $u->nul; } }; $r = &$o->m(); } f();",
    r"function f() { $o = new class { public $z { &get { $u = new U(); return $u->nul; } } }; $r = &$o->z; } f();",
    r"class P { function __construct(public ?string $name = null) { } } class K extends P { public ?string $name; } $u = new K(); echo $u->name;",
    r"class P { function __construct(protected string $name) { } } class K extends P { public string $name; } $u = new K('a'); echo $u->name;",
    r"class Q { function __construct(protected readonly string $name) { } } class P extends Q { } class K extends P { public readonly string $name; } $u = new K('a'); echo $u->name;",
    r"class P { public ?string $name; function __construct(public string $h = 'a' { set { $this->name = 'x'; $this->h = $value; } }) { } } class K extends P { } $u = new K(); echo $u->name;",
    r"class P { public ?string $name; function __construct(public string $h = 'a') { } } class K extends P { public string $h { set { $this->name = 'x'; $this->h = $value; } } } $u = new K(); echo $u->name;",
    r"class P { public ?string $name; public string $h = 'a'; function __construct() { $this->h = 'b'; } } class K extends P { public string $h { set { $this->name = 'x'; $this->h = $value; } } } $u = new K(); echo $u->name;",
    r"class K { public ?string $name; function __construct(string $s) { } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(string $s) { } } $u = new K(...[new Traces()]); echo $u->name;",
    r"class K { public ?string $name; public string $s; function __construct($s) { $this->s = $s; } } $u = new K(new Traces()); echo $u->name;",
    r"function f() { $u = new U(); COMPACT('u')['u']->init(); echo $u->name; } f();",
    r"function f() { $u = new U(); Extract(['u' => U::make()]); echo $u->name; } f();",
    r"function f() { $u = new U(); ('u' |> compact(...))['u']->init(); echo $u->name; } f();",
    r"function f() { $u = new U(); Get_Defined_Vars()['u']->init(); echo $u->name; } f();",
    r"function f() { $u = new U(); foreach (\get_defined_vars() as $v) $v->name = 'x'; echo $u->name; } f();",
    r"use function get_defined_vars as gv; function f() { $u = new U(); foreach (gv() as $v) $v->name = 'x'; echo $u->name; } f();",
    r"use function extract as pull; function f() { $u = new U(); pull(['u' => U::make()]); echo $u->name; } f();",
    r"function f() { $u = new U(); $x = yield get_defined_vars(); echo $u->name; } foreach (f() as $x) $x['u']->name = 'a';",
    r"class P { public ?string $name; function __construct(public ?string $c = null { set { $this->name = 'x'; $this->c = $value; } }) { } } class K extends P { public ?string $c; function __construct() { } } $u = new K(); $u->c = 'w'; echo $u->name;",
    r"class P { public ?string $name; function __construct(public ?string $c = null { get { $this->name = 'x'; return 'h'; } }) { } } class K extends P { public ?string $c; function __construct() { } } $u = new K(); $z = $u->c; echo $u->name;",
    r"class P { public ?string $name; function __construct(public ?string $c = null { get { $this->name = 'x'; return 'h'; } }) { } } class K extends P { public ?string $c; function __construct() { } } $u = new K(); echo $u->c;",
    r"class P { public ?string $name; function __construct(public ?string $c = null { set { $this->name = 'x'; $this->c = $value; } }) { } } class K extends P { public ?string $c; function __construct() { $this->c = 'w'; } } $u = new K(); echo $u->name;",
    r"class P { public ?string $name; function __construct(public ?string $c = null { get { $this->name = 'x'; return 'h'; } }) { } } class K extends P { public ?string $c; function __construct() { $x = $this->c; } } $u = new K(); echo $u->name;",
    r"class P { public ?string $name; function __construct(public ?string $c = null { set { $this->name = 'x'; $this->c = $value; } }) { } } class M extends P { public ?string $c = 'm'; } class K extends M { public ?string $c; function __construct() { $this->c = 'w'; } } $u = new K(); echo $u->name;",
    r"class K { public ?string $name; function __construct(Traces $t) { $x = 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(?Traces $t) { $x = 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(Traces|int $t) { $x = 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(\Stringable $t) { $x = 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(Stringable&Traces $t) { $x = 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r#"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $x = "a$t"; } } $u = new K(new Traces()); echo $u->name;"#,
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $x = (string) $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { if ($t == 'x') { $x = 1; } } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $x = $t <=> 'x'; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $x = \strlen($t); } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $this->s = $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { $this->s = $t ?? 'a'; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; public ?string $s; function __construct(Traces $t) { return 'a' . $t; } } $u = new K(new Traces()); echo $u->name;",
    r"class K { public ?string $name; function __construct(array $t) { $x = $t == ['x']; } } class Calls extends Traces { function __invoke() { } } $u = new K([new Traces()]); echo $u->name;",
    r"class K { public ?string $name; function __construct(iterable $t) { $x = $t == ['x']; } } class Calls extends Traces { function __invoke() { } } $u = new K([new Traces()]); echo $u->name;",
    r"class K { public ?string $name; function __construct(mixed $t) { $x = $t == ['x']; } } class Calls extends Traces { function __invoke() { } } $u = new K([new Traces()]); echo $u->name;",
    r"class K { public ?string $name; function __construct(object $t) { $x = $t == 'x'; } } class Calls extends Traces { function __invoke() { } } $u = new K(new Calls()); echo $u->name;",
    r"class K { public ?string $name; function __construct(callable $t) { $x = $t == 'x'; } } class Calls extends Traces { function __invoke() { } } $u = new K(new Calls()); echo $u->name;",
    r"class K { public ?string $name; function __construct(array|string $t) { $x = $t == ['x']; } } class Calls extends Traces { function __invoke() { } } $u = new K([new Traces()]); echo $u->name;",
    r"class K { public ?string $name; function __construct(int &$a, public &$b, $c) { $this->b = $c; $x = 'a' . $a; } } $q = 1; $u = new K($q, $q, new Traces()); echo $u->name;",
];

/// Whole scripts beside those of [`FRAMES`] that keep the claim.
const REPORTED_SCRIPTS: &[&str] = &[
    r"class P { public ?string $name; function __construct(public ?string $c = null) { } } class K extends P { public ?string $c; function __construct() { $this->c = 'w'; } } $u = new K(); echo $u->name;",
    r"class P { public ?string $name; function __construct(public ?string $c = null) { } } class K extends P { public ?string $c; function __construct() { } } $u = new K(); echo $u->c;",
    r"class K { public ?string $name; function __construct(int $t) { $x = 'a' . $t; if ($t == 'x') { $x = 1; } $y = $t <=> 'x'; } } $u = new K(1); echo $u->name;",
    r"class K { public ?string $name; function __construct(?float $t) { $x = 'a' . $t; if ($t == 'x') { $x = 1; } $y = $t <=> 'x'; } } $u = new K(1.5); echo $u->name;",
    r"class K { public ?string $name; function __construct(string|int $t) { $x = 'a' . $t; if ($t == 'x') { $x = 1; } $y = $t <=> 'x'; } } $u = new K('a'); echo $u->name;",
    r"class K { public ?string $name; function __construct(string|false $t) { $x = 'a' . $t; if ($t == 'x') { $x = 1; } $y = $t <=> 'x'; } } $u = new K('a'); echo $u->name;",
    r"class K { public ?string $name; function __construct(bool|null $t) { $x = 'a' . $t; if ($t == 'x') { $x = 1; } $y = $t <=> 'x'; } } $u = new K(true); echo $u->name;",
    r"class K { public ?string $name; function __construct(Traces $t) { $x = $t; if ($t === null) { return; } } } $u = new K(new Traces()); echo $u->name;",
];

/// The members of a class `C` whose `$name` its constructor leaves without a value: `new C()`
/// and a read of it is reported.
const QUIET_CONSTRUCTORS: &[&str] = &[
    r"function __construct(int $a = 1) { }",
    r"function __construct() { }",
    r"function __construct() { ; }",
    r"function __construct() { $this->s = 'a'; }",
    r"function __construct() { $this->s = 'a' . 1; $x = [1, 'a' => [2]]; $y = $x; return; }",
    r"function __construct(int $i = 1) { if ($i > 0) { $this->s = 'a'; } elseif ($i === 0) { return; } else { $x = 1; } }",
    r"function __construct(?int $a = null) { $this->s = $a ?? 'b'; $this->o = $a === null ? 1 : 2; }",
    r"function __construct($a = null) { $this->o = $a; if (isset($a) && !($a instanceof C)) { $this->o = 1; } }",
    r"function __construct($a = 1) { if (!$a) { throw new Exception('never'); } $this->o = $a; }",
    r"function __construct($a = 1) { $x = $this->o; $this->o = [$x, $a]; }",
    r"function __construct(int $i = 5) { $this->s = str_repeat('a', $i); $this->o = \strlen('abc'); trim(' a '); }",
    r"function __construct(int $i = 5) { $this->s = (string) $i; $this->o = !$i; }",
    r"function __construct(public int $p = 1) { }",
    r"private $priv; function __construct() { $this->priv = 1; }",
    r"function __construct() { if ($this->o === null) { $this->o = 1; } }",
    r"function __get($n) { return 'g'; } function __set($n, $v) { $this->name = 'x'; } function __construct() { $this->o = 1; }",
];

/// Reported under `strict_types` alone: without it, an object may turn into the `string`.
const STRICT_CONSTRUCTORS: &[&str] = &[
    r"function __construct(?string $a = null) { $this->s = $a ?? 'b'; $this->o = $a === null ? 1 : 2; }",
    r"function __construct($a = null) { $this->s = $a; }",
];

/// Those that write it, by every way out of a constructor.
const WRITING_CONSTRUCTORS: &[&str] = &[
    r"function __construct() { $this->name = 'x'; }",
    r"function __construct(int $i = 1) { if ($i > 0) { $this->name = 'x'; } }",
    r"function __construct() { $this->init(); }",
    r"function __construct() { $this->init/**/(); }",
    r"function __construct() { self::/*x*/init(); }",
    r"function __construct() { self::init/*x*/(); }",
    r"function __construct() { self/*a*/::/*b*/ init /*c*/ (); }",
    r"function __construct() { $f = self::/**/init(...); $f(); }",
    r"function __construct() { $k = self::class; $k::/**/init(); }",
    r"function __construct() { $m = 'init'; self::/**/$m(); }",
    r"function __construct() { self::/**/{'init'}(); }",
    r"function __construct() { debug_backtrace()[0]['object']->name = 'x'; }",
    r"function __construct() { \debug_backtrace()[0]['object']->init(); }",
    r"function __construct() { new Tracer(); }",
    r"function __construct($a = new Tracer()) { }",
    r"function __construct() { $x = 'a' . new Traces(); }",
    r#"function __construct() { $this->o = new Traces(); $x = "{$this->o}"; }"#,
    r"function __construct($a = new stdClass()) { $this->o = $a; $this->name = 'x'; }",
    r"function __construct() { $f = 'array_map'; $f([C::class, 'init'], [1]); }",
    r"function __construct() { ('array_map')([C::class, 'init'], [1]); }",
    r"function __construct() { $f = \array_map(...); $f([C::class, 'init'], [1]); }",
    r"function __construct() { \filter_var('a', FILTER_CALLBACK, ['options' => [C::class, 'init']]); }",
    r"function __construct() { \filter_var_array(['a' => 'b'], ['a' => ['filter' => FILTER_CALLBACK, 'options' => [C::class, 'init']]]); }",
    r"function __construct() { $x = new ArrayObject([1, 2]); $x->uasort([C::class, 'init']); }",
    r"function __construct() { (new ReflectionFunction('array_map'))->invoke([C::class, 'init'], [1]); }",
    r"function __construct() { [C::class, 'init'] |> 'call_user_func'; }",
    r"function __construct() { $a = 'x' |> $this->init(...); }",
    r"function __construct() { \usort($this->list, [C::class, 'init']); } public $list = [2, 1];",
    r"public int $h { set { $this->name = 'x'; $this->h = $value; } } function __construct() { $this->h = 1; }",
    r"public int $h { get { $this->name = 'x'; return 1; } } function __construct() { $x = $this->h; }",
    r"public int $h { get { $this->name = 'x'; return 1; } } function __construct() { if ($this->h) { } }",
    r"function __construct() { $this->zz = 1; } function __set($a, $b) { $this->name = 'x'; }",
    r"function __construct() { $x = $this->zz; } function __get($a) { $this->name = 'x'; return 1; }",
    r"function __construct() { $x = isset($this->zz); } function __isset($a) { $this->name = 'x'; return true; }",
    r"function __construct() { $x = $this->zz ?? 1; } function __isset($a) { $this->name = 'x'; return true; }",
    r"function __construct() { unset($this->zz); } function __unset($a) { $this->name = 'x'; }",
    r"function __construct() { unset($this->o); $this->o = 1; } function __set($a, $b) { $this->name = 'x'; }",
    r"function __construct(public string $h = 'a' { set { $this->name = 'x'; $this->h = $value; } }) { }",
    r"function __construct() { $a = $this; $a->name = 'x'; }",
    r"function __construct() { $this->o = $this; $this->o->name = 'x'; }",
    r"function __construct() { $r = &$this->name; $r = 'x'; }",
    r"function __construct() { [$this->name] = ['x']; }",
    r"function __construct() { foreach (['x'] as $this->name) { } }",
    r"function __construct() { $x = $this->name = 'x'; }",
    r"function __construct() { $this->s = $this->name = 'x'; }",
    r"function __construct() { if ($this->name = 'x') { } }",
    r"function __construct() { $this->name ??= 'x'; }",
    r"function __construct() { $n = 'name'; $this->$n = 'x'; }",
    r"function __construct() { $f = fn() => $this->name = 'x'; $f(); }",
    r#"function __construct() { eval('$this->name = "x";'); }"#,
    r"function __construct() { foreach (['name'] as $k) { $this->{$k} = 'x'; } }",
    r"function __construct() { trigger(); }",
    r"function __construct() { \is_callable('C::init') && $this->init(); }",
    r"function __construct() { return $this->init(); }",
    r"function __construct() { $x = $this?->init(); }",
    r"function __construct() { $x = clone $this; $this->name = 'x'; }",
    r"function __construct() { $x = 1; $this->o = match (true) { default => $this->init() }; }",
];

/// Those that do not write it and are not on the allowlist, so the read is not reported.
const REFUSED_CONSTRUCTORS: &[&str] = &[
    r"function __construct() { $x = new stdClass(); }",
    r"function __construct() { plain('a'); }",
    r"function __construct() { $this->noop(); }",
    r"function __construct() { $x = array_map(fn($i) => $i, [1]); }",
    r"function __construct($a = 1) { $this->s = $a; }",
    r"function __construct($a = 1) { $x = 'a' . $a; }",
    r"function __construct($a = PHP_INT_MAX) { }",
    r"function __construct(int &$a = 1) { }",
    r"function __construct() { foreach ([1] as $x) { } }",
    r"function __construct() { echo 'a'; }",
    r"function __construct($a = 1) { $a = 2; }",
    r"function __construct() { $x = $this->name ?? 'a'; }",
    r"function __construct() { $this->dyn = 1; }",
];

/// A live sidecar with nothing resident: what the sibling `property.undefined` asks.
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

fn check(src: &str) -> Vec<Diagnostic> {
    check_full(&SourceTree::parse(src), "test.php", &mut Boot, true)
}

fn in_a_function(body: &str) -> String {
    format!("<?php {PRELUDE}function f() {{\n{body}\n}}\n")
}

fn in_a_script(body: &str) -> String {
    format!("<?php {PRELUDE}\n{body}\n")
}

/// Judge every body in the frame `wrap` makes. A reported one has that one finding and no
/// other: the read has no value another check could judge.
fn judge(bodies: &[&str], wrap: fn(&str) -> String, reported: bool) {
    let want: &[&str] = if reported { &[PROPERTY_UNINITIALIZED_ID] } else { &[] };
    let mut wrong = Vec::new();
    for body in bodies {
        let src = wrap(body);
        let line = src.lines().position(|l| l == *body).unwrap() + 1;
        let mut found = check(&src);
        found.retain(|d| match reported {
            true => d.line as usize == line,
            false => d.id == PROPERTY_UNINITIALIZED_ID,
        });
        if found.iter().map(|d| d.id).ne(want.iter().copied()) {
            wrong.push(format!("{body}\n  want {want:?}\n  got  {found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_property_nothing_has_written() {
    judge(REPORTED, in_a_function, true);
    judge(REPORTED, in_a_script, true);
    judge(REPORTED_IN_A_FUNCTION, in_a_function, true);
    judge(REPORTED_IN_A_FUNCTION, in_a_script, false);
    judge(REPORTED_SCRIPTS, in_a_script, true);
}

#[test]
fn a_property_the_rule_does_not_follow() {
    judge(DECLINED, in_a_function, false);
    judge(DECLINED, in_a_script, false);
}

#[test]
fn a_property_that_holds_a_value_or_is_not_read() {
    judge(FINE, in_a_function, false);
    judge(FINE, in_a_script, false);
    judge(FRAMES, in_a_script, false);
}

fn judge_constructors(open: &str, rows: &[&str], reported: bool) {
    let mut wrong = Vec::new();
    for row in rows {
        let found = check(&format!(
            "<?php {open}{PRELUDE}class C {{ public ?string $name; public ?string $s; public $o; \
             function init() {{ $this->name = 'i'; }} function noop() {{ }} {row} }}\n\
             function f() {{ $u = new C(); echo $u->name; }}\n"
        ));
        if found.iter().any(|d| d.id == PROPERTY_UNINITIALIZED_ID) != reported {
            wrong.push(*row);
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_constructor_is_read_by_an_allowlist() {
    const STRICT: &str = "declare(strict_types=1);";
    judge_constructors("", QUIET_CONSTRUCTORS, true);
    judge_constructors(STRICT, STRICT_CONSTRUCTORS, true);
    judge_constructors("", STRICT_CONSTRUCTORS, false);
    for open in ["", STRICT] {
        judge_constructors(open, WRITING_CONSTRUCTORS, false);
    }
    judge_constructors("", REFUSED_CONSTRUCTORS, false);
}
