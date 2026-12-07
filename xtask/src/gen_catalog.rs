//! `gen-catalog`: regenerate the builtin class-hierarchy table from the pinned
//! php-src mining data (ADR-0043 §3).
//!
//! # Source of record
//!
//! `docs/research/phpsrc-mining/hierarchy.toml`: 380 class/interface/enum
//! declarations mined from the stubs at php-src tag `php-8.6.0`
//! (`48a5ee8a311db69103a6fa25b330e5ff3847af3d`), so a row is a class PHP 8.6 declares
//! and one only php-src's development branch declares is not a row. Records **direct**
//! `extends`/`implements`
//! edges; the is-a oracle walks `builtin_class_supers` for the transitive
//! closure ([crosscheck](docs/research/phpsrc-mining/crosscheck.txt) confirmed
//! it equals runtime `class_implements` for a sample).
//!
//! Parsed here via the xtask-only `toml` crate (shipped `steins-catalog` stays
//! dependency-free) into committed `hierarchy_generated.rs`: a sorted
//! `&[(&str, &[&str])]` table for binary search.
//!
//! # What is emitted, and what is not
//!
//! * `kind = 'class'`/`'interface'`: emitted, direct supers, lowercased key,
//!   declared casing kept, namespaces preserved.
//! * `kind = 'enum'`: SKIPPED — mining didn't capture implicit
//!   `UnitEnum`/`BackedEnum` interfaces or backing, so the (empty) recorded
//!   super-set is incomplete and would make the oracle return a spurious `No`
//!   against those interfaces. Absence → `None` → `Unknown` is the FP-safe
//!   verdict ADR-0043 §3 requires; re-mining backing data would allow `Some`.
//!
//! Four further tables ride the pipeline: curated return-fact refinements
//! ([`gen_return_facts`], `return_facts.toml`), the ADR-0069 declared-return
//! floor in both its halves — function-keyed ([`gen_declared_returns`],
//! `phpstan-mining/declared_returns.toml`) and `Class::method`-keyed
//! ([`gen_declared_method_returns`], `phpstan-mining/declared_method_returns.toml`,
//! issue #673), both sourced by `cargo xtask mine-function-map` — and the
//! ADR-0097 §2.6 migrated-class table ([`gen_migrated_resource_classes`],
//! `phpstan-mining/migrated_resource_classes.toml`, sourced by
//! `mine-function-map --migrated` at the declared-return table's own pin).
//!
//! A fourth, byproduct table: builtin-class **display names**
//! (`display_names_generated.rs`), lowercased key → php-src's declared casing
//! — needed because `ContractTy::Class` case-folds (`class_eq`), so the dump
//! surface would otherwise render `gmp` where PHPStan renders `GMP`
//! (ADR-0069 third-amendment residual). Unlike HIERARCHY it keeps enum rows:
//! display has no soundness gate to guard.
//!
//! A fifth, also from `hierarchy.toml`: builtin class **aliases**
//! (`class_aliases_generated.rs`), lowercased second name → the declared name of the
//! class entry both spellings name. A row carries `aliases = [...]` when php-src's stub
//! gives the class a class-level `/** @alias X */` (one at the pinned tag: `DOMException`
//! is also `Dom\DOMException`, #917). The second name is **no row** of the other tables:
//! it is the same class, so `builtin_class_supers` and `builtin_class_display` answer
//! through this table and a name never has two answers (ADR-0043, class identity is
//! resolved, not spelled).
//!
//! A sixth, also from `hierarchy.toml`: the **`since`** table
//! (`class_since_generated.rs`, [`gen_class_since`]), the first minor of the PHP
//! version window whose stubs declare a row, for the rows the older window tags lack.
//! `merge_hierarchy.py` writes the column from one mining per window tag (issue #1162).
//!
//! Run `cargo xtask gen-catalog` after editing any of those TOMLs; a test
//! asserts the committed files stay sorted and self-consistent.

use std::collections::BTreeMap;
use std::path::Path;

use crate::corpus::repo_root;

/// What a run did, for its own output — a `--check` run that says "emitted" is
/// telling the reader it wrote something.
fn verb(check: bool) -> &'static str {
    if check { "verified" } else { "emitted" }
}

/// Write a rendered table — or, in check mode, assert the committed file already
/// **is** it, byte for byte.
///
/// The check half is the point. A generator whose output is committed has two
/// sources of truth for one artefact, and they drift silently: editing a
/// committed header (as the 2026-08-15 comment-compression pass did) leaves the
/// render template behind, so the next regeneration of any table reverts files
/// nobody touched.
fn emit(dst: &Path, text: &str, check: bool) -> Result<(), String> {
    if !check {
        return std::fs::write(dst, text).map_err(|e| format!("write {}: {e}", dst.display()));
    }
    let have = std::fs::read_to_string(dst).map_err(|e| format!("read {}: {e}", dst.display()))?;
    if have == text {
        return Ok(());
    }
    let (line, committed, rendered) = have
        .lines()
        .zip(text.lines())
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map_or((0, "", ""), |(i, (a, b))| (i + 1, a, b));
    Err(format!(
        "{} is not what the generator renders — `cargo xtask gen-catalog` would rewrite it.\n  \
         first difference at line {line}:\n    committed: {committed}\n    rendered:  {rendered}\n  \
         Edit the render template in xtask/src/gen_catalog.rs, not the generated file.",
        dst.display()
    ))
}

/// Entry point for `cargo xtask gen-catalog`.
///
/// `check` renders every table and compares it with what is committed instead of
/// writing — `cargo xtask gen-catalog --check`. That mode exists because the
/// generator once drifted from its own output: the committed headers had been
/// edited (the 2026-08-15 comment-compression pass) while the render templates
/// still emitted the older, longer text, so the next person to regenerate ANY
/// table silently reverted three files they never meant to touch, and their
/// reviewer saw churn with nothing to do with the change. A generator whose
/// output is committed has to be idempotent, and now a test says so.
pub fn run(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/hierarchy.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: Doc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    // Lowercase-keyed BTreeMap → deterministic binary-search table. Enums are
    // skipped (see module docs); classes/interfaces are kept.
    let mut table: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Keeps EVERY row, enums included (see module docs).
    let mut display: BTreeMap<String, String> = BTreeMap::new();
    let mut skipped_enums = 0usize;
    let mut second_names: BTreeMap<String, String> = BTreeMap::new();
    for c in &doc.class {
        let key = c.name.to_ascii_lowercase();
        for second in &c.aliases {
            if let Some(prev) = second_names.insert(second.to_ascii_lowercase(), c.name.clone()) {
                return Err(format!("`{second}` names two classes: `{prev}` and `{}`", c.name));
            }
        }
        if let Some(prev) = display.insert(key.clone(), c.name.clone())
            && prev != c.name
        {
            return Err(format!("conflicting declared casing for `{key}`: `{prev}` vs `{}`", c.name));
        }
        if c.kind == "enum" {
            skipped_enums += 1;
            continue;
        }
        let mut supers = c.extends.clone();
        supers.extend(c.implements.iter().cloned());
        if let Some(prev) = table.insert(key.clone(), supers.clone())
            && prev != supers
        {
            return Err(format!("conflicting duplicate declaration for `{key}`"));
        }
    }

    let out = render(&table);
    let dst = repo_root().join("crates/steins-catalog/src/hierarchy_generated.rs");
    emit(&dst, &out, check)?;

    println!(
        "gen-catalog: {} classes/interfaces {}, {} enums skipped → {}",
        table.len(),
        verb(check),
        skipped_enums,
        dst.display()
    );

    let out = render_display_names(&display);
    let dst = repo_root().join("crates/steins-catalog/src/display_names_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} display-name rows {} → {}", display.len(), verb(check), dst.display());

    // A second name is the same class, never a row of its own: a name that is both is a
    // mining slip, and the lookups would give it two identities.
    if let Some(second) = second_names.keys().find(|second| display.contains_key(*second)) {
        return Err(format!("`{second}` is both a second name and a declared class"));
    }
    let out = render_class_aliases(&second_names);
    let dst = repo_root().join("crates/steins-catalog/src/class_aliases_generated.rs");
    emit(&dst, &out, check)?;
    println!(
        "gen-catalog: {} class-alias rows {} → {}",
        second_names.len(),
        verb(check),
        dst.display()
    );
    gen_class_since(&text, &doc, check)?;

    gen_return_facts(check)?;
    gen_resource_returns(check)?;
    gen_resource_params(check)?;
    gen_declared_returns(check)?;
    gen_declared_method_returns(check)?;
    gen_migrated_resource_classes(check)?;
    gen_param_facts(check)?;
    gen_constants(check)?;
    Ok(())
}

/// Regenerate the **migrated-class** table (ADR-0097 §2.6) from
/// `phpstan-mining/migrated_resource_classes.toml` into
/// `migrated_resource_classes_generated.rs`. One field survives transcription —
/// the class name, keyed lowercase for the lookup with the engine's own casing
/// beside it; the `from` lists and the `[declined]` buckets are the audit trail
/// and stay in the source of record. Sourced by
/// `cargo xtask mine-function-map --migrated`.
fn gen_migrated_resource_classes(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpstan-mining/migrated_resource_classes.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: MigratedDoc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut table: BTreeMap<String, String> = BTreeMap::new();
    for c in &doc.class {
        let name = c.name.trim_start_matches('\\');
        if name.is_empty() || name.contains('-') {
            return Err(format!("migrated-class row `{}` is not a class name", c.name));
        }
        if c.from.is_empty() {
            return Err(format!("migrated-class row `{name}` names no function that declares it"));
        }
        if let Some(prev) = table.insert(name.to_ascii_lowercase(), name.to_owned()) {
            return Err(format!("duplicate migrated-class row: `{prev}` and `{name}`"));
        }
    }
    if table.len() != doc.counts.classes {
        return Err(format!(
            "migrated_resource_classes.toml says {} classes and lists {}",
            doc.counts.classes,
            table.len()
        ));
    }

    let out = render_migrated_resource_classes(&doc.meta, &doc.counts, &table);
    let dst = repo_root().join("crates/steins-catalog/src/migrated_resource_classes_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} migrated-class rows {} → {}", table.len(), verb(check), dst.display());
    Ok(())
}

