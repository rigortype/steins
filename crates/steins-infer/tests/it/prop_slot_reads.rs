//! What a property read yields when the heap holds a proven fact for the slot
//! (issue #1159, the PR #1164 review).
//!
//! A guard over `$o->p` is decided on the slot's fact, so every way that fact can
//! be stale becomes a pruned branch as well as a wrong argument. The whole
//! predicate, one test per row: how the `h` slot comes to hold a proven `false`
//! (its default, a promoted constructor parameter, a constructor write, a method
//! write, a copy through `clone`, a readonly initialization, a declaration
//! inherited from a parent) x what may intervene (nothing, `__clone` declared by
//! the class or by its parent, `__get`, `__set`) x who reads it (global scope on a
//! public, private or protected property; the declaring class's own method; a
//! subclass method on a protected property, or on the parent's private one). The
//! read is `$v = <read>; needArray($v);` — a `TypeError` exactly when the read
//! yields anything but an array.
//!
//! Every row ran on `php -n` 8.6.0 first; its outcome is the row's fourth field.
//! A row the analysis reports on must be a `TypeError` there (checked by every
//! test). The rows PHP raises on that stay silent are reads the walk does not
//! follow, a `$this` read in a method body among them, and silent on the base as
//! well, except one family: a **private property declared by a parent**, read from
//! global scope. PHP reads the subclass's undefined property there (`null`, with a
//! warning), and the base reported the parent slot's `false` — the right verdict
//! for `needArray` on the wrong value, and a false positive for a `?int` sink
//! (`a_private_parent_property_read_from_outside_is_not_the_parent_slot`).
//!
//! The two shapes the review found are the `clone_*` and `get` rows: a `__clone`
//! that rewrites the slot (`copy` dropped its facts at the `clone` only where no
//! `__clone` can run) and an inaccessible slot read through `__get` (the read sees
//! the slot only from a scope that can see the property, `Store::prop_fact`).

use steins_infer::{ID, check_with};
use steins_syntax::SourceTree;

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Default,
    Promoted,
    Ctor,
    Assign,
    Clone,
    Readonly,
    Inherited,
}

#[derive(Clone, Copy, PartialEq)]
enum Hook {
    Nothing,
    CloneOwn,
    CloneParent,
    Get,
    Set,
}

#[derive(Clone, Copy, PartialEq)]
enum Reader {
    PubOut,
    PrivOut,
    PrivIn,
    ProtOut,
    ProtSub,
    PrivParentInSub,
}

/// The row's outcome on `php -n` 8.6.0.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Php {
    TypeError,
    Ok,
    /// `Cannot access private/protected property` — no `__get` to route through.
    Error,
}

