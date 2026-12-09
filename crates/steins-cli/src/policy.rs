//! Scoped policy (ADR-0023, issue #15): `[paths.sets]` and `[[policy]]`.
//!
//! A policy entry turns diagnostic ids off inside a set of paths. It is the
//! third stage of the suppression pipeline (ADR-0050 §6: vendor → surface →
//! **policy** → inline ignores → baseline), so it only ever removes findings
//! the active surface would have displayed, and inference never sees it.
//!
//! Every entry reports its **reach** (ADR-0023, 2026-07-26 amendment): the
//! number of findings its own scope removed in this run, zero included. Reach
//! is counted by the filtering pass itself, never estimated from the entry.
//!
//! `where` narrows an entry to findings written inside a named class-like or method, or
//! one whose class-like extends a named one ([`matcher`], [`lineage`]). A finding carries
//! no scope: the stage reads the enclosing declaration off the lowered tree at the
//! finding's position, and a finding it cannot place, or whose ancestry it cannot read to
//! the end, stays and is counted as undecided.
//!
//! Validation fails toward more findings: a key that asks for something else (`enable`)
//! and message matching are config errors; a key this build does not know warns and
//! leaves the whole entry unapplied.

mod lineage;
mod matcher;

pub(crate) use lineage::Lineage;

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use steins_infer::{Diagnostic, Layer, pattern_is_known, pattern_matches};
use steins_syntax::SourceTree;

use matcher::{Verdict, Where, WhereKeys};

/// Keys that ask for selection by message wording, which ADR-0023 refuses.
const MESSAGE_KEYS: &[&str] = &["message", "message-regex", "message_regex", "messages", "regex"];

/// The resolved `[[policy]]` entries, in declaration order.
#[derive(Default)]
pub(crate) struct Policy {
    entries: Vec<Entry>,
}

struct Entry {
    /// 1-based position among the declared `[[policy]]` tables.
    ordinal: usize,
    disable: Vec<String>,
    /// `in` as written, `@name` references unexpanded — what reports print.
    scope: Vec<String>,
    /// `in` with every `@name` expanded.
    globs: Vec<Glob>,
    reason: Option<String>,
    /// The `where` narrowing, if declared.
    narrowing: Option<Where>,
}

/// One entry as a run reports it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Reach {
    /// 1-based position among the declared `[[policy]]` tables, unapplied ones
    /// included.
    pub(crate) entry: usize,
    pub(crate) disable: Vec<String>,
    #[serde(rename = "in")]
    pub(crate) scope: Vec<String>,
    pub(crate) reason: Option<String>,
    /// Findings this entry's scope removed. Entries are counted independently,
    /// so two that overlap each count the findings they share.
    pub(crate) reach: usize,
    /// The declared `where` keys; present only on an entry that declares `where`.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub(crate) narrowing: Option<WhereKeys>,
    /// Findings inside the entry's ids and paths whose `where` could not be evaluated and
    /// which stayed; present only on an entry that declares `where`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) undecided: Option<usize>,
}

impl Reach {
    /// The one text spelling.
    pub(crate) fn line(&self) -> String {
        let mut line = format!(
            "[[policy]] #{} suppressed {} finding(s): disable {} in {}",
            self.entry,
            self.reach,
            one_line(&self.disable.join(", ")),
            one_line(&self.scope.join(", ")),
        );
        if let Some(keys) = &self.narrowing {
            line.push_str(&format!(" where {}", one_line(&keys.spelling())));
        }
        if let Some(reason) = &self.reason {
            line.push_str(&format!(" (reason: {})", one_line(reason)));
        }
        if self.reach == 0 {
            line.push_str(" — matched nothing in this run");
        }
        if let Some(n @ 1..) = self.undecided {
            line.push_str(&format!(" — {n} more left in place: `where` could not be decided"));
        }
        line
    }
}

/// Config text on one report line: a newline in a `reason` must not start a
/// line of its own (a `::` there would be a GitHub workflow command).
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

