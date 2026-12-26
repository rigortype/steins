//! Statement lowering: the [`Stmt`]/[`StmtKind`] trace entries, statement-end
//! reachability ([`BodyEnd`], ADR-0078), the `if`/`switch`/`match` shapes
//! (ADR-0088), and the file-wide site collectors (`foreach`, array literals,
//! operands, opaque constructs).

use std::collections::HashSet;
use std::rc::Rc;

use mago_span::HasSpan;
use mago_syntax::cst::{
    Access, Argument, ArrayElement, AssignmentOperator, BinaryOperator, Call, Construct, Expression,
    Node, Statement, StringPart, UnaryPrefixOperator, Variable, While,
};

use crate::ast::{
    ReadSet,
    AppendStmt, ArgValue, ArmLanding, ArrayKey, ArrayLiteralElement, ArrayLiteralSite,
    BinaryOperandOp, BodyEnd, CallExpr, Callee, ClosureRef, CondExpr, CondOperand, ForeachBodyShape,
    ForeachSite, Header, InvalidatedVar, LocalUses, MatchArmT, NameRef, NamedArg, OpaqueConstruct,
    OpaqueSite, OperandSite, OperandSiteKind, OperandSpan, PrevStmt, Receiver, RunArg, RunCall,
    Runs, SUPERGLOBALS, SlotWrite, Span, Stmt, StmtKind, StringContextKind, StringContextSite,
    UnaryOperandOp,
};
use crate::lower_expr::{
    append_base, assert_stmt_cond, const_key_offset, const_key_offset_path, const_prop_fetch_of,
    destructure_reads,
    instantiation_class, lower_arg_value,
    lower_array_key, lower_call, lower_cond, lower_cond_operand, lower_construct_call,
    lower_method_call, lower_opaque, lower_static_call, opaque_sets, prop_fetch_of,
};
use crate::lower_globals::{
    GlobalsKey, argument_globals, call_hands_dynamic_globals, node_writes_dynamic_globals,
    push_globals_writes,
};
use crate::lower_guards::{guard_regions_of, scan_guard_regions};
use crate::lower_pipe;
use crate::lower_presence::subtree_has_goto;
use crate::lower_read::{read_positions_of, read_positions_of_expr, read_positions_of_exprs};
use crate::lower_pure::{is_pure_expr, is_pure_statement};
use crate::lower_scope::node_is_generator;
use crate::lower_jump::{arm_landing, body_has_jump, ends_own_switch, jump_level};
use crate::lower_try::{lower_try, try_end};
use crate::lower_uses::{fill_statement_uses, statement_uses, target_slots, uses_of};
use crate::memo::{self, TryScan};
use crate::names::name_ref;
use crate::utf8_loss;
use crate::{bytes_to_string, children, strip_dollar, to_span};

/// Append the lowered [`Stmt`] for one source statement (or nothing, for benign
/// statements that neither define values nor disturb them).
pub(crate) fn lower_stmt(s: &Statement<'_>, out: &mut Vec<Stmt>) {
    // A brace block creates no PHP scope: flatten it into the enclosing trace so a
    // branch body `{ return; … }` is lowered statement-by-statement (its `return`
    // is a real terminator, not hidden inside an `Opaque`). This is what makes the
    // structured-`if` branches see their terminators (ADR-0031).
    if let Statement::Block(b) = s {
        for inner in b.statements.iter() {
            lower_stmt(inner, out);
        }
        return;
    }
    // A `match` in value position gets its arms walked, as an entry of its own
    // placed ahead of the statement that consumes its result (issue #430). The
    // consuming statement is lowered below exactly as before — this adds a walk,
    // never a value.
    let hoisted = out.len();
    value_position_matches(s, out);
    let stmt_span = to_span(s.span());
    let stmt = match s {
        // Benign: no effect on local values — keep known values flowing across.
        Statement::OpeningTag(_)
        | Statement::ClosingTag(_)
        | Statement::Inline(_)
        | Statement::Noop(_)
        | Statement::Use(_) => return,
        // A bare `$x;` is compiled away, so only the statement form is a no-op
        // (`lower_pure`); as a match arm the read is consumed and may warn.
        Statement::Expression(es) if is_pure_statement(es.expression) => {
            Stmt::lowered(StmtKind::Echo(Vec::new()), Vec::new())
        }
        Statement::Expression(es) => lower_expr_stmt(es.expression),
        Statement::Return(r) => {
            let value = r.value.map_or(ArgValue::Other, lower_arg_value);
            let mut invalidated = Vec::new();
            let mut call = None;
            // Point the diagnostic at the returned value, else the `return` word.
            let span = r.value.map_or_else(|| to_span(r.span()), |e| to_span(e.span()));
            if let Some(e) = r.value {
                invalidated = expr_invalidation(e);
                // `return f($s);` — carry the call so propagation/descent reach it.
                call = own_call(e);
            }
            Stmt::lowered(StmtKind::Return { value, call, span }, invalidated)
        }
        // `echo e1, e2, …;` — collect the statically-named calls among the
        // operands so propagation/descent check them; env stays conservative.
        Statement::Echo(e) => {
            let mut calls = Vec::new();
            // The ADR-0070 evidence is accumulated over the WHOLE echo: every
            // operand feeds the same per-name entries, so `echo trim($x), $o->m($x);`
            // turns `$x` opaque and discards its `trim` site too — the verdict is
            // statement-scoped, never per operand.
            let mut invalidated = Vec::new();
            for v in e.values.iter() {
                scan_invalidated(&Node::Expression(v), &mut invalidated, false);
                // Echo invalidates variables written by embedded assignments
                // (`echo $x = 5;`) or mutable calls (ADR-0031).
                note_embedded_writes(&Node::Expression(v), &mut invalidated);
                if let Some(c) = own_call(v) {
                    calls.push(c);
                }
            }
            Stmt::lowered(StmtKind::Echo(calls), invalidated)
        }
        // `if`/`elseif`/`else` is structured (ADR-0031): its control flow
        // is modeled, not erased.
        Statement::If(if_stmt) => lower_if(if_stmt),
        // A `switch` is structured (ADR-0031 Part B) when its subject and every
        // case condition lower to a variable/literal AND no non-empty case runs
        // into the next one (ADR-0103: the last may); else it stays `Opaque`.
        Statement::Switch(sw) => lower_switch(sw).unwrap_or_else(|| lower_opaque(s)),
        // A `while` is structured (ADR-0027 amendment, issue #649): the sets an
        // `Opaque` carries, plus its condition and its body as a sub-trace.
        Statement::While(wh) => lower_while(s, wh),
        // `break;` / `continue;` terminate the block they sit in (issue #649).
        // A trailing `break;` in a `switch` case never reaches here —
        // `strip_trailing_break` takes it before the arm body is lowered — so this
        // is the mid-block form, the one a guarded `break` inside a loop body is,
        // or a jump of another level (ADR-0103: `crate::lower_jump`).
        Statement::Break(_) | Statement::Continue(_) => {
            Stmt::lowered(StmtKind::LoopJump { span: stmt_span }, Vec::new())
        }
        // An unconditional `goto` ends its list too (ADR-0103): what follows it is
        // reached only through a label, which resumes the walk ([`StmtKind::Label`]).
        // The table of rows is on [`crate::lower_jump`].
        Statement::Goto(_) => Stmt::lowered(StmtKind::LoopJump { span: stmt_span }, Vec::new()),
        Statement::Label(_) => Stmt::lowered(StmtKind::Label { span: stmt_span }, Vec::new()),
        // The other three loop forms are structured too (issue #650), each with the
        // one difference its own semantics forces — see the variant docs.
        Statement::For(f) => lower_for(s, f),
        Statement::Foreach(fe) => lower_foreach(s, fe),
        Statement::DoWhile(d) => lower_do_while(s, d),
        // A `try` is structured too (the ADR-0027 `try` amendment, issue #943):
        // the sets an `Opaque` carries, plus the body, the catches and the
        // `finally` as sub-traces.
        Statement::Try(t) => lower_try(s, t),
        // `unset($var[<lit>]);` — a constant-key offset unset (ADR-0062 A-G8).
        // Barrier semantics plus the base and key, exactly as `OffsetWrite`; a
        // multi-target unset, `unset($var)` itself, and a dynamic key all fall
        // through to the plain barrier below.
        Statement::Unset(u)
            if u.values.len() == 1
                && u.values.iter().next().is_some_and(|v| const_key_offset(v).is_some()) =>
        {
            let (base, key) = u
                .values
                .iter()
                .next()
                .and_then(|v| const_key_offset(v))
                .expect("guarded above");
            Stmt::lowered(StmtKind::OffsetUnset { base, key }, Vec::new())
        }
        // Everything else (declarations, `declare`, other unsets,
        // `__halt_compiler`, …) stays a full Barrier: the sound floor for
        // anything whose write set the lowering cannot bound.
        _ => Stmt::lowered(StmtKind::Barrier, Vec::new()),
    };
    let runs = stmt_runs(s, &stmt.kind);
    let stmt = Stmt {
        span: stmt_span,
        string_contexts: string_context_sites(s),
        guards: guard_regions_of(s),
        read_positions: read_positions_of(s, &stmt.kind),
        // The reachability foundation's central fill (ADR-0078, issue #199) — read
        // off the CST statement, never off the lowered `kind`. See `stmt_end`.
        end: stmt_end(s),
        has_terminator: subtree_has_function_exit(&Node::Statement(s)),
        inner_exit: match s {
            Statement::Expression(_)
            | Statement::Return(_)
            | Statement::Echo(_)
            | Statement::EchoTag(_) => own_expressions(s).into_iter().any(has_inner_exit),
            _ => false,
        },
        runs,
        holds_label: holds_label(&stmt.kind),
        ..stmt
    };
    let mut stmt = with_heap_fill(stmt, &Node::Statement(s), &own_expressions(s));
    // `foreach ($xs as $q->p)` writes through `$q` on every iteration.
    if let Statement::Foreach(fe) = s {
        let mut writes = stmt.writes_through.take().map_or_else(Vec::new, |w| *w);
        push_prop_base(fe.target.value(), &mut writes);
        if let Some(key) = fe.target.key() {
            push_prop_base(key, &mut writes);
        }
        stmt.writes_through = (!writes.is_empty()).then(|| Box::new(writes));
    }
    fill_statement_uses(&mut stmt, s);
    if matches!(
        s,
        Statement::Expression(_) | Statement::Return(_) | Statement::Echo(_) | Statement::EchoTag(_)
    ) {
        lower_pipe::beside(&mut stmt, &own_expressions(s), |base| read_kind(s, base));
    }
    // A `match` hoisted out of this statement runs its arms among the statement's own
    // reads and writes, so it is entered under the statement's record (ADR-0110).
    hand_uses(&mut out[hoisted..], stmt.uses.as_deref());
    out.push(stmt);
}

/// The kind of a statement that evaluates a pipe as [`crate::lower_pipe`] reads it: the
/// kind [`lower_stmt`] builds, lowered again with the pipes read.
fn read_kind(s: &Statement<'_>, base: &StmtKind) -> StmtKind {
    match (s, base) {
        (Statement::Expression(es), _) if !is_pure_statement(es.expression) => {
            lower_expr_stmt(es.expression).kind
        }
        (Statement::Return(r), _) => match r.value {
            Some(e) => lower_pipe::returned(e, base),
            None => base.clone(),
        },
        (Statement::Echo(e), _) => {
            StmtKind::Echo(e.values.iter().filter_map(|v| own_call(v)).collect())
        }
        _ => base.clone(),
    }
}

/// Give every entry hoisted out of a statement that statement's [`Stmt::uses`].
fn hand_uses(hoisted: &mut [Stmt], uses: Option<&LocalUses>) {
    for entry in hoisted {
        entry.uses = uses.cloned().map(Box::new);
    }
}

/// The expressions a statement evaluates itself, before or instead of any nested
/// statement: an expression statement's, `echo`'s and `return`'s operands, an `if`
/// chain's conditions, a loop header, a `switch` subject. Nested statements carry
/// their own.
fn own_expressions<'a, 'arena>(s: &'a Statement<'arena>) -> Vec<&'a Expression<'arena>> {
    match s {
        Statement::Expression(es) => vec![es.expression],
        Statement::Return(r) => r.value.into_iter().collect(),
        Statement::Echo(e) => e.values.iter().copied().collect(),
        Statement::EchoTag(e) => e.values.iter().copied().collect(),
        Statement::If(i) => {
            let elseifs = i.body.else_if_clauses().into_iter().map(|(c, _)| c);
            std::iter::once(i.condition).chain(elseifs).collect()
        }
        Statement::While(w) => vec![w.condition],
        Statement::DoWhile(d) => vec![d.condition],
        Statement::For(f) => {
            let header = f.initializations.iter().chain(f.conditions.iter());
            header.chain(f.increments.iter()).copied().collect()
        }
        Statement::Foreach(fe) => vec![fe.expression],
        Statement::Switch(sw) => vec![sw.expression],
        _ => Vec::new(),
    }
}

/// Fill a lowered statement's heap-effect fields (issue #1048) from the expressions
/// it evaluates itself — [`Stmt::unspelled`], [`Stmt::suspends`] and
/// [`Stmt::writes_through`] — with `node` the subtree whose names `unspelled`
/// collects. Shared by every route that mints a statement.
pub(crate) fn with_heap_fill(mut stmt: Stmt, node: &Node<'_, '_>, own: &[&Expression<'_>]) -> Stmt {
    let suspends = own.iter().any(|e| node_is_generator(&Node::Expression(e)));
    // A statement-level `$q->p = …` is the kind's own, spelled write.
    let spelled_top = matches!(stmt.kind, StmtKind::PropAssign { .. });
    let mut writes = Vec::new();
    for e in own {
        match e.unparenthesized() {
            Expression::Assignment(a) if spelled_top => {
                collect_prop_writes(&Node::Expression(a.rhs), &mut writes);
            }
            _ => collect_prop_writes(&Node::Expression(e), &mut writes),
        }
    }
    stmt.unspelled = unspelled_reads(&stmt.kind, node, suspends).map(Box::new);
    stmt.suspends = suspends;
    stmt.writes_through = (!writes.is_empty()).then(|| Box::new(writes));
    stmt
}

/// The receivers `node` writes a property through: the leftmost variable of every
/// assigned, compound-assigned, incremented or decremented property chain. Nested
/// function-like bodies run only when called, as calls, and are not descended.
fn collect_prop_writes(node: &Node<'_, '_>, out: &mut Vec<String>) {
    match node {
        Node::Function(_)
        | Node::Method(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_) => return,
        Node::Assignment(a) => push_prop_base(a.lhs, out),
        Node::UnaryPrefix(u)
            if matches!(
                u.operator,
                UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_)
            ) =>
        {
            push_prop_base(u.operand, out);
        }
        Node::UnaryPostfix(u) => push_prop_base(u.operand, out),
        _ => {}
    }
    for child in children(node) {
        collect_prop_writes(&child, out);
    }
}

/// Push the leftmost variable of `lvalue` when it writes through a property
/// (`$q->p`, `$q->a->b`, `$q->arr[0]`, `$a[0]->p`), `""` when such a chain starts
/// at no variable, and nothing for a plain variable or array write.
fn push_prop_base(lvalue: &Expression<'_>, out: &mut Vec<String>) {
    let mut through_prop = false;
    let mut cur = lvalue.unparenthesized();
    let base = loop {
        match cur {
            Expression::Access(Access::Property(pa)) => {
                through_prop = true;
                cur = pa.object.unparenthesized();
            }
            Expression::Access(Access::NullSafeProperty(pa)) => {
                through_prop = true;
                cur = pa.object.unparenthesized();
            }
            Expression::ArrayAccess(aa) => cur = aa.array.unparenthesized(),
            Expression::Variable(Variable::Direct(dv)) => {
                break strip_dollar(bytes_to_string(dv.name));
            }
            _ => break String::new(),
        }
    };
    if through_prop && !out.contains(&base) {
        out.push(base);
    }
}

/// [`Stmt::unspelled`] for a statement lowered to `kind` from `node`: every direct
/// variable `node` mentions when one of the values `kind` carries lowered to
/// [`ArgValue::Other`] or the statement `suspends` (a `yield` hands its operand to
/// the consumer), and `None` otherwise.
fn unspelled_reads(kind: &StmtKind, node: &Node<'_, '_>, suspends: bool) -> Option<Vec<String>> {
    if !suspends && !kind_hides(kind) {
        return None;
    }
    let mut out = Vec::new();
    collect_direct_vars(node, &mut out);
    (!out.is_empty()).then_some(out)
}

/// Whether a value `kind` carries lowered to [`ArgValue::Other`] anywhere.
fn kind_hides(kind: &StmtKind) -> bool {
    match kind {
        StmtKind::Assign { value, call, .. } | StmtKind::Return { value, call, .. } => {
            value_hides(value) || call.as_ref().is_some_and(call_hides)
        }
        StmtKind::PropAssign { value, value_call, .. } => {
            value_hides(value) || value_call.as_ref().is_some_and(call_hides)
        }
        StmtKind::Call(c) => call_hides(c),
        StmtKind::Echo(calls) => calls.iter().any(call_hides),
        _ => false,
    }
}

/// Whether a lowered value has an [`ArgValue::Other`] anywhere inside it.
fn value_hides(value: &ArgValue) -> bool {
    match value {
        // A partial application is what `Other` was before issue #1154: its bound
        // arguments are not spelled for the heap.
        ArgValue::Other | ArgValue::Closure(ClosureRef::Partial { .. }) => true,
        ArgValue::Array(items) => items.iter().any(|(k, v)| {
            matches!(k, ArrayKey::Expr(k) if value_hides(k)) || value_hides(v)
        }),
        ArgValue::Ternary { then_val: a, else_val: b, .. }
        | ArgValue::Coalesce(a, b, _)
        | ArgValue::Concat(a, b)
        | ArgValue::Binary { lhs: a, rhs: b, .. }
        | ArgValue::Logical { lhs: a, rhs: b, .. }
        | ArgValue::OffsetRead { base: a, key: b } => value_hides(a) || value_hides(b),
        ArgValue::Not(v) | ArgValue::Cast { operand: v, .. } => value_hides(v),
        ArgValue::Call(_, args) => args.iter().any(value_hides),
        ArgValue::New(_, args, named) => args_hide(args, named),
        ArgValue::MethodCall { callee, args, named } => {
            callee_hides(callee) || args_hide(args, named)
        }
        _ => false,
    }
}

/// Whether a call hides a value it is handed: an argument that lowered to
/// [`ArgValue::Other`], a general spread, or a receiver the vocabulary cannot spell.
fn call_hides(call: &CallExpr) -> bool {
    call.has_spread
        || callee_hides(&call.receiver)
        || call.args.iter().any(|a| value_hides(&a.value))
        || call.named_args.iter().any(|n| value_hides(&n.value))
}

