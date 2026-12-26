//! `[$a, 'k' => $b] = E;` and `list(…) = E;` (issue #1182): each plain-variable target is
//! bound as the assignment `$a = E[key]` binds it.
//!
//! There is no second evaluator. The statement is walked as the assignments it stands for:
//! `E` goes to a name no program can spell, each nested pattern's element to another, and
//! every target is [`apply_assign`] of an element read off one of them. What they bind is
//! then carried over the barrier the statement still is for every other name.
//!
//! Witnessed on PHP 8.6.1:
//!
//! | Source or pattern | PHP | Here |
//! | --- | --- | --- |
//! | `E` and the targets | `E` first, then the targets left to right | the same |
//! | `[$a, $b] = [$b, $a]` | swaps | the literal is built from the old values |
//! | `[$a, $b] = $a`, `[$x, [$y]] = $x` | reads the old array throughout | `E` is held apart, so the same |
//! | `[$a, $a] = E` | the last element stays | the same |
//! | `[, $b]`, `[[$a], $b]`, `['k' => [$a]]` | a hole uses up its index; a nested pattern reads its element | the same |
//! | `['0' => $a]`, `[true => $a]`, `[-1 => $a]` | keys 0, 1, -1 | the read's own key rule |
//! | a missing key | null, with a warning | nothing bound; the offset family reports it |
//! | `E` is null or a scalar, or a nested element is | every target null, a scalar with a warning | nothing bound |
//! | `E` is an `ArrayAccess` object | `offsetGet` per key | nothing bound |
//! | `E` is another object | throws; the targets keep their values | nothing bound |
//! | `E` may be null, or may lack the key | null on that path | nothing bound |
//! | `E` is a superglobal | its elements, whatever a call has stored there | nothing bound |
//! | a superglobal among the targets | written, and by any later call too | that target is not bound |
//! | `[$i, $i => $v]`, `[f() => $a]`, a float key | the key is read after the earlier targets | not lowered: a barrier |
//! | `[&$a] = $m` | aliases and writes `$m[0]` | not lowered: a barrier, and the scope is poisoned |
//! | a property, static property, offset or `$$x` among the targets | may write a target already bound, or run code | no target is bound |
//! | `$r = [$a] = E`, a destructuring in a condition or an argument | the value is `E` | the targets are forgotten there, as embedded writes |
//! | `foreach (… as [$a])` | one destructuring per element | the targets stay plain writes ([`crate::foreach_bind`]) |
//!
//! Every target loses its old binding whatever the row: the barrier drops all lanes of all
//! names, and only what this module binds comes back.

use std::collections::HashMap;

use steins_syntax::{ArgValue, Stmt, StmtKind};

use crate::env::{ContractArm, Known, Store};
use crate::fold::Folder;
use crate::project::Diagnostic;
use crate::stmt_calls::StmtCalls;
use crate::walk::WalkCx;

use super::apply_assign;
use super::element::{is_superglobal, refused_argument};

/// The name holding the source (depth 0) or the element a pattern at `depth` destructures.
/// No PHP variable is spelled with a NUL here, so it shadows none.
fn held_name(depth: usize) -> String {
    format!("\0destructured{depth}")
}

/// A target and what its assignment left in the value lane and in the arm lane.
type Target<'a> = (&'a str, Option<Known>, Option<Vec<ContractArm>>);

/// Apply a [`StmtKind::Destructure`]: clear the env and the store, then bind the targets.
pub(crate) fn apply_destructure(
    w: &WalkCx,
    folder: &mut dyn Folder,
    stmt: &Stmt,
    calls: &StmtCalls,
    env: &mut HashMap<String, Known>,
    store: &mut Store,
    out: &mut Vec<Diagnostic>,
) {
    let StmtKind::Destructure { source, call, reads, targets, span } = &stmt.kind else { return };
    let mut bound: Vec<Target> = Vec::new();
    let superglobal = matches!(source, ArgValue::Var(name) if is_superglobal(name));
    if let Some(targets) = targets.as_ref().filter(|_| !w.scope.poisoned && !superglobal) {
        let held = held_name(0);
        if let ArgValue::Var(name) = source {
            // A copy holds what the name holds, in the two lanes an element is read from.
            if let Some(known) = env.get(name).filter(|k| !refused_argument(w, name, k)) {
                env.insert(held.clone(), known.clone());
            }
            if let Some(arms) = store.contract.get(name).cloned() {
                store.contract.insert(held, arms);
            }
        } else {
            apply_assign(
                w, folder, &held, source, call.as_ref(), span.start, env, store, &mut None,
                calls.summary.as_ref(), calls.ctor_heap.as_ref(), calls.return_arms.as_deref(),
                out,
            );
        }
        // `reads` lists a nested pattern's own read right before the ones under it, so the
        // name of each depth holds the element the deeper paths start from.
        for (path, target) in reads.iter().zip(targets) {
            let Some((key, outer)) = path.split_last() else { continue };
            let element = ArgValue::OffsetRead {
                base: Box::new(ArgValue::Var(held_name(outer.len()))),
                key: Box::new(key.clone()),
            };
            let nested;
            let name = match target {
                Some(name) => name,
                None => {
                    nested = held_name(path.len());
                    &nested
                }
            };
            apply_assign(
                w, folder, name, &element, None, span.start, env, store, &mut None, None, None,
                None, out,
            );
        }
        for name in targets.iter().flatten().filter(|n| !is_superglobal(n)) {
            bound.push((name, env.remove(name), store.contract.remove(name)));
        }
    }
    env.clear();
    store.clear();
    for (name, known, arms) in bound {
        // A name written twice was taken whole the first time.
        if let Some(known) = known {
            env.insert(name.to_owned(), known);
        }
        if let Some(arms) = arms {
            store.contract.insert(name.to_owned(), arms);
        }
    }
}
