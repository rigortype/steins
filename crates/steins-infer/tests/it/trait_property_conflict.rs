//! ADR-0078 / issue #545: `class.trait-property-conflict`. A class-like that composes one
//! property from two declarations PHP refuses to make one of. Every row was run on PHP
//! 8.3.33, 8.4.25, 8.5.10 and 8.6.1 (where its syntax exists): a `FIRES` row is a fatal at
//! class load and a `LOADS` row runs clean. A `SILENT` row is a documented limit.

use steins_db::{Project, SourceFile, SteinsDatabase};
use steins_infer::{
    CLASS_TRAIT_PROPERTY_CONFLICT_ID, Diagnostic, NoFold, check, check_project,
};
use steins_syntax::SourceTree;

fn conflicts(src: &str) -> Vec<Diagnostic> {
    let tree = SourceTree::parse(src);
    assert!(tree.parse_errors().is_empty(), "{src}");
    check(&tree, &[], "test.php")
        .into_iter()
        .filter(|d| d.id == CLASS_TRAIT_PROPERTY_CONFLICT_ID)
        .collect()
}

/// `left` and `right` as one property in every composition that meets them: two traits, a
/// trait and the class, a trait reached through a trait, and an anonymous class.
fn compositions(pre: &str, left: &str, right: &str) -> [String; 5] {
    [
        format!("<?php {pre} trait A {{ {left} }} trait B {{ {right} }} class C {{ use A; use B; }}"),
        format!("<?php {pre} trait A {{ {left} }} class C {{ use A; {right} }}"),
        format!("<?php {pre} trait A {{ {left} }} trait B {{ {right} }} trait M {{ use A; }} abstract class C {{ use M, B; }}"),
        format!("<?php {pre} trait A {{ {left} }} trait M {{ use A; {right} }}"),
        format!("<?php {pre} trait A {{ {left} }} $x = new class {{ use A; {right} }};"),
    ]
}