impl Policy {
    /// Resolve `[paths.sets]` and `[[policy]]`. Returns the policy and the
    /// warnings for keys left unread; `Err` is a config error (exit 2).
    pub(crate) fn from_config(
        sets: Option<toml::Value>,
        policy: Option<toml::Value>,
    ) -> Result<(Self, Vec<String>), String> {
        let sets = parse_sets(sets)?;
        let mut warnings = Vec::new();
        let mut entries = Vec::new();
        let tables = match policy {
            None => Vec::new(),
            Some(toml::Value::Array(tables)) => tables,
            Some(_) => {
                return Err("steins.toml: a scoped policy is written `[[policy]]`".to_owned());
            }
        };
        for (index, table) in tables.into_iter().enumerate() {
            let ordinal = index + 1;
            let at = format!("steins.toml [[policy]] #{ordinal}");
            let toml::Value::Table(table) = table else {
                return Err(format!("{at}: a scoped policy is written `[[policy]]`"));
            };
            if let Some(entry) = parse_entry(&at, ordinal, table, &sets, &mut warnings)? {
                entries.push(entry);
            }
        }
        Ok((Self { entries }, warnings))
    }

    /// The pipeline stage: drop every finding some entry covers, and say how
    /// many each entry covered. Mechanics ids and the debug lane are outside
    /// every suppression channel (ADR-0050 §1, ADR-0053 §4), so no entry
    /// reaches them.
    ///
    /// `files` are the trees of the run, by the path a finding names: the stage
    /// reads a `where` off them and never parses. `lineage` is the whole universe, asked
    /// for the supertypes of a class only by an entry with `where.extends`.
    pub(crate) fn apply(
        &self,
        findings: Vec<Diagnostic>,
        files: &[(String, &SourceTree)],
        lineage: &Lineage<'_>,
    ) -> (Vec<Diagnostic>, Vec<Reach>) {
        let mut reach: Vec<Reach> = self
            .entries
            .iter()
            .map(|e| Reach {
                entry: e.ordinal,
                disable: e.disable.clone(),
                scope: e.scope.clone(),
                reason: e.reason.clone(),
                reach: 0,
                narrowing: e.narrowing.as_ref().map(|w| w.keys.clone()),
                undecided: e.narrowing.as_ref().map(|_| 0),
            })
            .collect();
        if self.entries.is_empty() {
            return (findings, reach);
        }
        let base = std::env::current_dir().ok();
        let trees: HashMap<&str, &SourceTree> =
            files.iter().map(|(path, tree)| (path.as_str(), *tree)).collect();
        let mut relative: HashMap<String, Option<Vec<String>>> = HashMap::new();
        let mut kept = Vec::with_capacity(findings.len());
        for d in findings {
            if matches!(steins_infer::layer(d.id), Some(Layer::Mechanics | Layer::Debug)) {
                kept.push(d);
                continue;
            }
            let segments = relative
                .entry(d.path.clone())
                .or_insert_with(|| base.as_deref().and_then(|b| config_relative(b, &d.path)));
            let mut covered = false;
            // The entries whose `where` could not decide this finding: counted only if
            // no entry removes it, since `undecided` says what stayed.
            let mut undecided = Vec::new();
            // Placed once per finding, and only if an entry's ids and paths reach it.
            let mut place = None;
            if let Some(segments) = segments {
                for (index, (entry, reach)) in self.entries.iter().zip(&mut reach).enumerate() {
                    if !(entry.disable.iter().any(|p| pattern_matches(p, d.id))
                        && entry.globs.iter().any(|g| g.matches(segments)))
                    {
                        continue;
                    }
                    let verdict = entry.narrowing.as_ref().map_or(Verdict::Match, |w| {
                        let place = place.get_or_insert_with(|| matcher::locate(&trees, &d));
                        w.judge(place.as_ref(), lineage)
                    });
                    match verdict {
                        Verdict::Match => {
                            reach.reach += 1;
                            covered = true;
                        }
                        Verdict::No => {}
                        Verdict::Undecided => undecided.push(index),
                    }
                }
            }
            if !covered {
                for index in undecided {
                    *reach[index].undecided.get_or_insert(0) += 1;
                }
                kept.push(d);
            }
        }
        (kept, reach)
    }
}