/// The shape of `migrated_resource_classes.toml`. `[migrated]` and `[declined]`
/// document the derivation and are deliberately not read — nothing is generated
/// from them.
#[derive(serde::Deserialize)]
struct MigratedDoc {
    meta: MigratedMeta,
    counts: MigratedCounts,
    #[serde(default)]
    class: Vec<MigratedClass>,
}

#[derive(serde::Deserialize)]
struct MigratedMeta {
    phpstan_src_commit: String,
    php: String,
}

#[derive(serde::Deserialize)]
struct MigratedCounts {
    resource_rows: usize,
    migrated_functions: usize,
    classes: usize,
    declined: usize,
    declined_unloaded: usize,
    declined_typeless: usize,
    declined_no_class: usize,
}

#[derive(serde::Deserialize)]
struct MigratedClass {
    name: String,
    #[serde(default)]
    from: Vec<String>,
}

/// Render the committed migrated-class table. Deterministic (BTreeMap order).
fn render_migrated_resource_classes(
    meta: &MigratedMeta,
    counts: &MigratedCounts,
    table: &BTreeMap<String, String>,
) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpstan-mining/migrated_resource_classes.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // The MIGRATED-CLASS table (ADR-0097 §2.6): every class the pinned engine\n\
         // declares as the return of a function PHPStan's functionMap still spells\n\
         // `resource` — `CurlHandle` for `curl_init`, `GdImage` for the `imagecreate*`\n\
         // family, `LDAP\\Result`, `PgSql\\Connection`, `finfo`, …. It is the extension\n\
         // of \"a class PHP migrated a resource into\", derived from the one disagreement\n\
         // the ADR-0069 countersign records (`mine-function-map --migrated`) rather than\n\
         // hand-listed, off the BASE functionMap — the last record of what returned a\n\
         // resource before PHP 8 — so it is per class, not per row.\n\
         //\n\
         // WHERE IT SPEAKS: the contract relation, an OBJECT value against `@param\n\
         // resource`. A class here stays `Maybe` — the docblock is the suspect, a decade\n\
         // of `@param resource $ch` inherited across PHP 8's migration (ADR-0056 §8.5) —\n\
         // and an object of any other class is `No`: a genuine docblock violation, the\n\
         // verdict every other analyzer on the conformance page reaches. It retires\n\
         // itself (ADR-0097 §2.8): a class leaves when the resource era leaves the base\n\
         // map, i.e. when PHPStan drops the PHP that returned it.\n\
         //\n\
         // LINEAGE — see the root NOTICE file for both MIT permission notices:\n\
         //   Steins <- phpstan-src `resources/functionMap.php`\n\
         //              (MIT, Copyright (c) Ondrej Mirtes and contributors)\n\
         //          <- Phan `src/Phan/Language/Internal/FunctionSignatureMap.php`\n\
         //              (MIT, Copyright (c) 2015 Rasmus Lerdorf,\n\
         //                   Copyright (c) 2015 Andrew Morrison)\n\
         //\n",
    );
    let _ = writeln!(s, "// phpstan-src pin: {} (declared_returns.toml's, read with `git show`)", meta.phpstan_src_commit);
    let _ = writeln!(s, "// asked of PHP {} via the real sidecar.", meta.php);
    s.push_str("//\n// Counts at the pin:\n");
    let _ = writeln!(s, "//   {:>5}  base-map functions whose return type spells `resource`", counts.resource_rows);
    let _ = writeln!(s, "//   {:>5}  of those, the engine declares a class for (the `from` lists in the TOML)", counts.migrated_functions);
    let _ = writeln!(s, "//   {:>5}  distinct classes (the table below)", counts.classes);
    let _ = writeln!(s, "//   {:>5}  functions contributing no class, of which", counts.declined);
    let _ = writeln!(s, "//   {:>5}    the engine does not have (an unloaded extension)", counts.declined_unloaded);
    let _ = writeln!(s, "//   {:>5}    still declare no return type (the producers ADR-0056 §8.2 admits)", counts.declined_typeless);
    let _ = writeln!(s, "//   {:>5}    declare a type naming no class", counts.declined_no_class);
    s.push_str(
        "//\n\
         // Each row: (lowercased class name, the engine's own casing). The lookup is\n\
         // case-insensitive with the leading `\\` stripped — the normalization a\n\
         // resolved `ContractTy::Class` name carries — and compares the whole FQN, so\n\
         // a project `App\\CurlHandle` is not `CurlHandle`. Sorted by key for binary\n\
         // search.\n\n",
    );
    s.push_str("pub(crate) static MIGRATED_RESOURCE_CLASSES: &[(&str, &str)] = &[\n");
    for (key, name) in table {
        let _ = writeln!(s, "    ({key:?}, {name:?}),");
    }
    s.push_str("];\n");
    s
}

