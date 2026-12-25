//! The pipe operator, `L |> R`, judged as the call it is in PHP: `R` invoked with `L` as its
//! only argument (issue #1178). Every walker that asks about calls asks [`with_call`] for
//! that call, so what a call already does (argument checks, return type, effects, throws)
//! applies to a pipe without a second implementation.
//!
//! # The invariant
//!
//! **A pipe changes no flow.** A statement or header that evaluates one is lowered as though
//! the pipe were not read: a pipe statement is a barrier that falls through, keeps nothing,
//! and may call anything, a callee declared `never` included, and `exit(...)` too; an
//! embedded pipe is a call with no name kept. The reading with the pipes as calls stands
//! beside it ([`beside`], [`Stmt::piped`]), and the walk takes two things from it: the
//! judgments of its calls that point inside a pipe, and the value a plain `$x = …` binds. So
//! the findings a pipe adds are at the pipe, or follow from a variable it was bound to, and
//! no finding is lost except where a value is now known. No reader of flow can tell the
//! statement from one whose pipe is not read, because no field of it differs.
//!
//! # Right operands (PHP 8.6.1, `php -n`)
//!
//! | `R` | PHP | lowered as |
//! |---|---|---|
//! | `f(...)` | `f(L)` | `f(L)` |
//! | `$o->m(...)`, `(new C)->m(...)` | the member call | `$o->m(L)`, order permitting |
//! | `C::m(...)`, `static::m(...)`, `self::`, `parent::` | the static call | `C::m(L)` |
//! | `$f`, `'strtoupper'`, `[$o, 'm']`, `$f(...)` | the value called | `$f(L)` |
//! | `(fn ($x) => …)`, `function ($x) { … }` | called | `(R)(L)`, judged in place |
//! | `new C`, `(new C)` (invokable) | called | `(R)(L)`, unknown |
//! | `f(?)`, `str_replace('a', 'b', ?)` (8.6) | called with `L` in the hole | `(R)(L)`, unknown |
//! | `mk()`, any other expression | its value called | `(R)(L)`, unknown |
//! | unparenthesised `fn` | compile error | never reaches a run |
//! | `$o?->m(...)` | compile error (nullsafe with closure creation) | never reaches a run |
//! | `$o->m` (no call) | the property's value called | `(R)(L)`, unknown |
//! | by-reference parameter (`sort`, `r(&$x)`) | `Error`, whatever `L` is | the call |
//! | `void` callee | the pipe evaluates to `null` | the call |
//! | `never` callee | the pipe does not return | the call |
//! | zero parameters | the argument is ignored (user), `ArgumentCountError` (builtin) | the call |
//! | two required parameters | `ArgumentCountError` | the call |
//! | `extract(...)`, `compact(...)`, `assert(...)` | run on the caller's frame | the call |
//! | `exit(...)`, `die(...)` | the script ends, `L` its status | `exit(L)`, `die(L)` |
//! | `clone(...)` | the clone of `L` | `clone L` |
//!
//! A chain `a |> f(...) |> g(...)` is `g(f(a))`, and `|>` binds tighter than comparison and
//! looser than arithmetic and `.` (`'a' . 'b' |> f(...)` is `f('ab')`). The parser's tree
//! already carries that grouping.
//!
//! # Evaluation order
//!
//! PHP evaluates `L`, then `R`, then calls. The member call `$o->m(L)` reads `$o` first, so
//! the two differ exactly where `L` rebinds something `R` reads, or `R` rebinds something `L`
//! reads. In the first case the call is not lowered as written: it becomes a call of an unnamed
//! value, which the walk resolves to nothing.
//!
//! | `R` reads | `L` may rebind it | lowering |
//! |---|---|---|
//! | nothing (name, literal, `self::`, `$this`) | any | direct |
//! | `$v` (`$v->m(...)`, `$v(L)`) | assigns `$v`, or hands `$v` bare to a call | unnamed value |
//! | a closure literal | writes any local | unnamed value |
//! | anything else (`$a->b->m(...)`, `(new C)->m(...)`) | writes a local or runs a call | unnamed value |
//!
//! `R` writing what `L` reads (`$x |> (new Repo($x = 5))->find(...)`) is lowered directly. PHP
//! passes the old `$x`. No wrong report has been found from this.

use std::cell::Cell;

use mago_span::HasSpan;
use mago_syntax::cst::{
    Argument, ArgumentList, Array, ArrayElement, Call, Clone, Construct, DieConstruct,
    ExitConstruct, Expression, FunctionCall, FunctionPartialApplication, Identifier, Keyword,
    MethodCall, Node, PartialApplication, Pipe, PositionalArgument, StaticMethodCall,
    TokenSeparatedSequence, ValueArrayElement, Variable,
};