/// Whether a positional or named argument value hides one.
fn args_hide(args: &[ArgValue], named: &[NamedArg]) -> bool {
    args.iter().any(value_hides) || named.iter().any(|n| value_hides(&n.value))
}

/// Whether a callee's receiver hides an expression ([`Callee::Dynamic`], or a
/// `new` whose arguments do).
fn callee_hides(callee: &Callee) -> bool {
    match callee {
        Callee::Dynamic => true,
        Callee::Method { receiver: Receiver::New { args, named, .. }, .. } => {
            args_hide(args, named)
        }
        _ => false,
    }
}

// top-level rebind rule (issue #762)

/// The [`Runs`] record of one statement: which subtree is its own evaluation is
/// the type's rule, and the lowered `kind` says which rule applies. A structured
/// `if` reads its conditions, and so does a `match (true)` guard chain, which is
/// one; a structured `switch` or by-value `match` reads nothing, its subject and
/// every arm condition being a variable or a literal. Everything else, the
/// `Opaque` fallback of each of those included, reads its whole subtree.
///
/// The branches and arms are left out rather than over-counted, because the
/// walk forgets **before** it walks them: counting an arm's call would forget
/// the facts that decide which arms are live, and a dead arm the walk can no
/// longer prove dead is checked as if it ran.
fn stmt_runs(s: &Statement<'_>, kind: &StmtKind) -> Runs {
    let mut runs = Runs::default();
    let statement_match = match s {
        Statement::Expression(es) => match es.expression.unparenthesized() {
            Expression::Match(m) => Some(m),
            _ => None,
        },
        _ => None,
    };
    match (s, kind, statement_match) {
        (Statement::If(i), StmtKind::If { .. }, _) => {
            scan_runs(&Node::Expression(i.condition), &mut runs);
            for (c, _) in i.body.else_if_clauses() {
                scan_runs(&Node::Expression(c), &mut runs);
            }
        }
        (_, StmtKind::If { .. }, Some(m)) => {
            for arm in m.arms.iter() {
                if let mago_syntax::cst::MatchArm::Expression(a) = arm {
                    for c in a.conditions.iter() {
                        scan_runs(&Node::Expression(c), &mut runs);
                    }
                }
            }
        }
        // A `switch (true)` chain (issue #928) is an `if` whose conditions are the
        // case labels.
        (Statement::Switch(sw), StmtKind::If { .. }, _) => {
            for case in sw.body.cases() {
                if let Some(label) = case.expression() {
                    scan_runs(&Node::Expression(label), &mut runs);
                }
            }
        }
        (Statement::Switch(_), StmtKind::Match { .. }, _)
        | (_, StmtKind::Match { .. }, Some(_)) => {}
        _ => scan_runs(&Node::Statement(s), &mut runs),
    }
    if runs.other {
        runs.functions = Vec::new();
        runs.constructs = Vec::new();
    }
    runs
}

/// Collect `node`'s calls into `out` (see [`Runs`]), stopping at the first one a
/// function name cannot describe — the record's answer is decided there.
pub(crate) fn scan_runs(node: &Node<'_, '_>, out: &mut Runs) {
    // A `try` answers from the per-parse memo (see `memo::TryScan`).
    if let Node::Try(t) = node
        && let Some(runs) = memo::try_runs(t, || {
            let mut fresh = Runs::default();
            for child in children(node) {
                scan_runs(&child, &mut fresh);
                if fresh.other {
                    break;
                }
            }
            fresh
        })
    {
        out.functions.extend(runs.functions.iter().cloned());
        out.constructs.extend(runs.constructs.iter().cloned());
        out.other |= runs.other;
        return;
    }
    match node {
        // The callee spelled the way `lower_call` reads it: an identifier is a
        // function name, and anything else is a call through a value.
        Node::FunctionCall(fc) => match fc.function {
            Expression::Identifier(id) => out.functions.push(run_call(id, &fc.argument_list)),
            _ => out.other = true,
        },
        // A named class is recorded and its arguments scanned on; any other
        // `new` decides the record, as an anonymous class's constructor does.
        Node::Instantiation(inst) => match instantiation_class(inst) {
            Some(class) => out.constructs.push(class),
            None => out.other = true,
        },
        Node::MethodCall(_)
        | Node::NullSafeMethodCall(_)
        | Node::StaticMethodCall(_)
        | Node::Pipe(_)
        | Node::EvalConstruct(_)
        | Node::IncludeConstruct(_)
        | Node::IncludeOnceConstruct(_)
        | Node::RequireConstruct(_)
        | Node::RequireOnceConstruct(_) => out.other = true,
        Node::Function(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => {}
    }
    if out.other {
        return;
    }
    for child in children(node) {
        scan_runs(&child, out);
        if out.other {
            return;
        }
    }
}

/// One statically named call's [`RunCall`]: the positional arguments up to the
/// first named or spread one, each read only as far as [`RunArg`] asks.
fn run_call(
    id: &mago_syntax::cst::Identifier<'_>,
    list: &mago_syntax::cst::ArgumentList<'_>,
) -> RunCall {
    let mut args = Vec::new();
    let mut positional_only = true;
    for arg in list.arguments.iter() {
        match arg {
            Argument::Positional(p) if p.ellipsis.is_none() && positional_only => {
                args.push(run_arg(p.value));
            }
            _ => positional_only = false,
        }
    }
    RunCall { callee: name_ref(id), args, positional_only }
}

/// A callback position's reading of one argument: `null`, a string literal
/// spelled like a function name, or anything else.
fn run_arg(e: &Expression<'_>) -> RunArg {
    match e.unparenthesized() {
        Expression::Literal(mago_syntax::cst::Literal::Null(_)) => RunArg::Null,
        Expression::Literal(mago_syntax::cst::Literal::String(ls)) => {
            match utf8_loss::literal_name(ls) {
                Some(name) if spells_function_name(&name) => RunArg::Name(name),
                _ => RunArg::Other,
            }
        }
        _ => RunArg::Other,
    }
}

/// Whether a string is spelled like a (possibly qualified) function name — so
/// `'Foo::bar'`, `'a b'` and an interpolated string are not.
fn spells_function_name(s: &str) -> bool {
    let bare = s.strip_prefix('\\').unwrap_or(s);
    !bare.is_empty()
        && !bare.starts_with(|c: char| c.is_ascii_digit())
        && bare.split('\\').all(|seg| {
            !seg.is_empty()
                && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii())
        })
}

// end top-level rebind rule (issue #762)

// reachability foundation (ADR-0078, issue #199)

/// Where one CST statement leaves control — the per-statement half of the
/// terminality judgment ([`BodyEnd`]), computed here because this is the last
/// place the full construct is in hand.
///
/// # The per-construct table, and why each row answers what it does
///
/// | construct | answer | why |
/// | --- | --- | --- |
/// | `return`, `throw` (expression-statement), `exit`/`die`, `__halt_compiler` | `Terminates` | no edge to the successor at all |
/// | `break`, `continue` | `Terminates` | control leaves *this* statement list; where it lands is the enclosing construct's business, not this list's |
/// | `if` | join of every arm, with a missing `else` joined in as `FallsThrough`; a literal-true condition ends the chain at its own arm and a literal-false one drops it | the implicit empty else IS a terminator-free path to the successor — unless the condition is a literal, where there is no branch at all |
/// | `match` (statement position) | join of every arm, with a missing `default` joined in as `Terminates` | PHP throws `\UnhandledMatchError` on no match — witnessed 8.5.9 |
/// | `switch` | join of every case body, with a missing `default` joined in as `FallsThrough`; `Unknown` when the subtree holds any `break`/`continue`/`goto`, or when a case body runs into the next | a `break` exits the *switch* rather than the list it sits in, and resolving which is which is not this judgment's job; case-to-case fall-through is a real edge it does not model |
/// | `foreach` | `FallsThrough` | the iteration exhausts; see the recorded obstacle below |
/// | `while` / `for` / `do-while` with a provably-true condition and no `break`/`goto` in the subtree | `Terminates` | there is no exit edge to take |
/// | the same with a `break`/`goto` somewhere inside | `Unknown` | the jump's target is not resolved here, so whether *this* loop has an exit edge is undecided |
/// | `do-while` whose body terminates, with every `break`/`continue` in it a single-level jump of a nested construct and no `goto` | `Terminates` | the body runs at least once and no path through it reaches the condition or the successor (issue #679) |
/// | every other loop | `FallsThrough` | the condition can be false, which is an exit edge |
/// | `try` | `Terminates` when its `finally` does, or when its block and every live `catch` do; `Unknown` with a `goto`/label inside or an undecided part | a returning `finally` replaces any pending exit; one that falls through lets the pending exit proceed ([`try_end`]) |
/// | `goto`, a `label:` | `Unknown` | an unbounded jump; a label is an unbounded *incoming* edge, so the tail may be re-entered |
/// | everything else (assignments, calls, `echo`, `global`, `static`, `unset`, declarations, `use`, `declare`, `namespace`) | `FallsThrough` | straight-line |
///
/// # Recorded obstacles — silences this judgment names rather than hides
///
/// * **A `try` holding a `goto` or a label is `Unknown`.** Every other `try` is
///   judged by [`try_end`] (the ADR-0027 `try` amendment, issue #943): a `finally`
///   that terminates terminates it, and otherwise it terminates when its block and
///   every live `catch` do.
/// * **A call to a function proven never to return is not judged here.** A
///   statement-position call answers `FallsThrough` — deciding otherwise needs the
///   project index (does the callee declare `: never`?), and this judgment is
///   deliberately index-free and env-free; `type.return-missing` applies that
///   refinement itself, at the emitter.
/// * **An infinite `Traversable`.** `foreach ($generator as $v)` over a
///   never-ending generator has no exit edge, yet this judgment says
///   `FallsThrough` anyway — bounding it needs the iterator's value, whole-program
///   reasoning the syntactic CFG reading rules out.
pub(crate) fn stmt_end(s: &Statement<'_>) -> BodyEnd {
    // The arms that re-walk nested statements — an `if` in an `if` is otherwise
    // judged once per enclosing level, and every judged statement is judged
    // again by `lower_stmt` — are memoized per node (issue #484). Every other
    // arm is O(1) and cheaper than the lookup it would pay for.
    if !matches!(
        s,
        Statement::Block(_)
            | Statement::If(_)
            | Statement::Switch(_)
            | Statement::While(_)
            | Statement::DoWhile(_)
            | Statement::For(_)
            | Statement::Try(_)
    ) {
        return stmt_end_walk(s);
    }
    if let Some(end) = memo::stmt_end_lookup(s) {
        return end;
    }
    let end = stmt_end_walk(s);
    memo::stmt_end_store(s, end);
    end
}

/// The uncached judgment behind [`stmt_end`], one arm per construct.
fn stmt_end_walk(s: &Statement<'_>) -> BodyEnd {
    match s {
        Statement::Return(_) => BodyEnd::Terminates,
        // `break` / `continue` leave the enclosing statement list. A `switch`
        // case's trailing `break` is stripped before its body is lowered
        // (`strip_trailing_break`), so this row never mis-reads an arm as
        // terminating when it only ends the arm.
        Statement::Break(_) | Statement::Continue(_) => BodyEnd::Terminates,
        Statement::HaltCompiler(_) => BodyEnd::Terminates,
        Statement::Expression(es) => expr_end(es.expression),
        Statement::Block(b) => block_end(b.statements.as_slice()),
        Statement::If(i) => if_end(i),
        Statement::Switch(sw) => switch_end(sw),
        Statement::Foreach(_) => BodyEnd::FallsThrough,
        Statement::While(w) => loop_end(expr_is_true(w.condition), &Node::Statement(s)),
        Statement::DoWhile(d) => do_while_end(s, d),
        // `for (;;)` — no condition at all — is the canonical infinite `for`; a
        // written condition list is infinite when its LAST expression (the one PHP
        // actually tests) is a true literal.
        Statement::For(f) => {
            let infinite = f.conditions.iter().next_back().is_none_or(|c| expr_is_true(c));
            loop_end(infinite, &Node::Statement(s))
        }
        Statement::Try(t) => try_end(s, t),
        Statement::Goto(_) | Statement::Label(_) => BodyEnd::Unknown,
        _ => BodyEnd::FallsThrough,
    }
}

/// [`body_end`] over a borrowed CST statement list — the same fold, one level
/// earlier. Kept separate from [`body_end`] (which reads lowered [`Stmt`]s) because
/// a branch body is judged here *before* it is lowered, and the two must agree by
/// sharing this shape rather than by coincidence.
///
/// A terminator followed by a label is not the end of the list (ADR-0103): a `goto`
/// may land on the label and run on past it, as the walk does when it resumes there.
/// Any later `goto` or label makes the answer [`BodyEnd::Unknown`] — wider than the
/// walk's `holds_label`, which only costs a case being left unstructured.
pub(crate) fn block_end(statements: &[Statement<'_>]) -> BodyEnd {
    let mut undecided = false;
    for (i, s) in statements.iter().enumerate() {
        match stmt_end(s) {
            BodyEnd::Terminates => {
                let rest = &statements[i + 1..];
                if rest.iter().any(|r| subtree_has_goto(&Node::Statement(r))) {
                    return BodyEnd::Unknown;
                }
                return BodyEnd::Terminates;
            }
            BodyEnd::Unknown => undecided = true,
            BodyEnd::FallsThrough => {}
        }
    }
    if undecided { BodyEnd::Unknown } else { BodyEnd::FallsThrough }
}

/// An `if`'s terminality: the join over its arms, with the **implicit empty
/// `else`** joined in as [`BodyEnd::FallsThrough`] when no `else` is written —
/// why `if ($c) { return 1; }` is reported by `type.return-missing` and
/// `if ($c) { return 1; } else { return 2; }` is not.
///
/// # The one place a condition is read
///
/// Branch conditions are otherwise non-deterministic here (see [`stmt_end`]), but a
/// **literal** one is not a branch at all: `if (true) { return 1; }` has no
/// no-branch path to add, and reading it as one would accuse a function that
/// demonstrably returns. A provably-true condition ends the chain at its own arm
/// (no later `elseif`/`else`/implicit arm); a provably-false one contributes none.
///
/// **Recorded obstacle:** only *literals* are read. A constant-folded guard —
/// `if (PHP_VERSION_ID >= 80000) { return 1; }`, `if (self::ENABLED) { … }` — still
/// contributes the implicit fall-through arm, since folding needs the project index
/// this judgment does without. A guard of that shape with no `else` is
/// `type.return-missing`'s second named over-report risk, alongside the undeclared
/// never-returning callee.
fn if_end(i: &mago_syntax::cst::If<'_>) -> BodyEnd {
    let body = &i.body;
    let mut chain: Vec<(&Expression<'_>, &[Statement<'_>])> =
        vec![(i.condition, body.statements())];
    chain.extend(body.else_if_clauses());

    let mut arms = Vec::new();
    for (cond, stmts) in chain {
        if expr_is_false(cond) {
            // The arm can never be taken; it contributes no path.
            continue;
        }
        arms.push(block_end(stmts));
        if expr_is_true(cond) {
            // Always taken: no later arm and no implicit no-branch path exist.
            return BodyEnd::join_arms(arms);
        }
    }
    match body.else_statements() {
        Some(stmts) => arms.push(block_end(stmts)),
        // No `else`: the no-branch-taken path runs straight to the successor.
        None => arms.push(BodyEnd::FallsThrough),
    }
    BodyEnd::join_arms(arms)
}

/// A `switch`'s terminality: the join over its case bodies, with the **implicit
/// no-match arm** joined in as [`BodyEnd::FallsThrough`] when there is no
/// `default`.
///
/// Two shapes make the whole construct [`BodyEnd::Unknown`], both honest answers
/// rather than shortcuts:
///
/// * **any `break` / `continue` / `goto` in the subtree.** A `break` in a case
///   body exits the *switch* and lands on its successor — the exact opposite of
///   what [`stmt_end`] says about a `break` in isolation, where it terminates the
///   list it sits in. Telling the two apart means resolving the jump's target
///   through nested `if`s, loops and inner switches, which this judgment does not
///   do. A `switch` whose every case `break`s would otherwise be read as
///   *terminating*, and a dead-code consumer would call everything after it
///   unreachable — the single worst mistake available here.
/// * **a non-empty case body that runs off its end** into the *next* case. PHP's
///   case-to-case fall-through is a real control-flow edge, not modelled; an empty
///   case label (`case 1: case 2: body`) is that shape used deliberately, and
///   contributes no arm of its own.
///
/// The last non-empty case has no next case (ADR-0103 D4): its own end is its arm,
/// whatever it is. An empty label after it is an arm that reaches the successor
/// at once — `case 1: return 1; default:` falls through on a non-match, and PHP
/// rejects an `: int` function ending there with "none returned".
fn switch_end(sw: &mago_syntax::cst::Switch<'_>) -> BodyEnd {
    if subtree_has_switch_jump(&Node::Switch(sw)) {
        return BodyEnd::Unknown;
    }
    let mut arms = Vec::new();
    let mut has_default = false;
    let cases = sw.body.cases();
    let last_body = cases.iter().rposition(|c| !c.is_empty());
    for (position, case) in cases.iter().enumerate() {
        if case.expression().is_none() {
            has_default = true;
        }
        if case.is_empty() {
            if last_body.is_none_or(|last| position > last) {
                arms.push(BodyEnd::FallsThrough);
            }
            continue;
        }
        let end = block_end(case.statements());
        if !end.provably_terminates() && Some(position) != last_body {
            // The body runs off its end — into the next case, not past the switch.
            return BodyEnd::Unknown;
        }
        arms.push(end);
    }
    if !has_default {
        arms.push(BodyEnd::FallsThrough);
    }
    BodyEnd::join_arms(arms)
}

/// Whether `node`'s subtree contains a jump whose target could be this `switch`:
/// a `break`, a `continue` (which PHP accepts inside a `switch`, where it acts on
/// the enclosing loop) or a `goto`. Nested function-likes are not descended.
fn subtree_has_switch_jump(node: &Node<'_, '_>) -> bool {
    match node {
        Node::Break(_) | Node::Continue(_) | Node::Goto(_) => true,
        Node::Function(_) | Node::Method(_) | Node::Closure(_) | Node::ArrowFunction(_) => false,
        _ => children(node).iter().any(subtree_has_switch_jump),
    }
}