/// `path`'s segments relative to `base`, the directory `steins.toml` is read
/// from. `None` for a file outside it, which no glob covers.
///
/// The spelling is kept, so a glob names the tree as the user sees it,
/// symlinked files and directories included. An absolute or `..` spelling that
/// reaches `base` some other way is resolved only as far as `base` itself.
fn config_relative(base: &Path, path: &str) -> Option<Vec<String>> {
    let joined: PathBuf =
        base.join(path).components().filter(|c| *c != Component::CurDir).collect();
    let climbs = |p: &Path| p.components().any(|c| c == Component::ParentDir);
    let relative = match joined.strip_prefix(base) {
        Ok(relative) if !climbs(relative) => relative.to_path_buf(),
        _ => below_base(&base.canonicalize().ok()?, &joined)?,
    };
    Some(relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
}

/// What `path` spells below the outermost of its ancestors that is `base`, with
/// no `..` left in it. Failing that (a link from outside into a subdirectory of
/// `base`), where the resolved file sits under `base`.
fn below_base(base: &Path, path: &Path) -> Option<PathBuf> {
    let ancestors: Vec<&Path> = path.ancestors().skip(1).collect();
    for ancestor in ancestors.into_iter().rev() {
        let Ok(rest) = path.strip_prefix(ancestor) else { continue };
        if rest.components().all(|c| c != Component::ParentDir)
            && ancestor.canonicalize().is_ok_and(|a| a == base)
        {
            return Some(rest.to_path_buf());
        }
    }
    path.canonicalize().ok()?.strip_prefix(base).ok().map(Path::to_path_buf)
}

/// `[paths.sets]`: name → non-empty array of globs. Every set is validated,
/// referenced or not.
fn parse_sets(sets: Option<toml::Value>) -> Result<BTreeMap<String, Vec<Glob>>, String> {
    let Some(sets) = sets else { return Ok(BTreeMap::new()) };
    let toml::Value::Table(sets) = sets else {
        return Err("steins.toml [paths.sets]: want a table of name = [globs]".to_owned());
    };
    sets.into_iter()
        .map(|(name, value)| {
            let at = format!("steins.toml [paths.sets] {name}");
            let globs = match value {
                toml::Value::Array(items) if !items.is_empty() => strings(&at, items)?,
                _ => return Err(format!("{at}: want a non-empty array of globs")),
            };
            let globs = globs.iter().map(|g| Glob::parse(&at, g)).collect::<Result<_, _>>()?;
            Ok((name, globs))
        })
        .collect()
}

fn strings(at: &str, items: Vec<toml::Value>) -> Result<Vec<String>, String> {
    items
        .into_iter()
        .map(|item| match item {
            toml::Value::String(s) => Ok(s),
            other => Err(format!("{at}: want a string, got {}", other.type_str())),
        })
        .collect()
}

/// One `[[policy]]` table. `Ok(None)`: left unapplied, with its warning.
fn parse_entry(
    at: &str,
    ordinal: usize,
    table: toml::Table,
    sets: &BTreeMap<String, Vec<Glob>>,
    warnings: &mut Vec<String>,
) -> Result<Option<Entry>, String> {
    let mut disable = None;
    let mut scope = None;
    let mut reason = None;
    let mut narrowing = None;
    let mut unknown = Vec::new();
    let mut unapplied = false;
    for (key, value) in table {
        match key.as_str() {
            "disable" => disable = Some(parse_disable(at, value)?),
            "in" => scope = Some(parse_scope(at, value)?),
            "reason" => match value {
                toml::Value::String(s) => reason = Some(s),
                _ => return Err(format!("{at}: `reason` must be a string")),
            },
            "where" => match matcher::parse(at, value, warnings)? {
                Some(w) => narrowing = Some(w),
                // Only unknown keys: warned, and the entry is left unapplied.
                None => unapplied = true,
            },
            "enable" => {
                return Err(format!("{at}: `enable` is not implemented yet; only `disable` is"));
            }
            k if MESSAGE_KEYS.contains(&k) => {
                return Err(format!(
                    "{at}: `{k}`: message matching is not supported (wording is not a contract); select by id and path"
                ));
            }
            _ => unknown.push(key),
        }
    }
    if !unknown.is_empty() {
        for key in unknown {
            warnings.push(format!("{at}: unknown key `{key}`; the entry is not applied"));
        }
        return Ok(None);
    }
    if unapplied {
        return Ok(None);
    }
    let disable = disable.ok_or_else(|| format!("{at}: `disable` is required"))?;
    let scope = scope.ok_or_else(|| format!("{at}: `in` is required"))?;
    let mut globs = Vec::new();
    for item in &scope {
        match item.strip_prefix('@') {
            Some(name) => globs.extend_from_slice(sets.get(name).ok_or_else(|| {
                let defined: Vec<&str> = sets.keys().map(String::as_str).collect();
                let defined =
                    if defined.is_empty() { "none".to_owned() } else { defined.join(", ") };
                format!("{at}: unknown path set `@{name}` (defined: {defined})")
            })?),
            None => globs.push(Glob::parse(at, item)?),
        }
    }
    Ok(Some(Entry { ordinal, disable, scope, globs, reason, narrowing }))
}

fn parse_disable(at: &str, value: toml::Value) -> Result<Vec<String>, String> {
    let toml::Value::Array(items) = value else {
        return Err(format!("{at}: `disable` must be an array of diagnostic ids"));
    };
    if items.is_empty() {
        return Err(format!("{at}: `disable` must not be empty"));
    }
    let patterns = strings(at, items)?;
    if let Some(bad) = patterns.iter().find(|p| !pattern_is_known(p)) {
        return Err(format!("{at}: unknown diagnostic id `{bad}`"));
    }
    Ok(patterns)
}

fn parse_scope(at: &str, value: toml::Value) -> Result<Vec<String>, String> {
    let items = match value {
        toml::Value::String(s) => vec![s],
        toml::Value::Array(items) => strings(at, items)?,
        _ => return Err(format!("{at}: `in` must be a glob, a list of globs, or `@name`")),
    };
    if items.is_empty() {
        return Err(format!("{at}: `in` must not be empty"));
    }
    Ok(items)
}

/// A path glob, split on `/`. A `**` segment spans any number of whole
/// directories (at least one segment when it ends the glob); `*` matches any
/// run of characters inside one segment. Nothing else is special, and the
/// metacharacters of richer dialects are refused rather than matched literally.
#[derive(Clone)]
struct Glob(Vec<String>);

impl Glob {
    fn parse(at: &str, pattern: &str) -> Result<Self, String> {
        let why = if pattern.is_empty() {
            Some("it is empty")
        } else if pattern.starts_with('@') {
            Some("a path set cannot refer to another set")
        } else if pattern.starts_with('!') {
            Some("negation is not supported")
        } else if pattern.contains(['?', '[', ']', '{', '}', '\\']) {
            Some("only `*` and `**` are special, and the separator is `/`")
        } else if pattern.starts_with('/') {
            Some("paths are relative to the directory of steins.toml")
        } else if pattern.ends_with('/') {
            Some("a glob names files; write `dir/**` for everything under a directory")
        } else if pattern.split('/').any(|s| matches!(s, "" | "." | "..")) {
            Some("empty, `.` and `..` segments never match")
        } else if pattern.split('/').any(|s| s != "**" && s.contains("**")) {
            Some("`**` must be a whole segment")
        } else {
            None
        };
        match why {
            Some(why) => Err(format!("{at}: malformed glob `{pattern}` ({why})")),
            None => Ok(Self(pattern.split('/').map(str::to_owned).collect())),
        }
    }

    fn matches(&self, path: &[String]) -> bool {
        match_segments(&self.0, path)
    }
}

fn match_segments(pattern: &[String], path: &[String]) -> bool {
    let Some((first, rest)) = pattern.split_first() else { return path.is_empty() };
    if first == "**" {
        if rest.is_empty() {
            return !path.is_empty();
        }
        return (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]));
    }
    path.split_first().is_some_and(|(name, below)| {
        match_name(first.as_bytes(), name.as_bytes()) && match_segments(rest, below)
    })
}