/// Regenerate the **resource-return** table (ADR-0056 §8, ADR-0097 §2.1) from
/// `resource_returns.toml` into `resource_returns_generated.rs`. Three fields
/// survive transcription — name, whether the stub's `@return` carries a `false`
/// arm, and the handle's kind; the rest (stub path, probe transcript, confidence
/// grade) is evidence that belongs in the source of record, not here.
fn gen_resource_returns(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/resource_returns.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: ResourceDoc =
        toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut table: BTreeMap<String, (bool, &'static str)> = BTreeMap::new();
    for f in &doc.function {
        let key = f.name.to_ascii_lowercase();
        // The stub's `@return` vocabulary is only `resource` or `resource|false`;
        // anything else is a mis-transcribed row and must fail the build.
        let may_be_false = match f.arms.as_str() {
            "resource" => false,
            "resource|false" => true,
            other => {
                return Err(format!("resource-return row `{key}`: unexpected arms `{other}`"));
            }
        };
        // The kind vocabulary is `steins_catalog::ResourceKind`'s, spelled as the
        // TOML spells it; a row naming any other kind must fail the build rather
        // than land as a variant the closing table has never probed.
        let kind = match f.kind.as_str() {
            "stream" => "Stream",
            "persistent-stream" => "PersistentStream",
            "dir" => "Dir",
            "process" => "Process",
            "stream-context" => "StreamContext",
            "stream-filter" => "StreamFilter",
            other => {
                return Err(format!("resource-return row `{key}`: unexpected kind `{other}`"));
            }
        };
        if table.insert(key.clone(), (may_be_false, kind)).is_some() {
            return Err(format!("duplicate resource-return row for `{key}`"));
        }
    }

    let out = render_resource_returns(&table);
    let dst = repo_root().join("crates/steins-catalog/src/resource_returns_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} resource-return rows {} → {}", table.len(), verb(check), dst.display());
    Ok(())
}

/// The `[[function]]` shape of `resource_returns.toml`; evidence keys
/// (`stub`, `probe`, `confidence`) are documentation and ignored.
#[derive(serde::Deserialize)]
struct ResourceDoc {
    #[serde(default)]
    function: Vec<ResourceRow>,
}

#[derive(serde::Deserialize)]
struct ResourceRow {
    name: String,
    arms: String,
    kind: String,
}

/// Render the committed resource-return table. Deterministic (BTreeMap order).
fn render_resource_returns(table: &BTreeMap<String, (bool, &'static str)>) -> String {
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/resource_returns.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtins whose return is a legacy PHP RESOURCE (ADR-0056 §8): the one\n\
         // type PHP has no syntax to declare, so the reflected envelope every other\n\
         // return fact is anchored to can never carry it. A row is admitted at a\n\
         // call site only when all three §7 conditions hold — this table (the stub\n\
         // reading at the pin), the analyzing engine declaring NO return type for\n\
         // the name (the resource-to-object migration tripwire), and the project\n\
         // PHP minor equalling PINNED_PHP.\n\
         //\n\
         // Each row: (lowercased builtin name, whether the stub's `@return` carries\n\
         // a `false` arm, the kind of handle it returns — ADR-0097 §2.1). Sorted by\n\
         // key for binary search. Source of record is the TOML, which carries the\n\
         // per-row stub path and probe transcript.\n\n\
         use crate::ResourceKind;\n\n",
    );
    s.push_str("pub(crate) static RESOURCE_RETURNS: &[(&str, bool, ResourceKind)] = &[\n");
    for (key, (may_be_false, kind)) in table {
        s.push_str(&format!("    ({key:?}, {may_be_false}, ResourceKind::{kind}),\n"));
    }
    s.push_str("];\n");
    s
}

/// Regenerate the **resource-parameter** table (ADR-0097 §2.5, the consumer
/// twin of [`gen_resource_returns`]) from `resource_params.toml`, produced by
/// `cargo xtask mine-resource-params`, into `resource_params_generated.rs`.
/// Five fields survive transcription — function, position, the parameter's
/// name, and the two curated bits with the optional kind; the stub path and
/// the probe transcript are evidence that belongs in the source of record.
fn gen_resource_params(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/resource_params.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: ResourceParamDoc =
        toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut table: BTreeMap<(String, usize), ResourceParamRow> = BTreeMap::new();
    for p in &doc.param {
        let key = (p.function.to_ascii_lowercase(), p.index);
        if p.kind.is_some() && p.probe.is_none() {
            return Err(format!(
                "resource-param row `{}` #{}: a `kind` with no `probe` — a kind is a measured claim",
                key.0, key.1
            ));
        }
        if let Some(kind) = &p.kind
            && !["stream", "dir", "process", "stream-context", "stream-filter"].contains(&kind.as_str())
        {
            return Err(format!("resource-param row `{}` #{}: unknown kind `{kind}`", key.0, key.1));
        }
        if table.insert(key.clone(), p.clone()).is_some() {
            return Err(format!("duplicate resource-param row for `{}` #{}", key.0, key.1));
        }
    }

    let out = render_resource_params(&doc.meta, &table);
    let dst = repo_root().join("crates/steins-catalog/src/resource_params_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} resource-param rows {} → {}", table.len(), verb(check), dst.display());
    Ok(())
}

/// The shape of `resource_params.toml`; `stub` and `probe` are evidence and, past
/// the kind-needs-a-probe check, ignored.
#[derive(serde::Deserialize)]
struct ResourceParamDoc {
    meta: ResourceParamMeta,
    #[serde(default)]
    param: Vec<ResourceParamRow>,
}

#[derive(serde::Deserialize)]
struct ResourceParamMeta {
    php_src_commit: String,
    probe_php: Option<String>,
    rows: usize,
    declined: usize,
    methods_skipped: usize,
    probed: usize,
}

#[derive(Clone, serde::Deserialize)]
struct ResourceParamRow {
    function: String,
    index: usize,
    name: String,
    #[serde(default)]
    accepts_closed: bool,
    #[serde(default)]
    closes: bool,
    kind: Option<String>,
    probe: Option<String>,
}

/// Render the committed resource-parameter table. Deterministic (BTreeMap order,
/// `(function, index)` ascending for binary search).
fn render_resource_params(
    meta: &ResourceParamMeta,
    table: &BTreeMap<(String, usize), ResourceParamRow>,
) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/resource_params.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtin POSITIONS that demand a legacy PHP RESOURCE (ADR-0097 §2.5), the\n\
         // parameter twin of `resource_returns_generated.rs`. PHP has no syntax for a\n\
         // `resource` parameter, so the reflected signature every other builtin\n\
         // argument is judged against reports NO type here; the stub docblock is the\n\
         // only record of the demand. A row is admitted at a call site only when the\n\
         // three gate conditions hold — this table (the stub reading at the pin), the\n\
         // analyzing engine declaring NO type at the position (the tripwire: the day\n\
         // `fwrite` declares `Stream $stream`, the engine speaks and the row is\n\
         // disowned), and the project PHP minor equalling PINNED_PHP.\n\
         //\n",
    );
    let _ = writeln!(s, "// php-src pin {}; probes at PHP {}.", meta.php_src_commit, meta.probe_php.as_deref().unwrap_or("(none)"));
    s.push_str("//\n// Counts at the mining pin:\n");
    let _ = writeln!(s, "//   {:>5}  rows (one per exactly-`resource` position on a free function)", meta.rows);
    let _ = writeln!(s, "//   {:>5}  positions declined — unions, by-ref, variadic, natively typed, null default", meta.declined);
    let _ = writeln!(s, "//   {:>5}  method positions skipped (ADR-0056 §4's function-keyed bound)", meta.methods_skipped);
    let _ = writeln!(s, "//   {:>5}  rows carrying a probe transcript", meta.probed);
    s.push_str(
        "\n/// What one builtin position demands of a resource argument (ADR-0097 §2.5).\n\
         ///\n\
         /// `accepts_closed` and `closes` default to `false` and are `true` only where\n\
         /// the source of record carries a probe; `kind` is present only where a probe\n\
         /// established it. The state-dependent verdicts those bits feed are slice 1's\n\
         /// (the heap carries the state); this slice reads only the resource-ness.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n\
         pub struct ResourceParam {\n\
         \x20   /// The parameter's declared name without the `$`, so a finding can name\n\
         \x20   /// it the way PHP's own `TypeError` does (`fwrite(): Argument #1 ($stream)`).\n\
         \x20   pub name: &'static str,\n\
         \x20   /// The position answers on a CLOSED handle (`get_resource_id`); everywhere\n\
         \x20   /// else a closed handle is a `TypeError`. The SENTENCE varies by row —\n\
         \x20   /// `must be an open stream resource`, `must be a valid stream/context`,\n\
         \x20   /// `supplied resource is not a valid process resource` and more are all\n\
         \x20   /// on record in the table's probes — so a reader wanting PHP's own words\n\
         \x20   /// reads the row's `probe`, not this doc.\n\
         \x20   pub accepts_closed: bool,\n\
         \x20   /// The call leaves its argument closed when it returns (`fclose`, `pclose`,\n\
         \x20   /// `gzclose`, `bzclose`, `proc_close`, `stream_filter_remove`).\n\
         \x20   pub closes: bool,\n\
         \x20   /// The resource kind the position demands, where a probe established it:\n\
         \x20   /// `stream`, `dir`, `process`, `stream-context`, `stream-filter`.\n\
         \x20   pub kind: Option<&'static str>,\n\
         }\n\n",
    );
    let _ = writeln!(s, "/// Sorted by `(function, index)` for binary search; functions are lowercase.");
    let _ = writeln!(s, "pub(crate) static RESOURCE_PARAMS: &[(&str, usize, ResourceParam)] = &[");
    for ((function, index), r) in table {
        let _ = writeln!(
            s,
            "    ({function:?}, {index}, ResourceParam {{ name: {:?}, accepts_closed: {}, closes: {}, kind: {:?} }}),",
            r.name, r.accepts_closed, r.closes, r.kind
        );
    }
    let _ = writeln!(s, "];");
    s
}

/// Regenerate the builtin **declared-return floor** (ADR-0069, issues #73/#79)
/// from `phpstan-mining/declared_returns.toml` into
/// `declared_returns_generated.rs`. Two tables come from one source of
/// record: the declared rows, and the A11-shaped change oracle
/// (`[version_sensitive]`) the target gate reads. The TOML is produced by
/// `cargo xtask mine-function-map` (mining, lowerability filter, engine
/// cross-check); this function only transcribes it, so mining (needs
/// phpstan-src + live `php`) and generation (needs neither) run
/// independently.
fn gen_declared_returns(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpstan-mining/declared_returns.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: EnvelopeDoc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut rows: BTreeMap<String, String> = BTreeMap::new();
    for (name, ty) in &doc.declared {
        rows.insert(name.to_ascii_lowercase(), ty.clone());
    }
    let mut sensitive: BTreeMap<String, (u16, u16)> = BTreeMap::new();
    for (name, minor) in &doc.version_sensitive {
        let parsed = parse_minor(minor)
            .ok_or_else(|| format!("unparseable version_sensitive minor `{minor}` for `{name}`"))?;
        sensitive.insert(name.to_ascii_lowercase(), parsed);
    }

    let out = render_declared_returns(&doc.meta, &doc.counts, &rows, &sensitive);
    let dst = repo_root().join("crates/steins-catalog/src/declared_returns_generated.rs");
    emit(&dst, &out, check)?;
    println!(
        "gen-catalog: {} declared-return rows + {} version-sensitive names {} → {}",
        rows.len(),
        sensitive.len(),
        verb(check),
        dst.display()
    );
    Ok(())
}


/// Regenerate the **class-method** declared-return table (issue #673) from
/// `phpstan-mining/declared_method_returns.toml` into
/// `declared_method_returns_generated.rs` — the method twin of
/// [`gen_declared_returns`], sourced by `cargo xtask mine-function-map --methods`.
///
/// Keys are `class::method`, lowercased whole and sorted, so one binary search
/// answers both halves of the name; the static bit rides beside the spelling
/// because functionMap's key grammar cannot spell it and only reflection knows.
fn gen_declared_method_returns(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpstan-mining/declared_method_returns.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: MethodEnvelopeDoc =
        toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut rows: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for (key, row) in &doc.declared {
        let key = key.to_ascii_lowercase();
        if !key.contains("::") {
            return Err(format!("method row `{key}` is not a `class::method` key"));
        }
        rows.insert(key, row.clone());
    }
    let mut sensitive: BTreeMap<String, (u16, u16)> = BTreeMap::new();
    for (key, minor) in &doc.version_sensitive {
        let parsed = parse_minor(minor)
            .ok_or_else(|| format!("unparseable version_sensitive minor `{minor}` for `{key}`"))?;
        sensitive.insert(key.to_ascii_lowercase(), parsed);
    }

    // The shadow keys ship as a table of their own: the consumer needs them at the
    // call site, where "no row on this class" and "functionMap states this class
    // differently" must answer differently.
    let mut blocked: Vec<String> = Vec::new();
    for key in doc.blocked.keys() {
        let key = key.to_ascii_lowercase();
        if !key.contains("::") {
            return Err(format!("blocked key `{key}` is not a `class::method` key"));
        }
        if rows.contains_key(&key) {
            return Err(format!("`{key}` is both admitted and blocked — the miner disagrees with itself"));
        }
        blocked.push(key);
    }
    blocked.sort();

    let out = render_declared_method_returns(&doc.meta, &doc.counts, &rows, &sensitive, &blocked);
    let dst = repo_root().join("crates/steins-catalog/src/declared_method_returns_generated.rs");
    emit(&dst, &out, check)?;
    println!(
        "gen-catalog: {} declared method-return rows + {} version-sensitive keys + {} shadow keys {} → {}",
        rows.len(),
        sensitive.len(),
        blocked.len(),
        verb(check),
        dst.display()
    );
    Ok(())
}