/// A loop's terminality from the two facts that decide it: whether its condition
/// is a proven-true literal, and whether its subtree contains a jump that could
/// leave it.
///
/// * not provably infinite → [`BodyEnd::FallsThrough`]: the false-condition exit
///   edge exists (a `while ($x)` whose `$x` happens to always be true is a hang,
///   not a fall-through, but proving that is path feasibility — outside this
///   judgment by design, same as `if ($c) { return 1; }`);
/// * infinite with no `break`/`goto` anywhere inside → [`BodyEnd::Terminates`]:
///   there is no exit edge at all;
/// * infinite *with* one → [`BodyEnd::Unknown`]: a `break` may belong to a nested
///   `switch` or loop rather than to this one, and resolving jump targets is not
///   this judgment's job.
///
/// `continue` is deliberately not a jump here: it re-enters the loop, it never
/// leaves it — not even `continue 2` from a nested loop, which targets *this*
/// loop's next iteration.
fn loop_end(infinite: bool, node: &Node<'_, '_>) -> BodyEnd {
    if !infinite {
        return BodyEnd::FallsThrough;
    }
    if subtree_has_exit_jump(node) { BodyEnd::Unknown } else { BodyEnd::Terminates }
}

/// A `do`-`while`'s terminality: [`loop_end`]'s answer, plus the one exit-edge proof
/// only this loop has (issue #679). Its body runs at least once, so a body that
/// terminates on every path leaves no edge to the successor — unless one of those
/// "terminating" paths is a jump that comes back: a `break` of this loop lands on
/// the successor and a `continue` of it on the condition, which may fail. The gate
/// is the lowering's `break_free && continue_free` ([`body_jumps_stay_inside`]): with
/// it, every `break`/`continue` [`block_end`] counts as terminating belongs to a
/// nested construct, whose own row has already judged it.
fn do_while_end(s: &Statement<'_>, d: &mago_syntax::cst::DoWhile<'_>) -> BodyEnd {
    let body = std::slice::from_ref(d.statement);
    let by_condition = loop_end(expr_is_true(d.condition), &Node::Statement(s));
    if !body_jumps_stay_inside(body) {
        return by_condition;
    }
    if block_end(body) == BodyEnd::Terminates { BodyEnd::Terminates } else { by_condition }
}

/// Whether `node`'s subtree contains a **function exit** — a `return`, a `throw`
/// or an `exit`/`die` — at any depth (ADR-0078 §5). Nested function-likes are their
/// own scopes and are not descended: a `return` inside a closure exits the closure,
/// not the body that defines it.
///
/// Deliberately **not** counting `break`/`continue`: those leave a construct, never
/// the function, and a `switch` full of `break`s is no evidence at all that the
/// author meant to return something.
pub(crate) fn subtree_has_function_exit(node: &Node<'_, '_>) -> bool {
    match node {
        Node::Return(_)
        | Node::Throw(_)
        | Node::ExitConstruct(_)
        | Node::DieConstruct(_)
        | Node::HaltCompiler(_) => true,
        Node::Function(_) | Node::Method(_) | Node::Closure(_) | Node::ArrowFunction(_) => false,
        // `lower_stmt` fills `Stmt::has_terminator` at every nesting level, so
        // each statement is asked once per enclosing statement — memoized at
        // statement nodes (issue #484).
        Node::Statement(s) => {
            if let Some(hit) = memo::function_exit_lookup(s) {
                return hit;
            }
            let hit = children(node).iter().any(subtree_has_function_exit);
            memo::function_exit_store(s, hit);
            hit
        }
        _ => children(node).iter().any(subtree_has_function_exit),
    }
}

/// Whether an operand of `expr` holds an exit ([`Stmt::inner_exit`]): `throw` and `exit`
/// spelled as the whole expression are the statement's own.
pub(crate) fn has_inner_exit(expr: &Expression<'_>) -> bool {
    let expr = expr.unparenthesized();
    match expr {
        Expression::Throw(t) => subtree_has_function_exit(&Node::Expression(t.exception)),
        Expression::Construct(Construct::Exit(e)) => {
            children(&Node::ExitConstruct(e)).iter().any(subtree_has_function_exit)
        }
        Expression::Construct(Construct::Die(e)) => {
            children(&Node::DieConstruct(e)).iter().any(subtree_has_function_exit)
        }
        _ => subtree_has_function_exit(&Node::Expression(expr)),
    }
}

/// Whether `node`'s subtree contains a `break` or a `goto` — a jump that could
/// leave an enclosing loop. Nested function-likes are their own scopes and are not
/// descended (their jumps cannot leave this loop).
fn subtree_has_exit_jump(node: &Node<'_, '_>) -> bool {
    match node {
        Node::Break(_) | Node::Goto(_) => true,
        Node::Function(_) | Node::Method(_) | Node::Closure(_) | Node::ArrowFunction(_) => false,
        _ => children(node).iter().any(subtree_has_exit_jump),
    }
}

/// Whether an expression is a **proven-true literal** — the only conditions this
/// judgment reads as always-taken. `while (true)`, `while (1)` and `for (;;)` are
/// the idioms; anything else (a variable, a call, a comparison) is left to the
/// non-deterministic reading, which is the safe side for a *loop* condition
/// because it produces [`BodyEnd::FallsThrough`], never a claim of termination.
pub(crate) fn expr_is_true(expr: &Expression<'_>) -> bool {
    match lower_arg_value(expr.unparenthesized()) {
        ArgValue::Bool(b) => b,
        ArgValue::Int(i) => i != 0,
        _ => false,
    }
}

/// Whether an expression is a **proven-false literal** — the mirror of
/// [`expr_is_true`], read only for an `if`/`elseif` condition (see [`if_end`]).
/// `false`, `0` and `null` are the spellings that appear; anything non-literal is
/// left to the non-deterministic reading.
pub(crate) fn expr_is_false(expr: &Expression<'_>) -> bool {
    match lower_arg_value(expr.unparenthesized()) {
        ArgValue::Bool(b) => !b,
        ArgValue::Int(i) => i == 0,
        ArgValue::Null => true,
        _ => false,
    }
}

/// Where an expression in **statement position** leaves control. The expression
/// forms that terminate are exactly the three the trace IR already models as
/// terminators — `throw`, `exit`, `die` — plus a statement-position `match`,
/// whose arms are themselves expressions.
///
/// A plain call answers [`BodyEnd::FallsThrough`]; see `stmt_end`'s recorded
/// obstacle on never-returning callees for why, and where that refinement lives.
pub(crate) fn expr_end(expr: &Expression<'_>) -> BodyEnd {
    match expr.unparenthesized() {
        Expression::Throw(_) => BodyEnd::Terminates,
        Expression::Construct(Construct::Exit(_) | Construct::Die(_)) => BodyEnd::Terminates,
        Expression::Match(m) => match_end(m),
        _ => BodyEnd::FallsThrough,
    }
}

/// A `match`'s terminality: the join over its arm bodies, with the **implicit
/// no-match arm** joined in as [`BodyEnd::Terminates`] when there is no
/// `default` — PHP throws `\UnhandledMatchError` there (witnessed 8.5.9), and a
/// throw is a terminator.
///
/// This is the one place where a missing default makes a construct *more*
/// terminal rather than less, and it is the exact opposite of `switch`'s rule
/// above. The two are different constructs with different semantics; sharing one
/// rule between them would be wrong for one of them.
fn match_end(m: &mago_syntax::cst::Match<'_>) -> BodyEnd {
    let mut arms = Vec::new();
    let mut has_default = false;
    for arm in m.arms.iter() {
        match arm {
            mago_syntax::cst::MatchArm::Expression(a) => arms.push(expr_end(a.expression)),
            mago_syntax::cst::MatchArm::Default(a) => {
                has_default = true;
                arms.push(expr_end(a.expression));
            }
        }
    }
    if !has_default {
        arms.push(BodyEnd::Terminates);
    }
    BodyEnd::join_arms(arms)
}

// end reachability foundation (ADR-0078, issue #199)

/// Every [`StringContextSite`] a statement's **own** expressions carry (ADR-0078,
/// issue #193).
///
/// # The position boundary, and why it is here
///
/// Four statement kinds are read: an expression statement, `return`, and the two
/// `echo` forms — `$s = "x $v";`, `f((string) $v)`, `return 'a' . $v;`, `echo $v;`,
/// `print $v;`, `<?= $v ?>` — each a position where the walk's ENTRY env is exactly
/// the env PHP evaluates the expression in.
///
/// Everything else is recorded silence: a branch condition, loop header, `match`
/// subject or `switch` case is evaluated in an env this pass does not hold (an
/// `elseif` condition runs only after the previous branch is refuted; a loop
/// header runs once per iteration), and unstructured construct bodies are not
/// lowered as statements at all. Same position boundary every other value-reading
/// check carries, minus the `if`-guard the preg pattern check adds.
///
/// Nested statements are never descended: an `if` branch's body is lowered by
/// [`lower_stmt`] itself and collects its own sites, so nothing double-counts.
fn string_context_sites(s: &Statement<'_>) -> Vec<StringContextSite> {
    let mut out = Vec::new();
    match s {
        Statement::Expression(es) => {
            scan_string_contexts(&Node::Expression(es.expression), &mut out);
        }
        Statement::Return(r) => {
            if let Some(e) = r.value {
                scan_string_contexts(&Node::Expression(e), &mut out);
            }
        }
        // Each `echo` operand is itself a conversion. An operand that is a composite
        // string or a cast lowers to `Other` here (proving nothing) and is collected
        // again, precisely, by the scan — so a value is reported once, at the
        // innermost construct that names it.
        Statement::Echo(e) => {
            for v in e.values.iter() {
                out.push(echo_site(v));
                scan_string_contexts(&Node::Expression(v), &mut out);
            }
        }
        Statement::EchoTag(e) => {
            for v in e.values.iter() {
                out.push(echo_site(v));
                scan_string_contexts(&Node::Expression(v), &mut out);
            }
        }
        _ => {}
    }
    out
}

/// One `echo` / `<?= ?>` operand as a site.
fn echo_site(v: &Expression<'_>) -> StringContextSite {
    StringContextSite {
        value: lower_arg_value(v),
        span: to_span(v.span()),
        kind: StringContextKind::Echo,
    }
}

/// Collect the string conversions inside one expression subtree.
///
/// Function-like bodies are not descended — a closure, an arrow function and a
/// nested declaration are their own scopes, lowered (and judged) separately, and
/// their free variables are not this statement's env.
pub(crate) fn scan_string_contexts(node: &Node<'_, '_>, out: &mut Vec<StringContextSite>) {
    let mut site = |e: &Expression<'_>, kind| {
        out.push(StringContextSite { value: lower_arg_value(e), span: to_span(e.span()), kind });
    };
    match node {
        Node::Function(_) | Node::Method(_) | Node::Closure(_) | Node::ArrowFunction(_) => return,
        // `"a $v"`, `"{$v}"`, a heredoc body, and a backtick string: every embedded
        // expression is converted. A nowdoc and a single-quoted string carry only
        // literal parts and so contribute nothing.
        Node::CompositeString(cs) => {
            for part in cs.parts().iter() {
                match part {
                    StringPart::Literal(_) => {}
                    StringPart::Expression(e) => site(e, StringContextKind::Interpolation),
                    StringPart::BracedExpression(b) => {
                        site(b.expression, StringContextKind::Interpolation);
                    }
                }
            }
        }
        // `(string) $v`. Every other cast converts to something else entirely and is
        // not these ids' business.
        Node::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::StringCast(..)) => {
            site(u.operand, StringContextKind::Cast);
        }
        // `$a . $b` — BOTH operands convert, and PHP warns once per array operand, so
        // both are sites. A left-nested chain `'a' . $x . $y` visits each inner
        // `Binary` in turn, so every leaf is collected exactly once (the nested
        // operand lowers to `ArgValue::Concat`, which proves no value unless both
        // its own operands do — never a second report).
        Node::Binary(b) if b.operator.is_concatenation() => {
            site(b.lhs, StringContextKind::Concat);
            site(b.rhs, StringContextKind::Concat);
        }
        // `$a .= $b` reads `$a` in string context too — `$arr .= 'x'` warns on the
        // left-hand side exactly as `$arr . 'x'` does.
        Node::Assignment(a) if matches!(a.operator, AssignmentOperator::Concat(_)) => {
            site(a.lhs, StringContextKind::Concat);
            site(a.rhs, StringContextKind::Concat);
        }
        Node::PrintConstruct(p) => site(p.value, StringContextKind::Print),
        _ => {}
    }
    for child in children(node) {
        scan_string_contexts(&child, out);
    }
}

/// The full [`CallExpr`] when `expr` (unparenthesized) is a resolvable call —
/// a statically-named function, an instance/static method call, or a `new`
/// construction — else `None` (dynamic receivers carry nothing the checker can
/// resolve, so they are dropped rather than tracked).
pub(crate) fn named_call(expr: &Expression<'_>) -> Option<CallExpr> {
    match expr.unparenthesized() {
        Expression::Pipe(p) if lower_pipe::reading() => lower_pipe::with_call(p, named_call),
        Expression::Call(Call::Function(fc)) => {
            let call = lower_call(fc);
            // A named function (`f(...)`) or a variable call (`$fn(...)`) is
            // resolvable by the propagation walk; a fully dynamic callee is not.
            (call.receiver != Callee::Dynamic).then_some(call)
        }
        Expression::Call(Call::Method(mc)) => {
            let call = lower_method_call(mc.object, &mc.method, &mc.argument_list, to_span(mc.span()), false);
            (call.receiver != Callee::Dynamic).then_some(call)
        }
        Expression::Call(Call::NullSafeMethod(mc)) => {
            let call = lower_method_call(mc.object, &mc.method, &mc.argument_list, to_span(mc.span()), true);
            (call.receiver != Callee::Dynamic).then_some(call)
        }
        Expression::Call(Call::StaticMethod(sc)) => {
            let call = lower_static_call(sc.class, &sc.method, &sc.argument_list, to_span(sc.span()));
            (call.receiver != Callee::Dynamic).then_some(call)
        }
        Expression::Instantiation(inst) => lower_construct_call(inst),
        _ => None,
    }
}

/// The call a statement makes of its own: [`named_call`], or one of a callable value written in
/// place, `$x = (fn () => 1)();` ([`CallExpr::dynamic_callee`]).
pub(crate) fn own_call(expr: &Expression<'_>) -> Option<CallExpr> {
    match expr.unparenthesized() {
        Expression::Pipe(p) if lower_pipe::reading() => lower_pipe::with_call(p, own_call),
        Expression::Call(Call::Function(fc)) => {
            let call = lower_call(fc);
            (call.receiver != Callee::Dynamic || call.dynamic_callee.is_some()).then_some(call)
        }
        _ => named_call(expr),
    }
}

