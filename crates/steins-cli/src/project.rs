//! Project loading, shared by every subcommand: path validation, the `.php`
//! walk (`steins_db::walk` — the one the harnesses walk too, issue #524),
//! its real-identity dedup (issue #179), layout discovery (ADR-0015),
//! the plugin channel (ADR-0068), and [`load_project`] — the single door
//! through which `check`, `transform` and MCP (issue #117) build ONE salsa
//! project (ADR-0009/0015) so cross-file calls, class chains and effects resolve.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use steins_db::walk::{self, Sources};
use steins_db::{
    EffectsPolicy, PluginFacts, Project, ProjectLayout, Resolve, SourceFile, SteinsDatabase,
    composer, project_index,
};

use steins_edit::{EditPlan, Refusal};
use steins_syntax::{Utf8Loss, decode_source};

use crate::config::vendor_dirs_from_disk;

/// Reject explicitly-passed paths that name nothing (ADR-0050 §7 amendment):
/// previously `steins check /typo` reported an empty findings set at exit 0,
/// a false all-clear (a renamed directory kept CI green). A path that exists
/// but yields zero `.php` files still stays exit 0.
pub(crate) fn reject_missing_paths(paths: &[String]) -> Result<(), ExitCode> {
    let missing = missing_paths(paths);
    if missing.is_empty() {
        return Ok(());
    }
    for p in &missing {
        errln!("steins: path does not exist: {p}");
    }
    Err(ExitCode::from(2))
}

/// Resolve the run's [`ProjectLayout`] (ADR-0015): each governing
/// `composer.json` names its vendor dir; no manifest → [`ProjectLayout::fallback`].
/// `[paths] vendor-dirs` (issue #181) only supplies a floor a manifest beats.
pub(crate) fn resolve_layout(paths: &[String]) -> ProjectLayout {
    let Ok(cwd) = std::env::current_dir() else { return ProjectLayout::fallback() };
    let roots: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    composer::discover(&roots, &cwd).with_extra_vendor_dirs(vendor_dirs_from_disk())
}

/// The path arguments that name nothing on disk: exit 2 on the command line
/// ([`reject_missing_paths`]), a named tool error over MCP — same rule.
pub(crate) fn missing_paths(paths: &[String]) -> Vec<&String> {
    paths.iter().filter(|p| !Path::new(p.as_str()).exists()).collect()
}

/// The `.php` files `paths` names — [`steins_db::walk`], the one walk the
/// `steins` binary and the `xtask` harnesses share (issue #524). Callers that
/// want the walk's posture too (`doctor`) take [`collect_sources`].
pub(crate) fn collect_files(paths: &[String]) -> Vec<PathBuf> {
    collect_sources(&paths.iter().map(PathBuf::from).collect::<Vec<_>>()).files
}

/// [`collect_files`] keeping what the walk refused: the directory symlinks it
/// would have had to leave the tree (or re-enter it) to follow.
pub(crate) fn collect_sources(roots: &[PathBuf]) -> Sources {
    walk::php_files(roots)
}

/// A source file's bytes as the text the analysis reads, and what the decode replaced when
/// they are not valid UTF-8 (issue #927, ADR-0080 §3.2 interim). The single reading every
/// loader goes through, so a file is decoded the one way wherever it is read.
pub(crate) fn read_source(
    path: &Path,
) -> std::io::Result<(Arc<str>, Option<Arc<Utf8Loss>>)> {
    let (text, loss) = decode_source(std::fs::read(path)?);
    Ok((Arc::from(text), loss.map(Arc::new)))
}

/// The salsa input for one source file read through [`read_source`]: the loss map rides on
/// the input, so the parse that reads it knows which bytes the text stands in for.
pub(crate) fn source_input(
    db: &SteinsDatabase,
    path: String,
    text: Arc<str>,
    loss: Option<Arc<Utf8Loss>>,
) -> SourceFile {
    SourceFile::builder(path, text).loss(loss).new(db)
}

/// The reason a writer names for a file it leaves alone because the analysis read it through
/// a lossy decoding.
pub(crate) const BYTE_LOSSY_REASON: &str = steins_edit::common::REASON_BYTE_LOSSY_SOURCE;

/// The files of `project` that were analyzed through a lossy decoding: their bytes were not
/// valid UTF-8, so the text the analysis read has U+FFFD where each ill-formed sequence was.
///
/// Read off the analyzed inputs' loss maps, not re-read from disk, so it is the answer for
/// the very text an edit would be spliced into.
pub(crate) fn byte_lossy_paths(db: &SteinsDatabase, project: Project) -> HashSet<String> {
    project
        .files(db)
        .iter()
        .filter(|f| f.loss(db).is_some())
        .map(|f| f.path(db).to_owned())
        .collect()
}

