//! The `where` matchers of a `[[policy]]` entry (ADR-0023, issue #15): `method`, `class`
//! and `extends`, matched against the declaration a finding is written in.
//!
//! Every matcher is positive: there is no negation, so a finding the matcher cannot
//! place, or whose ancestry it cannot read to the end, is read as "does not match" and
//! stays. It is counted as undecided instead of being dropped quietly (ADR-0023, the
//! `where` amendment).

use steins_infer::Diagnostic;
use steins_syntax::{Enclosing, EnclosingClass, SourceTree};

use super::lineage::Lineage;
use super::{MESSAGE_KEYS, match_name, match_segments, strings};

/// The keys of a `where` table as written, in the order reports print them.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WhereKeys {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) class: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) extends: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) method: Vec<String>,
}

impl WhereKeys {
    /// `class A, B and method m`: alternatives within a key, every key required.
    pub(crate) fn spelling(&self) -> String {
        let keys = [("class", &self.class), ("extends", &self.extends), ("method", &self.method)];
        let parts: Vec<String> = keys
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| format!("{k} {}", v.join(", ")))
            .collect();
        parts.join(" and ")
    }
}

/// A resolved `where`: the keys as written, and the compiled patterns.
pub(crate) struct Where {
    pub(crate) keys: WhereKeys,
    class: Vec<Vec<String>>,
    extends: Vec<Vec<String>>,
    method: Vec<String>,
}

/// A finding placed in a readable tree: the file it is in and the declaration around it.
pub(super) struct Placed<'a> {
    path: &'a str,
    tree: &'a SourceTree,
    at: Enclosing<'a>,
}

/// What a `where` says about one finding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Verdict {
    /// Positive evidence: the finding is inside what `where` names.
    Match,
    /// Decided: it is not.
    No,
    /// The finding could not be placed in a readable tree, or no ancestor named matches
    /// and the ancestry is incomplete.
    Undecided,
}

/// `Ok(None)`: the table holds only keys this build does not know, so the entry is
/// left unapplied (the caller warns).
pub(super) fn parse(
    at: &str,
    value: toml::Value,
    warnings: &mut Vec<String>,
) -> Result<Option<Where>, String> {
    let toml::Value::Table(table) = value else {
        return Err(format!("{at}: `where` must be a table, `{{ method = \"test_*\" }}`"));
    };
    if table.is_empty() {
        return Err(format!(
            "{at}: `where` is empty; name at least one of `class`, `extends`, `method`"
        ));
    }
    let mut keys = WhereKeys::default();
    let (mut class, mut extends, mut method) = (Vec::new(), Vec::new(), Vec::new());
    let mut unknown = Vec::new();
    for (key, value) in table {
        let at_key = format!("{at}: `where.{key}`");
        match key.as_str() {
            "class" => {
                keys.class = patterns(&at_key, value)?;
                for p in &keys.class {
                    class.push(class_pattern(&at_key, p)?);
                }
            }
            "method" => {
                keys.method = patterns(&at_key, value)?;
                for p in &keys.method {
                    method.push(method_pattern(&at_key, p)?);
                }
            }
            "extends" => {
                keys.extends = patterns(&at_key, value)?;
                for p in &keys.extends {
                    extends.push(class_pattern(&at_key, p)?);
                }
            }
            k if MESSAGE_KEYS.contains(&k) => {
                return Err(format!(
                    "{at_key}: message matching is not supported (wording is not a contract); select by id, path and declaration"
                ));
            }
            _ => unknown.push(key),
        }
    }
    if !unknown.is_empty() {
        for key in unknown {
            warnings.push(format!("{at}: unknown key `where.{key}`; the entry is not applied"));
        }
        return Ok(None);
    }
    Ok(Some(Where { keys, class, extends, method }))
}

/// A string or a non-empty array of strings.
fn patterns(at: &str, value: toml::Value) -> Result<Vec<String>, String> {
    let items = match value {
        toml::Value::String(s) => vec![s],
        toml::Value::Array(items) if !items.is_empty() => strings(at, items)?,
        _ => return Err(format!("{at}: want a pattern or a non-empty array of patterns")),
    };
    Ok(items)
}

/// Characters no pattern of either dialect uses; richer dialects' metacharacters are
/// refused rather than matched literally.
fn refused(c: char) -> bool {
    matches!(c, '/' | ':' | '?' | '[' | ']' | '{' | '}' | '!' | '@')
        || c.is_whitespace()
        || c.is_control()
}

