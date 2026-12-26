//! The receiver of a member call that is itself a call, kept as the assignment that would
//! bind it ([`ReceiverCall`], ADR-0109 §5, issue #945): `makeUser(1)->missing()` carries
//! `$r = makeUser(1);` less the call, which the scope or the tree holds, and the walk judges the
//! call on `$r` after running it.
//!
//! The callee stays [`Callee::Dynamic`], so nothing that reads one sees a difference; the
//! record is on the calls of [`Scope::method_calls`], and on the call a pipe is.
//!
//! # Receiver forms
//!
//! | Receiver | Kept |
//! | --- | --- |
//! | `f(…)`, `$f(…)`, `C::m(…)`, `self::m(…)`, `$o->m(…)`, `$this->m(…)`, `(new C)->m(…)`, any `?->` of these | yes |
//! | `<any row above>->m(…)`, `<any row above>?->m(…)`: a chain | yes, one link per call |
//! | the same in one pair of parentheses, all the lowering looks through anywhere | yes |
//! | any of these that another use in the body reads | no ([`crate::lower_tested`]) |
//! | one inside the arguments of [`DEEPEST`](crate::lower_tested) receivers | no: each scans what its arguments hold |
//! | `$o->p->m(…)`, and every link above it | no: nothing resolves the callee of a property receiver |
//! | `new C(…)` | no: [`Receiver::New`] is that form |
//! | `(function () {…})(…)`, `(fn () => …)(…)`, `f(...)(…)`, `$o->m(...)(…)`, `[$o, 'm'](…)` | yes: a callable value written in place |
//! | `$c::m(…)`, `$o->$m(…)`, `$o->p(…)`, `f()(…)` | no: no callee to resolve |
//! | `$o->p`, `$a[0]`, `C::X`, `$x ?? f()`, `$c ? f() : g()`, `($v = f())`, `clone f()` | no: not a call (#945) |
//! | `('x' \|> f(...))` | no: a pipe is not read here ([`crate::lower_pipe`]) |
//!
//! A pipe into `f()->m(...)` is a call on a call and keeps `f()` as the written one does.
//!
//! A chain is one link per call: the record of `a()->b(1)->c()` is `$r = $r->b(1);`, with the
//! slot standing for `a()`, whose own record (`$r = a();`) is on the call `a()->b(1)`. So a
//! chain of `n` calls costs `n` records, and a link's argument is scanned once.
//!
//! [`Scope::method_calls`]: crate::ast::Scope::method_calls
//! [`Receiver::New`]: crate::ast::Receiver::New

use mago_span::HasSpan;
use mago_syntax::cst::{
    Call, ClassLikeMemberSelector, DirectVariable, Expression, MethodCall, Node,
    NullSafeMethodCall, Variable,
};

use crate::ast::{CallExpr, Callee, RECEIVER_SLOT, Receiver, ReceiverCall, Runs, Span, Stmt, StmtKind};
use crate::lower_expr::{lower_arg_value, lower_method_call, method_name_of};
use crate::lower_stmt::{
    expr_invalidation, has_inner_exit, own_call, scan_runs, subtree_has_function_exit,
    with_heap_fill,
};
use crate::lower_tested::{is_tested, runs_code_first};
use crate::lower_uses::statement_uses;
use crate::{lower_pipe, memo, to_span};