/// The shape of `declared_method_returns.toml`. The `[exclusions]` sections
/// document refusals and are deliberately not read — nothing is generated from
/// them. `[blocked]` is the one refusal record that IS read, because a refused
/// key is not merely an absence: it shadows the ancestor's row.
#[derive(serde::Deserialize)]
struct MethodEnvelopeDoc {
    meta: EnvelopeMeta,
    counts: MethodEnvelopeCounts,
    /// `class::method` -> `[canonical spelling, is_static]`.
    #[serde(default)]
    declared: BTreeMap<String, (String, bool)>,
    #[serde(default)]
    version_sensitive: BTreeMap<String, String>,
    /// `class::method` -> `[why it was refused, the ancestor it shadows]`. Only
    /// the key is generated; the pair is the audit trail.
    #[serde(default)]
    blocked: BTreeMap<String, (String, String)>,
}

#[derive(serde::Deserialize)]
struct MethodEnvelopeCounts {
    keys: usize,
    alternates_disagree: usize,
    not_lowerable: usize,
    not_lowerable_object_or_resource: usize,
    class_missing_rows: usize,
    class_missing_classes: usize,
    method_missing: usize,
    reflection_disagree: usize,
    engine_untyped: usize,
    engine_mixed: usize,
    blocked: usize,
    admitted: usize,
    admitted_static: usize,
    admitted_rich: usize,
}

/// Render the committed class-method declared-return tables, provenance header
/// and all.
fn render_declared_method_returns(
    meta: &EnvelopeMeta,
    counts: &MethodEnvelopeCounts,
    rows: &BTreeMap<String, (String, bool)>,
    sensitive: &BTreeMap<String, (u16, u16)>,
    blocked: &[String],
) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpstan-mining/declared_method_returns.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtin DECLARED METHOD RETURN TYPES: the ADR-0069 Asserted floor, keyed\n\
         // `class::method` (issue #673). The function table beside this one raised the\n\
         // floor for `str_repeat($s, $n)`; this one raises it for `$f->fgets()`, where\n\
         // the receiver is a builtin class BY DECLARATION and the project chain answers\n\
         // nothing.\n\
         //\n\
         // LINEAGE — see the root NOTICE file for both MIT permission notices:\n\
         //   Steins <- phpstan-src `resources/functionMap.php`\n\
         //              (MIT, Copyright (c) Ondrej Mirtes and contributors)\n\
         //          <- Phan `src/Phan/Language/Internal/FunctionSignatureMap.php`\n\
         //              (MIT, Copyright (c) 2015 Rasmus Lerdorf,\n\
         //                   Copyright (c) 2015 Andrew Morrison)\n\
         //\n",
    );
    let _ = writeln!(s, "// phpstan-src pin: {}", meta.phpstan_src_commit);
    let _ = writeln!(s, "// cross-checked against PHP {} via the real sidecar.", meta.crosscheck_php);
    if meta.crosscheck_diffed.len() > 1 {
        // The top engine decides each row's bucket; a lower minor that
        // CONTRADICTS an admitted row vetoes it, and the refusal names the
        // version that objected (issue #714).
        let _ = writeln!(s, "// Every minor asked, low first: {}.", meta.crosscheck_diffed.join(", "));
    }
    s.push_str("//\n// Mining counts at the pin:\n");
    let _ = writeln!(s, "//   {:>5}  `Class::method` entries (after the delta ladder)", counts.keys);
    let _ = writeln!(s, "//   {:>5}  keys whose alternate signatures disagree on the return type", counts.alternates_disagree);
    let _ = writeln!(s, "//   {:>5}  rows the declared-contract arm lane cannot carry, of which", counts.not_lowerable);
    let _ = writeln!(s, "//   {:>5}    objects / `callable` / `resource` / `void` / the `self`-family keywords", counts.not_lowerable_object_or_resource);
    let _ = writeln!(s, "//   {:>5}  rows on {} classes the pinned engine does not have", counts.class_missing_rows, counts.class_missing_classes);
    let _ = writeln!(s, "//   {:>5}  rows whose class the engine has WITHOUT the method", counts.method_missing);
    let _ = writeln!(s, "//   {:>5}  rows the arm-wise engine countersign refuses", counts.reflection_disagree);
    let _ = writeln!(s, "//   {:>5}  rows REFUSED because the engine declares no return type", counts.engine_untyped);
    let _ = writeln!(s, "//   {:>5}  rows REFUSED because the engine declares `mixed`", counts.engine_mixed);
    let _ = writeln!(s, "//   {:>5}  refused keys that SHADOW an ancestor's row (the second table below)", counts.blocked);
    let _ = writeln!(s, "//   {:>5}  ADMITTED (the table below), of which", counts.admitted);
    let _ = writeln!(s, "//   {:>5}    STATIC, by the engine's own reckoning", counts.admitted_static);
    let _ = writeln!(s, "//   {:>5}    RICHER than a single-base envelope", counts.admitted_rich);
    s.push_str(
        "//\n\
         // GRADE: every row seeds `Asserted`, never `Verified` (ADR-0069 §2), and an\n\
         // object-returning row is in the contract lane at all only because ADR-0093\n\
         // §3.1 sources it from a declaration. There is no Verified twin waiting to be\n\
         // built: a native stub's `@return` would be one, and functionMap is not a stub\n\
         // — it is a third party's claim about the engine, which is what the Asserted\n\
         // lane is for. The proof layer's all-Verified premise rule therefore excludes\n\
         // every row here from every finding by construction.\n\
         //\n\
         // WHERE IT SPEAKS: at a method or static call whose receiver's DECLARED class\n\
         // is a builtin, consulted after the project chain has answered nothing —\n\
         // ADR-0049 A17's declared-receiver lane supplies the class, A16 licenses\n\
         // reading a declaration off an unproven receiver, and a builtin class has no\n\
         // `ClassDecl` so it never reaches `resolve_in_chain` as a project class. A\n\
         // project class extending a builtin keeps its own declaration on every name it\n\
         // declares; this table answers the inherited names alone, and the two cannot\n\
         // disagree because the walk stops at the first project declaration it finds.\n\
         //\n\
         // INHERITANCE: the key is where functionMap puts the row, which may be a\n\
         // subclass of the class that declares the method. The consuming lookup walks\n\
         // the builtin hierarchy (ADR-0043) from the receiver's declared class upward,\n\
         // so `SplFileInfo::getPath` answers for an `SplFileObject` receiver — sound\n\
         // because PHP enforces return covariance at class-declaration time, making the\n\
         // declaring class's NATIVE, NON-`mixed` engine envelope an upper bound on\n\
         // every override (ADR-0049 A16). That is exactly why no row here was admitted\n\
         // over an untyped or `mixed` engine answer: such a row bounds nothing, and the\n\
         // walk would hand it to every descendant.\n\
         //\n\
         // ...and why the walk needs `BLOCKED_METHOD_KEYS` below. \"No row on the\n\
         // child\" is not the same fact as \"functionMap never mentioned the child\":\n\
         // only 957 of the 6,606 reduced keys became rows, so a key the map STATES and\n\
         // the miner dropped or refused is positive evidence that the child's own\n\
         // declaration differs from the ancestor's. `PDOException::getCode` is the\n\
         // witness the review found — stated as `['']`, unparseable, and the walk read\n\
         // it as `RuntimeException`'s `int` where PHP returns `\"HY000\"`.\n\
         //\n\
         // Each row: (lowercased `class::method`, canonical phpdoc spelling, whether\n\
         // the engine declares the method `static`). Re-lowered through the same\n\
         // `lower_str` → `flatten_arms` seam a project method's declared return takes.\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static DECLARED_METHOD_RETURNS: &[(&str, &str, bool)] = &[\n");
    for (key, (ty, is_static)) in rows {
        let _ = writeln!(s, "    ({key:?}, {ty:?}, {is_static}),");
    }
    s.push_str("];\n\n");
    s.push_str(
        "// The A11-shaped change oracle, keyed the same way: `class::method` entries\n\
         // whose declared RETURN type moves between two adjacent supported minors, keyed\n\
         // to the minor it moved AT. A project whose declared PhpTarget is below that\n\
         // minor declines the row; unknown target admits (the row is Asserted anyway,\n\
         // ADR-0069 §3). Listed independently of the table above since a key can be\n\
         // version-sensitive without an admitted row.\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static METHOD_RETURN_VERSION_SENSITIVE: &[(&str, (u16, u16))] = &[\n");
    for (key, (major, minor)) in sensitive {
        let _ = writeln!(s, "    ({key:?}, ({major}, {minor})),");
    }
    s.push_str("];\n\n");
    s.push_str(
        "// The SHADOW keys: `class::method` entries functionMap states and the miner\n\
         // dropped or refused, whose ancestor carries an admitted row for the same\n\
         // method. The consuming walk answers NOTHING at these keys rather than\n\
         // climbing to the ancestor's row, since the map itself says the child's\n\
         // declaration is not the ancestor's. Disjoint from the table above by\n\
         // construction — the generator refuses a key that is in both.\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static BLOCKED_METHOD_KEYS: &[&str] = &[\n");
    for key in blocked {
        let _ = writeln!(s, "    {key:?},");
    }
    s.push_str("];\n");
    s
}

/// The per-parameter facts table (issue #382): `param_facts.toml`, mined off the
/// engine's own arginfo by `cargo xtask mine-param-facts`, into
/// `param_facts_generated.rs`.
///
/// One row per internal function the mining build had — including the ones that
/// carry nothing, because "mined, and empty" has to be distinguishable from
/// "never looked at", and because `cargo xtask fold-probe --names <name>` reads
/// these facts to generate a candidate's tuples.
fn gen_param_facts(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/param_facts.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: ParamDoc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut rows: BTreeMap<String, ParamRow> = BTreeMap::new();
    for (name, row) in &doc.r#fn {
        rows.insert(name.to_ascii_lowercase(), row.clone());
    }

    let out = render_param_facts(&doc.meta, &doc.counts, &rows);
    let dst = repo_root().join("crates/steins-catalog/src/param_facts_generated.rs");
    emit(&dst, &out, check)?;
    println!(
        "gen-catalog: {} parameter-fact rows {} → {}",
        rows.len(),
        verb(check),
        dst.display()
    );
    Ok(())
}