/// A method name in which `*` matches any run of characters, folded for matching.
fn method_pattern(at: &str, pattern: &str) -> Result<String, String> {
    let why = if pattern.is_empty() {
        Some("it is empty")
    } else if pattern.contains('\\') || pattern.contains(refused) {
        Some("a method pattern is one name; only `*` is special")
    } else if pattern.contains("**") {
        Some("`**` is not special in a method name; write `*`")
    } else {
        None
    };
    match why {
        Some(why) => Err(format!("{at}: malformed pattern `{pattern}` ({why})")),
        None => Ok(pattern.to_ascii_lowercase()),
    }
}

/// A class path glob with `\` as the separator, folded for matching.
fn class_pattern(at: &str, pattern: &str) -> Result<Vec<String>, String> {
    let bare = pattern.strip_prefix('\\').unwrap_or(pattern);
    let why = if pattern.is_empty() {
        Some("it is empty")
    } else if pattern.contains(refused) {
        Some("only `*` and `**` are special, and the separator is `\\`")
    } else if bare.split('\\').any(str::is_empty) {
        Some("empty segments never match")
    } else if bare.split('\\').any(|s| s != "**" && s.contains("**")) {
        Some("`**` must be a whole segment")
    } else {
        None
    };
    match why {
        Some(why) => Err(format!("{at}: malformed pattern `{pattern}` ({why})")),
        None => Ok(bare.split('\\').map(str::to_ascii_lowercase).collect()),
    }
}

impl Where {
    /// What `where` says about a finding at `place`; `None` when the finding could not
    /// be placed. The cheap keys are asked first: the ancestry is read only for a finding
    /// every other key already admits.
    pub(super) fn judge(&self, place: Option<&Placed<'_>>, lineage: &Lineage<'_>) -> Verdict {
        let Some(place) = place else { return Verdict::Undecided };
        if !self.class.is_empty() && !self.class_matches(&place.at) {
            return Verdict::No;
        }
        if !self.method.is_empty() && !self.method_matches(&place.at) {
            return Verdict::No;
        }
        if !self.extends.is_empty() {
            return self.extends_verdict(place, lineage);
        }
        Verdict::Match
    }

    fn method_matches(&self, place: &Enclosing<'_>) -> bool {
        let name = place.method.map(|m| m.name.to_ascii_lowercase());
        name.is_some_and(|n| self.method.iter().any(|p| match_name(p.as_bytes(), n.as_bytes())))
    }

    fn class_matches(&self, place: &Enclosing<'_>) -> bool {
        let Some(EnclosingClass::Named(class)) = place.class else { return false };
        path_matches(&self.class, &class.display)
    }

    /// A known ancestor's name matches: `Match`. None does and the ancestry is whole: `No`.
    /// None does and it is not (a name nothing declares, or several declarations share,
    /// ends the walk): the finding stays and is counted. No class-like around the finding:
    /// decided `No`.
    fn extends_verdict(&self, place: &Placed<'_>, lineage: &Lineage<'_>) -> Verdict {
        let Some(class) = place.at.class else { return Verdict::No };
        let supers = lineage.supertypes(place.path, place.tree, class);
        if supers.names.iter().any(|n| path_matches(&self.extends, n)) {
            Verdict::Match
        } else if supers.complete {
            Verdict::No
        } else {
            Verdict::Undecided
        }
    }
}

/// Whether the fully qualified `name` matches one of the class patterns.
fn path_matches(patterns: &[Vec<String>], name: &str) -> bool {
    let fqn = name.trim_start_matches('\\').to_ascii_lowercase();
    let segments: Vec<String> = fqn.split('\\').map(str::to_owned).collect();
    patterns.iter().any(|p| match_segments(p, &segments))
}

/// The declaration `d` is written in, read off the tree at the finding's own position.
/// `None` when the finding cannot be placed: no tree, a position that maps to no byte,
/// a recovered tree (declarations may nest wrongly) or a name a replaced byte spans.
pub(super) fn locate<'a>(
    trees: &std::collections::HashMap<&'a str, &'a SourceTree>,
    d: &'a Diagnostic,
) -> Option<Placed<'a>> {
    let tree = *trees.get(d.path.as_str())?;
    if !tree.parse_errors().is_empty() || tree.names_lossy() {
        return None;
    }
    let at = tree.enclosing(tree.offset_at(d.line, d.column)?);
    Some(Placed { path: d.path.as_str(), tree, at })
}