fn count_each(rows: &[(&str, &str, &str)], want: usize) {
    let mut failed = Vec::new();
    for (pre, left, right) in rows {
        for (l, r) in [(left, right), (right, left)] {
            for src in compositions(pre, l, r) {
                let found = conflicts(&src);
                if found.len() != want {
                    failed.push(format!("{src}\n  {} findings, not {want}: {found:?}", found.len()));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// What two declarations that PHP refuses differ in.
#[test]
fn an_incompatible_pair_fires() {
    const TWO: &str = "class K {} class S extends K {} interface I {} enum E { case A; case B; }";
    count_each(
        &[
            ("", "public string $p;", "public int $p;"),
            ("", "public int $p;", "public int|string $p;"),
            ("", "public int $p;", "public ?int $p;"),
            ("", "public bool $p;", "public false $p;"),
            ("", "public float $p;", "public int|float $p;"),
            ("", "public $p;", "public int $p;"),
            ("", "public $p;", "public mixed $p;"),
            ("", "public mixed $p;", "public object|array|string|int|float|bool|null $p;"),
            ("", "public iterable $p;", "public array $p;"),
            ("", "public iterable $p;", "public \\Traversable $p;"),
            ("", "public \\ArrayObject $p;", "public int $p;"),
            ("", "public object $p;", "public \\ArrayObject $p;"),
            ("", "public \\ArrayObject $p;", "public \\ArrayIterator $p;"),
            (TWO, "public K $p;", "public S $p;"),
            (TWO, "public K $p;", "public I $p;"),
            (TWO, "public I&K $p;", "public K $p;"),
            // A name nothing declares is still a class.
            ("", "public Nope $p;", "public int $p;"),
            ("", "public Nope $p;", "public ?Nope $p;"),
            ("", "public self $p;", "public int $p;"),
            ("", "public int $p;", "protected int $p;"),
            ("", "protected int $p;", "private int $p;"),
            ("", "private int $p;", "private string $p;"),
            ("", "public static int $p;", "public int $p;"),
            ("", "public readonly int $p;", "public int $p;"),
            ("", "public int $p = 1;", "public int $p = 2;"),
            ("", "public int $p = 1;", "public int $p;"),
            ("", "public int $p = PHP_INT_MAX;", "public int $p;"),
            ("", "public ?int $p = null;", "public ?int $p;"),
            ("", "public $p = 1;", "public $p;"),
            ("", "public $p = '1';", "public $p = 1;"),
            ("", "public $p = 1.0;", "public $p = 1;"),
            ("", "public $p = false;", "public $p = null;"),
            ("", "public float $p = 1;", "public float $p = 1.5;"),
            ("", "public ?float $p = 0;", "public ?float $p = null;"),
            ("", "public string $p = \"\\n\";", "public string $p = '\\n';"),
            ("", "public array $p = [1, 2];", "public array $p = [1, 3];"),
            ("", "public array $p = [1.0];", "public array $p = [1];"),
            ("", "public array $p = ['a' => 1, 'b' => 2];", "public array $p = ['b' => 2, 'a' => 1];"),
            ("", "public array $p = [PHP_INT_MAX, 2];", "public array $p = [PHP_INT_MAX, 3];"),
            ("", "public static int $p = 1;", "public static int $p = 2;"),
            ("", "public int $p { get => 1; }", "public int $p;"),
            ("", "public int $p { get => 1; }", "public int $p { get => 1; }"),
        ],
        1,
    );
}

/// What PHP takes for one declaration, whatever the spelling.
#[test]
fn a_compatible_pair_loads() {
    const TWO: &str = "class K {} class S extends K {} interface I {} class J implements I {}";
    count_each(
        &[
            ("", "public int $p;", "public int $p;"),
            ("", "var $p;", "public $p;"),
            ("", "public $p = null;", "public $p;"),
            ("", "public ?int $p;", "public int|null $p;"),
            ("", "public int|string $p;", "public string|int $p;"),
            ("", "public INT $p;", "public int $p;"),
            ("", "public iterable $p;", "public \\Traversable|array $p;"),
            ("", "public iterable $p;", "public \\Traversable|array|\\ArrayObject $p;"),
            ("", "public \\ArrayObject $p;", "public arrayobject $p;"),
            ("", "public \\ArrayObject|\\ArrayIterator $p;", "public \\ArrayIterator|\\ArrayObject $p;"),
            ("", "public \\Countable&\\Traversable $p;", "public \\Traversable&\\Countable $p;"),
            ("", "public \\Iterator&\\Traversable $p;", "public \\Iterator $p;"),
            ("", "public (\\Countable&\\Traversable)|\\ArrayAccess $p;", "public \\ArrayAccess|(\\Traversable&\\Countable) $p;"),
            ("namespace N; use N\\K as Z; class K {}", "public Z $p;", "public \\N\\K $p;"),
            ("class K {} class_alias('K', 'Z');", "public Z $p;", "public K $p;"),
            (TWO, "public K $p;", "public K|S $p;"),
            (
                "trait T { function __toString(): string { return ''; } } class K { use T; }",
                "public K&\\Stringable $p;",
                "public K $p;",
            ),
            (TWO, "public I&J $p;", "public J $p;"),
            ("", "public Nope $p;", "public nope $p;"),
            ("", "public Nope|Nada $p;", "public Nada|Nope $p;"),
            ("", "public readonly int $p;", "readonly public int $p;"),
            ("", "private static int $p = 1;", "static private int $p = 1;"),
            ("", "public float $p = 1;", "public float $p = 1.0;"),
            ("", "public float|string $p = 1;", "public string|float $p = 1.0;"),
            ("", "public float $p = -0.0;", "public float $p = 0.0;"),
            ("", "public int $p = 16;", "public int $p = 0x10;"),
            ("", "public string $p = \"a\";", "public string $p = 'a';"),
            ("", "public string $p = \"\\x41\";", "public string $p = 'A';"),
            ("", "public array $p = [1, 2];", "public array $p = array(0 => 1, 1 => 2);"),
            ("", "public array $p = ['0' => 1];", "public array $p = [1];"),
            ("", "public array $p = ['a' => 1, 'a' => 2];", "public array $p = ['a' => 2];"),
            ("", "public array $p = [];", "public array $p = array();"),
            ("", "public string $p = 'ab';", "public string $p = 'a' . 'b';"),
            ("", "public int $p = 2;", "public int $p = 1 + 1;"),
            ("", "public bool $p = true;", "public bool $p = !false;"),
            ("const X = 1;", "public int $p = X;", "public int $p = 1;"),
            ("const X = null;", "public $p = X;", "public $p;"),
            ("", "public string $p = \\ArrayObject::class;", "public string $p = 'ArrayObject';"),
            ("enum E { case A; }", "public E $p = E::A;", "public E $p = E::A;"),
            ("", "/** @var int */ public $p;", "/** @var string */ public $p;"),
            ("", "#[Foo] public int $p;", "public int $p;"),
            ("", "final public int $p;", "public int $p;"),
            ("", "public private(set) int $p;", "public int $p;"),
            ("", "public private(set) int $p;", "public protected(set) int $p;"),
        ],
        0,
    );
}

/// `object` holds every class, so the `Traversable` that `iterable` brings beside it says
/// nothing: the one way PHP lets a class member into a union with `object`.
#[test]
fn a_class_beside_object_says_nothing() {
    count_each(
        &[
            ("", "public iterable|object $p;", "public array|object $p;"),
            ("", "public iterable|object $p;", "public object|iterable $p;"),
            ("", "public iterable|object|null $p;", "public array|object|null $p;"),
            ("", "public iterable|object|int $p;", "public int|array|object $p;"),
            ("", "public iterable|object|false $p;", "public array|object|false $p;"),
            ("", "public iterable|object|bool $p;", "public array|object|bool $p;"),
            (
                "",
                "public iterable|object|string|int|float|bool|null $p;",
                "public array|object|string|int|float|bool|null $p;",
            ),
        ],
        0,
    );
    count_each(
        &[
            ("", "public iterable|object $p;", "public object $p;"),
            ("", "public iterable|object $p;", "public ?object $p;"),
            ("", "public iterable|object $p;", "public iterable $p;"),
            ("", "public iterable|object $p;", "public array $p;"),
            ("", "public iterable|object $p;", "public array|object|null $p;"),
            ("", "public iterable|object $p;", "public iterable|\\Iterator $p;"),
            ("", "public iterable|object $p;", "public \\Traversable|array $p;"),
            ("", "public iterable|object $p;", "public mixed $p;"),
            ("", "public iterable|\\Closure $p;", "public iterable $p;"),
            ("", "public iterable|object $p = [1];", "public array|object $p = [2];"),
        ],
        1,
    );
}

/// Pairs PHP refuses, or refuses on some versions, that the declarations alone do not decide.
#[test]
fn an_undecided_pair_is_silent() {
    count_each(
        &[
            ("", "public Nope $p;", "public Nada $p;"),
            ("", "public Nope $p;", "public \\ArrayObject $p;"),
            ("", "public self $p;", "public self $p;"),
            ("", "public self|\\ArrayObject $p;", "public \\ArrayObject|self $p;"),
            ("", "public self $p;", "public C $p;"),
            ("", "public int $p = 3;", "public int $p = 1 + 1;"),
            ("const X = 1;", "public int $p = X;", "public int $p = 2;"),
            ("enum E { case A; case B; }", "public E $p = E::A;", "public E $p = E::B;"),
            ("", "public float $p = NAN;", "public float $p = NAN;"),
        ],
        0,
    );
}

/// The class being composed is not `Stringable` yet when PHP compares, where the method is a
/// trait's. PHP refuses this one; a class composed before it is `Stringable` (a `LOADS` row).
#[test]
fn a_composer_stringable_through_a_trait_is_silent() {
    let src = "<?php trait T { function __toString(): string { return ''; } } \
               trait A { public C&\\Stringable $p; } trait B { public C $p; } class C { use T, A, B; }";
    assert!(conflicts(src).is_empty(), "{:?}", conflicts(src));
}

/// The finding's position and words, and the declarer a trait of a trait is.
#[test]
fn the_message_names_both_declarers_and_what_differs() {
    let of = |src: &str| {
        let found = conflicts(src);
        assert_eq!(found.len(), 1, "{found:?}");
        (found[0].line, found[0].message.clone())
    };
    assert_eq!(
        of("<?php\nnamespace N;\ntrait A { public ?string $p; }\ntrait B { public int $p; }\nfinal class C {\n  use A;\n  use B;\n}\n"),
        (5, "class N\\C takes property $p from trait N\\A and from trait N\\B, and their types differ (?string, int) — fatal when the class is loaded".to_owned()),
    );
    assert_eq!(
        of("<?php\ntrait A { public $p = 1; }\ntrait M { use A; }\nenum E {}\nclass C { use M; public $p; }\n"),
        (5, "class C takes property $p from its own declaration and from trait A, and their default values differ (null, 1) — fatal when the class is loaded".to_owned()),
    );
    assert_eq!(
        of("<?php\ntrait A { public readonly int $p; }\n$x = new class { use A; public int $p; };\n").1,
        "anonymous class takes property $p from its own declaration and from trait A, and only one of them is readonly (not readonly, readonly) — fatal when the class is loaded",
    );
    let long = format!("<?php trait A {{ public $p = '{}'; }} class C {{ use A; public $p; }}", "é".repeat(90));
    assert!(of(&long).1.contains("..."), "{}", of(&long).1);
}

/// One declaration reached twice is one property, and an adaptation block is about methods.
#[test]
fn what_the_use_lists_reach() {
    let fires = [
        "trait A { public int $p; function m() {} } trait B { public string $p; function m() {} } class C { use A, B { A::m insteadof B; } }",
        "trait A { public int $p; } trait B { public int $p; } trait D { public string $p; } class C { use A, B, D; }",
        "class C { use A, B; } trait A { public int $p; } trait B { public string $p; }",
        // The pair stands whatever the third trait is.
        "trait A { public int $p; } trait B { public string $p; } class C { use A, Nope, B; }",
        "trait A { public int $p; } class_alias('A', 'Z'); trait B { public string $p; } class C { use Z, B; }",
        "trait A { public static int $p = 1; } trait B { public static string $p = 'a'; } enum E { use A, B; case X; }",
        "trait A { public int $p; } class C { use A; function __construct(public string $p) {} }",
        "trait A { function __construct(public int $p) {} } trait B { public string $p; } class C { use A, B; }",
        // A promoted property has no default, so the trait's is one too many.
        "trait A { public int $p = 3; } class C { use A; function __construct(public int $p = 3) {} }",
        "trait A { public int $p; } class C { use A; function __construct(public int $p { get => 1; }) {} }",
        "trait A { public int $p; } readonly class C { use A; public int $p; }",
        // The trait's own fatal, reported there and not again at its importers.
        "trait A { public int $p; } trait B { public string $p; } trait M { use A, B; } class C { use M; } class D { use M, B; }",
        "trait A { public int $p; } class P { public string $p; } class C extends P { use A; public string $p; }",
    ];
    let silent = [
        "trait A { public int $p = 1; } class C { use A; use A; }",
        "trait A { public int $p = 1; } trait L { use A; } trait R { use A; } class C { use L, R, A; }",
        "trait A { public null|self|ArrayObject $p = null; } trait L { use A; } trait R { use A; } class C { use L, R; }",
        "trait A { public int $p { get => 1; } } trait L { use A; } trait R { use A; } class C { use L, R; }",
        // What the nearer trait declares is what it gives.
        "trait A { private $q; } trait M { use A; public int $p; } trait B { public int $p; } class C { use M, B; }",
        "trait A { public int $p; } trait B { public string $P; } class C { use A, B; }",
        "trait A { public int $p; } class C { use A; function __construct(public int $p = 3) {} }",
        "trait A { public $p; } class C { use A; function __construct(public $p = 3) {} }",
        "trait A { public readonly int $p; } readonly class C { use A; public int $p; }",
        "trait A { public readonly int $p; } $x = new readonly class { use A; public int $p; };",
        // Other fatals: a readonly class's, an interface's, and a trait that does not exist.
        "trait A { public int $p; } trait B { public string $p; } readonly class C { use A, B; }",
        "class A { public int $p; } trait B { public string $p; } class C { use A, B; }",
        // Not one declaration: which one binds is decided at run time.
        "if (rand(0, 1)) { trait A { public int $p; } } trait B { public string $p; } class C { use A, B; }",
        "trait A { public int $p; } trait A { public string $p; } trait B { public string $p; } class C { use A, B; }",
        // The inheritance rule, which another check judges.
        "trait A { public int $p; } class P { public string $p; } class C extends P { use A; }",
        "trait A { public int $p = 1; } class P { public int $p = 2; } class C extends P { use A; }",
        // A trait that uses itself is no composition.
        "trait A { use B; public int $p; } trait B { use A; public string $p; } class C { }",
    ];
    for (rows, want) in [(&fires[..], 1), (&silent[..], 0)] {
        for src in rows {
            let found = conflicts(&format!("<?php {src}"));
            assert_eq!(found.len(), want, "{src}\n{found:?}");
        }
    }
}

fn project(files: &[(&str, &str)]) -> Vec<Diagnostic> {
    let db = SteinsDatabase::default();
    let inputs: Vec<SourceFile> =
        files.iter().map(|(p, t)| SourceFile::new(&db, (*p).to_owned(), (*t).into())).collect();
    let layout = steins_db::ProjectLayout::fallback();
    let project = Project::new(&db, inputs, layout, steins_db::PluginFacts::none());
    let mut found = check_project(&db, project, &mut NoFold);
    found.retain(|d| d.id == CLASS_TRAIT_PROPERTY_CONFLICT_ID);
    found
}

/// A hint is read in the file and namespace that write it, and so is its text.
#[test]
fn hints_resolve_where_they_are_written() {
    let a = ("a.php", "<?php\nnamespace A;\nuse X\\K;\ntrait T { public K $p; }\n");
    let c = ("c.php", "<?php\nnamespace C;\nclass Z { use \\A\\T, \\B\\T; }\n");
    let k = ("k.php", "<?php\nnamespace X;\nclass K {}\n");
    let same = ("b.php", "<?php\nnamespace B;\ntrait T { public \\X\\K $p; }\n");
    let other = ("b.php", "<?php\nnamespace B;\nclass K {}\ntrait T { public K $p; }\n");
    assert!(project(&[a, same, c, k]).is_empty());
    let found = project(&[a, other, c, k]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].path.as_str(), found[0].line), ("c.php", 3));
    assert!(found[0].message.contains("(X\\K, B\\K)"), "{}", found[0].message);
}

/// A trait in a file the parser could not read whole may have lost the declaration that
/// shadows another.
#[test]
fn a_trait_in_a_broken_file_gives_nothing() {
    let c = ("c.php", "<?php class C { use A, B; }");
    let b = ("b.php", "<?php trait B { public string $p; }");
    assert_eq!(project(&[c, b, ("a.php", "<?php trait A { public int $p; }")]).len(), 1);
    assert!(project(&[c, b, ("a.php", "<?php trait A { public int $p; } function (")]).is_empty());
}