/// The shape of `param_facts.toml`.
#[derive(serde::Deserialize)]
struct ParamDoc {
    meta: ParamMeta,
    counts: ParamCounts,
    #[serde(default)]
    r#fn: BTreeMap<String, ParamRow>,
}

#[derive(serde::Deserialize)]
struct ParamMeta {
    php: String,
    extensions: Vec<String>,
    /// `["8.5.10", "Darwin"]` per build the union asked, in the order asked
    /// (issue #703). Empty on a table mined before the slice.
    #[serde(default)]
    engines: Vec<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct ParamCounts {
    internal_functions: usize,
    rows: usize,
    hazardous: usize,
}

#[derive(Clone, serde::Deserialize)]
struct ParamRow {
    by_ref: Vec<usize>,
    callable: Vec<usize>,
    variadic: Vec<usize>,
    optional: Vec<usize>,
    params: Vec<String>,
    param_names: Vec<String>,
    params_required: usize,
}

/// Render `param_facts_generated.rs`.
fn render_param_facts(
    meta: &ParamMeta,
    counts: &ParamCounts,
    rows: &BTreeMap<String, ParamRow>,
) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/param_facts.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtin PER-PARAMETER FACTS (issue #382), read off the engines' own arginfo\n\
         // through `ReflectionFunction` — the INDEPENDENT source `out_params` (ADR-0077)\n\
         // and `invocation_shape` (ADR-0033) are checked against. Both of those were\n\
         // transcribed from php-src's stubs by hand; a second transcription of the same\n\
         // stubs would agree with them wherever they are wrong.\n\
         //\n",
    );
    // The UNION over the engines, not the top one's set: `param_facts.toml`
    // renders it that way (an extension ANY build had), and the constants table
    // reads the same list back as its allowlist.
    let _ = writeln!(s, "// Mined at PHP {}, over the engines' extensions:", meta.php);
    let mut line = String::from("//   ");
    for e in &meta.extensions {
        if line.len() + e.len() + 2 > 96 {
            let _ = writeln!(s, "{}", line.trim_end());
            line = String::from("//   ");
        }
        line.push_str(e);
        line.push_str(", ");
    }
    if line.trim() != "//" {
        let _ = writeln!(s, "{}", line.trim_end().trim_end_matches(','));
    }
    s.push_str("//\n// Counts at the mining pin:\n");
    let _ = writeln!(s, "//   {:>5}  internal functions the build had", counts.internal_functions);
    let _ = writeln!(s, "//   {:>5}  rows (one per internal function — an empty row is a FACT)", counts.rows);
    let _ = writeln!(s, "//   {:>5}    of those, carrying by-ref / declared-callable / variadic", counts.hazardous);
    if meta.engines.len() > 1 {
        // A build is one operating system, and `chroot` is a Linux builtin no
        // Darwin PHP has at any minor — so the rows are the union across these,
        // and a name the sources disagree about by-ref is refused rather than
        // merged (issue #703).
        s.push_str("//\n// Every build the union asked, in the order asked:\n");
        for e in &meta.engines {
            let (php, os) = (e.first().map_or("", String::as_str), e.get(1).map_or("", String::as_str));
            let _ = writeln!(s, "//   PHP {php}  {os}");
        }
    }
    s.push_str(
        "\n/// One internal function's parameter facts, as the engine's arginfo reports\n\
         /// them. Positions are 0-based and ascending.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n\
         pub struct ParamFacts {\n\
         \x20   /// Positions declared `&$x` — what the fold seam cannot write back\n\
         \x20   /// through, and what `out_params` must have a row for (ADR-0077).\n\
         \x20   pub by_ref: &'static [usize],\n\
         \x20   /// Positions whose DECLARED type admits a callable. Sound, not complete:\n\
         \x20   /// a comparator at a `mixed` variadic tail (`array_udiff`) or callables\n\
         \x20   /// inside an array (`preg_replace_callback_array`) are not declared.\n\
         \x20   pub callable: &'static [usize],\n\
         \x20   /// Variadic positions — where the families this table cannot see by type\n\
         \x20   /// put their callback.\n\
         \x20   pub variadic: &'static [usize],\n\
         \x20   /// Optional positions, in the engine's own reckoning.\n\
         \x20   pub optional: &'static [usize],\n\
         \x20   /// Each position's declared type as the engine spells it; `mixed` when\n\
         \x20   /// the parameter has no declared type at all.\n\
         \x20   pub params: &'static [&'static str],\n\
         \x20   /// Each position's declared NAME. Only the name tells a size-shaped\n\
         \x20   /// `int` ($length, $times) from an offset — and an oversized probe on\n\
         \x20   /// the first is a multi-gigabyte allocation, a PHP fatal, and a dead\n\
         \x20   /// runner (ADR-0066's deliberately-absent probe).\n\
         \x20   pub param_names: &'static [&'static str],\n\
         \x20   /// `getNumberOfRequiredParameters()`.\n\
         \x20   pub params_required: usize,\n\
         }\n\n",
    );
    let _ = writeln!(s, "/// Sorted by name for binary search; keys are lowercase.");
    let _ = writeln!(s, "pub(crate) static PARAM_FACTS: &[(&str, ParamFacts)] = &[");
    for (name, r) in rows {
        let _ = writeln!(
            s,
            "    ({name:?}, ParamFacts {{ by_ref: &{:?}, callable: &{:?}, variadic: &{:?}, \
             optional: &{:?}, params: &{:?}, param_names: &{:?}, params_required: {} }}),",
            r.by_ref, r.callable, r.variadic, r.optional, r.params, r.param_names, r.params_required
        );
    }
    let _ = writeln!(s, "];");
    s
}

/// The **engine-constant** table (ADR-0094 §2): `constants.toml`, mined off the
/// resident engine's `get_defined_constants(true)` and php-src's per-minor
/// branches by `cargo xtask mine-constants`, into `constants_generated.rs`.
///
/// Only spec-fixed literals are in the source of record — the host sets, the
/// integer width and the engine version are answered by class in the resolver,
/// and the miner records them as refusals rather than rows (ADR-0094 §3).
fn gen_constants(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/constants.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: ConstDoc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut rows: BTreeMap<String, ConstRow> = BTreeMap::new();
    for (name, row) in &doc.r#const {
        // The key is PHP's own: namespace segments lowercased, final segment as
        // written. The miner applies it; re-applying it here would hide a source
        // of record that had drifted, so this only checks.
        if name.trim_start_matches('\\') != name.as_str() {
            return Err(format!("constant row `{name}`: key must not carry a leading `\\`"));
        }
        if rows.insert(name.clone(), row.clone()).is_some() {
            return Err(format!("duplicate constant row for `{name}`"));
        }
    }

    let out = render_constants(&doc.meta, &doc.counts, &rows)?;
    let dst = repo_root().join("crates/steins-catalog/src/constants_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} engine-constant rows {} → {}", rows.len(), verb(check), dst.display());
    Ok(())
}

/// The shape of `constants.toml`. `[refused]` is documentation — the names the
/// miner deliberately left out, recorded so a reviewer can see the refusal —
/// and deliberately not read: nothing is generated from it.
#[derive(serde::Deserialize)]
struct ConstDoc {
    meta: ConstMeta,
    counts: ConstCounts,
    #[serde(default)]
    r#const: BTreeMap<String, ConstRow>,
}

#[derive(serde::Deserialize)]
struct ConstMeta {
    php: String,
    extensions: Vec<String>,
    /// The engine versions the run diffed, low minor first (`php` is the top
    /// one). Since issue #718 these are also the minors whose PRESENCE decided
    /// every `since` and `until`, so a single entry means both "nothing was
    /// diffed" and "no row carries a range" — a real difference in what the rows
    /// are worth, and so part of the header.
    #[serde(default)]
    diffed: Vec<String>,
}

#[derive(serde::Deserialize)]
struct ConstCounts {
    mined: usize,
    rows: usize,
    gated: usize,
    /// Rows carrying `until` and no value — the names the top engine no longer
    /// has (issue #718). `0` on a table mined before the slice.
    #[serde(default)]
    value_less: usize,
}

#[derive(Clone, serde::Deserialize)]
struct ConstRow {
    ext: String,
    /// The type and the value's spelling, or both absent on a **value-less row**:
    /// the name is gone from the top engine, so the row carries only its `until`.
    /// One without the other is a malformed row and fails the run.
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    v: Option<String>,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    until: Option<String>,
}

impl ConstRow {
    /// The Rust literal for this row's value, in the `ConstValue` vocabulary.
    ///
    /// A float goes through PHP's `var_export` spelling (`1.7976931348623157E+308`),
    /// which Rust parses as its own literal only after the exponent marker is
    /// lowercased — and the round trip is CHECKED, because a float that does not
    /// parse back to the mined bits is a wrong answer rather than a missing one.
    ///
    /// `None` for a value-less row (issue #718): the top engine does not have the
    /// name, so the row carries a departure and no literal. A row with one half of
    /// the pair and not the other is malformed and fails the run — a type with no
    /// value describes nothing, and a value with no type cannot be spelled.
    fn value_literal(&self, name: &str) -> Result<Option<String>, String> {
        let (t, v) = match (&self.t, &self.v) {
            (Some(t), Some(v)) => (t.as_str(), v.as_str()),
            (None, None) => {
                if self.until.is_none() {
                    return Err(format!(
                        "constant `{name}`: a value-less row must carry `until` — it exists only \
                         to say the engine took the name away"
                    ));
                }
                return Ok(None);
            }
            _ => {
                return Err(format!("constant `{name}`: `t` and `v` must be given together"));
            }
        };
        Self::scalar_literal(name, t, v).map(Some)
    }