/// The [`ReceiverCall`] of the member call `object->selector(…)`; `None` for a receiver of a
/// form the module table does not keep, and for a dynamic method name.
pub(crate) fn receiver_call(
    object: &Expression<'_>,
    selector: &ClassLikeMemberSelector<'_>,
    nullsafe: bool,
) -> Option<Box<ReceiverCall>> {
    let object = object.unparenthesized();
    let Expression::Call(call) = object else { return None };
    let method = method_name_of(selector)?;
    let span = to_span(object.span());
    if is_tested(span) {
        return None;
    }
    // The receiver of the receiver, where that is a call too: the link's slot.
    let under = match call {
        Call::Method(mc) => Some(mc.object),
        Call::NullSafeMethod(mc) => Some(mc.object),
        _ => None,
    }
    .map(Expression::unparenthesized)
    .filter(|e| matches!(e, Expression::Call(_)));
    let bound = match under {
        Some(under) => {
            // A node of this stack frame, not of the parse arena (see `memo::suspend`).
            let _memo = memo::suspend();
            let slot = Expression::Variable(Variable::Direct(DirectVariable {
                span: under.span(),
                name: b"$\0receiver",
            }));
            let link = match call.clone() {
                Call::Method(mc) => Call::Method(MethodCall { object: &slot, ..mc }),
                Call::NullSafeMethod(mc) => {
                    Call::NullSafeMethod(NullSafeMethodCall { object: &slot, ..mc })
                }
                other => other,
            };
            binding(&Expression::Call(link), Span { start: to_span(under.span()).end, ..span }, span)
        }
        // One byte in: a docblock is adopted by the statement that starts under it, and that
        // is the written one, which has applied it already.
        None => binding(object, Span { start: span.start + 1, ..span }, span),
    }?;
    let StmtKind::Assign { value, .. } = bound.kind else { return None };
    Some(Box::new(ReceiverCall {
        span,
        under: under.map(|e| to_span(e.span())),
        method,
        nullsafe,
        after_code: runs_code_first(span),
        extent: bound.span,
        value,
        invalidated: bound.invalidated,
        runs: bound.runs,
        uses: bound.uses,
        unspelled: bound.unspelled.map(|names| *names),
        writes_through: bound.writes_through.map(|names| *names),
        has_terminator: bound.has_terminator,
        inner_exit: bound.inner_exit,
        suspends: bound.suspends,
    }))
}

/// `$r = value;` as the statement lowering builds an assignment, less its read positions,
/// guards and string contexts, which the written statement holds. `extent` is the source it
/// covers and `span` the call.
fn binding(value: &Expression<'_>, extent: Span, span: Span) -> Option<Stmt> {
    let call = own_call(value)?;
    if matches!(call.receiver, Callee::Method { receiver: Receiver::Prop { .. }, .. }) {
        return None;
    }
    let node = Node::Expression(value);
    let mut runs = Runs::default();
    scan_runs(&node, &mut runs);
    if runs.other {
        runs.functions = Vec::new();
        runs.constructs = Vec::new();
    }
    let kind = StmtKind::Assign {
        var: RECEIVER_SLOT.to_owned(),
        value: lower_arg_value(value),
        span,
        call: Some(call),
    };
    let stmt = Stmt {
        span: extent,
        runs,
        uses: statement_uses(value),
        has_terminator: subtree_has_function_exit(&node),
        inner_exit: has_inner_exit(value),
        ..Stmt::lowered(kind, expr_invalidation(value))
    };
    Some(with_heap_fill(stmt, &node, &[value]))
}

/// The member call `e` writes, where its receiver is one the module table keeps: what a pipe
/// into `f()->m(...)` is, whose call the tree does not hold ([`crate::lower_pipe`]).
pub(crate) fn call_on_a_call(e: &Expression<'_>) -> Option<CallExpr> {
    let Expression::Call(Call::Method(mc)) = e else { return None };
    let kept = receiver_call(mc.object, &mc.method, false)?;
    let span = to_span(mc.span());
    let call = lower_method_call(mc.object, &mc.method, &mc.argument_list, span, false);
    Some(CallExpr { receiver_call: Some(kept), ..call })
}

/// The span of `value` where it is a member call on a call: one a statement whose kind spells
/// the call it evaluates cannot spell ([`ReadSet::own`]).
///
/// [`ReadSet::own`]: crate::ast::ReadSet::own
pub(crate) fn own_member_call(value: &Expression<'_>) -> Option<Span> {
    let object = match value.unparenthesized() {
        Expression::Call(Call::Method(mc)) => mc.object,
        Expression::Call(Call::NullSafeMethod(mc)) => mc.object,
        Expression::Pipe(p) if lower_pipe::reading() => {
            return lower_pipe::with_call(p, own_member_call);
        }
        _ => return None,
    };
    matches!(object.unparenthesized(), Expression::Call(_))
        .then(|| to_span(value.unparenthesized().span()))
}
