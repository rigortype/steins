//! What a statement or a header may leave the function through while it is evaluated
//! (ADR-0109 §2.1, issue #554), for the marks of [`crate::condition_point`] alone.
//!
//! ```text
//! spelling                                     marked before its checks   after it
//! -------------------------------------------- -------------------------- ---------
//! `f($o ?? throw $e, $v)`, `f($v) or die()`    yes                        yes
//! `return $o ?? throw $e;`, `throw g($o ??     yes                        no
//!   throw $e);`                                                           (it ends)
//! `return f($v);`, `throw f($v);`, `die(…);`   no                         no
//! a callee declared `never` that is the        no: its arguments run      yes, unless
//!   statement's own call, `fail($v);`,         first                      the walk ends
//!   `$x = fail($v);`                                                      there (#599)
//! the same callee anywhere else,               yes                        yes
//!   `f($o ?? fail(), $v)`, `f(fail(), $v)`
//! ```
//!
//! Which calls are to a callee declared `never` is [`crate::declared_never`]'s. A docblock may
//! be wrong and a declared receiver may be overridden, so nothing is pruned on that reading
//! ([`crate::walk`] keeps the stricter one): a mark only withdraws a claim. A callee that does
//! not say so returns, as far as the every-arm verdict goes.

use std::collections::HashMap;

use steins_syntax::{Header, ReadKind, Span, Stmt, StmtKind};

use crate::declared_never::{any_declared_never, declared_never, unlowered_declared_never};
use crate::env::{Known, Store};
use crate::stmt_calls::call_at;
use crate::walk::WalkCx;

/// Where a statement may be left, on a condition or a declaration the walk did not decide.
#[derive(Clone, Copy, Default)]
pub(crate) struct Leaves {
    /// Among the operands the statement's own checks judge.
    pub(crate) inside: bool,
    /// By the time what follows it runs.
    pub(crate) after: bool,
}

impl Leaves {
    /// Read `stmt`, one the walk does not enter: a structured statement's headers are asked
    /// one by one ([`header_may_leave`]).
    pub(crate) fn of(
        w: &WalkCx,
        stmt: &Stmt,
        env: &HashMap<String, Known>,
        store: &Store,
    ) -> Leaves {
        if stmt.kind.is_structured() {
            return Leaves::default();
        }
        let own = match &stmt.kind {
            StmtKind::Echo(_) => None,
            kind => kind.own_calls().first().map(|c| c.span),
        };
        let mut never = Leaves::default();
        for call in never_calls(w, stmt, env, store) {
            never.after = true;
            never.inside |= Some(call) != own;
        }
        Leaves {
            inside: stmt.inner_exit || never.inside,
            after: stmt.has_terminator || never.after,
        }
    }
}

/// Whether evaluating `head` may leave the function.
pub(crate) fn header_may_leave(
    w: &WalkCx,
    head: &Header,
    env: &HashMap<String, Known>,
    store: &Store,
) -> bool {
    head.may_exit()
        || head.eval.as_deref().is_some_and(|s| never_calls(w, s, env, store).next().is_some())
}

/// The calls `stmt` evaluates whose callee is declared `never`, or may be: one the lowering
/// keeps no callee of (`new $c`) may be any the project declares.
fn never_calls<'a>(
    w: &'a WalkCx,
    stmt: &'a Stmt,
    env: &'a HashMap<String, Known>,
    store: &'a Store,
) -> impl Iterator<Item = Span> + 'a {
    let calls = || stmt.read_positions().iter().filter(|p| matches!(p.kind, ReadKind::Call));
    // What calls something and is no call by its spelling (a pipe, `new class`, `include`), or
    // is one in a `match` arm, is counted and has no position.
    let unlisted = stmt.uses.as_ref().is_some_and(|u| u.calls as usize > calls().count());
    calls()
        .filter(move |p| {
            // A `new` the statement's kind spells is in no list.
            call_at(w, stmt, p)
                .or_else(|| stmt.kind.own_calls().into_iter().find(|c| c.span == p.span))
                .map_or_else(
                    || unlowered_declared_never(w, p.span, env, store),
                    |c| declared_never(w, c, env, store),
                )
        })
        .map(|p| p.span)
        .chain((unlisted && any_declared_never(w)).then_some(stmt.span))
}