    /// The `ConstValue` literal for one `(type, spelling)` pair.
    fn scalar_literal(name: &str, t: &str, v: &str) -> Result<String, String> {
        match t {
            "int" => {
                let n: i64 =
                    v.parse().map_err(|_| format!("constant `{name}`: `{v}` is not an i64"))?;
                // `i64::MIN` has no negative literal in Rust (the `-` is an
                // operator applied to an out-of-range positive), so it is spelled
                // by name. `PHP_INT_MIN` itself is platform-ruled and never gets
                // here, but a mined row may still carry the value.
                Ok(if n == i64::MIN {
                    "ConstValue::Int(i64::MIN)".to_owned()
                } else {
                    format!("ConstValue::Int({n})")
                })
            }
            "float" => {
                let spelled = v.replace('E', "e");
                let f: f64 = spelled
                    .parse()
                    .map_err(|_| format!("constant `{name}`: `{v}` is not an f64"))?;
                if !f.is_finite() {
                    return Err(format!(
                        "constant `{name}`: non-finite float `{v}` has no Rust literal"
                    ));
                }
                Ok(format!("ConstValue::Float({f:?})"))
            }
            "bool" => match v {
                "true" => Ok("ConstValue::Bool(true)".to_owned()),
                "false" => Ok("ConstValue::Bool(false)".to_owned()),
                other => Err(format!("constant `{name}`: `{other}` is not a bool")),
            },
            "null" => Ok("ConstValue::Null".to_owned()),
            "string" => Ok(format!("ConstValue::Str({v:?})")),
            other => Err(format!("constant `{name}`: unexpected type `{other}`")),
        }
    }
}

/// Render `constants_generated.rs`.
fn render_constants(
    meta: &ConstMeta,
    counts: &ConstCounts,
    rows: &BTreeMap<String, ConstRow>,
) -> Result<String, String> {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/constants.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // ENGINE CONSTANTS (ADR-0094 §2, issue #598): the generated, committed table\n\
         // that gives a bare global constant a value, in place of a sidecar\n\
         // `constant('PHP_INT_MAX')` call. `ArgValue::GlobalConst` is unproven by\n\
         // construction (issue #168), and the obvious fix would extend the fold seam's\n\
         // recognizer surface — the analyzed source naming a symbol the engine then\n\
         // evaluates — which ADR-0060/ADR-0066 fence. Nothing here runs at analysis time.\n\
         //\n\
         // ONE SOURCE, ASKED ONCE PER MINOR. Values and extensions come from the TOP\n\
         // engine's `get_defined_constants(true)`; `since` and `until` come from the\n\
         // SAME engines' PRESENCE, one per minor (issue #718, which retired the php-src\n\
         // branch scan that was blind to macro token-pasting). Presence is judged only\n\
         // against the engines that loaded a name's extension: a build without `brotli`\n\
         // is silent about `BROTLI_*`, and reading its silence as an absence would dress\n\
         // a packaging difference as a language change.\n\
         //\n\
         // A ROW WITH NO VALUE. A name the older engines have and the top one does not\n\
         // carries `until` and no value at all. The value resolver ignores it — there is\n\
         // no literal to answer with — and the absence family reads it: above `until` the\n\
         // engine has taken the name away. The table still never says a constant IS\n\
         // defined; a value-less row says only that it stopped being.\n\
         //\n\
         // WHAT IS NOT HERE (ADR-0094 §3). A row is a SPEC-FIXED literal: the same value\n\
         // on every host that has the constant at all, which is what lets the resolver\n\
         // seed it `Verified`. The host sets (`PHP_EOL`), the 64-bit integer width\n\
         // (`PHP_INT_MAX`) and the `PhpTarget`-derived engine version (`PHP_VERSION_ID`)\n\
         // are answered by CLASS in `steins-infer`'s resolver, never mined — a mined row\n\
         // would be the analysis machine's answer to a question about the deployment\n\
         // target. Build-dependent names (a linked library's version, an installation\n\
         // path) are refused outright and answer nothing.\n\
         //\n",
    );
    // The UNION over the engines, not the top one's set: `param_facts.toml`
    // renders it that way (an extension ANY build had), and the constants table
    // reads the same list back as its allowlist.
    let _ = writeln!(s, "// Mined at PHP {}, over the engines' extensions:", meta.php);
    let mut line = String::from("//   ");
    for e in &meta.extensions {
        if line.len() + e.len() + 2 > 96 {
            let _ = writeln!(s, "{}", line.trim_end());
            line = String::from("//   ");
        }
        line.push_str(e);
        line.push_str(", ");
    }
    if line.trim() != "//" {
        let _ = writeln!(s, "{}", line.trim_end().trim_end_matches(','));
    }
    if meta.diffed.len() > 1 {
        let _ = writeln!(
            s,
            "//\n// The engines this run diffed, low minor first — a name they disagreed about\n\
             // inside its own minor range is refused, not mined from whichever answered\n\
             // first, and their presence is what every `since` and `until` below is read\n\
             // off:\n\
             //   {}",
            meta.diffed.join(", ")
        );
    } else {
        s.push_str(
            "//\n// ONE engine answered: no value was diffed across minors, so a name whose\n\
             // value moves with the build is caught only by the miner's rosters — and no\n\
             // row carries a range, since one engine knows only its own minor.\n",
        );
    }
    s.push_str("//\n// Counts at the mining pin:\n");
    let _ = writeln!(s, "//   {:>5}  constants the build had, over the catalog's extensions", counts.mined);
    let _ = writeln!(s, "//   {:>5}  rows (the spec-fixed literals, plus the value-less)", counts.rows);
    let _ = writeln!(s, "//   {:>5}    of those, carrying a `since` the engines' presence proved", counts.gated);
    let _ = writeln!(s, "//   {:>5}    of those, value-less — `until` and nothing else", counts.value_less);
    s.push_str(
        "\n// `M_PI` and its siblings ARE the mathematical constants, spelled to the last\n\
         // bit php-src spells them to, so `clippy::approx_constant` fires on every one of\n\
         // them. Using Rust's own `std::f64::consts` here would be a second source for a\n\
         // value this table exists to carry from the engine.\n\
         #![allow(clippy::approx_constant)]\n\
         \n/// One engine constant's value, in the four scalar shapes a PHP constant of the\n\
         /// mined extensions takes. No array or object arm: `STDIN` and its two siblings\n\
         /// are resources and are refused at mining time, and nothing else is non-scalar.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub enum ConstValue {\n\
         \x20   /// An integer, at the 64-bit width ADR-0094 §3.1 fixes.\n\
         \x20   Int(i64),\n\
         \x20   /// A float, round-tripped through its `var_export` spelling at generation.\n\
         \x20   Float(f64),\n\
         \x20   Bool(bool),\n\
         \x20   Null,\n\
         \x20   /// A string constant's bytes. Every mined one is valid UTF-8 (the miner\n\
         \x20   /// refuses a row that is not, rather than inventing a byte spelling).\n\
         \x20   Str(&'static str),\n\
         }\n\n\
         /// One engine constant's row: what it is worth, and the PHP minors it is known\n\
         /// over.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct ConstRow {\n\
         \x20   /// The value every host that has this constant gives it, or `None` on a\n\
         \x20   /// **value-less row**: the top mined engine no longer has the name, so\n\
         \x20   /// there is no literal to carry and the row exists for its [`Self::until`]\n\
         \x20   /// alone. The value resolver answers nothing for such a row; the absence\n\
         \x20   /// family reads it.\n\
         \x20   pub value: Option<ConstValue>,\n\
         \x20   /// The lowest mined minor that has the name, when a lower one that loaded\n\
         \x20   /// its extension does not. `None` is the common case and means only that no\n\
         \x20   /// arrival was observed inside the mined window — never that the constant\n\
         \x20   /// is eternal.\n\
         \x20   pub since: Option<(u16, u16)>,\n\
         \x20   /// The highest mined minor that still has the name, when a higher one that\n\
         \x20   /// loaded its extension does not — the engine took the name away after it.\n\
         \x20   /// Always paired with a `None` value: a name the top engine has has not\n\
         \x20   /// left yet.\n\
         \x20   pub until: Option<(u16, u16)>,\n\
         }\n\n",
    );
    let _ = writeln!(
        s,
        "/// Sorted by name for binary search. Keys are PHP's own identity for a constant:\n\
         /// namespace segments lowercased, the final segment exactly as declared."
    );
    let _ = writeln!(s, "pub(crate) static ENGINE_CONSTANTS: &[(&str, ConstRow)] = &[");
    for (name, r) in rows {
        let value = r
            .value_literal(name)?
            .map_or_else(|| "None".to_owned(), |v| format!("Some({v})"));
        let since = minor_literal(r.since.as_deref(), name)?;
        let until = minor_literal(r.until.as_deref(), name)?;
        // The extension is provenance, not a decision input — it lives in the
        // source of record, and appears here only as the row's own comment.
        let _ = writeln!(
            s,
            "    ({name:?}, ConstRow {{ value: {value}, since: {since}, until: {until} }}), // {}",
            r.ext
        );
    }
    let _ = writeln!(s, "];");
    Ok(s)
}

/// Render an optional `"8.2"` minor as its `Option<(u16, u16)>` literal.
fn minor_literal(spelled: Option<&str>, name: &str) -> Result<String, String> {
    match spelled {
        None => Ok("None".to_owned()),
        Some(m) => {
            let (major, minor) = parse_minor(m)
                .ok_or_else(|| format!("constant `{name}`: unparseable minor `{m}`"))?;
            Ok(format!("Some(({major}, {minor}))"))
        }
    }
}