fn fixture(origin: Origin, hook: Hook, reader: Reader) -> String {
    let vis = match reader {
        Reader::PubOut => "public",
        Reader::PrivOut | Reader::PrivIn | Reader::PrivParentInSub => "private",
        Reader::ProtOut | Reader::ProtSub => "protected",
    };
    let (ro, typ) = if origin == Origin::Readonly { ("readonly ", "mixed ") } else { ("", "") };
    let in_sub = matches!(reader, Reader::ProtSub | Reader::PrivParentInSub);
    let in_base = origin == Origin::Inherited
        || reader == Reader::PrivParentInSub
        || hook == Hook::CloneParent
        || in_sub;
    let (decl, ctor) = match origin {
        Origin::Promoted => (
            String::new(),
            format!("    public function __construct({vis} {typ}$h = false)\n    {{\n    }}\n"),
        ),
        Origin::Ctor | Origin::Readonly => (
            format!("    {vis} {ro}{typ}$h;\n"),
            "    public function __construct()\n    {\n        $this->h = false;\n    }\n"
                .to_owned(),
        ),
        Origin::Assign => (
            format!("    {vis} {typ}$h;\n"),
            "    public function set(): void\n    {\n        $this->h = false;\n    }\n"
                .to_owned(),
        ),
        Origin::Default | Origin::Clone | Origin::Inherited => {
            (format!("    {vis} {typ}$h = false;\n"), String::new())
        }
    };
    let hooks = match hook {
        Hook::Nothing => "",
        Hook::CloneOwn | Hook::CloneParent => {
            "    public function __clone()\n    {\n        $this->h = [];\n    }\n"
        }
        Hook::Get => "    public function __get($n)\n    {\n        return [];\n    }\n",
        Hook::Set => "    public function __set($n, $v)\n    {\n    }\n",
    };
    let verify = "    public function verify(): void\n    {\n        $v = $this->h;\n        \
        needArray($v);\n    }\n";
    let own = if reader == Reader::PrivIn { verify } else { "" };
    let sub = if in_sub { verify } else { "" };
    let body = format!("{decl}{ctor}{hooks}{own}");
    let class = if in_base {
        format!("class B\n{{\n{body}}}\n\nfinal class C extends B\n{{\n{sub}}}\n")
    } else {
        format!("final class C\n{{\n{body}}}\n")
    };
    let mut driver = vec!["    $c = new C;".to_owned()];
    if origin == Origin::Assign {
        driver.push("    $c->set();".to_owned());
    }
    if origin == Origin::Clone || matches!(hook, Hook::CloneOwn | Hook::CloneParent) {
        driver.push("    $c = clone $c;".to_owned());
    }
    if matches!(reader, Reader::PrivIn | Reader::ProtSub | Reader::PrivParentInSub) {
        driver.push("    $c->verify();".to_owned());
    } else {
        driver.push("    $v = $c->h;\n    needArray($v);".to_owned());
    }
    format!(
        "<?php\n\ndeclare(strict_types=1);\n\nfunction needArray(array $a): void\n{{\n}}\n\n\
         {class}\nfunction w(): void\n{{\n{}\n}}\n",
        driver.join("\n")
    )
}

fn mismatches(src: &str) -> Vec<String> {
    let tree = SourceTree::parse(src);
    check_with(&tree, &[], "t.php", &mut steins_infer::NoFold)
        .into_iter()
        .filter(|d| d.id == ID)
        .map(|d| d.message)
        .collect()
}

fn reports(origin: Origin, hook: Hook, reader: Reader, php: Php) {
    assert_eq!(php, Php::TypeError, "a row the analysis reports on must raise on PHP");
    let src = fixture(origin, hook, reader);
    let out = mismatches(&src);
    assert_eq!(out.len(), 1, "expected one finding, got {out:?} for:\n{src}");
    assert!(out[0].starts_with("argument false"), "{out:?} for:\n{src}");
}

fn silent(origin: Origin, hook: Hook, reader: Reader, _php: Php) {
    let src = fixture(origin, hook, reader);
    let out = mismatches(&src);
    assert!(out.is_empty(), "expected silence, got {out:?} for:\n{src}");
}

macro_rules! row {
    ($name:ident, $o:ident, $h:ident, $r:ident, $php:ident, $verdict:ident $(,)?) => {
        #[test]
        fn $name() {
            $verdict(Origin::$o, Hook::$h, Reader::$r, Php::$php);
        }
    };
}

/// The base's wrong premise on the `PrivParentInSub`-from-outside family: PHP reads
/// the undefined property (`null`) and passes it, the parent slot's `false` would not.
#[test]
fn a_private_parent_property_read_from_outside_is_not_the_parent_slot() {
    let src = "<?php\n\ndeclare(strict_types=1);\n\n\
        function needNullableInt(?int $i): void\n{\n}\n\n\
        class B\n{\n    private $h = false;\n}\n\nfinal class C extends B\n{\n}\n\n\
        function w(): void\n{\n    $c = new C;\n    $v = $c->h;\n    needNullableInt($v);\n}\n";
    assert!(mismatches(src).is_empty());
}