/// Drop from `plan` every edit to a file in `lossy`, and say so: one `(path, notice)` per
/// file, in plan order, each notice naming [`BYTE_LOSSY_REASON`].
///
/// The writers splice into the decoded text, and writing it back over a file that was not
/// valid UTF-8 would replace its own bytes with U+FFFD. Moving the source to bytes
/// (ADR-0080 §3.2) is what lets a writer touch such a file; until then its edits are left
/// out and the rest of the plan stands, judged and written as the edits that remain.
pub(crate) fn drop_byte_lossy_edits(
    plan: &mut EditPlan,
    lossy: &HashSet<String>,
) -> Vec<(String, String)> {
    let skipped: Vec<(String, usize)> = plan
        .edited_paths()
        .into_iter()
        .filter(|p| lossy.contains(*p))
        .map(|p| (p.to_owned(), plan.edits.iter().filter(|e| e.path == p).count()))
        .collect();
    plan.edits.retain(|e| !lossy.contains(&e.path));
    skipped
        .into_iter()
        .map(|(path, n)| {
            let notice = byte_lossy_notice(&path, &format!("writing {n} edit(s) back"));
            (path, notice)
        })
        .collect()
}

/// The notice for a file left alone because it is byte-lossy; `writing` says what the file
/// would have been written with.
fn byte_lossy_notice(path: &str, writing: &str) -> String {
    format!(
        "left {path} alone ({BYTE_LOSSY_REASON}): the file is not valid UTF-8, so it was analyzed through a decoding that replaces each ill-formed byte, and {writing} would destroy the original bytes (convert the file to UTF-8, or make the edit by hand)"
    )
}

/// One notice per file in which a transform refused sites as byte-lossy
/// ([`BYTE_LOSSY_REASON`]), in first-refusal order, each with the count of sites it left.
///
/// The planners refuse such a site themselves, so it is counted in the report's refusals
/// and the oracle and no edit for it ever reaches the plan; this only says so.
pub(crate) fn byte_lossy_refusal_notices(refusals: &[Refusal]) -> Vec<String> {
    let mut per_file: Vec<(&str, usize)> = Vec::new();
    for r in refusals.iter().filter(|r| r.reason == BYTE_LOSSY_REASON) {
        match per_file.iter_mut().find(|(path, _)| *path == r.site.path) {
            Some((_, n)) => *n += 1,
            None => per_file.push((&r.site.path, 1)),
        }
    }
    per_file
        .into_iter()
        .map(|(path, n)| {
            byte_lossy_notice(path, &format!("writing the edits for {n} site(s) back"))
        })
        .collect()
}

/// One analyzed project: salsa database, [`Project`] input, parsed file
/// handles, each file's text keyed by diagnostic path. `db` owns everything
/// salsa ids point into — hand out `&loaded.db`, not moved out.
pub(crate) struct LoadedProject {
    pub(crate) db: SteinsDatabase,
    pub(crate) project: Project,
    pub(crate) inputs: Vec<SourceFile>,
    /// Each file's contents by diagnostic path (ADR-0022 baseline hash, splices). The very
    /// allocation the salsa input and the parsed tree hold (issue #890).
    pub(crate) texts: HashMap<String, Arc<str>>,
    pub(crate) layout: ProjectLayout,
}

/// Load `files` as ONE project (ADR-0009/0015): one salsa DB, so cross-file
/// calls resolve. Single door: `check`, `transform`, MCP (issue #117) all come
/// through here. An unreadable file is reported on stderr and left out.
pub(crate) fn load_project(
    files: &[PathBuf],
    paths: &[String],
    allow: Option<&[String]>,
    effects: EffectsPolicy,
) -> LoadedProject {
    let db = SteinsDatabase::default();
    let mut inputs: Vec<SourceFile> = Vec::new();
    let mut texts: HashMap<String, Arc<str>> = HashMap::new();
    for file_path in files {
        let (text, loss) = match read_source(file_path) {
            Ok(read) => read,
            Err(e) => {
                errln!("steins: cannot read {}: {e}", file_path.display());
                continue;
            }
        };
        let path = file_path.to_string_lossy().into_owned();
        texts.insert(path.clone(), Arc::clone(&text));
        inputs.push(source_input(&db, path, text, loss));
    }
    let layout = resolve_layout(paths);
    // The plugin channel (ADR-0068), read once at the boundary like the layout.
    let plugins = load_plugins(&layout, allow);
    // Tolerated-effects vocabulary judged against this run's registry (ADR-0084 §5).
    for notice in effects.label_notices(plugins.registry()) {
        errln!("steins: {notice}");
    }
    let project =
        Project::builder(inputs.clone(), layout.clone(), plugins).effects(effects).new(&db);
    // Attribution keys checked against the symbol table. Never a diagnostic:
    // a key naming an unvendored class is a stale config line.
    for notice in attribution_notices(&db, project) {
        errln!("steins: {notice}");
    }
    LoadedProject { db, project, inputs, texts, layout }
}