/// Parse a `"8.5"` minor spelling to `(major, minor)`.
fn parse_minor(s: &str) -> Option<(u16, u16)> {
    let (major, minor) = s.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The shape of `declared_returns.toml`. Exclusion sections document refusals
/// and are deliberately not read — nothing is generated from them.
#[derive(serde::Deserialize)]
struct EnvelopeDoc {
    meta: EnvelopeMeta,
    counts: EnvelopeCounts,
    #[serde(default)]
    declared: BTreeMap<String, String>,
    #[serde(default)]
    version_sensitive: BTreeMap<String, String>,
}

#[derive(serde::Deserialize)]
struct EnvelopeMeta {
    phpstan_src_commit: String,
    crosscheck_php: String,
    /// Every engine the countersign asked, low minor first (issue #714);
    /// `crosscheck_php` is the top one, and the rest were vetoes. Empty on a
    /// table mined before the slice.
    #[serde(default)]
    crosscheck_diffed: Vec<String>,
}

#[derive(serde::Deserialize)]
struct EnvelopeCounts {
    total_keys: usize,
    methods_skipped: usize,
    alternates_disagree: usize,
    not_lowerable: usize,
    not_lowerable_shaped_arrays: usize,
    not_lowerable_object_or_resource: usize,
    reflection_disagree: usize,
    reflection_missing: usize,
    admitted: usize,
    admitted_rich: usize,
}

/// Render the committed declared-return tables, provenance header and all.
fn render_declared_returns(
    meta: &EnvelopeMeta,
    counts: &EnvelopeCounts,
    rows: &BTreeMap<String, String>,
    sensitive: &BTreeMap<String, (u16, u16)>,
) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpstan-mining/declared_returns.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtin DECLARED RETURN TYPES: the ADR-0069 Asserted floor (issues #73/#79,\n\
         // widened for arrays by ADR-0071). Without a live engine a builtin call with\n\
         // variable operands types as `unknown`; these rows raise that floor to the\n\
         // builtin's declared type.\n\
         //\n\
         // LINEAGE — see the root NOTICE file for both MIT permission notices:\n\
         //   Steins <- phpstan-src `resources/functionMap.php`\n\
         //              (MIT, Copyright (c) Ondrej Mirtes and contributors)\n\
         //          <- Phan `src/Phan/Language/Internal/FunctionSignatureMap.php`\n\
         //              (MIT, Copyright (c) 2015 Rasmus Lerdorf,\n\
         //                   Copyright (c) 2015 Andrew Morrison)\n\
         //\n",
    );
    let _ = writeln!(s, "// phpstan-src pin: {}", meta.phpstan_src_commit);
    let _ = writeln!(s, "// cross-checked against PHP {} via the real sidecar.", meta.crosscheck_php);
    if meta.crosscheck_diffed.len() > 1 {
        // The top engine decides each row's bucket; a lower minor that
        // CONTRADICTS an admitted row vetoes it, and the refusal names the
        // version that objected (issue #714).
        let _ = writeln!(s, "// Every minor asked, low first: {}.", meta.crosscheck_diffed.join(", "));
    }
    s.push_str("//\n// Mining counts at the pin:\n");
    let _ = writeln!(s, "//   {:>5}  functionMap entries (after the delta ladder)", counts.total_keys);
    let _ = writeln!(s, "//   {:>5}  `Class::method` rows skipped (methods stay out of this slice)", counts.methods_skipped);
    let _ = writeln!(s, "//   {:>5}  names whose alternate signatures disagree on the return type", counts.alternates_disagree);
    let _ = writeln!(s, "//   {:>5}  rows the declared-contract arm lane cannot carry, of which", counts.not_lowerable);
    let _ = writeln!(s, "//   {:>5}    shaped arrays / lists", counts.not_lowerable_shaped_arrays);
    let _ = writeln!(s, "//   {:>5}    objects / class names / callable / resource", counts.not_lowerable_object_or_resource);
    let _ = writeln!(s, "//   {:>5}  rows the arm-wise engine countersign refuses", counts.reflection_disagree);
    let _ = writeln!(s, "//   {:>5}  names the pinned engine does not know as functions", counts.reflection_missing);
    let _ = writeln!(s, "//   {:>5}  ADMITTED (the table below), of which", counts.admitted);
    let _ = writeln!(s, "//   {:>5}    RICHER than a single-base envelope (the #79 and ADR-0071 reach)", counts.admitted_rich);
    s.push_str(
        "//\n\
         // The object half of that bucket is no longer deferred. ADR-0071 emptied the\n\
         // shaped-array bucket by giving `array`/`list<T>`/`array<K, V>`/`array{…}` a\n\
         // structural denotation, and the same move reached the class rows through\n\
         // `subsumes_class`'s reflexivity — a row naming the class the engine names\n\
         // countersigns on that alone, a row naming a different one stays `Maybe` and is\n\
         // refused. What ADR-0093 §3 then added is the missing half: those rows now\n\
         // SPELL, so `date_create` dumps `DateTime|false` instead of `unknown`, under\n\
         // §3.1's sourcing rule (an object arm enters the contract lane only from a\n\
         // declaration — this table is one). ADR-0069 §5 / ADR-0071 §2.3 lift for the\n\
         // object rows on that ruling (ADR-0093 is PENDING ratification).\n\
         //\n\
         // The `Class::method` rows this count calls skipped are no longer deferred\n\
         // either: they are `declared_method_returns_generated.rs`, mined by the same\n\
         // pipeline at the same pin (issue #673). What is LEFT in the bucket the count\n\
         // names is `callable`, the intersections, `resource` and `void` — those have\n\
         // no extensional denotation the countersign could use, so it could only\n\
         // answer `Maybe`, which ADR-0069 §3 refuses.\n\
         //\n\
         // GRADE: every row seeds `Asserted`, never `Verified` (ADR-0069 §2) — it\n\
         // reaches the dump surface and contracts-tier reasoning, but the proof\n\
         // layer's all-Verified premise rule excludes it from every finding.\n\
         //\n\
         // WHEN IT SPEAKS: per NAME, not per run, where the folder's reflected\n\
         // envelope yielded None (`--no-php` is the total case). With a live engine it\n\
         // speaks only where the engine is SILENT (unloaded extension, or no declared\n\
         // return type); the engine is never overridden. The absence family never\n\
         // reads these rows — existence is a boot-surface fact, complementary to an\n\
         // absence finding.\n\
         //\n\
         // Each row: (lowercased builtin name, canonical phpdoc spelling). Re-lowered\n\
         // through the same `lower_str` → `flatten_arms` seam a PROJECT function's\n\
         // declared return takes (issue #60), seeded Asserted. Sorted by key for\n\
         // binary search.\n\n",
    );
    s.push_str("pub(crate) static DECLARED_RETURNS: &[(&str, &str)] = &[\n");
    for (key, ty) in rows {
        let _ = writeln!(s, "    ({key:?}, {ty:?}),");
    }
    s.push_str("];\n\n");
    s.push_str(
        "// The A11-shaped change oracle: names whose declared RETURN type moves between\n\
         // two adjacent supported minors, keyed to the minor it moved AT. A project whose\n\
         // declared PhpTarget is below that minor declines the row; unknown target admits\n\
         // (the row is Asserted anyway, ADR-0069 §3). Listed independently of the table\n\
         // above since a name can be version-sensitive without an admitted row.\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static RETURN_VERSION_SENSITIVE: &[(&str, (u16, u16))] = &[\n");
    for (key, (major, minor)) in sensitive {
        let _ = writeln!(s, "    ({key:?}, ({major}, {minor})),");
    }
    s.push_str("];\n");
    s
}

/// Regenerate the builtin return-fact refinement table (ADR-0056) from
/// `return_facts.toml` into `return_facts_generated.rs`. Each row is a curated
/// phpdoc-type refinement keyed by lowercased builtin name; may be empty (R1
/// lands zero rows — the reflected envelope alone serves the bool family).
fn gen_return_facts(check: bool) -> Result<(), String> {
    let src = repo_root().join("docs/research/phpsrc-mining/return_facts.toml");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let doc: ReturnDoc = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", src.display()))?;

    let mut table: BTreeMap<String, String> = BTreeMap::new();
    for f in &doc.function {
        let key = f.name.to_ascii_lowercase();
        if table.insert(key.clone(), f.refinement.clone()).is_some() {
            return Err(format!("duplicate return-fact row for `{key}`"));
        }
    }

    let out = render_return_facts(&table);
    let dst = repo_root().join("crates/steins-catalog/src/return_facts_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} return-fact rows {} → {}", table.len(), verb(check), dst.display());
    Ok(())
}

/// The `[[function]]` shape of `return_facts.toml`; other keys (evidence/probe
/// notes) are documentation and ignored here.
#[derive(serde::Deserialize)]
struct ReturnDoc {
    #[serde(default)]
    function: Vec<ReturnRow>,
}

#[derive(serde::Deserialize)]
struct ReturnRow {
    name: String,
    refinement: String,
}

/// Render the committed return-fact table. Deterministic (BTreeMap order).
fn render_return_facts(table: &BTreeMap<String, String>) -> String {
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/return_facts.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // Builtin return-fact REFINEMENTS (ADR-0056): each row is a curated phpdoc\n\
         // type string that narrows strictly WITHIN a builtin's reflected return\n\
         // envelope. The reflected envelope itself is seeded without a row; a row is\n\
         // consumed only after the acceptance machinery confirms it is an extensional\n\
         // subset of the envelope AND the project PHP minor equals PINNED_PHP\n\
         // (ADR-0056 §2). The table may be empty — R1 lands zero rows (the bool\n\
         // family's envelope is already `bool`). Source of record is the TOML.\n\
         //\n\
         // Each row: (lowercased builtin name, curated refinement phpdoc string).\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static RETURN_FACTS: &[(&str, &str)] = &[\n");
    for (key, refinement) in table {
        s.push_str(&format!("    ({key:?}, {refinement:?}),\n"));
    }
    s.push_str("];\n");
    s
}