use crate::ast::{CallExpr, Piped, Span, Stmt, StmtKind};
use crate::lower_expr::{OperandWriters, lower_arg_value, lower_call, operand_writers};
use crate::lower_read::read_positions_of_exprs;
use crate::lower_stmt::{collect_assign_writes, named_call};
use crate::{bytes_to_string, children, memo, stack_guard, strip_dollar, to_span};

thread_local! {
    static READING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the lowering is building what stands beside a statement ([`beside`]): only then
/// is a pipe a call to the statement and expression lowerings.
pub(crate) fn reading() -> bool {
    READING.get()
}

fn read<R>(f: impl FnOnce() -> R) -> R {
    let was = READING.replace(true);
    let out = f();
    READING.set(was);
    out
}

/// Keep beside `stmt`, whose own expressions are `exprs`, what it is with the pipes read
/// ([`Stmt::piped`]): `kind` is called for that reading, with the statement's own kind. No
/// field of `stmt` but that one is touched.
pub(crate) fn beside(
    stmt: &mut Stmt,
    exprs: &[&Expression<'_>],
    kind: impl FnOnce(&StmtKind) -> StmtKind,
) {
    let mut spans = Vec::new();
    for e in exprs {
        pipe_spans(&Node::Expression(e), &mut spans);
    }
    if spans.is_empty() {
        return;
    }
    let (kind, positions) = read(|| {
        let kind = kind(&stmt.kind);
        let positions = read_positions_of_exprs(exprs, &kind);
        (kind, positions)
    });
    let mut beside = stmt.clone();
    beside.kind = kind;
    beside.read_positions = positions;
    beside.piped = None;
    stmt.piped = Some(Box::new(Piped { read: beside, spans }));
}

/// The pipes `node` evaluates. A nested function-like or class runs its body elsewhere.
fn pipe_spans(node: &Node<'_, '_>, out: &mut Vec<Span>) {
    if stack_guard::exhausted() {
        return;
    }
    match node {
        Node::Function(_)
        | Node::Method(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::Class(_)
        | Node::AnonymousClass(_) => return,
        Node::Pipe(p) => out.push(to_span(p.span())),
        _ => {}
    }
    for child in children(node) {
        pipe_spans(&child, out);
    }
}

/// Push the function call `pipe` is, where it is one.
pub(crate) fn piped_call(pipe: &Pipe<'_>, out: &mut Vec<CallExpr>) {
    read(|| {
        with_call(pipe, |call| {
            if let Expression::Call(Call::Function(fc)) = call {
                out.push(lower_call(fc));
            }
        });
    });
}

/// The `return` of `value` as the reading builds it, in the place `base` points at.
pub(crate) fn returned(value: &Expression<'_>, base: &StmtKind) -> StmtKind {
    match base {
        StmtKind::Return { span, .. } => StmtKind::Return {
            value: lower_arg_value(value),
            call: named_call(value),
            span: *span,
        },
        _ => base.clone(),
    }
}

/// Run `f` over the call expression `pipe` is.
///
/// The expression lives on this stack frame and borrows the parse's nodes for its parts, so
/// nothing `f` keeps may borrow from it. Its spans are the source's: the argument's is `L`,
/// the call's is `R` (from the callee or the receiver to the end of the pipe), so a finding
/// about the argument points at the left operand and one about the call at the callee. The
/// argument lies outside the call's span, unlike a written call's. The per-parse memo is
/// suspended meanwhile, because it keys on node addresses and a stack node's address is
/// reused.
pub(crate) fn with_call<R>(pipe: &Pipe<'_>, f: impl FnOnce(&Expression<'_>) -> R) -> R {
    let _memo = memo::suspend();
    let arguments = [Argument::Positional(PositionalArgument { ellipsis: None, value: pipe.input })];
    let list = ArgumentList {
        left_parenthesis: pipe.input.span(),
        arguments: TokenSeparatedSequence::from_slices(&arguments, &[]),
        right_parenthesis: pipe.callable.span(),
    };
    let callable = pipe.callable.unparenthesized();
    if let Some(name) = construct_name(pipe) {
        return f(&construct(name, pipe, list));
    }
    match callable {
        Expression::PartialApplication(partial) if partial.is_first_class_callable() => {
            match partial {
                PartialApplication::Function(fpa) if order_safe(pipe.input, fpa.function) => {
                    f(&function_call(fpa.function, list))
                }
                PartialApplication::Method(mpa) if order_safe(pipe.input, mpa.object) => {
                    f(&Expression::Call(Call::Method(MethodCall {
                        object: mpa.object,
                        arrow: mpa.arrow,
                        method: mpa.method.clone(),
                        argument_list: list,
                    })))
                }
                PartialApplication::StaticMethod(spa) if order_safe(pipe.input, spa.class) => {
                    f(&Expression::Call(Call::StaticMethod(StaticMethodCall {
                        class: spa.class,
                        double_colon: spa.double_colon,
                        method: spa.method.clone(),
                        argument_list: list,
                    })))
                }
                _ => unnamed_call(pipe, list, f),
            }
        }
        _ if order_safe(pipe.input, callable) => f(&function_call(pipe.callable, list)),
        _ => unnamed_call(pipe, list, f),
    }
}

/// `exit(...)`, `die(...)` and `clone(...)` name a language construct, not a function: the
/// written `exit(L)`, `die(L)` and `clone(L)` are what the pipe is, so it lowers to them.
#[derive(Clone, Copy)]
enum Named {
    Exit,
    Die,
    Clone,
}

fn construct_name(pipe: &Pipe<'_>) -> Option<Named> {
    let id = named_function(pipe)?;
    let name = bytes_to_string(id.value());
    match name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "exit" => Some(Named::Exit),
        "die" => Some(Named::Die),
        "clone" => Some(Named::Clone),
        _ => None,
    }
}

fn construct<'a>(name: Named, pipe: &Pipe<'a>, list: ArgumentList<'a>) -> Expression<'a> {
    let keyword = |value: &'static [u8]| Keyword { span: pipe.callable.span(), value };
    match name {
        Named::Exit => Expression::Construct(Construct::Exit(ExitConstruct {
            exit: keyword(b"exit"),
            arguments: Some(list),
        })),
        Named::Die => Expression::Construct(Construct::Die(DieConstruct {
            die: keyword(b"die"),
            arguments: Some(list),
        })),
        Named::Clone => {
            Expression::Clone(Clone { clone: keyword(b"clone"), object: pipe.input })
        }
    }
}

/// The name of the function `pipe` calls, when `R` is `name(...)`.
fn named_function<'a, 'arena>(
    pipe: &'a Pipe<'arena>,
) -> Option<&'a Identifier<'arena>> {
    let Expression::PartialApplication(PartialApplication::Function(fpa)) =
        pipe.callable.unparenthesized()
    else {
        return None;
    };
    match fpa {
        FunctionPartialApplication { function: Expression::Identifier(id), argument_list }
            if argument_list.is_first_class_callable() =>
        {
            Some(id)
        }
        _ => None,
    }
}

fn function_call<'a>(function: &'a Expression<'a>, list: ArgumentList<'a>) -> Expression<'a> {
    Expression::Call(Call::Function(FunctionCall { function, argument_list: list }))
}