/// `*` wildcards within one segment, by the two-pointer backtracking walk.
fn match_name(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if pattern.get(p) == Some(&b'*') {
            star = Some((p, n));
            p += 1;
        } else if pattern.get(p) == Some(&name[n]) {
            p += 1;
            n += 1;
        } else if let Some((at, from)) = star {
            (p, n) = (at + 1, from + 1);
            star = Some((at, from + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, path: &str) -> bool {
        let segments: Vec<String> = path.split('/').map(str::to_owned).collect();
        Glob::parse("test", pattern).expect("well-formed").matches(&segments)
    }

    #[test]
    fn the_glob_dialect() {
        assert!(matches("tests/**", "tests/a.php"));
        assert!(matches("tests/**", "tests/deep/a.php"));
        assert!(!matches("tests/**", "tests"));
        assert!(!matches("tests/**", "mytests/a.php"));
        assert!(!matches("tests/**", "src/tests/a.php"), "anchored at the config directory");
        assert!(matches("**/tests/**", "src/tests/a.php"));
        assert!(matches("**/*Test.php", "ATest.php"), "`**/` may span nothing");
        assert!(matches("**/*Test.php", "a/b/ATest.php"));
        assert!(!matches("**/ATest.php", "a/BATest.php"));
        assert!(matches("tests/*.php", "tests/a.php"));
        assert!(!matches("tests/*.php", "tests/deep/a.php"));
        assert!(matches("a/**/b.php", "a/b.php"));
        assert!(matches("a/**/b.php", "a/x/y/b.php"));
        assert!(matches("*a*a*.php", "xaya.php"));
        assert!(!matches("*a*a*.php", "xay.php"));
        assert!(matches("**", "any/file.php"));
    }

    #[test]
    fn what_a_glob_refuses() {
        for bad in
            ["", "a/", "/a", "./a", "a/../b", "a//b", "a?", "[ab].php", "{a}", "a\\b", "!a", "a**"]
        {
            assert!(Glob::parse("test", bad).is_err(), "{bad:?}");
        }
    }

    fn policy(config: &str) -> Policy {
        let doc: toml::Table = config.parse().expect("toml");
        Policy::from_config(None, doc.get("policy").cloned()).expect("loads").0
    }

    fn finding(path: &str, line: u32, column: u32) -> Diagnostic {
        Diagnostic {
            id: steins_infer::UNTYPED_RETURN_ID,
            path: path.to_owned(),
            line,
            column,
            message: String::new(),
            facet: None,
            fix: None,
        }
    }

    /// What `where` cannot place stays, and the entry says how many.
    #[test]
    fn a_finding_that_cannot_be_placed_stays_and_is_counted_undecided() {
        let policy = policy(
            "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = { method = \"test_*\" }\n",
        );
        let ok = SourceTree::parse("<?php\nclass C {\n    function test_a() {}\n}\n");
        let broken = SourceTree::parse("<?php\nclass C {\n    function test_a() {}\n");
        assert!(!broken.parse_errors().is_empty(), "the fixture must not parse");
        let files = vec![("src/ok.php".to_owned(), &ok), ("src/broken.php".to_owned(), &broken)];
        let findings = vec![
            finding("src/ok.php", 3, 14),
            finding("src/broken.php", 3, 14),
            finding("src/ghost.php", 3, 14),
            finding("src/ok.php", 99, 1),
        ];
        let (kept, reach) = policy.apply(findings, &files, &Lineage::empty());
        let kept: Vec<&str> = kept.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(kept, ["src/broken.php", "src/ghost.php", "src/ok.php"]);
        assert_eq!(reach[0].reach, 1);
        assert_eq!(reach[0].undecided, Some(3), "no tree, a recovered tree, an unmapped position");
        assert!(
            reach[0].line().ends_with(" — 3 more left in place: `where` could not be decided"),
            "{}",
            reach[0].line()
        );
    }

    /// `undecided` counts what stayed: a finding another entry removed is not "left in
    /// place" by the entry that could not place it.
    #[test]
    fn a_finding_another_entry_removed_is_not_counted_undecided() {
        let policy = policy(
            "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\n\n\
             [[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = { method = \"test_*\" }\n",
        );
        let files: Vec<(String, &SourceTree)> = Vec::new();
        let (kept, reach) =
            policy.apply(vec![finding("src/ghost.php", 3, 14)], &files, &Lineage::empty());
        assert!(kept.is_empty(), "entry 1 removes it");
        assert_eq!(reach[0].reach, 1);
        assert_eq!(reach[1].reach, 0);
        assert_eq!(reach[1].undecided, Some(0), "entry 2 could not decide it, but it did not stay");

        let only_second = self::policy(
            "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = { method = \"test_*\" }\n",
        );
        let (kept, reach) =
            only_second.apply(vec![finding("src/ghost.php", 3, 14)], &files, &Lineage::empty());
        assert_eq!(kept.len(), 1);
        assert_eq!(reach[0].undecided, Some(1), "kept and undecided is still counted");
    }

    /// An ancestor's tree is decoded for an entry with `extends`, once, and for no other.
    #[test]
    fn only_an_extends_entry_reads_an_ancestor_tree() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use steins_infer::{ClassIndex, FileUnit, LazyTree};

        const CHILD: &str = "<?php\nclass Child extends Base {\n    function test_a() {}\n}\n";
        const BASE: &str = "<?php\nclass Base extends Root {}\nclass Root {}\n";
        let (child, base) = (SourceTree::parse(CHILD), SourceTree::parse(BASE));
        let (child_h, base_h) = (LazyTree::borrowed(&child), LazyTree::borrowed(&base));
        let classes = ClassIndex::from_units(&[
            FileUnit { path: "src/child.php", tree: &child_h },
            FileUnit { path: "src/base.php", tree: &base_h },
        ]);
        let decoded = AtomicUsize::new(0);
        let deferred = LazyTree::deferred(|| {
            decoded.fetch_add(1, Ordering::Relaxed);
            SourceTree::parse(BASE)
        });
        let lineage = Lineage::kept(
            vec![
                FileUnit { path: "src/child.php", tree: &child_h },
                FileUnit { path: "src/base.php", tree: &deferred },
            ],
            &classes,
        );
        let files = vec![("src/child.php".to_owned(), &child)];
        let run = |narrowing: &str| {
            let config = format!(
                "[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\nwhere = {narrowing}\n"
            );
            let (kept, reach) =
                policy(&config).apply(vec![finding("src/child.php", 3, 14)], &files, &lineage);
            (kept.len(), reach[0].reach)
        };
        assert_eq!(run(r#"{ method = "test_*" }"#), (0, 1));
        assert_eq!(run(r#"{ class = "Child" }"#), (0, 1));
        assert_eq!(decoded.load(Ordering::Relaxed), 0, "no ancestry was asked");
        assert_eq!(run(r#"{ extends = "Root" }"#), (0, 1));
        assert_eq!(run(r#"{ extends = "Base" }"#), (0, 1));
        assert_eq!(run(r#"{ extends = "Other" }"#), (1, 0));
        assert_eq!(decoded.load(Ordering::Relaxed), 1, "Base's tree, once, though asked thrice");
    }

    #[test]
    fn an_entry_without_where_prints_and_serializes_as_it_always_did() {
        let policy = policy("[[policy]]\ndisable = [\"untyped.return\"]\nin = \"**\"\n");
        let (_, reach) = policy.apply(Vec::new(), &[], &Lineage::empty());
        assert_eq!(reach[0].narrowing, None);
        assert_eq!(reach[0].undecided, None);
        let json = serde_json::to_string(&reach[0]).expect("json");
        assert!(!json.contains("where") && !json.contains("undecided"), "{json}");
        assert_eq!(
            reach[0].line(),
            "[[policy]] #1 suppressed 0 finding(s): disable untyped.return in ** — matched nothing in this run"
        );
    }

    #[test]
    fn a_reason_stays_on_one_line() {
        let reach = Reach {
            entry: 3,
            disable: vec!["type".to_owned()],
            scope: vec!["**".to_owned()],
            reason: Some("a\n::error::b".to_owned()),
            reach: 1,
            narrowing: None,
            undecided: None,
        };
        assert_eq!(
            reach.line(),
            "[[policy]] #3 suppressed 1 finding(s): disable type in ** (reason: a ::error::b)"
        );
    }
}