/// Render the committed display-name table. Deterministic (BTreeMap order).
fn render_display_names(table: &BTreeMap<String, String>) -> String {
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/hierarchy.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // php-src tag: php-8.6.0 (48a5ee8a311db69103a6fa25b330e5ff3847af3d). Source of\n\
         // record is the TOML; run\n\
         // `cargo xtask gen-catalog` to regenerate after editing it.\n\
         //\n\
         // Each row: (lowercased name, php-src's DECLARED casing). Display fidelity\n\
         // only — judgments compare via the case-insensitive `class_eq`, so nothing\n\
         // decides on this table. Unlike HIERARCHY, enum rows are kept: HIERARCHY\n\
         // excludes them to guard the is-a oracle against an incomplete super-edge\n\
         // set, a soundness gate that doesn't apply here.\n\
         //\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static DISPLAY_NAMES: &[(&str, &str)] = &[\n");
    for (key, name) in table {
        s.push_str(&format!("    ({key:?}, {name:?}),\n"));
    }
    s.push_str("];\n");
    s
}

/// Render the committed class-alias table. Deterministic (BTreeMap order).
fn render_class_aliases(table: &BTreeMap<String, String>) -> String {
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/hierarchy.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // php-src tag: php-8.6.0 (48a5ee8a311db69103a6fa25b330e5ff3847af3d). Source of\n\
         // record is the TOML; run\n\
         // `cargo xtask gen-catalog` to regenerate after editing it.\n\
         //\n\
         // Each row: (lowercased SECOND name, the class's declared name). A stub's\n\
         // class-level `@alias` registers a second name for the same class entry, so\n\
         // `ReflectionClass::getName()` of either spelling answers the declared name\n\
         // and every is-a, catch and type check treats the two as one class (#917).\n\
         // The second name is no row of HIERARCHY or DISPLAY_NAMES; those answer\n\
         // through this table.\n\
         //\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static CLASS_ALIASES: &[(&str, &str)] = &[\n");
    for (key, canonical) in table {
        s.push_str(&format!("    ({key:?}, {canonical:?}),\n"));
    }
    s.push_str("];\n");
    s
}

/// One `# window tag:` line of `hierarchy.toml`'s header: the tag, its object id and
/// commit, and the minor it is a release of.
struct WindowTag {
    tag: String,
    object: String,
    commit: String,
    minor: (u16, u16),
}

/// The window tags `merge_hierarchy.py` recorded, oldest first.
fn window_tags(text: &str) -> Result<Vec<WindowTag>, String> {
    let mut tags = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("# window tag: ") else { continue };
        let mut words = rest.split_whitespace();
        let (Some(tag), Some(object), Some("commit"), Some(commit), None) =
            (words.next(), words.next(), words.next(), words.next(), words.next())
        else {
            return Err(format!("hierarchy.toml: unreadable window line `{line}`"));
        };
        let minor = tag
            .strip_prefix("php-")
            .and_then(|v| v.rsplit_once('.'))
            .and_then(|(minor, _)| parse_minor(minor))
            .ok_or_else(|| format!("hierarchy.toml: `{tag}` is no release tag"))?;
        let object = object.trim_start_matches('(').trim_end_matches(')').to_owned();
        tags.push(WindowTag { tag: tag.to_owned(), object, commit: commit.to_owned(), minor });
    }
    Ok(tags)
}

/// Regenerate the **`since`** table (issue #1162) from the `since` column
/// `merge_hierarchy.py` writes on a `hierarchy.toml` row the older window tags lack,
/// into `class_since_generated.rs`. Every row kind is kept, enums included: a class's
/// presence on a minor is a membership fact, whatever its edges.
///
/// The header's window tags are held against `steins_catalog`'s two ends, so a pin bump
/// that re-mines only the newest tag fails here and in `--check`: the oldest tag must be
/// of `WINDOW_FLOOR_PHP`'s minor, the newest of `PINNED_PHP`'s, with one tag per minor
/// between them, and every `since` must name a window minor above the floor.
fn gen_class_since(text: &str, doc: &Doc, check: bool) -> Result<(), String> {
    let tags = window_tags(text)?;
    let minors: Vec<(u16, u16)> = tags.iter().map(|t| t.minor).collect();
    let (floor, pin) = (steins_catalog::WINDOW_FLOOR_PHP, steins_catalog::PINNED_PHP);
    let expected: Vec<(u16, u16)> = (floor.1..=pin.1).map(|m| (floor.0, m)).collect();
    if floor.0 != pin.0 || minors != expected {
        return Err(format!(
            "hierarchy.toml: the window tags are of minors {minors:?}, and the window is \
             {floor:?}..={pin:?}: mine every window tag and merge them (docs/agents/mining.md)"
        ));
    }
    let mut table: BTreeMap<String, (u16, u16)> = BTreeMap::new();
    for c in &doc.class {
        let Some(since) = c.since.as_deref() else { continue };
        let minor = parse_minor(since)
            .filter(|m| *m > floor && minors.contains(m))
            .ok_or_else(|| {
                format!("hierarchy.toml: `{}` has `since = '{since}'`, no window minor above the floor", c.name)
            })?;
        table.insert(c.name.to_ascii_lowercase(), minor);
    }
    let out = render_class_since(&tags, &table);
    let dst = repo_root().join("crates/steins-catalog/src/class_since_generated.rs");
    emit(&dst, &out, check)?;
    println!("gen-catalog: {} class-since rows {} → {}", table.len(), verb(check), dst.display());
    Ok(())
}

/// Render the committed `since` table. Deterministic (BTreeMap order).
fn render_class_since(tags: &[WindowTag], table: &BTreeMap<String, (u16, u16)>) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/hierarchy.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // The stubs at every tag of the PHP version window, oldest first, merged by\n\
         // merge_hierarchy.py (issue #1162):\n",
    );
    for t in tags {
        let _ = writeln!(s, "//   {} ({}) commit {}", t.tag, t.object, t.commit);
    }
    s.push_str(
        "//\n\
         // Each row: (lowercased class/interface/enum name, the first window minor whose\n\
         // stubs declare it). A hierarchy row absent here is declared at every window tag\n\
         // with the same edges; a row the merge lists as changed carries the minor its\n\
         // present edges start at. Enum rows are kept: presence is membership.\n\
         //\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static CLASS_SINCE: &[(&str, (u16, u16))] = &[\n");
    for (key, (major, minor)) in table {
        let _ = writeln!(s, "    ({key:?}, ({major}, {minor})),");
    }
    s.push_str("];\n");
    s
}

/// The `[[class]]` array-of-tables shape of `hierarchy.toml`.
#[derive(serde::Deserialize)]
struct Doc {
    class: Vec<Class>,
}

#[derive(serde::Deserialize)]
struct Class {
    name: String,
    kind: String,
    #[serde(default)]
    extends: Vec<String>,
    #[serde(default)]
    implements: Vec<String>,
    #[serde(default)]
    aliases: Vec<String>,
    /// The first window minor whose stubs declare the row (`merge_hierarchy.py`);
    /// absent on a row every window tag declares.
    since: Option<String>,
}

/// Render the committed Rust table. Deterministic (BTreeMap iteration order).
fn render(table: &BTreeMap<String, Vec<String>>) -> String {
    let mut s = String::new();
    s.push_str(
        "// @generated by `cargo xtask gen-catalog` from\n\
         // docs/research/phpsrc-mining/hierarchy.toml — DO NOT EDIT BY HAND.\n\
         //\n\
         // php-src tag: php-8.6.0 (48a5ee8a311db69103a6fa25b330e5ff3847af3d). Source of\n\
         // record is the TOML; run\n\
         // `cargo xtask gen-catalog` to regenerate after editing it.\n\
         //\n\
         // Each row: (lowercased class/interface name, DIRECT supertypes with declared\n\
         // casing — `extends` then `implements`). The is-a oracle (ADR-0043) walks\n\
         // these transitively; an absent name is an unknown external (→ `Unknown`,\n\
         // never `No`). Builtin enums are omitted (incomplete implicit-interface/\n\
         // backing data — see gen_catalog.rs).\n\
         //\n\
         // Sorted by key for binary search.\n\n",
    );
    s.push_str("pub(crate) static HIERARCHY: &[(&str, &[&str])] = &[\n");
    for (key, supers) in table {
        let supers_lit = if supers.is_empty() {
            "&[]".to_owned()
        } else {
            let items: Vec<String> = supers.iter().map(|x| format!("{x:?}")).collect();
            format!("&[{}]", items.join(", "))
        };
        s.push_str(&format!("    ({key:?}, {supers_lit}),\n"));
    }
    s.push_str("];\n");
    s
}

#[cfg(test)]
mod tests {
    /// **Regenerating is a no-op**, which is the property a committed generated
    /// file needs and did not have.
    ///
    /// The templates and their output are two sources of truth for one artefact,
    /// and they drifted: the 2026-08-15 comment-compression pass edited the
    /// committed headers of `hierarchy_generated.rs`,
    /// `display_names_generated.rs` and `declared_returns_generated.rs`, the
    /// render templates kept emitting the older text, and so the next
    /// `cargo xtask gen-catalog` — run for an unrelated table — reverted three
    /// files nobody had touched. That is invisible to a reviewer reading a diff
    /// for something else, which is what makes it worth a test rather than a
    /// note.
    ///
    /// A failure here means the render template and the committed file disagree.
    /// Fix the **template**; the generated file is the output, not the source.
    #[test]
    fn regenerating_the_catalog_tables_changes_nothing() {
        super::run(true).expect("`cargo xtask gen-catalog` must be a no-op on a clean tree");
    }
}