/// The [`Header`] of a branch condition, a loop header or a `switch` subject or label:
/// `exprs` in evaluation order (ADR-0104's S4 amendment). The header is lowered as the
/// expression statement it would be, with a no-op kind, so the read-position consumers
/// read it as they read a statement: its positions, guard regions, rebound names and the
/// calls it runs. No `eval` when it records no read position and does nothing to a local.
pub(crate) fn header_of(exprs: &[&Expression<'_>]) -> Header {
    let span = match (exprs.first(), exprs.last()) {
        (Some(first), Some(last)) => {
            Span { start: first.span().start.offset, end: last.span().end.offset }
        }
        _ => Span { start: 0, end: 0 },
    };
    let kind = StmtKind::Echo(Vec::new());
    let nodes: Vec<Node<'_, '_>> = exprs.iter().map(|e| Node::Expression(e)).collect();
    let uses = uses_of(&nodes);
    let read_positions = read_positions_of_exprs(exprs, &kind);
    let has_terminator = nodes.iter().any(subtree_has_function_exit);
    if read_positions.is_none() && uses.is_none() && !has_terminator {
        return Header::none(span);
    }
    let mut invalidated = Vec::new();
    let mut runs = Runs::default();
    let mut guards = Vec::new();
    for e in exprs {
        let node = Node::Expression(e);
        scan_invalidated(&node, &mut invalidated, false);
        note_embedded_writes(&node, &mut invalidated);
        scan_runs(&node, &mut runs);
        scan_guard_regions(&node, &mut guards);
    }
    // The sweep judges a header's guard regions with its read positions, as before a
    // header without any had a record.
    if read_positions.is_none() {
        guards.clear();
    }
    if runs.other {
        runs.functions = Vec::new();
        runs.constructs = Vec::new();
    }
    let stmt = Stmt {
        span,
        runs,
        guards,
        read_positions,
        uses,
        has_terminator,
        ..Stmt::lowered(kind, invalidated)
    };
    let mut stmt = stmt;
    lower_pipe::beside(&mut stmt, exprs, StmtKind::clone);
    // A header's kind spells no call, so none of its calls is one it would have spelled.
    stmt.read_sets_mut().for_each(|r| r.own.clear());
    Header { span, eval: Some(Box::new(stmt)) }
}

/// [`header_of`] for a header evaluated in an env the walk does not hold (see
/// `lower_read`'s module doc): every position is recorded `Conditional`.
pub(crate) fn conditional_header_of(exprs: &[&Expression<'_>]) -> Header {
    let mut head = header_of(exprs);
    if let Some(st) = head.eval.as_mut() {
        st.read_sets_mut().for_each(ReadSet::conditional);
    }
    head
}

/// [`header_of`] for alternatives PHP tries in order and stops at the first that holds:
/// a `match` arm's conditions (`a, b => …`) and a `switch` arm's stacked labels
/// (`case a: case b:`). Every position after the first expression's is `Conditional`, as
/// the right of `||` is. A `for` header's comma-separated conditions are not this: PHP
/// evaluates each of them.
pub(crate) fn alternatives_header_of(exprs: &[&Expression<'_>]) -> Header {
    let mut head = header_of(exprs);
    if let (Some(second), Some(st)) = (exprs.get(1), head.eval.as_mut()) {
        let from = second.span().start.offset;
        st.read_sets_mut().for_each(|set| set.conditional_from(from));
    }
    head
}

/// Lower a structured `if`/`elseif`/`else` statement (ADR-0031) to
/// [`StmtKind::If`]. Each branch body is lowered by the same statement rules as
/// the enclosing scope (so nested ifs recurse and unstructured constructs inside
/// a branch appear as `Opaque`/`Barrier` within the sub-trace). Both the brace
/// body and the colon-delimited (`if: … endif;`) form are handled via the CST's
/// body accessors.
fn lower_if(if_stmt: &mago_syntax::cst::If<'_>) -> Stmt {
    let body = &if_stmt.body;
    let cond = lower_cond(if_stmt.condition);
    let then_trace = lower_trace(body.statements());
    let clauses = body.else_if_clauses();
    let heads = std::iter::once(if_stmt.condition)
        .chain(clauses.iter().map(|(c, _)| *c))
        .map(|c| header_of(&[c]))
        .collect();
    let elseifs =
        clauses.into_iter().map(|(c, stmts)| (lower_cond(c), lower_trace(stmts))).collect();
    let else_trace = body.else_statements().map(lower_trace);
    Stmt::lowered(StmtKind::If { cond, then_trace, elseifs, else_trace, heads }, Vec::new())
}

/// Lower a `while` to [`StmtKind::While`] (ADR-0027 amendment, issue #649). The
/// sets come from [`opaque_sets`] over the whole construct, unchanged — the
/// condition is part of that subtree, so every name the header mentions is
/// already forgotten before the walk applies the header's own narrowing. The body
/// lowers by the same statement rules as any other sub-trace, so a nested `if`
/// recurses and a nested `try` lowers as the structured `try` it is.
///
/// A condition [`lower_cond`] cannot represent becomes [`CondExpr::Opaque`],
/// which narrows nothing — the body still lowers and still walks. There is no
/// refusal path here for that reason: unlike `switch`, no part of a `while` is
/// unrepresentable enough to cost the whole construct its body.
fn lower_while(s: &Statement<'_>, wh: &While<'_>) -> Stmt {
    let (writes, reads, poisons, may_return) = opaque_sets(&Node::Statement(s));
    let cond = lower_cond(wh.condition);
    let head = header_of(&[wh.condition]);
    let break_free = body_is_break_free(wh.body.statements());
    let body = lower_trace(wh.body.statements());
    Stmt::lowered(
        StmtKind::While { cond, head, body, break_free, writes, reads, poisons, may_return },
        Vec::new(),
    )
}

/// Lower a `for` to [`StmtKind::For`] (issue #650). The construct's own sets come
/// from [`opaque_sets`] over the whole statement, unchanged, so its fall-through is
/// an `Opaque`'s to the byte; what the variant adds is the body, the tested
/// condition, the initialization statements and `carried`.
///
/// `carried` is the difference between the two write questions a `for` asks. The
/// fall-through owes the whole construct's writes; the body's **entry** owes only
/// what can change between iterations, and an `init` write that nothing in the
/// condition, the increments or the body writes again cannot. Computing it here —
/// where the clauses are still separable — is what keeps the walk's own rule the
/// single [`StmtKind::While`] one.
fn lower_for(s: &Statement<'_>, f: &mago_syntax::cst::For<'_>) -> Stmt {
    let (writes, reads, poisons, may_return) = opaque_sets(&Node::Statement(s));
    let init: Vec<Stmt> = f.initializations.iter().flat_map(|e| lower_expr_position(e)).collect();
    // PHP tests the LAST condition expression; the earlier ones are evaluated for
    // their effects alone, and those effects are already in the sets above. No
    // condition at all is `true` — PHP's own reading of `for (;;)` — and it
    // lowers as the literal so `for (;;) { …; return; }` terminates the way
    // `while (true)` does (issue #651), instead of an `Opaque` that decides nothing.
    let cond = f
        .conditions
        .iter()
        .next_back()
        .map_or_else(|| CondExpr::Truthy(CondOperand::Literal(ArgValue::Bool(true))), |c| lower_cond(c));
    let conditions: Vec<&Expression<'_>> = f.conditions.iter().copied().collect();
    let head = header_of(&conditions);
    let increments: Vec<&Expression<'_>> = f.increments.iter().copied().collect();
    let step = conditional_header_of(&increments);
    let body = lower_trace(f.body.statements());
    // The loop proper: everything but `init`. A name it writes may hold something
    // else on iteration 2, so it goes at the entry however it was first bound.
    let mut loop_writes = Vec::new();
    let mut note = |node: &Node<'_, '_>| {
        for w in opaque_sets(node).0 {
            if !loop_writes.contains(&w) {
                loop_writes.push(w);
            }
        }
    };
    for c in f.conditions.iter() {
        note(&Node::Expression(c));
    }
    for inc in f.increments.iter() {
        note(&Node::Expression(inc));
    }
    for st in f.body.statements() {
        note(&Node::Statement(st));
    }
    let carried: Vec<String> =
        writes.iter().filter(|w| !loop_writes.contains(w)).cloned().collect();
    let break_free = body_is_break_free(f.body.statements());
    let kind = StmtKind::For {
        init,
        cond,
        head,
        step,
        body,
        carried,
        break_free,
        writes,
        reads,
        poisons,
        may_return,
    };
    Stmt::lowered(kind, Vec::new())
}

/// `head` with the places its `foreach` writes at every iteration, a plain local aside.
fn with_targets(mut head: Header, targets: Vec<SlotWrite>) -> Header {
    if !targets.is_empty() {
        let span = head.span;
        let eval = head.eval.get_or_insert_with(|| {
            Box::new(Stmt { span, ..Stmt::lowered(StmtKind::Echo(Vec::new()), Vec::new()) })
        });
        eval.uses.get_or_insert_default().slots.extend(targets);
    }
    head
}

/// Lower a `foreach` to [`StmtKind::Foreach`] (issue #650) — the sets, the body, and
/// the header's own spelling: a `foreach` header binds rather than tests, so there is
/// no condition to carry, but there ARE the three names the binding is about. The
/// `$k`/`$v` targets stay ordinary writes (they always were); carrying the header is
/// what lets a walker rebind them from the subject's element type (issue #652).
///
/// Every field goes through the same two readers [`lower_foreach_site`] uses, so the
/// trace variant and the ADR-0076 site can never disagree about what the header says.
fn lower_foreach(s: &Statement<'_>, fe: &mago_syntax::cst::Foreach<'_>) -> Stmt {
    let (writes, reads, poisons, may_return) = opaque_sets(&Node::Statement(s));
    let body = lower_trace(fe.body.statements());
    let target = &fe.target;
    let value = target.value();
    let targets = target_slots(target.key().into_iter().chain([strip_reference(value)]));
    let kind = StmtKind::Foreach {
        subject: direct_var_name(fe.expression),
        head: with_targets(header_of(&[fe.expression]), targets),
        key_var: target.key().and_then(direct_var_name),
        // The by-ref flag is the refusal-bearing fact, so the name is read off the
        // stripped target either way and the walker decides what to do with it.
        value_var: direct_var_name(strip_reference(value)),
        by_ref: value.is_reference(),
        body,
        writes,
        reads,
        poisons,
        may_return,
    };
    Stmt::lowered(kind, Vec::new())
}

/// Lower a `do`-`while` to [`StmtKind::DoWhile`] (issue #650, amended by #651). The
/// condition is carried for the **exit** alone — it is evaluated immediately before
/// the fall-through, and after the body, so a reader that narrows the body's entry
/// by it is wrong in the two ways the variant docs spell out. Withholding the field
/// was the previous slice's way of saying so; it cost the exit its condition, which
/// this form owes on exactly a `while`'s terms.
fn lower_do_while(s: &Statement<'_>, d: &mago_syntax::cst::DoWhile<'_>) -> Stmt {
    let (writes, reads, poisons, may_return) = opaque_sets(&Node::Statement(s));
    let cond = lower_cond(d.condition);
    let head = conditional_header_of(&[d.condition]);
    let body = lower_trace(std::slice::from_ref(d.statement));
    let break_free = body_is_break_free(std::slice::from_ref(d.statement));
    let continue_free = body_is_continue_free(std::slice::from_ref(d.statement));
    Stmt::lowered(
        StmtKind::DoWhile {
            cond,
            head,
            body,
            break_free,
            continue_free,
            writes,
            reads,
            poisons,
            may_return,
        },
        Vec::new(),
    )
}

/// Whether a loop body can be left by anything but its own header going false
/// (issue #651) — the gate on carrying the negated condition to the fall-through.
///
/// A loop is left in exactly two ways: the condition went false, or a jump left the
/// body. When no jump can, the condition is false at the statement after the loop,
/// and the negation holds there for the same reason an `if`'s else-branch's does.
/// So this answers `true` only when nothing in the body targets this loop or
/// anything outside it:
///
/// * `break N` (`N` defaulting to 1) leaves `N` enclosing breakable structures.
///   Counting the loops and `switch`es between the jump and the body's top level as
///   `depth`, it targets THIS loop when `N > depth` — so a `break;` inside a nested
///   `switch` is the switch's and disqualifies nothing, while a `break 2;` in the
///   same place is this loop's and disqualifies it.
/// * `continue N` targets this loop at `N == depth + 1`, which is harmless: it
///   re-tests the header. A larger `N` targets a loop OUTSIDE this one, which leaves
///   this body without evaluating this header at all, and disqualifies.
/// * any `goto` disqualifies — its label is unbounded, so it may leave the loop.
/// * a non-literal level (`break $n`, which PHP has rejected since 5.4) is read as
///   the worst case and disqualifies.
///
/// `return`, `throw` and `exit` are not jumps out of the loop in the sense that
/// matters: they do not reach the fall-through at all, so what holds there is not
/// their business. Nested function-likes are separate scopes and are not descended.
fn body_is_break_free(body: &[Statement<'_>]) -> bool {
    !body.iter().any(|s| body_has_jump(&Node::Statement(s), 0, &jump_escapes_loop))
}

/// Whether no `continue` in a `do`-`while` body targets this loop (issue #679, relaxed
/// by #904 step 3) — together with [`body_is_break_free`], the gate on letting the
/// body's own end decide the loop's.
///
/// A jump of this loop comes back: a `break` lands on the successor and a `continue`
/// on the condition, which may fail. So a body whose paths all end in a jump that
/// [`block_end`] counts as terminating still reaches the successor unless no such
/// jump is this loop's. [`body_is_break_free`] answers for `break` (and for every
/// jump that leaves the loop for an outer one, and for a `goto` or a level that is
/// not a literal); this answers for the `continue` it deliberately lets through.
/// Jumps are credited by level (ADR-0103), so a jump aimed at a nested loop or
/// `switch` is that construct's own row and does not count, however many levels it
/// climbs inside the body.
///
/// The rule, for a jump `depth` breakable structures below the body's top level,
/// witnessed on PHP 8.5.11 (the loop is accepted when no row refuses):
///
/// | jump | target | refuses |
/// | --- | --- | --- |
/// | `break N`, `N <= depth` | an inner loop or `switch` | no |
/// | `break N`, `N == depth + 1` | this loop | yes (`break_free`) |
/// | `break N`, `N > depth + 1`, or no literal level | an outer construct, or nothing | yes (`break_free`) |
/// | `continue N`, `N <= depth` | an inner loop, or an inner `switch` (where it is `break`) | no |
/// | `continue N`, `N == depth + 1` | this loop | yes (here) |
/// | `continue N`, `N > depth + 1` | an outer loop | yes (`break_free`) |
/// | `goto` | an unbounded label | yes (`break_free`) |
/// | any of the above in a `try` whose `finally` terminates | replaced by the `finally`, lands nowhere | no |
pub(crate) fn body_is_continue_free(body: &[Statement<'_>]) -> bool {
    !body.iter().any(|s| body_has_jump(&Node::Statement(s), 0, &jump_continues_loop))
}

/// The one gate both consumers of a `do`-`while` body's end share: the body holds no
/// jump of this loop, so its end is the loop's.
pub(crate) fn body_jumps_stay_inside(body: &[Statement<'_>]) -> bool {
    body_is_break_free(body) && body_is_continue_free(body)
}

/// [`body_is_continue_free`]'s question about one jump node `depth` breakable
/// structures below the body's top level.
fn jump_continues_loop(jump: &Node<'_, '_>, depth: u32) -> bool {
    matches!(jump, Node::Continue(c) if jump_level(c.level) == Some(depth + 1))
}

/// [`body_is_break_free`]'s question about one jump node `depth` breakable
/// structures below the body's top level.
fn jump_escapes_loop(jump: &Node<'_, '_>, depth: u32) -> bool {
    match jump {
        Node::Break(b) => jump_level(b.level).is_none_or(|n| n > depth),
        Node::Continue(c) => jump_level(c.level).is_none_or(|n| n > depth + 1),
        _ => true,
    }
}

/// Lower a borrowed statement list to a sub-trace (a branch body). Shares the
/// per-statement lowering with the top-level scope walk.
pub(crate) fn lower_trace(statements: &[Statement<'_>]) -> Vec<Stmt> {
    let mut out = Vec::new();
    for s in statements {
        lower_stmt(s, &mut out);
    }
    out
}

/// Lower an expression PHP evaluates in statement position to a sub-trace: a
/// match-arm body (`… => <expr>`) and a `for` initialization are both one. The
/// expression reuses [`lower_expr_stmt`] (so an arm body that is `throw …` lowers
/// to a real [`StmtKind::Throw`] terminator), preceded by the entries a `match` in
/// value position inside it contributes (issue #430) — either is a statement
/// position by any other name, so it gets the same treatment [`lower_stmt`] gives
/// one.
fn lower_expr_position(expr: &Expression<'_>) -> Vec<Stmt> {
    let mut out = Vec::new();
    // A `match` that IS the expression is a statement position: `lower_expr_stmt`
    // structures it below, and hoisting it here too would walk its arms twice.
    if !matches!(expr.unparenthesized(), Expression::Match(_)) {
        scan_value_matches(&Node::Expression(expr), &mut out);
    }
    let st = lower_expr_stmt(expr);
    // This path bypasses `lower_stmt`, so it owns its own terminality fill
    // (ADR-0078, issue #199) — from the arm's expression, the same `expr_end` a
    // statement-position expression gets.
    let st = Stmt {
        span: to_span(expr.span()),
        end: expr_end(expr),
        has_terminator: subtree_has_function_exit(&Node::Expression(expr)),
        inner_exit: has_inner_exit(expr),
        // The arm body is an expression PHP evaluates for its value, not a
        // statement the author wrote (issue #320): `width($v)` as an arm of
        // `echo match (…)` lowers to a `StmtKind::Call` whose result the `echo`
        // consumes. Marked here, at the one site that mints these.
        value_position: true,
        ..st
    };
    let uses = if st.kind.is_structured() { None } else { statement_uses(expr) };
    hand_uses(&mut out, uses.as_deref());
    let st = Stmt { read_positions: read_positions_of_expr(expr, &st.kind), uses, ..st };
    let mut st = with_heap_fill(st, &Node::Expression(expr), &[expr]);
    if !st.kind.is_structured() {
        lower_pipe::beside(&mut st, &[expr], |_| lower_expr_stmt(expr).kind);
    }
    out.push(st);
    out
}

/// The trace entries a statement's **value-position** `match` expressions
/// contribute, pushed ahead of the statement that consumes them (issue #430).
///
/// A `match` whose result is consumed — `$r = match (…)`, `return match (…)`,
/// `echo match (…)`, `f(match (…))` — is the form nearly all real code uses, and
/// until it lowered here its arms were never walked at all: only the
/// statement-position path reached [`lower_match_stmt`], so every arm body was
/// invisible to the walk. The hoisted entry restores exactly what statement
/// position already had — per-arm first-match certainty, dead-arm marking, and
/// the diagnostics an arm body emits — and nothing else. The **value** the
/// `match` produces stays what it was: `lower_arg_value` still answers
/// [`ArgValue::Other`] for a `match` and `named_call` still answers `None`, so
/// the consuming statement's own value lane is untouched by this.
///
/// Only the positions whose expressions PHP evaluates in the statement's own
/// entry env are read — an expression statement, `return`, and the two `echo`
/// forms — the same boundary [`string_context_sites`] draws and for the same
/// reason. A `match` in an `if` condition or a loop header is evaluated in an env
/// this pass does not hold, and stays unstructured.
fn value_position_matches(s: &Statement<'_>, out: &mut Vec<Stmt>) {
    match s {
        Statement::Expression(es) => {
            // A `match` that IS the statement is a statement position, already
            // structured by `lower_expr_stmt`; hoisting it would double the walk.
            if matches!(es.expression.unparenthesized(), Expression::Match(_)) {
                return;
            }
            scan_value_matches(&Node::Expression(es.expression), out);
        }
        Statement::Return(r) => {
            if let Some(e) = r.value {
                scan_value_matches(&Node::Expression(e), out);
            }
        }
        Statement::Echo(e) => {
            for v in e.values.iter() {
                scan_value_matches(&Node::Expression(v), out);
            }
        }
        Statement::EchoTag(e) => {
            for v in e.values.iter() {
                scan_value_matches(&Node::Expression(v), out);
            }
        }
        _ => {}
    }
}

/// Collect the structured entries for every value-position `match` in one
/// expression subtree, in source order.
///
/// Two subtrees are never descended, each for its own reason:
///
/// * a nested function-like or class — a separate scope, lowered separately, and
///   its free variables are not this statement's env;
/// * the arms of a `match` this scan has already taken — [`lower_expr_position`] runs
///   the same hoist inside each arm, so descending here would walk them twice.
///
/// A `match` [`lower_match_stmt`] refuses contributes nothing and is not
/// descended either: all-or-nothing structuring is what makes the first-match and
/// no-`default`-throws rules sound, and an arm of an unstructured outer `match`
/// is not a position this walk can claim is reached.
fn scan_value_matches(node: &Node<'_, '_>, out: &mut Vec<Stmt>) {
    match node {
        Node::Function(_)
        | Node::Method(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        Node::Match(m) => {
            if let Some(mut st) = lower_match_stmt(m) {
                hoisted_heads(&mut st.kind);
                out.push(Stmt {
                    span: to_span(m.span()),
                    // The same terminality a statement-position `match` gets, off
                    // the same CST node (ADR-0078): a construct every arm of which
                    // throws does not fall through just because its result was
                    // about to be assigned.
                    end: match_end(m),
                    has_terminator: subtree_has_function_exit(node),
                    ..st
                });
            }
            return;
        }
        _ => {}
    }
    for child in children(node) {
        scan_value_matches(&child, out);
    }
}

/// The arm conditions of a hoisted `match`: the walk reaches them ahead of the statement
/// that evaluates the `match`, before the operands to its left run, so they are evaluated
/// in an env it does not hold and are recorded `Conditional` (ADR-0104's S4 amendment).
fn hoisted_heads(kind: &mut StmtKind) {
    let heads: Vec<&mut Header> = match kind {
        StmtKind::If { heads, .. } => heads.iter_mut().collect(),
        StmtKind::Match { arms, .. } => arms.iter_mut().map(|a| &mut a.head).collect(),
        _ => Vec::new(),
    };
    for head in heads {
        if let Some(st) = head.eval.as_mut() {
            st.read_sets_mut().for_each(ReadSet::conditional);
        }
    }
}

/// Structure a statement-position `match ($subject) { … }` (ADR-0031 Part B).
/// Returns `None` — falling back to `Opaque` — when neither shape fits: the
/// **by-value** shape ([`lower_match_by_value`], subject and every arm condition a
/// variable/literal) or the **guard-chain** shape ([`lower_match_guard_chain`],
/// `match (true)`/`match (false)` over conditions). Both are all-or-nothing:
/// partial structuring is unsound for the first-match and no-`default`-throws
/// rules.
///
/// The by-value shape is tried first, so nothing it already structures changes
/// meaning — `match (true) { true => …, false => … }` stays a by-value `match` on
/// a boolean subject, and the guard chain is reached only where the answer used to
/// be `Opaque`.
fn lower_match_stmt(m: &mago_syntax::cst::Match<'_>) -> Option<Stmt> {
    lower_match_by_value(m).or_else(|| lower_match_guard_chain(m))
}

/// The by-value `match`: subject and every arm condition lower to a
/// variable/literal, and the arms are compared against the subject with `===`.
/// `None` when any of them does not lower, or when more than one `default` arm is
/// present.
fn lower_match_by_value(m: &mago_syntax::cst::Match<'_>) -> Option<Stmt> {
    let subject = usable_operand(m.expression)?;
    // The subject is an operand of the statement evaluating the `match`, read there.
    let head = Header::none(to_span(m.expression.span()));
    let mut arms = Vec::new();
    let mut default: Option<Vec<Stmt>> = None;
    for arm in m.arms.iter() {
        match arm {
            mago_syntax::cst::MatchArm::Expression(a) => {
                let mut conditions = Vec::new();
                for c in a.conditions.iter() {
                    conditions.push(usable_operand(c)?);
                }
                let exprs: Vec<&Expression<'_>> = a.conditions.iter().copied().collect();
                let head = alternatives_header_of(&exprs);
                let trace = lower_expr_position(a.expression);
                arms.push(MatchArmT { conditions, head, trace, lands: None });
            }
            mago_syntax::cst::MatchArm::Default(a) => {
                if default.is_some() {
                    return None; // two defaults — give up (unreachable in valid PHP)
                }
                default = Some(lower_expr_position(a.expression));
            }
        }
    }
    let kind =
        StmtKind::Match { subject, head, arms, default, default_lands: None, loose: false };
    Some(Stmt::lowered(kind, Vec::new()))
}

/// Structure `match (true) { <guard> => …, … }` — an `if`/`elseif` chain written
/// in `match` syntax (issue #431) — as exactly that: a [`StmtKind::If`] whose
/// links are the arms in source order and whose `else` is the `default`.
///
/// The desugaring is the whole point. First-match order *is* `elseif` order, so
/// the arm walk, the accumulated subtraction every later arm and the `default`
/// inherit (ADR-0052's arm-wise negation), the guard vocabulary and the dead-branch
/// marking all arrive as the `if` path's, not as a second implementation of them.
/// `default` becomes the `else` wherever it is written, since PHP consults it only
/// when nothing else matched.
///
/// Three refusals, each all-or-nothing (`None` → the whole construct is `Opaque`):
///
/// * a subject that is not the literal `true`/`false`. `match ($x) { is_int($y) => … }`
///   is a *comparison* against `$x`, not a guard chain, and `match (1) { … }` likewise;
/// * an arm condition [`arm_cond_is_bool_valued`] refuses — `match` compares with
///   `===`, so reading the arm as its condition's truth is only sound where the two
///   agree;
/// * a second `default`.
///
/// `match (false)` is the same chain with every arm's sense inverted: the arm runs
/// when its condition is `false`, which is `!cond` for the conditions this accepts.
fn lower_match_guard_chain(m: &mago_syntax::cst::Match<'_>) -> Option<Stmt> {
    let sense = bool_literal_subject(m.expression)?;
    let mut links: Vec<(CondExpr, Vec<Stmt>)> = Vec::new();
    let mut heads = Vec::new();
    let mut default: Option<Vec<Stmt>> = None;
    for arm in m.arms.iter() {
        match arm {
            mago_syntax::cst::MatchArm::Expression(a) => {
                // `cond1, cond2 => …` takes the arm when EITHER holds, so the
                // conditions fold with `||` — after the per-condition inversion, so
                // `match (false) { a, b => … }` reads `!a || !b`.
                let mut cond: Option<CondExpr> = None;
                for c in a.conditions.iter() {
                    let one = guard_arm_cond(c, sense)?;
                    cond = Some(match cond {
                        None => one,
                        // The operand's own extent, so a decided earlier condition
                        // marks it dead.
                        Some(acc) => {
                            let span = OperandSpan(to_span(c.span()));
                            CondExpr::Or(Box::new(acc), Box::new(one), span)
                        }
                    });
                }
                let exprs: Vec<&Expression<'_>> = a.conditions.iter().copied().collect();
                heads.push(alternatives_header_of(&exprs));
                links.push((cond?, lower_expr_position(a.expression)));
            }
            mago_syntax::cst::MatchArm::Default(a) => {
                if default.is_some() {
                    return None; // two defaults — give up (unreachable in valid PHP)
                }
                default = Some(lower_expr_position(a.expression));
            }
        }
    }
    let mut links = links.into_iter();
    let (cond, then_trace) = links.next()?; // `match (true) { default => … }` is by-value
    let elseifs = links.collect();
    Some(Stmt::lowered(
        StmtKind::If { cond, then_trace, elseifs, else_trace: default, heads },
        Vec::new(),
    ))
}

/// Structural scan (issue #448, ADR-0088 §5's note) for `match (true)`/`match
/// (false)` guard chains with no `default` arm — the shape [`lower_match_guard_chain`]
/// desugars to [`StmtKind::If`] with `else_trace: None`. Populates
/// [`Scope::guard_chain_no_default`]; see that field's doc for why this lives
/// outside the trace IR rather than as a bit on [`StmtKind::If`] itself.
///
/// Authoritative rather than re-deriving the three refusals by hand: a `Match`
/// node's span is recorded exactly when [`lower_match_stmt`] — the same function
/// [`scan_value_matches`] and the statement-position lowering both call — answers
/// with an `If` carrying no `else`. Cheap: the re-lowering this calls is pure and
/// runs only on an actual `match` construct, and default-less `match (true)`
/// chains are rare.
///
/// Nested scopes are skipped, matching every sibling structural scan
/// (the site scan, `scan_owner_sites`); a `match` inside a live arm
/// is still reached, since only the outer construct's own arms are skipped by
/// [`lower_match_stmt`] itself, not this walk.
pub(crate) fn scan_guard_chain_no_default(node: &Node<'_, '_>, out: &mut Vec<Span>) {
    if let Node::Match(m) = node
        && !m.arms.iter().any(mago_syntax::cst::MatchArm::is_default)
        && matches!(
            lower_match_stmt(m),
            Some(Stmt { kind: StmtKind::If { else_trace: None, .. }, .. })
        )
    {
        out.push(to_span(m.span()));
        // Fall through (below) to descend into the arms too — they may hold
        // matches of their own.
    }
    if matches!(
        node,
        Node::Function(_)
            | Node::Closure(_)
            | Node::ArrowFunction(_)
            | Node::AnonymousClass(_)
            | Node::Class(_)
            | Node::Interface(_)
            | Node::Trait(_)
            | Node::Enum(_)
    ) {
        return;
    }
    for child in children(node) {
        scan_guard_chain_no_default(&child, out);
    }
}

/// `Some(true)` / `Some(false)` when the `match` subject is written as the literal
/// `true` / `false`, else `None`. Read off [`lower_cond_operand`] so a parenthesized
/// or case-varied spelling (`match (TRUE)`) answers the same as the bare one.
fn bool_literal_subject(expr: &Expression<'_>) -> Option<bool> {
    match lower_cond_operand(expr) {
        CondOperand::Literal(ArgValue::Bool(b)) => Some(b),
        _ => None,
    }
}

/// One arm condition of a guard chain, lowered by [`lower_cond`] — the very
/// lowering the `if` path uses — and inverted for a `match (false)` subject.
fn guard_arm_cond(expr: &Expression<'_>, sense: bool) -> Option<CondExpr> {
    let cond = lower_cond(expr);
    if !arm_cond_is_bool_valued(&cond) {
        return None;
    }
    Some(if sense { cond } else { CondExpr::Not(Box::new(cond)) })
}

/// May a `match (true)` arm be read as "its condition holds"?
///
/// `match` compares with `===`, so the arm runs on `<cond> === true` and the later
/// arms inherit `<cond> !== true` — which is the condition's negation **only where
/// the condition is boolean-valued**. `match (true) { $n => … }` is the shape that
/// makes the difference bite: `$n = 5` takes no arm, and reading the residue as
/// "`$n` is falsy" would hand every later arm and the `default` a narrowing PHP
/// never proved. So [`CondExpr::Truthy`] — the one lowered form whose truth set is
/// wider than `{true}` — is refused, and with it the whole construct.
///
/// `!`, `&&` and `||` yield `bool` in PHP whatever their operands are, comparisons
/// and `instanceof` and `isset` likewise, so those are unconditionally fine.
/// [`CondExpr::Opaque`] is fine for the opposite reason: it narrows nothing on
/// either side, so no reading of it can claim anything.
///
/// [`CondExpr::Call`] is the judgment call. A call in `match (true)` arm position
/// is a predicate in every idiom that works — a callee returning anything but
/// `bool` matches *no* arm at all, so the code would not be written — and refusing
/// calls would refuse `is_string($foo)`, the form the feature exists for. The
/// residual exposure is a non-`bool` callee that also carries
/// `@phpstan-assert-if-false` or an out-parameter (`preg_match(…) => …`), where the
/// no-match path would read the tag at a polarity PHP did not prove; measured at
/// zero occurrences across the public corpus.
fn arm_cond_is_bool_valued(cond: &CondExpr) -> bool {
    match cond {
        CondExpr::Cmp { .. }
        | CondExpr::Instanceof { .. }
        | CondExpr::Not(_)
        | CondExpr::And(..)
        | CondExpr::Or(..)
        | CondExpr::Isset { .. }
        | CondExpr::IssetVar { .. }
        | CondExpr::InstanceofDyn { .. }
        | CondExpr::Call { .. }
        | CondExpr::Opaque { .. } => true,
        CondExpr::Truthy(_) => false,
    }
}

/// Structure a `switch ($subject) { … }` (ADR-0031 Part B) into the same
/// [`StmtKind::Match`] node with `loose: true`. Returns `None` — falling back to
/// `Opaque` — unless the subject and every case condition lower to a
/// variable/literal AND every non-empty case but the last ends in a jump or a
/// terminator, with no fall-through into the next case ([`collect_switch_arms`]).
/// Empty case labels stack onto the following non-empty case as extra conditions
/// (`case 1: case 2: body`), matching PHP fall-through-to-the-body semantics; a
/// trailing `break;` is stripped (end-of-arm, not a trace terminator).
///
/// A jump inside a case is credited by its level (ADR-0103, `crate::lower_jump`): one
/// that lands on this switch's successor sets the arm's [`MatchArmT::lands`], and one
/// that leaves for an outer construct ends the arm like a `return`.
///
/// A `switch (true)` whose cases are not all variables and literals is offered to
/// [`lower_switch_true`] before it is given up (issue #928).
fn lower_switch(sw: &mago_syntax::cst::Switch<'_>) -> Option<Stmt> {
    let label = |e| Some((usable_operand(e)?, e));
    let by_value = usable_operand(sw.expression)
        .and_then(|subject| Some((subject, collect_switch_arms(sw, label)?)));
    let Some((subject, SwitchArms { arms, default })) = by_value else {
        return lower_switch_true(sw);
    };
    let arms = arms
        .into_iter()
        .map(|SwitchArm { labels, trace, lands }| {
            let exprs: Vec<&Expression<'_>> = labels.iter().map(|(_, e)| *e).collect();
            let head = alternatives_header_of(&exprs);
            let conditions = labels.into_iter().map(|(c, _)| c).collect();
            MatchArmT { conditions, head, trace, lands }
        })
        .collect();
    let (default, default_lands) = match default {
        Some(SwitchArm { trace, lands, .. }) => (Some(trace), lands),
        None => (None, None),
    };
    let head = header_of(&[sw.expression]);
    let kind = StmtKind::Match { subject, head, arms, default, default_lands, loose: true };
    Some(Stmt::lowered(kind, Vec::new()))
}

/// One arm of a structured `switch`: its labels (stacked empty labels in front; none
/// for the `default` body), its body, and the landing a jump in it owes the
/// successor.
struct SwitchArm<C> {
    labels: Vec<C>,
    trace: Vec<Stmt>,
    lands: Option<ArmLanding>,
}

/// The case arms of a structured `switch`, generic over what a case label lowers to,
/// and the `default` body when there is one.
struct SwitchArms<C> {
    arms: Vec<SwitchArm<C>>,
    default: Option<SwitchArm<C>>,
}

/// Read a `switch`'s cases into [`SwitchArms`], under the conditions
/// [`lower_switch`] documents: every label lowers through `lower_label`, and every
/// non-empty case but the last ends without running into the next one.
///
/// A case ends cleanly when its last statement is the switch's own `break` (or a
/// `continue` of level 1, which is one there), which is stripped, or when no path
/// runs off its end ([`case_body_ends`]).
/// The **last** non-empty case may also run off its end (ADR-0103 D4): only empty
/// labels follow it, so it leaves the switch exactly as a `break` does, and those
/// trailing labels stand for the no-op bodies they are — an empty arm, or an empty
/// `default`.
fn collect_switch_arms<'a, 'arena, C>(
    sw: &'a mago_syntax::cst::Switch<'arena>,
    lower_label: impl Fn(&'a Expression<'arena>) -> Option<C>,
) -> Option<SwitchArms<C>> {
    let mut arms: Vec<SwitchArm<C>> = Vec::new();
    let mut default: Option<SwitchArm<C>> = None;
    // Conditions of consecutive empty case labels, waiting to stack onto the next
    // non-empty case body; `pending_default` records an empty `default:` label.
    let mut pending: Vec<C> = Vec::new();
    let mut pending_default = false;

    let cases = sw.body.cases();
    let last = cases.len().checked_sub(1);
    let last_body = cases.iter().rposition(|c| !c.is_empty());
    for (position, case) in cases.iter().enumerate() {
        // The case's own label (None for `default`), rejected early if it does not
        // lower.
        let cond = match case.expression() {
            Some(e) => Some(lower_label(e)?),
            None => None,
        };
        if case.is_empty() {
            // An empty label falls through to the next case body: remember it.
            match cond {
                Some(c) => pending.push(c),
                None => {
                    if default.is_some() {
                        return None;
                    }
                    pending_default = true;
                }
            }
            continue;
        }
        let raw = case.statements();
        let (body, ends_break) = strip_trailing_break(raw);
        let trace = lower_trace(body);
        if !ends_break && Some(position) != last_body && !case_body_ends(body) {
            // The body would fall through to the next case, which structuring
            // cannot model.
            return None;
        }
        let arm = SwitchArm { labels: Vec::new(), trace, lands: arm_landing(body) };
        // Build this arm, stacking any pending empty-label conditions in front.
        match cond {
            Some(c) if !pending_default => {
                let mut labels = std::mem::take(&mut pending);
                labels.push(c);
                arms.push(SwitchArm { labels, ..arm });
            }
            // This body is (or is reached by fall-through from) `default:`. A default
            // that shares its body with case labels is the `else` only when it is the
            // last body: a later case could also match the shared labels first and
            // would then own a body this arm cannot give it, and treating the shared
            // body as the `else` would run it for a case the later label decides.
            _ => {
                if default.is_some()
                    || ((cond.is_some() || !pending.is_empty()) && Some(position) != last)
                {
                    return None;
                }
                default = Some(arm);
            }
        }
        pending.clear();
        pending_default = false;
    }
    // Trailing empty labels with no following body do nothing at runtime: a trailing
    // `default:` is an empty `default` (absorbing any labels stacked on it), trailing
    // `case`s an empty arm.
    if pending_default {
        if default.is_some() {
            return None;
        }
        default = Some(SwitchArm { labels: Vec::new(), trace: Vec::new(), lands: None });
    } else if !pending.is_empty() {
        arms.push(SwitchArm { labels: pending, trace: Vec::new(), lands: None });
    }
    Some(SwitchArms { arms, default })
}

/// Whether a `goto` from outside a lowered statement can land in it (see
/// [`Stmt::holds_label`]): a label, or an `if` or `try` with a sub-trace that holds
/// one. Read off the already-lowered sub-traces, so the fill is linear in the nest.
fn holds_label(kind: &StmtKind) -> bool {
    let any = |trace: &[Stmt]| trace.iter().any(|s| s.holds_label);
    match kind {
        StmtKind::Label { .. } => true,
        StmtKind::If { then_trace, elseifs, else_trace, .. } => {
            any(then_trace)
                || elseifs.iter().any(|(_, t)| any(t))
                || else_trace.as_deref().is_some_and(any)
        }
        StmtKind::Try { body, catches, finally, .. } => {
            any(body) || catches.iter().any(|c| any(&c.trace)) || finally.as_deref().is_some_and(any)
        }
        _ => false,
    }
}

/// Whether a case body that is not stripped of a `break` still cannot run into the
/// next case: [`block_end`] proves it has no edge off its end — every path ends in a
/// `return`/`throw`/`exit` or a jump (every `break`/`continue` leaves the case,
/// whatever its level, and one that lands is the arm's [`ArmLanding`]) — or its last
/// statement is a `goto`, which lowers as a barrier but never falls through.
fn case_body_ends(body: &[Statement<'_>]) -> bool {
    matches!(body.last(), Some(Statement::Goto(_))) || block_end(body) == BodyEnd::Terminates
}

/// Structure a `switch (true) { case <test>: … }` as the `if`/`elseif`/`else` chain it
/// is (issue #928). `true == <test>` holds exactly when `<test>` is truthy, so each case
/// label lowers as the condition an `if` would carry, stacked labels join with `||`, and
/// the `default` body — taken only when no case matches, wherever it is written — is the
/// `else`. Under [`collect_switch_arms`]'s conditions, so no case falls through into the
/// next.
///
/// An `if` has no landing edge to carry, so a chain with a case whose jump lands on
/// the successor ([`MatchArmT::lands`]) stays `Opaque`.
///
/// What this buys is the same guard discharge an `if` has: `case defined('X'): return X;`
/// is a call in guard position, folded and pruned as an `if` condition is. A `switch`
/// with no `case` at all (`default:` alone) stays `Opaque`.
fn lower_switch_true(sw: &mago_syntax::cst::Switch<'_>) -> Option<Stmt> {
    if bool_literal_subject(sw.expression) != Some(true) {
        return None;
    }
    let SwitchArms { arms, default } =
        collect_switch_arms(sw, |e| Some((lower_cond(e), to_span(e.span()), e)))?;
    if arms.iter().chain(&default).any(|a| a.lands.is_some()) {
        return None;
    }
    let mut heads = Vec::new();
    let mut links = arms.into_iter().map(|SwitchArm { labels, trace, .. }| {
        let exprs: Vec<&Expression<'_>> = labels.iter().map(|(_, _, e)| *e).collect();
        heads.push(alternatives_header_of(&exprs));
        let cond = labels
            .into_iter()
            .map(|(cond, span, _)| (cond, span))
            .reduce(|(acc, _), (one, span)| {
                (CondExpr::Or(Box::new(acc), Box::new(one), OperandSpan(span)), span)
            })
            .map(|(cond, _)| cond)
            .expect("an arm carries at least its own label");
        (cond, trace)
    });
    let (cond, then_trace) = links.next()?;
    let elseifs = links.collect();
    let else_trace = default.map(|d| d.trace);
    Some(Stmt::lowered(StmtKind::If { cond, then_trace, elseifs, else_trace, heads }, Vec::new()))
}

/// Lower an operand to a *usable* [`CondOperand`] — a bare variable, a literal, or
/// a class-constant/enum-case fetch — or `None` for anything else (a call,
/// property fetch, arithmetic). Used to gate whether the **by-value** shape of a
/// `match`/`switch` can be structured at all; a `match` this refuses is offered to
/// [`lower_match_guard_chain`] before it is given up as `Opaque`.
///
/// [`CondOperand::ClassConst`] used to refuse here too (issue #429), keeping every
/// enum `match`/`switch` opaque until the no-match path could subtract a case
/// (#439) and the throw-origin gate could tell an exhaustive chain from one
/// missing a case (issue #433, ADR-0088 §5). Both landed, so structuring
/// `case Suit::Hearts:` is sound now: measured on the public corpus at 184
/// `case X::C:` labels / 463 `X::C =>` arms with a 0-line A/B diff.
fn usable_operand(expr: &Expression<'_>) -> Option<CondOperand> {
    match lower_cond_operand(expr) {
        CondOperand::Other { .. } => None,
        operand => Some(operand),
    }
}

/// Split a case body into (body-without-its-own-break, ended-in-it): a trailing
/// `break;`/`break 1;`, or `continue;`/`continue 1;` (a `break` there, ADR-0103), is
/// stripped. Any other trailing jump stays in the body, where it lowers as a
/// [`StmtKind::LoopJump`] that ends the arm, and lands or not by its level.
fn strip_trailing_break<'a, 'arena>(
    raw: &'a [Statement<'arena>],
) -> (&'a [Statement<'arena>], bool) {
    match raw.split_last() {
        Some((last, rest)) if ends_own_switch(last) => (rest, true),
        _ => (raw, false),
    }
}

/// What an offset write or append invalidates besides its base (issue #641). The
/// total barrier used to mask everything else the statement could touch; once the
/// write clears only its base, the statement's other writers have to be named:
/// a by-ref call anywhere in it — the KEY included, since `const_key_offset_path`
/// admits any expression there — and an embedded assignment or increment on
/// either side (`$b[$s = 'k'] = 1`, `$b['k'] = $s++`). Echo's recipe exactly: the
/// calls with their evidence, the writes as opaque entries. The base itself is
/// not collected — `collect_assign_writes` reads only assignment lvalues, and
/// the lvalue here is the whole offset path, which is the base's own business.
fn offset_write_invalidation(
    whole: &Expression<'_>,
    a: &mago_syntax::cst::Assignment<'_>,
) -> Vec<InvalidatedVar> {
    let mut invalidated = call_invalidation(&Node::Expression(whole));
    note_embedded_writes(&Node::Expression(a.lhs), &mut invalidated);
    note_embedded_writes(&Node::Expression(a.rhs), &mut invalidated);
    invalidated
}

/// What an expression-statement operand can rebind (issue #694): the by-ref call
/// arguments [`call_invalidation`] names, plus every embedded assignment or
/// increment as an opaque entry — `$x = ($s = 'bar')`, `$x = $s++`,
/// `strlen($s = 'zz')`. The walk applies no nested assignment expression, so a
/// name missing here keeps its pre-statement value past the statement.
pub(crate) fn expr_invalidation(e: &Expression<'_>) -> Vec<InvalidatedVar> {
    let mut invalidated = call_invalidation(&Node::Expression(e));
    note_embedded_writes(&Node::Expression(e), &mut invalidated);
    invalidated
}

/// Record every name an embedded assignment or increment in `node` writes, each
/// as an opaque entry. A name the statement WRITES is not a by-value-argument
/// question at all: the write is the reason it is invalidated, no signature can
/// excuse it, so no site may vouch for it.
fn note_embedded_writes(node: &Node<'_, '_>, out: &mut Vec<InvalidatedVar>) {
    let mut writes = Vec::new();
    collect_assign_writes(node, &mut writes);
    for name in writes {
        note_occurrence(out, name, None);
    }
}

/// Lower an expression-statement to a trace entry.
pub(crate) fn lower_expr_stmt(expr: &Expression<'_>) -> Stmt {
    match expr.unparenthesized() {
        Expression::Assignment(a) => {
            if let Expression::Variable(Variable::Direct(dv)) = a.lhs.unparenthesized() {
                let var = strip_dollar(bytes_to_string(dv.name));
                // Only a plain `=` yields a value; compound ops (`+=`, `.=`, …)
                // make the variable unknown.
                let value = if a.operator.is_assign() { lower_arg_value(a.rhs) } else { ArgValue::Other };
                let invalidated = expr_invalidation(a.rhs);
                // `$x = f($s);` — carry the RHS call for propagation/descent.
                let call = if a.operator.is_assign() { own_call(a.rhs) } else { None };
                let span = to_span(a.lhs.span());
                Stmt::lowered(StmtKind::Assign { var, value, span, call }, invalidated)
            } else if let Expression::Access(Access::Property(pa)) = a.lhs.unparenthesized()
                && let Some((target_var, prop)) = prop_fetch_of(pa.object, &pa.property)
            {
                // `$var->prop = <rvalue>` / `$this->prop = <rvalue>` (ADR-0036). A
                // compound op (`+=`, `.=`, …) makes the property value unknown.
                let value = if a.operator.is_assign() { lower_arg_value(a.rhs) } else { ArgValue::Other };
                let value_call = if a.operator.is_assign() { named_call(a.rhs) } else { None };
                let invalidated = expr_invalidation(a.rhs);
                let span = to_span(a.lhs.span());
                let kind = StmtKind::PropAssign { target_var, prop, value, value_call, span };
                Stmt::lowered(kind, invalidated)
            } else if let Expression::Access(Access::Property(pa)) = a.lhs.unparenthesized()
                && let Some((recv, prop)) = const_prop_fetch_of(pa.object, &pa.property)
            {
                // `CONST->prop = <rvalue>` / `Foo::BAR->prop = <rvalue>` (issue #1154): a
                // const-receiver write. The walk reads it as the barrier it was lowered to
                // before, so it carries no invalidation, as that barrier did.
                let value = if a.operator.is_assign() { lower_arg_value(a.rhs) } else { ArgValue::Other };
                let value_call = if a.operator.is_assign() { named_call(a.rhs) } else { None };
                let span = to_span(a.lhs.span());
                let kind = StmtKind::ConstPropAssign { recv, prop, value, value_call, span };
                Stmt::lowered(kind, Vec::new())
            } else if a.operator.is_assign()
                && let Some(base) = append_base(a.lhs)
            {
                // `$var[] = …` (ADR-0062 Amendment K, issue #636). The index is
                // not in the source at all — PHP picks it — so this carries no
                // key and the walk computes the landing index from the base's
                // own witnessed key sequence.
                let invalidated = offset_write_invalidation(expr, a);
                let value = lower_arg_value(a.rhs);
                Stmt::lowered(StmtKind::OffsetAppend { base, value }, invalidated)
            } else if a.operator.is_assign()
                && let Some((base, keys)) = const_key_offset_path(a.lhs)
            {
                // `$var[<lit>] = …` / `$var[<lit>][<lit>] = …` (ADR-0062 A-G8).
                // Still a barrier in the walk — see `StmtKind::OffsetWrite` — but
                // one that names the base and key so the shape lane survives it.
                let invalidated = offset_write_invalidation(expr, a);
                let value = lower_arg_value(a.rhs);
                Stmt::lowered(StmtKind::OffsetWrite { base, keys, value }, invalidated)
            } else if a.operator.is_assign()
                && let Some(reads) = destructure_reads(a.lhs)
            {
                // `[$a, $b] = <source>;` / `list($a, $b) = <source>;` (issue #288).
                // Barrier semantics for the targets, plus the source's own reads —
                // see `StmtKind::Destructure`.
                let invalidated = expr_invalidation(a.rhs);
                let source = lower_arg_value(a.rhs);
                let call = named_call(a.rhs);
                let span = to_span(a.lhs.span());
                Stmt::lowered(StmtKind::Destructure { source, call, reads, span }, invalidated)
            } else {
                // Assignment to a non-simple lvalue (`$a[] = …`, `$a[$i] = …`,
                // `$o->$p = …`, `$a->b->c = …`, `Foo::$s = …`). Barrier (the sound
                // floor); a by-ref property alias `$r = &$x->p` is caught by the
                // poison family above.
                Stmt::lowered(StmtKind::Barrier, Vec::new())
            }
        }
        Expression::Pipe(p) if lower_pipe::reading() => lower_pipe::with_call(p, lower_expr_stmt),
        Expression::Call(Call::Function(fc)) => {
            // `assert(<expr>)` — a statement-position assert whose argument lowers to
            // a condition (ADR-0052 §5). `assert` is a pure by-value builtin (it never
            // mutates its argument by reference), so the narrowed variables carry no
            // call invalidation — only what the argument itself writes
            // (`assert(($s = f()) !== null)`, issue #694); a non-lowerable argument
            // falls back to a plain `Call`.
            if let Some(cond) = assert_stmt_cond(fc) {
                let mut invalidated = Vec::new();
                note_embedded_writes(&Node::Expression(expr), &mut invalidated);
                Stmt::lowered(StmtKind::Assert { cond }, invalidated)
            } else {
                let invalidated = expr_invalidation(expr);
                Stmt::lowered(StmtKind::Call(lower_call(fc)), invalidated)
            }
        }
        // Statement-level method / static / constructor calls. A resolvable
        // receiver becomes a `Call`; a dynamic one is a `Barrier` (but its
        // call-var invalidation is still collected below via the fallthrough).
        Expression::Call(Call::Method(_) | Call::NullSafeMethod(_) | Call::StaticMethod(_))
        | Expression::Instantiation(_) => match named_call(expr) {
            Some(call) => {
                let invalidated = expr_invalidation(expr);
                Stmt::lowered(StmtKind::Call(call), invalidated)
            }
            None => {
                let invalidated = expr_invalidation(expr);
                Stmt::lowered(StmtKind::Barrier, invalidated)
            }
        },
        // A statement-position `match` (ADR-0031 Part B): structure its arms when
        // the subject and every arm condition lower to a variable/literal, or when
        // it is a `match (true)`/`match (false)` guard chain; else fall back to
        // `Opaque` over the whole subtree (partial structuring is unsound for the
        // first-match / no-default-throws rules).
        Expression::Match(m) => lower_match_stmt(m).unwrap_or_else(|| {
            let node = Node::Expression(expr);
            let (writes, reads, poisons, may_return) = opaque_sets(&node);
            Stmt::lowered(StmtKind::Opaque { writes, reads, poisons, may_return }, Vec::new())
        }),
        // `throw <expr>;` — a trace terminator (ADR-0031). Variables the thrown
        // expression hands to a call are still invalidated (by-ref conservatism),
        // though the terminator makes anything after it unreachable.
        Expression::Throw(t) => {
            let invalidated = expr_invalidation(t.exception);
            Stmt::lowered(StmtKind::Throw { span: to_span(expr.span()) }, invalidated)
        }
        // `exit;` / `die;` — a trace terminator (ADR-0019 never-returns).
        Expression::Construct(Construct::Exit(_) | Construct::Die(_)) => {
            Stmt::lowered(StmtKind::Exit { span: to_span(expr.span()) }, Vec::new())
        }
        // `print e;` is `echo e;` that also yields 1, which the statement discards: the
        // same operand call and the same invalidation, and the env survives it (as a
        // `Barrier` it cleared every known value, whatever its operand did).
        Expression::Construct(Construct::Print(p)) => {
            let calls = own_call(p.value).into_iter().collect();
            Stmt::lowered(StmtKind::Echo(calls), expr_invalidation(p.value))
        }
        // A pure expression writes nothing (`1;`, `$i;`, a literal match arm): the
        // empty `Echo` is the no-op entry, which keeps its `guards` and `runs` and
        // leaves the env alone. The table is on [`crate::lower_pure`] (issue #946).
        _ if is_pure_expr(expr) => Stmt::lowered(StmtKind::Echo(Vec::new()), Vec::new()),
        _ => Stmt::lowered(StmtKind::Barrier, Vec::new()),
    }
}

/// Collect the names of bare local variables passed as an argument to any call
/// within `node`. Used to invalidate those variables after the statement.
///
/// A function body's statements go through this twice — once building the
/// callback map, once building the receiver-write set — so the per-entry result
/// is memoized (issue #484). The cached list is merged with the same
/// first-occurrence dedup the walk applies, so a shared `out` accumulating
/// across statements reads identically either way.
pub(crate) fn collect_call_vars(node: &Node<'_, '_>, out: &mut Vec<String>) {
    let key = if memo::enabled() { memo::node_key(node) } else { None };
    let Some(key) = key else {
        collect_call_vars_walk(node, out);
        return;
    };
    if let Some(cached) = memo::call_vars_lookup(key) {
        merge_names(out, &cached);
        return;
    }
    let mut fresh = Vec::new();
    collect_call_vars_walk(node, &mut fresh);
    merge_names(out, &fresh);
    memo::call_vars_store(key, Rc::new(fresh));
}

/// First-occurrence-order union, the dedup [`collect_call_vars_walk`] applies
/// name by name.
fn merge_names(out: &mut Vec<String>, names: &[String]) {
    merge_names_except(out, names, &[]);
}

/// [`merge_names`] leaving out every name in `except`. Hashed, so merging a deep
/// `try`'s memoized names is linear in the two lists rather than their product
/// (issue #943's review): the name lists grow with the nesting.
fn merge_names_except(out: &mut Vec<String>, names: &[String], except: &[String]) {
    let mut seen: HashSet<String> = out.iter().chain(except).cloned().collect();
    for name in names {
        if seen.insert(name.clone()) {
            out.push(name.clone());
        }
    }
}

/// The uncached walk behind [`collect_call_vars`].
fn collect_call_vars_walk(node: &Node<'_, '_>, out: &mut Vec<String>) {
    // A `try` answers from the per-parse memo (see `memo::TryScan`).
    if let Node::Try(t) = node
        && let Some(names) = memo::try_names(t, TryScan::CallVars, || {
            let mut fresh = Vec::new();
            for child in children(node) {
                collect_call_vars_walk(&child, &mut fresh);
            }
            fresh
        })
    {
        merge_names(out, &names);
        return;
    }
    let arguments = match node {
        Node::FunctionCall(c) => Some(&c.argument_list),
        Node::MethodCall(c) => Some(&c.argument_list),
        Node::NullSafeMethodCall(c) => Some(&c.argument_list),
        Node::StaticMethodCall(c) => Some(&c.argument_list),
        // `new C($x)` — a constructor can take `&$x` like any call (issue #678).
        Node::Instantiation(i) => i.argument_list.as_ref(),
        _ => None,
    };
    if let Some(list) = arguments {
        for arg in list.arguments.iter() {
            if let Expression::Variable(Variable::Direct(dv)) = arg.value().unparenthesized() {
                let name = strip_dollar(bytes_to_string(dv.name));
                if !out.contains(&name) {
                    out.push(name);
                }
            } else if let Some(GlobalsKey::Literal(name)) = argument_globals(arg.value())
                && !out.contains(&name)
            {
                // `f($GLOBALS['x'])` hands global `x` to the call (issue #902).
                out.push(name);
            }
        }
    }
    for child in children(node) {
        collect_call_vars_walk(&child, out);
    }
}

/// The [`InvalidatedVar`] entries a trace entry carries: every variable the
/// subtree hands to a call, one entry per name in first-occurrence order, each
/// carrying its provable sites or the opaque verdict (ADR-0070). Every
/// construction site takes the whole answer from this one walk, so a name and
/// its evidence can never be computed over different subtrees.
pub(crate) fn call_invalidation(node: &Node<'_, '_>) -> Vec<InvalidatedVar> {
    let mut invalidated = Vec::new();
    scan_invalidated(node, &mut invalidated, false);
    invalidated
}

/// The one walk behind [`Stmt::invalidated`]: [`collect_call_vars`]'s shape —
/// same five call nodes, same descent — but recording each occurrence's evidence
/// on the name's entry as it collects it, so the name set and its evidence are
/// one answer by construction. A describable occurrence appends a
/// `(callee, position)` site; an unprovable one marks the entry opaque,
/// discarding every site it has and refusing it any future one.
///
/// Beyond the bare `$v` argument the two walks share, this one also recognizes
/// an argument spelled as a pure offset chain (`$v[0]`, `$v['k'][1]`, …) and
/// records the chain's ROOT under the same site/opaque rules (issue #609): a
/// by-ref parameter at that position writes through the reference into the
/// element, so the enclosing array's binding is what the statement may change.
/// `collect_call_vars` deliberately does not follow — its consumers (the
/// `Opaque` write set, receiver/callback/rethrow conservatism) each cover the
/// root through their own read or heap channels.
///
/// Unprovable, and therefore opaque (kept on the blanket drop):
///
/// * a method/nullsafe-method/static-method call — receiver mutability is a
///   separate question (ADR-0070 §4) and no `NameRef` names the target anyway;
/// * a constructor call (`new C($a)`, issue #678) — the by-value gate resolves
///   functions only, so no site describes a constructor parameter;
/// * a dynamic function callee (`$f($a)`, `($o->cb)($a)`) — nothing to resolve;
/// * an argument list carrying a **named** or **spread** argument, or a
///   first-class callable (`f(...)`) — positional mapping is defeated;
/// * an occurrence inside a nested function-like body (`nested`) — a different
///   variable scope, still collected (blanket-drop conservatism) but no site may
///   vouch for it.
///
/// Language constructs (`isset`, `empty`, `unset`, `list`, `eval`, `exit`) are not
/// call nodes and never reach this walk.
fn scan_invalidated(node: &Node<'_, '_>, out: &mut Vec<InvalidatedVar>, nested: bool) {
    let nested = nested
        || matches!(
            node,
            Node::Function(_)
                | Node::Closure(_)
                | Node::ArrowFunction(_)
                | Node::AnonymousClass(_)
                | Node::Class(_)
                | Node::Interface(_)
                | Node::Trait(_)
                | Node::Enum(_)
        );
    let arguments = match node {
        Node::FunctionCall(c) => {
            let callee = match c.function {
                Expression::Identifier(id) => Some(name_ref(id)),
                _ => None,
            };
            Some((&c.argument_list, callee))
        }
        Node::MethodCall(c) => Some((&c.argument_list, None)),
        Node::NullSafeMethodCall(c) => Some((&c.argument_list, None)),
        Node::StaticMethodCall(c) => Some((&c.argument_list, None)),
        Node::Instantiation(i) => i.argument_list.as_ref().map(|l| (l, None)),
        _ => None,
    };
    if let Some((list, callee)) = arguments {
        // One named or spread argument anywhere makes every index in the list
        // unreliable, so the verdict is taken over the whole list, not per
        // argument.
        let all_positional = list
            .arguments
            .iter()
            .all(|a| matches!(a, Argument::Positional(p) if p.ellipsis.is_none()));
        for (position, arg) in list.arguments.iter().enumerate() {
            let var = match arg.value().unparenthesized() {
                Expression::Variable(Variable::Direct(dv)) => {
                    Some(strip_dollar(bytes_to_string(dv.name)))
                }
                other => offset_argument_root(other),
            };
            if let Some(var) = var {
                let site = match &callee {
                    Some(c) if all_positional && !nested => Some((c.clone(), position as u32)),
                    _ => None,
                };
                note_occurrence(out, var, site);
            }
        }
    }
    for child in children(node) {
        scan_invalidated(&child, out, nested);
    }
}

/// The direct-variable root of an argument spelled as a pure offset chain
/// (`$v[0]`, `$v['k'][1]`, …), or `None` for any other expression (issue #609).
///
/// A by-ref parameter at such a position writes through the reference into the
/// element, so the enclosing array's binding is what the statement may change;
/// the chain's keys are reads and record nothing. A chain that passes through
/// anything but offsets on its way to a variable (`$o->p[0]`, `f()[0]`,
/// `$s[0]->p`) roots in a different carrier — the heap's, or nobody's — and
/// stays unrecorded: the value such a callee can reach is shared object state,
/// never the local binding this channel forgets.
fn offset_argument_root(expr: &Expression<'_>) -> Option<String> {
    // `$GLOBALS['x'][…]` roots in global `x`, not in the `GLOBALS` table (issue #902).
    if let Some(GlobalsKey::Literal(name)) = argument_globals(expr) {
        return Some(name);
    }
    let mut e = expr;
    let mut through_offset = false;
    while let Expression::ArrayAccess(aa) = e {
        through_offset = true;
        e = aa.array.unparenthesized();
    }
    match e {
        Expression::Variable(Variable::Direct(dv)) if through_offset => {
            Some(strip_dollar(bytes_to_string(dv.name)))
        }
        _ => None,
    }
}

/// Record one occurrence of `name` on its [`InvalidatedVar`] entry (created on
/// first sight, so entries keep first-occurrence order): a provable occurrence
/// carries its `(callee, position)` site, an unprovable one (`None`) marks the
/// entry opaque. Maintained here and nowhere else — turning opaque discards
/// sites already gathered, and a site arriving after the verdict is dropped.
fn note_occurrence(out: &mut Vec<InvalidatedVar>, name: String, site: Option<(NameRef, u32)>) {
    let entry = match out.iter().position(|e| e.name == name) {
        Some(i) => &mut out[i],
        None => {
            out.push(InvalidatedVar { name, opaque: false, sites: Vec::new() });
            out.last_mut().expect("just pushed")
        }
    };
    match site {
        Some(s) if !entry.opaque => entry.sites.push(s),
        Some(_) => {}
        None => {
            entry.opaque = true;
            entry.sites.clear();
        }
    }
}

/// Collect the names of variables a subtree may **write** — over-approximated,
/// which is always sound (it only makes the walk forget more). Covers every
/// assignment lvalue, compound assignment, increment/decrement, `foreach`
/// value/key binding, `catch` parameter, `list()`/array destructuring target,
/// and `unset` target. Does **not** descend into nested function-like bodies (separate
/// scopes); their internal writes are not the enclosing construct's concern.
pub(crate) fn collect_assign_writes(node: &Node<'_, '_>, out: &mut Vec<String>) {
    // A `try` answers from the per-parse memo (see `memo::TryScan`).
    if let Node::Try(t) = node
        && let Some(names) = memo::try_names(t, TryScan::AssignWrites, || {
            let mut fresh = Vec::new();
            for child in children(node) {
                collect_assign_writes(&child, &mut fresh);
            }
            fresh
        })
    {
        merge_names(out, &names);
        return;
    }
    // A write through `$GLOBALS['lit']` is a write of `lit` (issue #902).
    push_globals_writes(node, out);
    match node {
        // Any direct variable in an assignment lvalue is a write target
        // (`$a[$i] = …` over-collects `$i` too — sound). Recurse into the rhs
        // for nested writes/increments; the lhs is handled here in full.
        Node::Assignment(a) => {
            collect_direct_vars(&Node::Expression(a.lhs), out);
            collect_assign_writes(&Node::Expression(a.rhs), out);
            return;
        }
        // `++$x` / `--$x` write their operand; other prefix operators do not.
        Node::UnaryPrefix(u) => {
            if matches!(
                u.operator,
                UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_)
            ) {
                collect_direct_vars(&Node::Expression(u.operand), out);
            }
        }
        // `$x++` / `$x--` (the only postfix operators) write their operand.
        Node::UnaryPostfix(u) => collect_direct_vars(&Node::Expression(u.operand), out),
        // `unset($x)` removes the binding and `unset($a['k'])` rewrites the array
        // (issue #685): each target is collected as an assignment lvalue is, keys
        // included.
        Node::Unset(u) => {
            for target in u.values.iter() {
                collect_direct_vars(&Node::Expression(target), out);
            }
            return;
        }
        // `foreach ($it as &$v)` writes THROUGH its subject: every element the
        // body assigns to `$v` lands in `$it`, and the alias outlives the loop. The
        // subject is a write of the construct (issue #677) — the one thing that
        // keeps an enclosing loop's entry env from reading `$it` as the literal it
        // was before the aliased iteration rewrote it. The targets are collected by
        // the arms below through the ordinary recursion.
        Node::Foreach(fe) => {
            if fe.target.value().is_reference() {
                collect_direct_vars(&Node::Expression(fe.expression), out);
            }
        }
        // `foreach ($it as $v)` / `foreach ($it as $k => $v)` bind their targets.
        Node::ForeachValueTarget(t) => {
            collect_direct_vars(&Node::Expression(t.value), out);
            return;
        }
        Node::ForeachKeyValueTarget(t) => {
            collect_direct_vars(&Node::Expression(t.key), out);
            collect_direct_vars(&Node::Expression(t.value), out);
            return;
        }
        // `catch (T $e)` binds the exception variable; recurse into the block.
        Node::TryCatchClause(c) => {
            if let Some(v) = &c.variable {
                let name = strip_dollar(bytes_to_string(v.name));
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        // Nested scopes are their own concern — do not count their writes.
        Node::Function(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => {}
    }
    for child in children(node) {
        collect_assign_writes(&child, out);
    }
}

/// Collect every direct variable name (`$x` → `x`) anywhere in a subtree. Used
/// for assignment-lvalue / binding positions where over-collection is intended.
pub(crate) fn collect_direct_vars(node: &Node<'_, '_>, out: &mut Vec<String>) {
    if let Node::DirectVariable(dv) = node {
        let name = strip_dollar(bytes_to_string(dv.name));
        if !out.contains(&name) {
            out.push(name);
        }
    }
    for child in children(node) {
        collect_direct_vars(&child, out);
    }
}

/// Collect the **read set** of an `Opaque` construct: every direct variable
/// mentioned anywhere in the subtree (conditions, call arguments, expressions)
/// that is not already a `write`. Over-collection is sound (it only forgets
/// more). Nested function-like bodies are their own scopes and are **not**
/// descended, exactly as [`collect_assign_writes`] treats them.
pub(crate) fn collect_read_vars(node: &Node<'_, '_>, writes: &[String], out: &mut Vec<String>) {
    // A `try` answers from the per-parse memo (see `memo::TryScan`): every name it
    // mentions, filtered here by this caller's `writes` as the walk filters it.
    if let Node::Try(t) = node
        && let Some(names) = memo::try_names(t, TryScan::Mentioned, || {
            let mut fresh = Vec::new();
            for child in children(node) {
                collect_read_vars(&child, &[], &mut fresh);
            }
            fresh
        })
    {
        merge_names_except(out, &names, writes);
        return;
    }
    match node {
        Node::DirectVariable(dv) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            if !writes.contains(&name) && !out.contains(&name) {
                out.push(name);
            }
        }
        // Nested scopes are their own concern — do not read their internals.
        Node::Function(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => {}
    }
    for child in children(node) {
        collect_read_vars(&child, writes, out);
    }
}

/// Collect one [`ForeachSite`] per `foreach` statement in the subtree, in source
/// order (ADR-0076 §4: **every** `foreach` is a candidate, so the transform's
/// refusal distribution measures its own narrowness).
///
/// `scope_end` is the end offset of the enclosing **variable** scope, refreshed
/// whenever the walk enters a function-like body — PHP's variable scope is the
/// function, the region an iteration variable can outlive the loop in.
///
/// Sibling order comes straight from [`Node::children`]: every statement-sequence
/// container emits its statements as consecutive `Node::Statement` children, so
/// the statement preceding a `foreach` is whichever came before it here.
pub(crate) fn collect_foreach_sites(node: &Node<'_, '_>, scope_end: u32, out: &mut Vec<ForeachSite>) {
    let scope_end = match node {
        Node::Function(_)
        | Node::Method(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::PropertyHook(_) => to_span(node.span()).end,
        _ => scope_end,
    };
    let mut prev: Option<&Statement<'_>> = None;
    for child in children(node) {
        if let Node::Statement(s) = child {
            if let Statement::Foreach(fe) = s {
                out.push(lower_foreach_site(fe, to_span(s.span()), prev, scope_end));
            }
            prev = Some(s);
        }
        collect_foreach_sites(&child, scope_end, out);
    }
}

// invalid operands (ADR-0078, issue #191)

/// Collect every arithmetic/bitwise/shift operator application in the file, in
/// pre-order (ADR-0078, issue #191). Recursion is unconditional, matching
/// [`collect_array_literal_sites`]: a site nested in a call argument, an array
/// element or a closure body is still found — `enclosing_body` on each site is
/// what keeps a closure's site from being judged against the enclosing scope's
/// env, not a truncated walk.
///
/// Pre-order plus source-ordered children means the output is sorted by span
/// start, the ordering [`SourceTree::operand_sites`] promises.
pub(crate) fn collect_operand_sites(node: &Node<'_, '_>, body: Option<Span>, out: &mut Vec<OperandSite>) {
    // The innermost enclosing function-like body, refreshed on entry exactly as
    // `collect_foreach_sites` refreshes `scope_end` — PHP's variable scope is
    // the function, and this field's whole job is to name that scope.
    let body = match node {
        Node::Function(_)
        | Node::Method(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::PropertyHook(_) => Some(to_span(node.span())),
        _ => body,
    };
    match node {
        Node::Binary(b) => {
            if let Some(op) = binary_operand_op(&b.operator) {
                out.push(OperandSite {
                    span: to_span(node.span()),
                    kind: OperandSiteKind::Binary {
                        op,
                        lhs: lower_arg_value(b.lhs),
                        rhs: lower_arg_value(b.rhs),
                    },
                    enclosing_body: body,
                });
            }
        }
        Node::UnaryPrefix(u) => {
            if let Some(op) = unary_operand_op(&u.operator) {
                out.push(OperandSite {
                    span: to_span(node.span()),
                    kind: OperandSiteKind::Unary { op, operand: lower_arg_value(u.operand) },
                    enclosing_body: body,
                });
            }
        }
        _ => {}
    }
    for child in children(node) {
        collect_operand_sites(&child, body, out);
    }
}

/// The [`BinaryOperandOp`] of a CST binary operator, or `None` for an operator
/// whose operand types PHP never refuses fatally — see [`OperandSite`] for why
/// concatenation, the comparisons and the logical operators are all `None`.
fn binary_operand_op(op: &BinaryOperator<'_>) -> Option<BinaryOperandOp> {
    match op {
        BinaryOperator::Addition(_) => Some(BinaryOperandOp::Add),
        BinaryOperator::Subtraction(_) => Some(BinaryOperandOp::Sub),
        BinaryOperator::Multiplication(_) => Some(BinaryOperandOp::Mul),
        BinaryOperator::Division(_) => Some(BinaryOperandOp::Div),
        BinaryOperator::Modulo(_) => Some(BinaryOperandOp::Mod),
        BinaryOperator::Exponentiation(_) => Some(BinaryOperandOp::Pow),
        BinaryOperator::BitwiseAnd(_) => Some(BinaryOperandOp::BitAnd),
        BinaryOperator::BitwiseOr(_) => Some(BinaryOperandOp::BitOr),
        BinaryOperator::BitwiseXor(_) => Some(BinaryOperandOp::BitXor),
        BinaryOperator::LeftShift(_) => Some(BinaryOperandOp::ShiftLeft),
        BinaryOperator::RightShift(_) => Some(BinaryOperandOp::ShiftRight),
        _ => None,
    }
}

/// The [`UnaryOperandOp`] of a CST unary prefix operator. `!`, the casts, `@`,
/// `&` and `++`/`--` are all `None` (see [`OperandSite`]).
fn unary_operand_op(op: &UnaryPrefixOperator<'_>) -> Option<UnaryOperandOp> {
    match op {
        UnaryPrefixOperator::Negation(_) => Some(UnaryOperandOp::Minus),
        UnaryPrefixOperator::Plus(_) => Some(UnaryOperandOp::Plus),
        UnaryPrefixOperator::BitwiseNot(_) => Some(UnaryOperandOp::BitNot),
        _ => None,
    }
}

// end invalid operands (ADR-0078, issue #191)

/// Collect every literal array expression in the file, file-wide, including
/// nested ones (issue #187) — recursion is unconditional, matching
/// [`collect_foreach_sites`], so an array literal nested inside another
/// array's value, a call argument, a closure body, … is still found.
pub(crate) fn collect_array_literal_sites(node: &Node<'_, '_>, out: &mut Vec<ArrayLiteralSite>) {
    match node {
        Node::Array(a) => out.push(lower_array_literal_site(a.elements.iter())),
        Node::LegacyArray(a) => out.push(lower_array_literal_site(a.elements.iter())),
        _ => {}
    }
    for child in children(node) {
        collect_array_literal_sites(&child, out);
    }
}

/// Lower one array literal's elements to their [`ArrayLiteralSite`] shape.
/// Purely syntactic: only the key side is resolved (`lower_array_key`'s
/// coercion); the value side is never lowered or evaluated.
fn lower_array_literal_site<'a>(
    elements: impl Iterator<Item = &'a ArrayElement<'a>>,
) -> ArrayLiteralSite {
    let elements = elements
        .map(|el| {
            let span = to_span(el.span());
            let key = match el {
                ArrayElement::Value(_) => Some(ArrayKey::Auto),
                ArrayElement::KeyValue(kv) => lower_array_key(kv.key),
                // A spread contributes an unknown number of unknown keys; a
                // destructuring hole (only ever seen in `list()` lvalue position,
                // never a legal literal) contributes none — both `None`, the same
                // "no knowable key here" the fold gate uses for an unresolvable key.
                ArrayElement::Variadic(_) | ArrayElement::Missing(_) => None,
            };
            ArrayLiteralElement { key, span }
        })
        .collect();
    ArrayLiteralSite { elements }
}

/// Lower one `foreach` into its [`ForeachSite`] shape. Purely syntactic — every
/// field is a fact about how the loop is *written*.
fn lower_foreach_site(
    fe: &mago_syntax::cst::Foreach<'_>,
    span: Span,
    prev: Option<&Statement<'_>>,
    scope_end: u32,
) -> ForeachSite {
    let target = &fe.target;
    let value = target.value();
    ForeachSite {
        span,
        subject: direct_var_name(fe.expression),
        key_binding: target.key().is_some(),
        by_ref_binding: value.is_reference(),
        // A by-ref target's operand is still a variable; the by-ref flag is the
        // refusal-bearing fact, so the name is reported either way.
        value_var: direct_var_name(strip_reference(value)),
        body: lower_foreach_body(&fe.body),
        prev_stmt: prev.map(lower_prev_stmt),
        scope_end,
    }
}

/// The variable name of an expression that is exactly `$name` (no `$`); `None`
/// for every other expression, including `$$name` and `${…}`.
fn direct_var_name(expr: &Expression<'_>) -> Option<String> {
    match expr {
        Expression::Variable(Variable::Direct(dv)) => {
            Some(strip_dollar(bytes_to_string(dv.name)))
        }
        _ => None,
    }
}

/// Peel a leading `&` off a by-reference binding target, so the bound name is
/// still readable.
fn strip_reference<'a, 'arena: 'a>(expr: &'a Expression<'arena>) -> &'a Expression<'arena> {
    match expr {
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Reference(_)) => {
            u.operand
        }
        _ => expr,
    }
}

/// Reduce the statement preceding a `foreach` to the adjacency rule's inputs
/// (ADR-0076 §3): is it an assignment, to which variable, and is the right-hand
/// side an empty array literal?
fn lower_prev_stmt(s: &Statement<'_>) -> PrevStmt {
    let span = to_span(s.span());
    let Statement::Expression(es) = s else {
        return PrevStmt { span, assign_target: None, assigns_empty_array: false };
    };
    let Expression::Assignment(a) = es.expression else {
        return PrevStmt { span, assign_target: None, assigns_empty_array: false };
    };
    if !a.operator.is_assign() {
        return PrevStmt { span, assign_target: None, assigns_empty_array: false };
    }
    PrevStmt {
        span,
        assign_target: direct_var_name(a.lhs),
        assigns_empty_array: is_empty_array_literal(a.rhs),
    }
}

/// Whether an expression is an empty array literal — `[]` or `array()`.
fn is_empty_array_literal(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::Array(a) => a.elements.is_empty(),
        Expression::LegacyArray(a) => a.elements.is_empty(),
        _ => false,
    }
}

/// Lower a `foreach` body to its [`ForeachBodyShape`].
///
/// The braced form `foreach (…) { … }` arrives as a single `Statement::Block`, so
/// the block is unwrapped: `{ $out[] = $x; }` is a **one**-statement body, not a
/// one-block one. A `Noop` (`foreach (…) ;`) is an empty body, not one-statement.
fn lower_foreach_body(body: &mago_syntax::cst::ForeachBody<'_>) -> ForeachBodyShape {
    let raw: &[Statement<'_>] = match body.statements() {
        [Statement::Block(b)] => b.statements.as_slice(),
        other => other,
    };
    let statements: Vec<&Statement<'_>> =
        raw.iter().filter(|s| !matches!(s, Statement::Noop(_))).collect();
    let append = match statements.as_slice() {
        [only] => lower_append_stmt(only),
        _ => None,
    };
    let early_exit =
        statements.iter().copied().any(|s| body_has_early_exit(&Node::Statement(s)));
    ForeachBodyShape { stmt_count: statements.len(), append, early_exit }
}

/// Lower a statement that is exactly `$acc[] = <expr>;` into an [`AppendStmt`];
/// `None` for anything else (a compound `.=`, an offset write `$acc[$k] = …`, a
/// non-variable base, a call, a nested construct).
fn lower_append_stmt(s: &Statement<'_>) -> Option<AppendStmt> {
    let Statement::Expression(es) = s else { return None };
    let Expression::Assignment(a) = es.expression else { return None };
    if !a.operator.is_assign() {
        return None;
    }
    let Expression::ArrayAppend(app) = a.lhs else { return None };
    let acc = direct_var_name(app.array)?;

    let mut value_vars = Vec::new();
    collect_direct_vars(&Node::Expression(a.rhs), &mut value_vars);
    let mut writes = Vec::new();
    collect_assign_writes(&Node::Expression(a.rhs), &mut writes);
    Some(AppendStmt {
        acc,
        value_span: to_span(a.rhs.span()),
        value_vars,
        value_writes: !writes.is_empty(),
        value_unmodelled: expr_is_unmodelled(&Node::Expression(a.rhs)),
    })
}

/// Whether a subtree carries a `break` / `continue` / `return` / `goto` that
/// belongs to the enclosing loop. Nested function-like bodies are skipped: a
/// `return` inside a closure returns from the closure, not from the loop.
fn body_has_early_exit(node: &Node<'_, '_>) -> bool {
    match node {
        Node::Break(_) | Node::Continue(_) | Node::Return(_) | Node::Goto(_) => return true,
        Node::Function(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return false,
        _ => {}
    }
    children(node).iter().any(body_has_early_exit)
}

/// The scope-sensitive builtins whose meaning is defined by the *frame* they are
/// written in, so moving the expression into an arrow function changes what they
/// answer (ADR-0076: read as an unanalyzable call target).
const FRAME_SENSITIVE_BUILTINS: &[&str] =
    &["compact", "get_defined_vars", "func_get_args", "func_num_args"];

/// Whether an expression carries a construct the effect scan does not model as a
/// call, and which therefore cannot be shown effect-free: `new` (constructor
/// effects are not on the fixpoint), `clone` (`__clone`), `yield`, a backtick shell
/// execute, an ADR-0001 poison construct, or a frame-sensitive builtin. Nested
/// function-like bodies are descended deliberately — an arrow function in the
/// appended expression is part of what the rewrite moves.
fn expr_is_unmodelled(node: &Node<'_, '_>) -> bool {
    node_poisons(node) || scan_unmodelled(node)
}

/// The construct half of [`expr_is_unmodelled`] (the poison half runs once, over
/// the whole expression, in the caller).
fn scan_unmodelled(node: &Node<'_, '_>) -> bool {
    match node {
        Node::Instantiation(_)
        | Node::Clone(_)
        | Node::Yield(_)
        | Node::YieldFrom(_)
        | Node::YieldPair(_)
        | Node::YieldValue(_)
        | Node::ShellExecuteString(_)
        | Node::AnonymousClass(_) => return true,
        Node::FunctionCall(fc) => {
            if let Expression::Identifier(id) = fc.function {
                let name = bytes_to_string(id.last_segment()).to_ascii_lowercase();
                if FRAME_SENSITIVE_BUILTINS.contains(&name.as_str()) {
                    return true;
                }
            }
        }
        _ => {}
    }
    children(node).iter().any(scan_unmodelled)
}

/// Whether a node (scanned within a single scope, not descending into nested
/// function-like bodies) contains a construct on the ADR-0001 whole-scope
/// give-up list. Over-detection is always safe — it only silences the scope.
///
/// The predicate is `scan_opaque` asking for the first site only: one walk decides
/// poisoning and enumerates the reasons, so [`Scope::opaque`] cannot disagree with
/// [`Scope::poisoned`].
pub(crate) fn node_poisons(node: &Node<'_, '_>) -> bool {
    // No heap allocation on the (overwhelmingly common) clean path: `Vec::new` does
    // not allocate, and `stop_at_first` pushes at most once.
    let mut first = Vec::new();
    scan_opaque(node, &mut first, true);
    !first.is_empty()
}

/// Collect the ADR-0001 give-up-list constructs in `node`'s subtree, appending one
/// [`OpaqueSite`] per construct in source order. Nested function-like bodies are
/// their own scopes and are not descended (they get their own [`Scope`]) — a
/// closure's `use (&$x)` clause is the one exception: a by-ref capture poisons the
/// *enclosing* scope, so it is recorded here and, separately, on the closure's own
/// scope (ADR-0033).
///
/// `stop_at_first` makes the walk exit as soon as one site exists — the predicate
/// path ([`node_poisons`]), which asks only whether the scope is poisoned; the
/// inventory path passes `false` and gets every site. Both share this control flow
/// exactly, so the predicate cannot recognize a construct the inventory misses.
///
/// A body's statements go through this twice — the predicate for the effects
/// context, the inventory for the scope build — so the full inventory is
/// memoized per entry (issue #484), and even the predicate path computes it on a
/// miss: sharing one traversal means emptiness agrees either way, and the full
/// result is what the inventory call reuses. The predicate path still receives
/// at most the first site, exactly what the early exit gave it.
pub(crate) fn scan_opaque(node: &Node<'_, '_>, out: &mut Vec<OpaqueSite>, stop_at_first: bool) {
    let key = if memo::enabled() { memo::node_key(node) } else { None };
    let Some(key) = key else {
        scan_opaque_walk(node, out, stop_at_first);
        return;
    };
    let sites = match memo::opaque_lookup(key) {
        Some(sites) => sites,
        None => {
            let mut full = Vec::new();
            scan_opaque_walk(node, &mut full, false);
            let sites = Rc::new(full);
            memo::opaque_store(key, Rc::clone(&sites));
            sites
        }
    };
    if stop_at_first {
        out.extend(sites.first().copied());
    } else {
        out.extend(sites.iter().copied());
    }
}

/// The uncached walk behind [`scan_opaque`]; see there for the traversal
/// discipline. A matched construct is not descended into: the outermost
/// construct is the site (`extract(compact($a))` is one `extract`), where the
/// predicate stops too.
fn scan_opaque_walk(node: &Node<'_, '_>, out: &mut Vec<OpaqueSite>, stop_at_first: bool) {
    // A `try` answers from the per-parse memo (see `memo::TryScan`), keyed apart
    // from the statement that holds it.
    if let Node::Try(t) = node
        && memo::enabled()
    {
        let key = memo::try_key(t);
        let sites = memo::opaque_lookup(key).unwrap_or_else(|| {
            let mut full = Vec::new();
            for child in children(node) {
                scan_opaque_walk(&child, &mut full, false);
            }
            let sites = Rc::new(full);
            memo::opaque_store(key, Rc::clone(&sites));
            sites
        });
        if stop_at_first {
            out.extend(sites.first().copied());
        } else {
            out.extend(sites.iter().copied());
        }
        return;
    }
    let direct = match node {
        // Direct markers.
        Node::Global(_) => Some(OpaqueConstruct::Global),
        Node::Static(_) => Some(OpaqueConstruct::StaticVar),
        Node::EvalConstruct(_) => Some(OpaqueConstruct::Eval),
        Node::IncludeConstruct(_)
        | Node::IncludeOnceConstruct(_)
        | Node::RequireConstruct(_)
        | Node::RequireOnceConstruct(_) => Some(OpaqueConstruct::Include),
        Node::NestedVariable(_) | Node::IndirectVariable(_) => {
            Some(OpaqueConstruct::VariableVariable)
        }
        // `extract(...)` / `compact(...)`.
        Node::FunctionCall(fc) => {
            if let Expression::Identifier(id) = fc.function {
                match bytes_to_string(id.last_segment()).as_str() {
                    "extract" => Some(OpaqueConstruct::Extract),
                    "compact" => Some(OpaqueConstruct::Compact),
                    _ => call_hands_dynamic_globals(node)
                        .then_some(OpaqueConstruct::VariableVariable),
                }
            } else {
                call_hands_dynamic_globals(node).then_some(OpaqueConstruct::VariableVariable)
            }
        }
        // Reference assignment `$x = &$y`; any other assignment (or increment, `unset`,
        // `foreach` target) through `$GLOBALS[$k]` writes a global named at run time.
        Node::Assignment(a) if a.rhs.is_reference() => Some(OpaqueConstruct::ReferenceAssign),
        Node::Assignment(_)
        | Node::UnaryPostfix(_)
        | Node::Unset(_)
        | Node::ForeachValueTarget(_)
        | Node::ForeachKeyValueTarget(_)
            if node_writes_dynamic_globals(node) =>
        {
            Some(OpaqueConstruct::VariableVariable)
        }
        // A `&` standing anywhere else (issue #641). [`Expression::is_reference`] is a
        // top-level test, so the arm above sees `$b = &$a` and nothing more: `['key' => &$a]`
        // has an `Expression::Array` right-hand side and `foreach ($rows as &$row)` is not an
        // assignment at all, yet both tie two names to one cell. Since PHP 8 removed
        // call-time pass-by-reference, those two are the whole remaining family of a `&`
        // in EXPRESSION position, so one arm covers it: a `use (&$x)` capture is a
        // variable behind an ampersand TOKEN (the closure arm below reads it), and a
        // declaration's `&` (`function &f()`, `&$p` in a parameter list) is not an
        // expression either. The arm above still takes `$x = &$y` first, so a reference
        // assignment is never recorded twice.
        Node::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Reference(_)) => {
            Some(OpaqueConstruct::ReferenceBinding)
        }
        Node::UnaryPrefix(_) if node_writes_dynamic_globals(node) => {
            Some(OpaqueConstruct::VariableVariable)
        }
        // A dynamic-key `$GLOBALS` fetch handed to a call may reach a by-ref parameter.
        Node::MethodCall(_)
        | Node::NullSafeMethodCall(_)
        | Node::StaticMethodCall(_)
        | Node::Instantiation(_)
            if call_hands_dynamic_globals(node) =>
        {
            Some(OpaqueConstruct::VariableVariable)
        }
        // Closure: inspect its `use (&$x)` capture list, but do not descend into
        // its body (a separate scope).
        Node::Closure(c) => {
            push_byref_captures(c, out, stop_at_first);
            return;
        }
        // Other nested scopes — skip entirely (their own give-up list is their
        // own concern).
        Node::Function(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => None,
    };
    if let Some(construct) = direct {
        out.push(OpaqueSite { construct, span: to_span(node.span()) });
        return;
    }
    for child in children(node) {
        scan_opaque_walk(&child, out, stop_at_first);
        if stop_at_first && !out.is_empty() {
            return;
        }
    }
}

/// Record one [`OpaqueConstruct::ByRefCapture`] site per `use (&$x)` variable of a
/// closure. Shared by the enclosing-scope walk ([`scan_opaque`]) and the closure's
/// own scope build, which is why the by-ref capture appears on both scopes — it is
/// one aliasing fact that defeats value tracking on either side of the capture.
pub(crate) fn push_byref_captures(
    cl: &mago_syntax::cst::Closure<'_>,
    out: &mut Vec<OpaqueSite>,
    stop_at_first: bool,
) {
    let Some(use_clause) = &cl.use_clause else { return };
    for v in use_clause.variables.iter() {
        if v.ampersand.is_some() {
            out.push(OpaqueSite {
                construct: OpaqueConstruct::ByRefCapture,
                span: to_span(v.variable.span()),
            });
            if stop_at_first {
                return;
            }
        }
    }
}

/// A reference binding write placement reads (issue #1277, ADR-0108 §10): `$v` is bound to
/// `source` itself, or to one element of it, and the binding holds in `holds`.
pub(crate) struct RefBinding<'a, 'arena> {
    /// The span [`scan_opaque`] records for the construct: the `&$v` of a `foreach` target
    /// or a destructuring element, or the whole `$v = &E` assignment.
    pub(crate) site: Span,
    /// The bound name, without the `$`.
    pub(crate) name: String,
    /// `E`: what the name is bound to, or the array it is bound into.
    pub(crate) source: &'a Expression<'arena>,
    /// Whether the name is bound to one element of `source` (a `foreach`, a destructuring)
    /// rather than to `source` itself (`$v = &E`).
    pub(crate) element: bool,
    /// Where the binding must hold: the `foreach` body, or everything after the binding
    /// statement to the end of the frame.
    pub(crate) holds: Span,
}

/// The reference bindings one statement of a frame's own list carries: every
/// `foreach (E as [$k =>] &$v)` under it, and, the statement itself being `$v = &E;`,
/// `[&$v, ...] = E;` or `['k' => &$v, ...] = E;`, that binding. Each with a plain `$v`
/// only; every other `&` is left for [`scan_opaque`] to report. Nested function-like
/// bodies are frames of their own and are not descended.
pub(crate) fn ref_bindings_of<'a, 'arena>(
    statement: &'a Statement<'arena>,
    out: &mut Vec<RefBinding<'a, 'arena>>,
) {
    if let Statement::Expression(es) = statement
        && let Expression::Assignment(a) = es.expression
        && matches!(a.operator, AssignmentOperator::Assign(_))
    {
        let holds = Span { start: to_span(statement.span()).end, end: u32::MAX };
        if let Expression::UnaryPrefix(u) = a.rhs
            && matches!(u.operator, UnaryPrefixOperator::Reference(_))
        {
            if let Some(name) = bound_name(a.lhs) {
                let site = to_span(a.span());
                out.push(RefBinding { site, name, source: u.operand, element: false, holds });
            }
        } else if let Expression::Array(arr) = a.lhs {
            destructured_bindings(arr.elements.iter(), a.rhs, holds, out);
        } else if let Expression::List(list) = a.lhs {
            destructured_bindings(list.elements.iter(), a.rhs, holds, out);
        }
    }
    foreach_bindings(&Node::Statement(statement), out);
}

/// The `&$v` elements of a destructuring target bound into `source`; a nested target or
/// any other element binds nothing here.
fn destructured_bindings<'a, 'arena: 'a>(
    elements: impl Iterator<Item = &'a ArrayElement<'arena>>,
    source: &'a Expression<'arena>,
    holds: Span,
    out: &mut Vec<RefBinding<'a, 'arena>>,
) {
    for element in elements {
        let value = match element {
            ArrayElement::Value(v) => v.value,
            ArrayElement::KeyValue(kv) => kv.value,
            _ => continue,
        };
        if let Expression::UnaryPrefix(u) = value
            && matches!(u.operator, UnaryPrefixOperator::Reference(_))
            && let Some(name) = bound_name(u.operand)
        {
            let site = to_span(value.span());
            out.push(RefBinding { site, name, source, element: true, holds });
        }
    }
}

/// Every `foreach (E as [$k =>] &$v)` under `node`, outside nested function-like bodies.
fn foreach_bindings<'a, 'arena>(node: &Node<'a, 'arena>, out: &mut Vec<RefBinding<'a, 'arena>>) {
    match node {
        Node::Foreach(f) => {
            let value = f.target.value();
            if let Expression::UnaryPrefix(u) = value
                && matches!(u.operator, UnaryPrefixOperator::Reference(_))
                && let Some(name) = bound_name(u.operand)
            {
                let site = to_span(value.span());
                let holds = to_span(f.body.span());
                out.push(RefBinding { site, name, source: f.expression, element: true, holds });
            }
        }
        node if is_nested_frame(node) => return,
        _ => {}
    }
    for child in children(node) {
        foreach_bindings(&child, out);
    }
}

/// Whether `node` opens a frame of its own (a function-like body or a class-like).
const fn is_nested_frame(node: &Node<'_, '_>) -> bool {
    matches!(
        node,
        Node::Function(_)
            | Node::Closure(_)
            | Node::ArrowFunction(_)
            | Node::AnonymousClass(_)
            | Node::Class(_)
            | Node::Interface(_)
            | Node::Trait(_)
            | Node::Enum(_)
    )
}

/// The name a binding binds, when the bound expression is a plain `$v` that is neither
/// `$this` nor a superglobal.
fn bound_name(expr: &Expression<'_>) -> Option<String> {
    let Expression::Variable(Variable::Direct(dv)) = expr else { return None };
    let name = strip_dollar(bytes_to_string(dv.name));
    (name != "this" && !SUPERGLOBALS.contains(&name.as_str())).then_some(name)
}

/// The plain names an `unset(...)` under `node` unbinds, each with the byte offset of the
/// `unset`, outside nested function-like bodies.
pub(crate) fn unset_names(node: &Node<'_, '_>, out: &mut Vec<(String, u32)>) {
    match node {
        Node::Unset(u) => {
            let at = to_span(u.span()).start;
            for value in u.values.iter() {
                if let Expression::Variable(Variable::Direct(dv)) = value {
                    out.push((strip_dollar(bytes_to_string(dv.name)), at));
                }
            }
        }
        node if is_nested_frame(node) => return,
        _ => {}
    }
    for child in children(node) {
        unset_names(&child, out);
    }
}

/// The plain names a frame may bind to something other than what the call bound them to
/// (issue #1277): an `unset($a)`, the target of `$a = &E`, of `foreach (.. as &$a)` or of a
/// destructured `&$a` at any depth, and a `global`/`static` name. Nested function-like
/// bodies are frames of their own and are not descended.
pub(crate) fn rebound_names(node: &Node<'_, '_>, out: &mut HashSet<String>) {
    match node {
        Node::Unset(u) => {
            for value in u.values.iter() {
                push_direct(value, out);
            }
        }
        Node::Assignment(a) if a.rhs.is_reference() => push_direct(a.lhs, out),
        Node::Assignment(a) => push_reference_targets(a.lhs, out),
        Node::Foreach(f) => push_reference_targets(f.target.value(), out),
        Node::Global(g) => {
            for v in g.variables.iter() {
                if let Variable::Direct(dv) = v {
                    out.insert(strip_dollar(bytes_to_string(dv.name)));
                }
            }
        }
        Node::Static(st) => {
            for item in st.items.iter() {
                out.insert(strip_dollar(bytes_to_string(item.variable().name)));
            }
        }
        node if is_nested_frame(node) => return,
        _ => {}
    }
    for child in children(node) {
        rebound_names(&child, out);
    }
}

/// The name of a plain `$a`.
fn push_direct(expr: &Expression<'_>, out: &mut HashSet<String>) {
    if let Expression::Variable(Variable::Direct(dv)) = expr {
        out.insert(strip_dollar(bytes_to_string(dv.name)));
    }
}

/// The names a write target binds by reference: `&$a` itself, or an `&$a` element of a
/// destructuring target at any depth.
fn push_reference_targets(target: &Expression<'_>, out: &mut HashSet<String>) {
    match target {
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Reference(_)) => {
            push_direct(u.operand, out);
        }
        Expression::Array(arr) => arr.elements.iter().for_each(|e| push_element(e, out)),
        Expression::List(list) => list.elements.iter().for_each(|e| push_element(e, out)),
        _ => {}
    }
}

/// [`push_reference_targets`] over one destructuring element's value.
fn push_element(element: &ArrayElement<'_>, out: &mut HashSet<String>) {
    match element {
        ArrayElement::Value(v) => push_reference_targets(v.value, out),
        ArrayElement::KeyValue(kv) => push_reference_targets(kv.value, out),
        _ => {}
    }
}
