//! A write through a receiver known only as a declared lower bound (issue #1219):
//! a subclass may redeclare the property with a `set` hook that accepts a wider
//! type, so `type.property-mismatch` is a proof only where no class that can stand
//! in for the receiver hooks the property. Every row below was run on PHP 8.6.0.

use steins_db::{Project, SourceFile, SteinsDatabase};
use steins_infer::{Diagnostic, NoFold, PROP_MISMATCH_ID, check_project};

fn findings(src: &str) -> Vec<Diagnostic> {
    findings_in(&[src])
}

fn findings_in(sources: &[&str]) -> Vec<Diagnostic> {
    let db = SteinsDatabase::default();
    let inputs = sources
        .iter()
        .enumerate()
        .map(|(i, src)| SourceFile::new(&db, format!("f{i}.php"), (*src).to_owned()))
        .collect();
    let project = Project::new(
        &db,
        inputs,
        steins_db::ProjectLayout::fallback(),
        steins_db::PluginFacts::none(),
    );
    check_project(&db, project, &mut NoFold)
        .into_iter()
        .filter(|d| d.id == PROP_MISMATCH_ID)
        .collect()
}

const SUB: &str = "class Sub extends Open { public int $n { set(int|string $v) { $this->n = (int) $v; } } }\n";

/// The issue's snippet: PHP prints `OK`.
#[test]
fn non_final_receiver_with_a_widening_subclass_is_quiet() {
    let src = format!(
        "<?php\ndeclare(strict_types=1);\nclass Open {{ public int $n = 0; }}\n{SUB}function f(Open $s): void {{ $s->n = \"5\"; }}\nf(new Sub);\n"
    );
    let f = findings(&src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A subclass further down the chain still stands in for the receiver.
#[test]
fn a_grandchild_hook_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Mid extends Open {}\nclass Sub extends Mid { public int $n { set(int|string $v) { $this->n = (int) $v; } } }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A hook a subclass imports from a trait is the subclass's own.
#[test]
fn a_trait_imported_hook_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\ntrait T { public int $n { set(int|string $v) { $this->n = (int) $v; } } }\nclass Sub extends Open { use T; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A `final` declared class has no subclass: the proof stands, and the message
/// spells the class as it is declared.
#[test]
fn final_receiver_still_reports() {
    let src = "<?php\ndeclare(strict_types=1);\nfinal class Open { public int $n = 0; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert!(f[0].message.contains("Open::$n"), "{}", f[0].message);
}

/// An exact receiver is judged against its own class whatever a subclass hooks.
#[test]
fn exact_receiver_still_reports() {
    let src = format!(
        "<?php\ndeclare(strict_types=1);\nclass Open {{ public int $n = 0; }}\n{SUB}function f(): void {{ $s = new Open; $s->n = \"5\"; }}\n"
    );
    let f = findings(&src);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert!(f[0].message.contains("Open::$n"), "{}", f[0].message);
}

/// No class of the universe hooks the property: the lower bound proves the error
/// (the declared-receiver dispatch guard declines any non-final method, but the
/// property check has the universe's own hook table to ask instead).
#[test]
fn non_final_receiver_with_no_hooking_subclass_still_reports() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Sub extends Open { public int $m = 0; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert!(f[0].message.contains("Open::$n"), "{}", f[0].message);
}

/// A hook on another property, or on a class unrelated to the receiver, does not
/// stand in for it.
#[test]
fn an_unrelated_hook_still_reports() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; public int $m = 0; }\nclass Sub extends Open { public int $m { set(int|string $v) { $this->m = (int) $v; } } }\nclass Other { public int $n { set(int|string $v) { $this->n = (int) $v; } } }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// The optional refinement (reading the hook's parameter type) is not made: a
/// hook that accepts only `int|string` still silences a write of `[]`.
#[test]
fn a_hook_parameter_type_is_not_read() {
    let src = format!(
        "<?php\ndeclare(strict_types=1);\nclass Open {{ public int $n = 0; }}\n{SUB}function f(Open $s): void {{ $s->n = []; }}\n"
    );
    let f = findings(&src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A subclass whose `__set` catches the write once the slot is `unset()`: PHP
/// calls the magic method and never raises.
#[test]
fn a_subclass_magic_set_over_an_unset_slot_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Sub extends Open { public function __construct() { unset($this->n); } public function __set($k, $v) { echo \"set $k\\n\"; } }\nfunction f(Open $s): void { $s->n = \"5\"; }\nf(new Sub);\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A class with an unreadable parent and trait, unrelated to the receiver, does not
/// stand in for it: the unreadable composition counts only for a class shown to be
/// the receiver's subclass.
#[test]
fn an_unrelated_unreadable_class_still_reports() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Unrelated extends \\Vendor\\Missing { use \\Vendor\\MissingTrait; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// A subclass importing a trait the index cannot read may bring a hook or a
/// `__set`: it is shown to be the receiver's subclass, so it counts.
#[test]
fn a_subclass_with_an_unreadable_trait_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Sub extends Open { use \\Vendor\\MissingTrait; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// `protected(set)`: the write from the declaring class's own method lands in the
/// subclass's hook.
#[test]
fn a_protected_set_write_in_the_declaring_class_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public protected(set) int $n = 0; public function w(): void { $this->n = \"5\"; } }\nclass Sub extends Open { public protected(set) int $n { set(int|string $v) { $this->n = (int) $v; } } }\n(new Sub)->w();\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// `$this` in a non-final class is a lower bound too.
#[test]
fn this_in_a_non_final_class_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; public function w(): void { $this->n = \"5\"; } }\nclass Sub extends Open { public int $n { set(int|string $v) { $this->n = (int) $v; } } }\n(new Sub)->w();\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A hook on a promoted constructor property is the subclass's own.
#[test]
fn a_promoted_property_hook_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nclass Sub extends Open { public function __construct(public int $n = 0 { set(int|string $v) { $this->n = (int) $v; } }) {} }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// An anonymous subclass can hook the property too.
#[test]
fn an_anonymous_subclass_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nfunction f(Open $s): void { $s->n = \"5\"; }\nf(new class extends Open { public int $n { set(int|string $v) { $this->n = (int) $v; } } });\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// A subclass whose trait composition declines (here an `as` adaptation, C5) with no
/// `__set` anywhere: the property table is unreadable, so the subclass may hold a hook
/// it cannot see. It is shown to be the receiver's subclass, so it counts.
#[test]
fn a_subclass_with_a_declined_trait_composition_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\ntrait T { public function hi(): void {} }\nclass Sub extends Open { use T { hi as protected hello; } }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

/// The same composition on a class unrelated to the receiver stands in for nothing.
#[test]
fn an_unrelated_class_with_a_declined_trait_composition_still_reports() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\ntrait T { public function hi(): void {} }\nclass Other { use T { hi as protected hello; } }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";
    let f = findings(src);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// A `__set` the subclass gets from a trait catches the write once the slot is
/// `unset()`, as one it declares itself does.
#[test]
fn a_trait_imported_magic_set_is_quiet() {
    let src = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\ntrait TSet { public function __set($k, $v) { echo \"set $k\\n\"; } }\nclass Sub extends Open { use TSet; public function __construct() { unset($this->n); } }\nfunction f(Open $s): void { $s->n = \"5\"; }\nf(new Sub);\n";
    let f = findings(src);
    assert!(f.is_empty(), "{f:#?}");
}

const DUP_OPEN: &str = "<?php\ndeclare(strict_types=1);\nclass Open { public int $n = 0; }\nfunction f(Open $s): void { $s->n = \"5\"; }\n";

/// A class declared twice, unrelated to the receiver, stands in for nothing: PHP
/// raises the TypeError, as the base did.
#[test]
fn a_duplicate_declared_unrelated_class_still_reports() {
    let a = "<?php\ntrait T { public function hi(): void {} }\nclass Dup { use T; }\n";
    let b = "<?php\nclass Dup { public function __get($k) { return 1; } }\n";
    let f = findings_in(&[DUP_OPEN, a, b]);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// A duplicate-declared intermediate parent with a `__set` is never shown to be the
/// receiver's subclass, so the write reports (the base reports it too); when the
/// declaration that binds extends the receiver PHP calls the `__set`, which this
/// does not prove either way.
#[test]
fn a_duplicate_declared_intermediate_parent_with_magic_set_reports() {
    let a = "<?php\nclass Mid extends Open { public function __set($k, $v) {} }\nclass Sub extends Mid { public function __construct() { unset($this->n); } }\n";
    let b = "<?php\nclass Mid {}\n";
    let f = findings_in(&[DUP_OPEN, a, b]);
    assert_eq!(f.len(), 1, "{f:#?}");
}
