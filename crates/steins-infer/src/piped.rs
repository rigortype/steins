//! A statement or header that evaluates a pipe `|>` (issue #1178).
//!
//! The walk reads it as though the pipe were not read, and then judges it a second time from
//! the reading beside it ([`Stmt::piped`]), where each pipe is the call it is. **Nothing of
//! that second reading changes flow**: it is handed the entry env and store to read, a
//! finding of it is kept only where it points inside a pipe, and the one other thing taken
//! from it is the value a plain `$x = …` binds. The statement the walk reads has every field
//! it would have with no pipe read, so no reader of flow can tell them apart.

use std::collections::HashMap;

use steins_syntax::{ArgValue, CallExpr, Piped, Stmt, StmtKind};

use crate::env::{Descent, Known, Store};
use crate::fold::Folder;
use crate::project::Diagnostic;
use crate::stmt_calls::{StmtCalls, check_position_calls, check_stmt_calls};
use crate::stmt_checks::{check_read_positions, check_return_value};
use crate::declared_never::declared_never;
use crate::walk::WalkCx;

/// Judge `piped`'s reading of a statement under the env and store it is entered with, and
/// hand back what its calls came to, for [`bound`].
pub(crate) fn judge_statement(
    w: &WalkCx,
    folder: &mut dyn Folder,
    piped: &Piped,
    env: &HashMap<String, Known>,
    store: &Store,
    descent: &mut Option<Descent<'_>>,
    out: &mut Vec<Diagnostic>,
) -> StmtCalls {
    let read = &piped.read;
    let mut found = Vec::new();
    // Its own memo: a descent the reading made first must not stand for one the statements
    // that follow make, whose findings a memo hit would not raise again.
    let (mut stack, mut memo) = match descent.as_ref() {
        Some(d) => (d.stack.clone(), d.memo.clone()),
        None => Default::default(),
    };
    let mut own = descent.as_ref().map(|d| Descent {
        provenance: d.provenance,
        depth: d.depth,
        stack: &mut stack,
        memo: &mut memo,
    });
    let calls = check_stmt_calls(w, folder, read, env, store, &mut own, &mut found);
    if descent.is_none() {
        check_read_positions(w, folder, read, env, store, &mut found);
        check_return_value(w, folder, read, env, store, &mut own, &calls, &mut found);
    }
    keep_at_pipes(w, piped, found, out);
    calls
}

/// [`judge_statement`] for a header, whose calls are all positions.
pub(crate) fn judge_header(
    w: &WalkCx,
    folder: &mut dyn Folder,
    piped: &Piped,
    env: &HashMap<String, Known>,
    store: &Store,
    out: &mut Vec<Diagnostic>,
) {
    let mut found = Vec::new();
    check_position_calls(w, folder, &piped.read, env, store, &mut found);
    check_read_positions(w, folder, &piped.read, env, store, &mut found);
    keep_at_pipes(w, piped, found, out);
}

/// The value `stmt`, a plain `$x = …`, binds as its reading has it, and the call it is.
/// `None` for any other statement, and for a call declared `never`: the walk goes on past a
/// pipe, so it must not hold what a call that does not return would give.
pub(crate) fn bound<'a>(
    w: &WalkCx,
    stmt: &'a Stmt,
    env: &HashMap<String, Known>,
    store: &Store,
) -> Option<(&'a ArgValue, Option<&'a CallExpr>)> {
    let StmtKind::Assign { var, .. } = &stmt.kind else { return None };
    let StmtKind::Assign { var: read, value, call, .. } = &stmt.piped.as_ref()?.read.kind else {
        return None;
    };
    let never = call.as_ref().is_some_and(|c| declared_never(w, c, env, store));
    (var == read && !never).then_some((value, call.as_ref()))
}

/// Push onto `out` what of `found` points inside one of `piped`'s pipes and is not there
/// already: a finding with the same id and words at a pipe of this statement.
pub(crate) fn keep_at_pipes(
    w: &WalkCx,
    piped: &Piped,
    found: Vec<Diagnostic>,
    out: &mut Vec<Diagnostic>,
) {
    let tree = w.cx.tree();
    let path = w.cx.path();
    let ranges: Vec<_> = piped
        .spans
        .iter()
        .map(|s| {
            let (from, to) = (tree.position(s.start), tree.position(s.end));
            (from.line, from.column)..(to.line, to.column)
        })
        .collect();
    let at_pipe =
        |d: &Diagnostic| d.path == path && ranges.iter().any(|r| r.contains(&(d.line, d.column)));
    for d in found {
        let seen = || out.iter().any(|o| o.id == d.id && o.message == d.message && at_pipe(o));
        if at_pipe(&d) && !seen() {
            out.push(d);
        }
    }
}