// origin, hook, reader, outcome on `php -n` 8.6.0, verdict
row!(assign_clone_own_priv_in, Assign, CloneOwn, PrivIn, Ok, silent);
row!(assign_clone_own_priv_out, Assign, CloneOwn, PrivOut, Error, silent);
row!(assign_clone_own_priv_parent_in_sub, Assign, CloneOwn, PrivParentInSub, TypeError, silent);
row!(assign_clone_own_prot_out, Assign, CloneOwn, ProtOut, Error, silent);
row!(assign_clone_own_prot_sub, Assign, CloneOwn, ProtSub, Ok, silent);
row!(assign_clone_own_pub_out, Assign, CloneOwn, PubOut, Ok, silent);
row!(assign_clone_parent_priv_in, Assign, CloneParent, PrivIn, Ok, silent);
row!(assign_clone_parent_priv_out, Assign, CloneParent, PrivOut, TypeError, silent);
row!(
    assign_clone_parent_priv_parent_in_sub, Assign, CloneParent, PrivParentInSub, TypeError, silent,
);
row!(assign_clone_parent_prot_out, Assign, CloneParent, ProtOut, Error, silent);
row!(assign_clone_parent_prot_sub, Assign, CloneParent, ProtSub, Ok, silent);
row!(assign_clone_parent_pub_out, Assign, CloneParent, PubOut, Ok, silent);
row!(assign_get_priv_in, Assign, Get, PrivIn, TypeError, silent);
row!(assign_get_priv_out, Assign, Get, PrivOut, Ok, silent);
row!(assign_get_priv_parent_in_sub, Assign, Get, PrivParentInSub, Ok, silent);
row!(assign_get_prot_out, Assign, Get, ProtOut, Ok, silent);
row!(assign_get_prot_sub, Assign, Get, ProtSub, TypeError, silent);
row!(assign_get_pub_out, Assign, Get, PubOut, TypeError, reports);
row!(assign_none_priv_in, Assign, Nothing, PrivIn, TypeError, silent);
row!(assign_none_priv_out, Assign, Nothing, PrivOut, Error, silent);
row!(assign_none_priv_parent_in_sub, Assign, Nothing, PrivParentInSub, TypeError, silent);
row!(assign_none_prot_out, Assign, Nothing, ProtOut, Error, silent);
row!(assign_none_prot_sub, Assign, Nothing, ProtSub, TypeError, silent);
row!(assign_none_pub_out, Assign, Nothing, PubOut, TypeError, reports);
row!(assign_set_priv_in, Assign, Set, PrivIn, TypeError, silent);
row!(assign_set_priv_out, Assign, Set, PrivOut, Error, silent);
row!(assign_set_priv_parent_in_sub, Assign, Set, PrivParentInSub, TypeError, silent);
row!(assign_set_prot_out, Assign, Set, ProtOut, Error, silent);
row!(assign_set_prot_sub, Assign, Set, ProtSub, TypeError, silent);
row!(assign_set_pub_out, Assign, Set, PubOut, TypeError, silent);
row!(clone_clone_own_priv_in, Clone, CloneOwn, PrivIn, Ok, silent);
row!(clone_clone_own_priv_out, Clone, CloneOwn, PrivOut, Error, silent);
row!(clone_clone_own_priv_parent_in_sub, Clone, CloneOwn, PrivParentInSub, TypeError, silent);
row!(clone_clone_own_prot_out, Clone, CloneOwn, ProtOut, Error, silent);
row!(clone_clone_own_prot_sub, Clone, CloneOwn, ProtSub, Ok, silent);
row!(clone_clone_own_pub_out, Clone, CloneOwn, PubOut, Ok, silent);
row!(clone_clone_parent_priv_in, Clone, CloneParent, PrivIn, Ok, silent);
row!(clone_clone_parent_priv_out, Clone, CloneParent, PrivOut, TypeError, silent);
row!(clone_clone_parent_priv_parent_in_sub, Clone, CloneParent, PrivParentInSub, TypeError, silent);
row!(clone_clone_parent_prot_out, Clone, CloneParent, ProtOut, Error, silent);
row!(clone_clone_parent_prot_sub, Clone, CloneParent, ProtSub, Ok, silent);
row!(clone_clone_parent_pub_out, Clone, CloneParent, PubOut, Ok, silent);
row!(clone_get_priv_in, Clone, Get, PrivIn, TypeError, silent);
row!(clone_get_priv_out, Clone, Get, PrivOut, Ok, silent);
row!(clone_get_priv_parent_in_sub, Clone, Get, PrivParentInSub, Ok, silent);
row!(clone_get_prot_out, Clone, Get, ProtOut, Ok, silent);
row!(clone_get_prot_sub, Clone, Get, ProtSub, TypeError, silent);
row!(clone_get_pub_out, Clone, Get, PubOut, TypeError, reports);
row!(clone_none_priv_in, Clone, Nothing, PrivIn, TypeError, silent);
row!(clone_none_priv_out, Clone, Nothing, PrivOut, Error, silent);
row!(clone_none_priv_parent_in_sub, Clone, Nothing, PrivParentInSub, TypeError, silent);
row!(clone_none_prot_out, Clone, Nothing, ProtOut, Error, silent);
row!(clone_none_prot_sub, Clone, Nothing, ProtSub, TypeError, silent);
row!(clone_none_pub_out, Clone, Nothing, PubOut, TypeError, reports);
row!(clone_set_priv_in, Clone, Set, PrivIn, TypeError, silent);
row!(clone_set_priv_out, Clone, Set, PrivOut, Error, silent);
row!(clone_set_priv_parent_in_sub, Clone, Set, PrivParentInSub, TypeError, silent);
row!(clone_set_prot_out, Clone, Set, ProtOut, Error, silent);
row!(clone_set_prot_sub, Clone, Set, ProtSub, TypeError, silent);
row!(clone_set_pub_out, Clone, Set, PubOut, TypeError, reports);
row!(ctor_clone_own_priv_in, Ctor, CloneOwn, PrivIn, Ok, silent);
row!(ctor_clone_own_priv_out, Ctor, CloneOwn, PrivOut, Error, silent);
row!(ctor_clone_own_priv_parent_in_sub, Ctor, CloneOwn, PrivParentInSub, TypeError, silent);
row!(ctor_clone_own_prot_out, Ctor, CloneOwn, ProtOut, Error, silent);
row!(ctor_clone_own_prot_sub, Ctor, CloneOwn, ProtSub, Ok, silent);
row!(ctor_clone_own_pub_out, Ctor, CloneOwn, PubOut, Ok, silent);
row!(ctor_clone_parent_priv_in, Ctor, CloneParent, PrivIn, Ok, silent);
row!(ctor_clone_parent_priv_out, Ctor, CloneParent, PrivOut, TypeError, silent);
row!(ctor_clone_parent_priv_parent_in_sub, Ctor, CloneParent, PrivParentInSub, TypeError, silent);
row!(ctor_clone_parent_prot_out, Ctor, CloneParent, ProtOut, Error, silent);
row!(ctor_clone_parent_prot_sub, Ctor, CloneParent, ProtSub, Ok, silent);
row!(ctor_clone_parent_pub_out, Ctor, CloneParent, PubOut, Ok, silent);
row!(ctor_get_priv_in, Ctor, Get, PrivIn, TypeError, silent);
row!(ctor_get_priv_out, Ctor, Get, PrivOut, Ok, silent);
row!(ctor_get_priv_parent_in_sub, Ctor, Get, PrivParentInSub, Ok, silent);
row!(ctor_get_prot_out, Ctor, Get, ProtOut, Ok, silent);
row!(ctor_get_prot_sub, Ctor, Get, ProtSub, TypeError, silent);
row!(ctor_get_pub_out, Ctor, Get, PubOut, TypeError, reports);
row!(ctor_none_priv_in, Ctor, Nothing, PrivIn, TypeError, silent);
row!(ctor_none_priv_out, Ctor, Nothing, PrivOut, Error, silent);
row!(ctor_none_priv_parent_in_sub, Ctor, Nothing, PrivParentInSub, TypeError, silent);
row!(ctor_none_prot_out, Ctor, Nothing, ProtOut, Error, silent);
row!(ctor_none_prot_sub, Ctor, Nothing, ProtSub, TypeError, silent);
row!(ctor_none_pub_out, Ctor, Nothing, PubOut, TypeError, reports);
row!(ctor_set_priv_in, Ctor, Set, PrivIn, TypeError, silent);
row!(ctor_set_priv_out, Ctor, Set, PrivOut, Error, silent);
row!(ctor_set_priv_parent_in_sub, Ctor, Set, PrivParentInSub, TypeError, silent);
row!(ctor_set_prot_out, Ctor, Set, ProtOut, Error, silent);
row!(ctor_set_prot_sub, Ctor, Set, ProtSub, TypeError, silent);
row!(ctor_set_pub_out, Ctor, Set, PubOut, TypeError, silent);
row!(default_clone_own_priv_in, Default, CloneOwn, PrivIn, Ok, silent);
row!(default_clone_own_priv_out, Default, CloneOwn, PrivOut, Error, silent);
row!(default_clone_own_priv_parent_in_sub, Default, CloneOwn, PrivParentInSub, TypeError, silent);
row!(default_clone_own_prot_out, Default, CloneOwn, ProtOut, Error, silent);
row!(default_clone_own_prot_sub, Default, CloneOwn, ProtSub, Ok, silent);
row!(default_clone_own_pub_out, Default, CloneOwn, PubOut, Ok, silent);
row!(default_clone_parent_priv_in, Default, CloneParent, PrivIn, Ok, silent);
row!(default_clone_parent_priv_out, Default, CloneParent, PrivOut, TypeError, silent);
row!(
    default_clone_parent_priv_parent_in_sub,
    Default, CloneParent, PrivParentInSub, TypeError, silent,
);
row!(default_clone_parent_prot_out, Default, CloneParent, ProtOut, Error, silent);
row!(default_clone_parent_prot_sub, Default, CloneParent, ProtSub, Ok, silent);
row!(default_clone_parent_pub_out, Default, CloneParent, PubOut, Ok, silent);
row!(default_get_priv_in, Default, Get, PrivIn, TypeError, silent);
row!(default_get_priv_out, Default, Get, PrivOut, Ok, silent);
row!(default_get_priv_parent_in_sub, Default, Get, PrivParentInSub, Ok, silent);
row!(default_get_prot_out, Default, Get, ProtOut, Ok, silent);
row!(default_get_prot_sub, Default, Get, ProtSub, TypeError, silent);
row!(default_get_pub_out, Default, Get, PubOut, TypeError, reports);
row!(default_none_priv_in, Default, Nothing, PrivIn, TypeError, silent);
row!(default_none_priv_out, Default, Nothing, PrivOut, Error, silent);
row!(default_none_priv_parent_in_sub, Default, Nothing, PrivParentInSub, TypeError, silent);
row!(default_none_prot_out, Default, Nothing, ProtOut, Error, silent);
row!(default_none_prot_sub, Default, Nothing, ProtSub, TypeError, silent);
row!(default_none_pub_out, Default, Nothing, PubOut, TypeError, reports);
row!(default_set_priv_in, Default, Set, PrivIn, TypeError, silent);
row!(default_set_priv_out, Default, Set, PrivOut, Error, silent);
row!(default_set_priv_parent_in_sub, Default, Set, PrivParentInSub, TypeError, silent);
row!(default_set_prot_out, Default, Set, ProtOut, Error, silent);
row!(default_set_prot_sub, Default, Set, ProtSub, TypeError, silent);
row!(default_set_pub_out, Default, Set, PubOut, TypeError, reports);
row!(inherited_clone_own_priv_in, Inherited, CloneOwn, PrivIn, Ok, silent);
row!(inherited_clone_own_priv_out, Inherited, CloneOwn, PrivOut, TypeError, silent);
row!(
    inherited_clone_own_priv_parent_in_sub, Inherited, CloneOwn, PrivParentInSub, TypeError, silent,
);
row!(inherited_clone_own_prot_out, Inherited, CloneOwn, ProtOut, Error, silent);
row!(inherited_clone_own_prot_sub, Inherited, CloneOwn, ProtSub, Ok, silent);
row!(inherited_clone_own_pub_out, Inherited, CloneOwn, PubOut, Ok, silent);
row!(inherited_clone_parent_priv_in, Inherited, CloneParent, PrivIn, Ok, silent);
row!(inherited_clone_parent_priv_out, Inherited, CloneParent, PrivOut, TypeError, silent);
row!(
    inherited_clone_parent_priv_parent_in_sub,
    Inherited, CloneParent, PrivParentInSub, TypeError, silent,
);
row!(inherited_clone_parent_prot_out, Inherited, CloneParent, ProtOut, Error, silent);
row!(inherited_clone_parent_prot_sub, Inherited, CloneParent, ProtSub, Ok, silent);
row!(inherited_clone_parent_pub_out, Inherited, CloneParent, PubOut, Ok, silent);
row!(inherited_get_priv_in, Inherited, Get, PrivIn, TypeError, silent);
row!(inherited_get_priv_out, Inherited, Get, PrivOut, Ok, silent);
row!(inherited_get_priv_parent_in_sub, Inherited, Get, PrivParentInSub, Ok, silent);
row!(inherited_get_prot_out, Inherited, Get, ProtOut, Ok, silent);
row!(inherited_get_prot_sub, Inherited, Get, ProtSub, TypeError, silent);
row!(inherited_get_pub_out, Inherited, Get, PubOut, TypeError, reports);
row!(inherited_none_priv_in, Inherited, Nothing, PrivIn, TypeError, silent);
row!(inherited_none_priv_out, Inherited, Nothing, PrivOut, TypeError, silent);
row!(inherited_none_priv_parent_in_sub, Inherited, Nothing, PrivParentInSub, TypeError, silent);
row!(inherited_none_prot_out, Inherited, Nothing, ProtOut, Error, silent);
row!(inherited_none_prot_sub, Inherited, Nothing, ProtSub, TypeError, silent);
row!(inherited_none_pub_out, Inherited, Nothing, PubOut, TypeError, reports);
row!(inherited_set_priv_in, Inherited, Set, PrivIn, TypeError, silent);
row!(inherited_set_priv_out, Inherited, Set, PrivOut, TypeError, silent);
row!(inherited_set_priv_parent_in_sub, Inherited, Set, PrivParentInSub, TypeError, silent);
row!(inherited_set_prot_out, Inherited, Set, ProtOut, Error, silent);
row!(inherited_set_prot_sub, Inherited, Set, ProtSub, TypeError, silent);
row!(inherited_set_pub_out, Inherited, Set, PubOut, TypeError, reports);
row!(promoted_clone_own_priv_in, Promoted, CloneOwn, PrivIn, Ok, silent);
row!(promoted_clone_own_priv_out, Promoted, CloneOwn, PrivOut, Error, silent);
row!(promoted_clone_own_priv_parent_in_sub, Promoted, CloneOwn, PrivParentInSub, TypeError, silent);
row!(promoted_clone_own_prot_out, Promoted, CloneOwn, ProtOut, Error, silent);
row!(promoted_clone_own_prot_sub, Promoted, CloneOwn, ProtSub, Ok, silent);
row!(promoted_clone_own_pub_out, Promoted, CloneOwn, PubOut, Ok, silent);
row!(promoted_clone_parent_priv_in, Promoted, CloneParent, PrivIn, Ok, silent);
row!(promoted_clone_parent_priv_out, Promoted, CloneParent, PrivOut, TypeError, silent);
row!(
    promoted_clone_parent_priv_parent_in_sub,
    Promoted, CloneParent, PrivParentInSub, TypeError, silent,
);
row!(promoted_clone_parent_prot_out, Promoted, CloneParent, ProtOut, Error, silent);
row!(promoted_clone_parent_prot_sub, Promoted, CloneParent, ProtSub, Ok, silent);
row!(promoted_clone_parent_pub_out, Promoted, CloneParent, PubOut, Ok, silent);
row!(promoted_get_priv_in, Promoted, Get, PrivIn, TypeError, silent);
row!(promoted_get_priv_out, Promoted, Get, PrivOut, Ok, silent);
row!(promoted_get_priv_parent_in_sub, Promoted, Get, PrivParentInSub, Ok, silent);
row!(promoted_get_prot_out, Promoted, Get, ProtOut, Ok, silent);
row!(promoted_get_prot_sub, Promoted, Get, ProtSub, TypeError, silent);
row!(promoted_get_pub_out, Promoted, Get, PubOut, TypeError, reports);
row!(promoted_none_priv_in, Promoted, Nothing, PrivIn, TypeError, silent);
row!(promoted_none_priv_out, Promoted, Nothing, PrivOut, Error, silent);
row!(promoted_none_priv_parent_in_sub, Promoted, Nothing, PrivParentInSub, TypeError, silent);
row!(promoted_none_prot_out, Promoted, Nothing, ProtOut, Error, silent);
row!(promoted_none_prot_sub, Promoted, Nothing, ProtSub, TypeError, silent);
row!(promoted_none_pub_out, Promoted, Nothing, PubOut, TypeError, reports);
row!(promoted_set_priv_in, Promoted, Set, PrivIn, TypeError, silent);
row!(promoted_set_priv_out, Promoted, Set, PrivOut, Error, silent);
row!(promoted_set_priv_parent_in_sub, Promoted, Set, PrivParentInSub, TypeError, silent);
row!(promoted_set_prot_out, Promoted, Set, ProtOut, Error, silent);
row!(promoted_set_prot_sub, Promoted, Set, ProtSub, TypeError, silent);
row!(promoted_set_pub_out, Promoted, Set, PubOut, TypeError, reports);
row!(readonly_clone_own_priv_in, Readonly, CloneOwn, PrivIn, Ok, silent);
row!(readonly_clone_own_priv_out, Readonly, CloneOwn, PrivOut, Error, silent);
row!(readonly_clone_own_priv_parent_in_sub, Readonly, CloneOwn, PrivParentInSub, TypeError, silent);
row!(readonly_clone_own_prot_out, Readonly, CloneOwn, ProtOut, Error, silent);
row!(readonly_clone_own_prot_sub, Readonly, CloneOwn, ProtSub, Ok, silent);
row!(readonly_clone_own_pub_out, Readonly, CloneOwn, PubOut, Ok, silent);
row!(readonly_clone_parent_priv_in, Readonly, CloneParent, PrivIn, Ok, silent);
row!(readonly_clone_parent_priv_out, Readonly, CloneParent, PrivOut, TypeError, silent);
row!(
    readonly_clone_parent_priv_parent_in_sub,
    Readonly, CloneParent, PrivParentInSub, TypeError, silent,
);
row!(readonly_clone_parent_prot_out, Readonly, CloneParent, ProtOut, Error, silent);
row!(readonly_clone_parent_prot_sub, Readonly, CloneParent, ProtSub, Ok, silent);
row!(readonly_clone_parent_pub_out, Readonly, CloneParent, PubOut, Ok, silent);
row!(readonly_get_priv_in, Readonly, Get, PrivIn, TypeError, silent);
row!(readonly_get_priv_out, Readonly, Get, PrivOut, Ok, silent);
row!(readonly_get_priv_parent_in_sub, Readonly, Get, PrivParentInSub, Ok, silent);
row!(readonly_get_prot_out, Readonly, Get, ProtOut, Ok, silent);
row!(readonly_get_prot_sub, Readonly, Get, ProtSub, TypeError, silent);
row!(readonly_get_pub_out, Readonly, Get, PubOut, TypeError, reports);
row!(readonly_none_priv_in, Readonly, Nothing, PrivIn, TypeError, silent);
row!(readonly_none_priv_out, Readonly, Nothing, PrivOut, Error, silent);
row!(readonly_none_priv_parent_in_sub, Readonly, Nothing, PrivParentInSub, TypeError, silent);
row!(readonly_none_prot_out, Readonly, Nothing, ProtOut, Error, silent);
row!(readonly_none_prot_sub, Readonly, Nothing, ProtSub, TypeError, silent);
row!(readonly_none_pub_out, Readonly, Nothing, PubOut, TypeError, reports);
row!(readonly_set_priv_in, Readonly, Set, PrivIn, TypeError, silent);
row!(readonly_set_priv_out, Readonly, Set, PrivOut, Error, silent);
row!(readonly_set_priv_parent_in_sub, Readonly, Set, PrivParentInSub, TypeError, silent);
row!(readonly_set_prot_out, Readonly, Set, ProtOut, Error, silent);
row!(readonly_set_prot_sub, Readonly, Set, ProtSub, TypeError, silent);
row!(readonly_set_pub_out, Readonly, Set, PubOut, TypeError, silent);