/// `[R](L)`: a call of a value nothing names, for a row whose order the lowered shape
/// cannot keep.
fn unnamed_call<'a, R>(
    pipe: &Pipe<'a>,
    list: ArgumentList<'_>,
    f: impl FnOnce(&Expression<'_>) -> R,
) -> R {
    let elements = [ArrayElement::Value(ValueArrayElement { value: pipe.callable })];
    let array = Expression::Array(Array {
        left_bracket: pipe.callable.span(),
        elements: TokenSeparatedSequence::from_slices(&elements, &[]),
        right_bracket: pipe.callable.span(),
    });
    f(&function_call(&array, list))
}

/// Whether `L` cannot rebind what `R` (`callee`: the value, or the receiver of the member
/// called) reads, so reading `R` first is the same as reading it after `L`.
fn order_safe(input: &Expression<'_>, callee: &Expression<'_>) -> bool {
    match callee.unparenthesized() {
        Expression::Identifier(_)
        | Expression::Literal(_)
        | Expression::Self_(_)
        | Expression::Static(_)
        | Expression::Parent(_) => true,
        Expression::Variable(Variable::Direct(dv)) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            name == "this" || !written_locals(input).contains(&name)
        }
        Expression::Closure(_) | Expression::ArrowFunction(_) => written_locals(input).is_empty(),
        _ => {
            let node = Node::Expression(input);
            let mut pipes = Vec::new();
            pipe_spans(&node, &mut pipes);
            pipes.is_empty() && operand_writers(&node) == OperandWriters::None
        }
    }
}

/// The locals `L` may rebind: every one it assigns, and every one it hands bare to a call,
/// which may take it by reference.
fn written_locals(input: &Expression<'_>) -> Vec<String> {
    let node = Node::Expression(input);
    let mut names = Vec::new();
    collect_assign_writes(&node, &mut names);
    handed_locals(&node, &mut names);
    names
}

fn handed_locals(node: &Node<'_, '_>, out: &mut Vec<String>) {
    if let Node::Argument(a) = node
        && let Expression::Variable(Variable::Direct(dv)) = a.value().unparenthesized()
    {
        out.push(strip_dollar(bytes_to_string(dv.name)));
    }
    if matches!(node, Node::Closure(_) | Node::ArrowFunction(_)) {
        return;
    }
    for child in children(node) {
        handed_locals(&child, out);
    }
}