/// Assemble a [`LoadedProject`] from texts already in hand — the generation
/// path (issue #489), whose sources came back from the sealed capture and whose
/// trees are owned by the orchestrator. Builds the same salsa view
/// [`load_project`] builds (so `--fix`'s post-check and the baseline machinery
/// work unchanged) but triggers no parse and prints no notices: the caller
/// collects the channel notices itself and prints them once the run is known
/// to have succeeded (issue #525), and the attribution check came back from
/// the orchestrator without forcing a salsa parse.
///
/// `entries` must be in the orchestrator's universe-slot order, so the salsa
/// project and the generation analysis agree on file identity.
pub(crate) fn assemble_loaded(
    entries: Vec<(String, Arc<str>, Option<Arc<Utf8Loss>>)>,
    layout: ProjectLayout,
    plugins: PluginFacts,
    effects: EffectsPolicy,
) -> LoadedProject {
    let db = SteinsDatabase::default();
    let mut inputs: Vec<SourceFile> = Vec::with_capacity(entries.len());
    let mut texts: HashMap<String, Arc<str>> = HashMap::with_capacity(entries.len());
    for (path, text, loss) in entries {
        texts.insert(path.clone(), Arc::clone(&text));
        inputs.push(source_input(&db, path, text, loss));
    }
    let project =
        Project::builder(inputs.clone(), layout.clone(), plugins).effects(effects).new(&db);
    LoadedProject { db, project, inputs, texts, layout }
}

/// Load the plugin channel (ADR-0068) for `layout`, reporting every load-time
/// refusal on stderr. Never a diagnostic — the zero-FP banner covers the
/// user's code, not a third party's packaging mistake.
pub(crate) fn load_plugins(layout: &ProjectLayout, allow: Option<&[String]>) -> PluginFacts {
    let facts = PluginFacts::discover(layout, allow);
    for notice in facts.notices() {
        errln!("steins: {notice}");
    }
    facts
}

/// `[effects.attribution]` keys naming no symbol (ADR-0084 §5), by
/// [`steins_infer::attribution_notices`] over the salsa project's index. An
/// empty table builds no index.
fn attribution_notices(db: &SteinsDatabase, project: Project) -> Vec<String> {
    let policy = project.effects(db);
    if policy.is_empty() {
        return Vec::new();
    }
    let index = project_index(db, project);
    steins_infer::attribution_notices(policy, |name| {
        !matches!(index.resolve_class(name), Resolve::Absent)
            || !matches!(index.resolve_function(name), Resolve::Absent)
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The CLI's text map, the salsa input and the parsed tree hold one allocation per file
    /// (issue #890): a second copy of the universe's source was 22% of the live heap.
    #[test]
    fn a_files_text_is_held_once_by_the_map_the_input_and_the_tree() {
        let dir = std::env::temp_dir().join(format!("steins-text-once-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the scratch directory is creatable");
        let file = dir.join("a.php");
        std::fs::write(&file, "<?php\nfunction a() { return 1; }\n").expect("the file is writable");

        let paths = [dir.to_string_lossy().into_owned()];
        let loaded =
            load_project(std::slice::from_ref(&file), &paths, None, EffectsPolicy::default());
        let _ = std::fs::remove_dir_all(&dir);

        let path = file.to_string_lossy().into_owned();
        let mapped = loaded.texts.get(&path).expect("the file was read");
        let input = loaded.inputs[0].text(&loaded.db);
        assert!(Arc::ptr_eq(mapped, input), "the map and the input hold separate copies");
        let tree = steins_db::parse(&loaded.db, loaded.inputs[0]);
        let held = tree.source_from(0).expect("the tree holds the text");
        assert!(std::ptr::eq(held, &**mapped), "the tree holds a copy of the text");
    }
}
