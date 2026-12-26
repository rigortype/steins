//! Expression lowering: calls and their arguments ([`ArgValue`]), receivers and
//! static classes, literals and array literals, and the condition grammar
//! ([`CondExpr`], ADR-0031) the linear-trace statements carry.

use std::borrow::Cow;

use mago_span::HasSpan;
use mago_syntax::cst::{
    Access, Argument, ArrayElement, Binary, BinaryOperator, Call, ClassLikeConstantSelector,
    ClassLikeMemberSelector, CompositeString, Construct, DeclareItem, Expression, FunctionCall,
    FunctionPartialApplication, Instantiation, Literal, Node, PartialApplication, PartialArgument,
    Sequence, Statement, StringPart, UnaryPrefixOperator, Variable,
};
use steins_domain::PhpStr;

use crate::ast::{
    Arg, ArgValue, ArrayKey, CallExpr, Callee, CastTarget, ClosureRef, CmpOp, CondExpr, CondOperand,
    ConstRef, EffectRecv, IssetOperand, LogicalOp, NameRef, NamedArg, OperandSpan, PartialSlot,
    Receiver, RefKind, Span,
    StaticClass, Stmt, StmtKind, ValueOp, EXISTENCE_PREDICATES,
    flatten_spread_operand,
};
use crate::lower_effect::EffectScanCx;
use crate::lower_pipe;
use crate::lower_scope::{
    arrow_def_offset, arrow_free_vars, closure_def_offset, closure_use_captures,
};
use crate::lower_stmt::{
    call_invalidation, collect_assign_writes, collect_call_vars, collect_read_vars, named_call,
    node_poisons,
};
use crate::names::name_ref;
use crate::stack_guard;
use crate::utf8_loss;
use crate::memo::{self, TryScan};
use crate::{bytes_to_string, children, strip_dollar, to_span};

pub(crate) fn lower_call(c: &FunctionCall<'_>) -> CallExpr {
    let (callee, callee_ref, receiver) = function_callee(c.function);
    let dynamic_callee = match receiver {
        Callee::Dynamic => in_place_callee(c.function.unparenthesized()),
        _ => None,
    };
    let LoweredArgs { args, named_args, has_spread, positional_only, arg_conds } =
        lower_argument_list(&c.argument_list);
    CallExpr {
        callee,
        callee_ref,
        receiver,
        args,
        named_args,
        has_spread,
        positional_only,
        span: to_span(c.span()),
        arg_conds,
        dynamic_callee,
        receiver_call: None,
    }
}

/// The callee of a dynamic call when it is a callable value written in place (see
/// [`CallExpr::dynamic_callee`]); `None` for any other expression.
fn in_place_callee(callee: &Expression<'_>) -> Option<ArgValue> {
    if !matches!(
        callee,
        Expression::Closure(_)
            | Expression::ArrowFunction(_)
            | Expression::PartialApplication(_)
            | Expression::Literal(_)
            | Expression::Array(_)
            | Expression::LegacyArray(_)
    ) {
        return None;
    }
    match lower_arg_value(callee) {
        // A partial application written in place (issue #1154) is judged by nothing yet.
        ArgValue::Closure(ClosureRef::Partial { .. }) => None,
        v @ (ArgValue::Closure(_) | ArgValue::Str(_) | ArgValue::Array(_)) => Some(v),
        _ => None,
    }
}

/// The callee of a function call: the simple name, the reference for project-wide
/// resolution, and the receiver dimension. A named function (`f(...)`), a variable call
/// (`$fn(...)` — the closure/callable dispatch of ADR-0033) or an unresolvable dynamic callee.
fn function_callee(function: &Expression<'_>) -> (Option<String>, Option<NameRef>, Callee) {
    let (callee, callee_ref) = match function {
        Expression::Identifier(id) => (Some(bytes_to_string(id.last_segment())), Some(name_ref(id))),
        _ => (None, None),
    };
    let receiver = match (&callee, function.unparenthesized()) {
        (Some(name), _) => Callee::Function(name.clone()),
        (None, Expression::Variable(Variable::Direct(dv))) => {
            Callee::DynamicVar(strip_dollar(bytes_to_string(dv.name)))
        }
        (None, _) => Callee::Dynamic,
    };
    (callee, callee_ref, receiver)
}

/// Lower a **function first-class callable** `f(...)` into a reference-"call": a
/// [`CallExpr`] with no arguments and `positional_only = false`, the shape
/// [`first_class_method_ref`] gives a method's. It builds a `Closure`; it invokes nothing.
pub(crate) fn first_class_function_ref(function: &Expression<'_>, span: Span) -> CallExpr {
    let (callee, callee_ref, receiver) = function_callee(function);
    CallExpr {
        callee,
        callee_ref,
        receiver,
        args: Vec::new(),
        named_args: Vec::new(),
        has_spread: false,
        positional_only: false,
        span,
        arg_conds: Vec::new(),
        dynamic_callee: None,
        receiver_call: None,
    }
}

/// Lower a **partial application** of a named free function, `f(1, ?, n: ?, ...)` (issue
/// #1154), into a [`ClosureRef::Partial`]. `None` for what it does not model: `f(...)` alone (a
/// first-class callable), a callee that is not a plain name, an unpacked argument, and a shape
/// PHP rejects at compile time (a positional argument after a named one, a `...` that is not
/// the last argument or that comes twice).
pub(crate) fn lower_partial(fpa: &FunctionPartialApplication<'_>) -> Option<ClosureRef> {
    if fpa.argument_list.is_first_class_callable() {
        return None;
    }
    let Expression::Identifier(id) = fpa.function else { return None };
    let bound = |value: &Expression<'_>| {
        PartialSlot::Bound(Arg { value: lower_arg_value(value), span: to_span(value.span()) })
    };
    let (mut slots, mut named, mut rest) = (Vec::new(), Vec::new(), false);
    for arg in fpa.argument_list.arguments.iter() {
        // Nothing follows a `...`, and no positional argument follows a named one.
        let positional =
            matches!(arg, PartialArgument::Positional(_) | PartialArgument::Placeholder(_));
        if rest || (positional && !named.is_empty()) {
            return None;
        }
        match arg {
            PartialArgument::Positional(p) if p.ellipsis.is_none() => slots.push(bound(p.value)),
            PartialArgument::Positional(_) => return None,
            PartialArgument::Placeholder(_) => slots.push(PartialSlot::Hole),
            PartialArgument::Named(n) => {
                named.push((bytes_to_string(n.name.value), bound(n.value)));
            }
            PartialArgument::NamedPlaceholder(n) => {
                named.push((bytes_to_string(n.name.value), PartialSlot::Hole));
            }
            PartialArgument::VariadicPlaceholder(_) => rest = true,
        }
    }
    Some(ClosureRef::Partial { callee: name_ref(id), slots, named, rest })
}

/// Whether an array element or key lowers to no value an array literal carries: an
/// expression this vocabulary does not spell, an offset read (not a proven value), or a partial
/// application (issue #1154), which was one of the first before it had a vocabulary.
fn unrepresentable(value: &ArgValue) -> bool {
    matches!(
        value,
        ArgValue::Other
            | ArgValue::OffsetRead { .. }
            | ArgValue::Closure(ClosureRef::Partial { .. })
    )
}

/// The lowered condition of a statement-position `assert(<expr>[, <desc>])` call
/// (ADR-0052 §5), or `None` when the callee is not the global `assert` builtin or
/// the call has no positional first argument. Case-insensitive; accepts `assert`
/// and `\assert`, rejects a namespaced `Foo\assert`.
pub(crate) fn assert_stmt_cond(c: &FunctionCall<'_>) -> Option<CondExpr> {
    let Expression::Identifier(id) = c.function else { return None };
    let name = bytes_to_string(id.last_segment());
    if !name.eq_ignore_ascii_case("assert")
        || !matches!(name_ref(id).kind, RefKind::Unqualified | RefKind::FullyQualified)
    {
        return None;
    }
    let first = c.argument_list.arguments.iter().find_map(|arg| match arg {
        Argument::Positional(p) if p.ellipsis.is_none() => Some(p.value),
        _ => None,
    })?;
    Some(lower_cond(first))
}

/// The lowered form of an argument list, shared by every call shape (function /
/// method / static / constructor). See [`CallExpr`] for the field semantics.
struct LoweredArgs {
    args: Vec<Arg>,
    named_args: Vec<NamedArg>,
    has_spread: bool,
    positional_only: bool,
    arg_conds: Vec<Option<CondExpr>>,
}

/// Lower an argument list, separating positional and named arguments and flagging
/// argument unpacking (ADR-0049 §6). A positional argument after a named/spread
/// one is a PHP compile error; folded into `has_spread` (the "unanalyzable shape"
/// signal) so the arity check stays silent on it.
///
/// A spread of an **array literal** flattens into `args` at its written position
/// and leaves `has_spread` down (issue #616): the operand names its own
/// cardinality, order and values, so the list stays a proven positional list.
/// Every other spread keeps the flag raised. See [`flatten_spread_operand`].
fn lower_argument_list(list: &mago_syntax::cst::ArgumentList<'_>) -> LoweredArgs {
    lower_arguments(list, true)
}

/// [`lower_argument_list`] for a caller that keeps only the values: an
/// [`ArgValue`] carries no guard reading, so none is lowered. Reading the guards
/// there was a second lowering of every nested argument (issue #1063): a call's
/// guard reading lowers the call again, so `$o->m($o->m(…))` nested `n` deep
/// lowered `2^n` argument lists, the value and the guard road each re-entering
/// both.
fn lower_argument_values(list: &mago_syntax::cst::ArgumentList<'_>) -> LoweredArgs {
    lower_arguments(list, false)
}

/// The one argument-list lowering; `guards` says whether each positional argument
/// is also read as a guard ([`CallExpr::arg_conds`]).
fn lower_arguments(list: &mago_syntax::cst::ArgumentList<'_>, guards: bool) -> LoweredArgs {
    let mut positional_only = true;
    let mut has_spread = false;
    let mut seen_non_positional = false;
    // Any `...` at all, flattened or not: what makes a *following* plain
    // positional non-canonical, which a flattened spread must still record.
    let mut seen_unpacking = false;
    let mut args = Vec::new();
    let mut named_args = Vec::new();
    let mut arg_conds: Vec<Option<CondExpr>> = Vec::new();
    for arg in list.arguments.iter() {
        match arg {
            Argument::Positional(p) if p.ellipsis.is_none() => {
                // A plain positional after a named/spread argument is non-canonical
                // (a compile error) — mark the whole list unanalyzable.
                if seen_non_positional || seen_unpacking {
                    has_spread = true;
                }
                args.push(Arg { value: lower_arg_value(p.value), span: to_span(p.value.span()) });
                arg_conds.push(if guards { lower_guard_arg(p.value) } else { None });
            }
            Argument::Named(n) => {
                positional_only = false;
                seen_non_positional = true;
                named_args.push(NamedArg {
                    name: bytes_to_string(n.name.value),
                    value: lower_arg_value(n.value),
                    span: to_span(n.span()),
                });
            }
            // A spread `...expr` positional argument. A literal operand names the
            // arguments it contributes, so it flattens here; anything else leaves
            // the count unproven. Flattening after a *declined* non-positional
            // would misplace the values, so it is gated on the prefix being clean.
            Argument::Positional(p) => {
                seen_unpacking = true;
                let flattened = if seen_non_positional {
                    None
                } else {
                    flatten_spread_operand(&lower_arg_value(p.value))
                };
                match flattened {
                    Some(values) => {
                        // The elements have no spans of their own here: each
                        // carries the operand's, which is where the argument is
                        // written.
                        let span = to_span(p.value.span());
                        for value in values {
                            args.push(Arg { value, span });
                            // A flattened element is a value, not a guard reading
                            // — declining claims nothing and keeps the parallel
                            // vector aligned with `args`.
                            arg_conds.push(None);
                        }
                    }
                    None => {
                        positional_only = false;
                        has_spread = true;
                        seen_non_positional = true;
                    }
                }
            }
        }
    }
    // The common case is "no argument is a condition"; keep the parallel vector
    // empty then, so an ordinary call carries no extra allocation.
    if arg_conds.iter().all(Option::is_none) {
        arg_conds.clear();
    }
    LoweredArgs { args, named_args, has_spread, positional_only, arg_conds }
}

/// The **guard reading** of one call argument (see [`CallExpr::arg_conds`]), or
/// `None` when the argument is not a condition the [`CondExpr`] vocabulary models.
///
/// Not `lower_cond` under another name: that's total (walks the subtree, answering
/// `Opaque { reads }` for anything unmodeled), but this runs on **every argument of
/// every call in the project** and must decline in O(1) for the dominant shapes
/// (variable, literal, property fetch, concatenation) — only recognized arms walk.
fn lower_guard_arg(expr: &Expression<'_>) -> Option<CondExpr> {
    // Out of headroom (issue #264): the guard is unmodelled, which claims nothing
    // on either polarity — exactly what an unrecognized operand already yields.
    if stack_guard::exhausted() {
        return None;
    }
    match expr.unparenthesized() {
        // `isset(…)` / `empty(…)`: `lower_cond` owns both forms and their
        // scope rules; an unmodelled one comes back `Opaque` and is declined.
        Expression::Construct(Construct::Isset(_) | Construct::Empty(_)) => {
            match lower_cond(expr) {
                CondExpr::Opaque { .. } => None,
                c => Some(c),
            }
        }
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Not(_)) => {
            Some(CondExpr::Not(Box::new(lower_guard_arg(u.operand)?)))
        }
        Expression::Binary(b) => match b.operator {
            // A composition is modelled only when BOTH halves are: a guard whose
            // one half is unknown claims nothing on either polarity.
            BinaryOperator::And(_) | BinaryOperator::LowAnd(_) => Some(CondExpr::And(
                Box::new(lower_guard_arg(b.lhs)?),
                Box::new(lower_guard_arg(b.rhs)?),
                OperandSpan(to_span(b.rhs.span())),
            )),
            BinaryOperator::Or(_) | BinaryOperator::LowOr(_) => Some(CondExpr::Or(
                Box::new(lower_guard_arg(b.lhs)?),
                Box::new(lower_guard_arg(b.rhs)?),
                OperandSpan(to_span(b.rhs.span())),
            )),
            // Equality/identity over a constant-key projection is the tag
            // discrimination guard (A-G4); `lower_binary_cond` decides whether the
            // operands are representable and says `Opaque` when they are not.
            BinaryOperator::Identical(_)
            | BinaryOperator::NotIdentical(_)
            | BinaryOperator::Equal(_)
            | BinaryOperator::NotEqual(_)
            | BinaryOperator::AngledNotEqual(_) => match lower_binary_cond(b) {
                CondExpr::Opaque { .. } => None,
                c => Some(c),
            },
            _ => None,
        },
        // A named call — `array_key_exists('a', $d)` and its siblings. `reads` is
        // the honest set, as the guard-position lowering computes it.
        other @ (Expression::Call(_) | Expression::Instantiation(_)) => {
            let call = named_call(other)?;
            Some(CondExpr::Call {
                call: Box::new(call),
                reads: cond_reads(other),
                writes: cond_writes(other),
            })
        }
        _ => None,
    }
}

/// The simple method name of a member selector, if it is a plain identifier
/// (`->m`, `::m`). Dynamic selectors (`->$m`, `->{...}`) yield `None`.
pub(crate) fn method_name_of(selector: &ClassLikeMemberSelector<'_>) -> Option<String> {
    match selector {
        ClassLikeMemberSelector::Identifier(id) => Some(bytes_to_string(id.value)),
        _ => None,
    }
}

/// The constant / enum-case name of a `Class::NAME` access, if statically named
/// (`::CONST`, `::Case`). A dynamic name (`Class::{$x}`) yields `None`.
pub(crate) fn class_const_name(selector: &ClassLikeConstantSelector<'_>) -> Option<String> {
    match selector {
        ClassLikeConstantSelector::Identifier(id) => Some(bytes_to_string(id.value)),
        _ => None,
    }
}

/// The class reference of an instantiation's class expression, if statically
/// named (`new Foo(...)`). Dynamic (`new $c()`) yields `None`.
pub(crate) fn instantiation_class(inst: &Instantiation<'_>) -> Option<NameRef> {
    match inst.class {
        Expression::Identifier(id) => Some(name_ref(id)),
        _ => None,
    }
}

/// The trace [`Receiver`] of a method-call object expression, or `None` when the
/// receiver is not one resolution can reason about.
fn trace_recv_of_object(object: &Expression<'_>) -> Option<Receiver> {
    match object.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            Some(if name == "this" { Receiver::This } else { Receiver::Var(name) })
        }
        // `(new Foo(args))->m()`: the constructor's arguments travel with the
        // receiver (issue #386), because the receiver object is minted right here
        // and its state is what the call dispatches against. Same lowering the
        // `Instantiation` arm of [`lower_arg_value`] gives an argument-position
        // `new`, so the two positions cannot disagree about what was written.
        Expression::Instantiation(inst) => instantiation_class(inst).map(|class| {
            let (args, named) = match &inst.argument_list {
                Some(list) => {
                    let LoweredArgs { args, named_args, .. } = lower_argument_values(list);
                    (args.into_iter().map(|a| a.value).collect(), named_args)
                }
                None => (Vec::new(), Vec::new()),
            };
            Receiver::New { class, args, named }
        }),
        // A depth-1 property-fetch receiver `$var->prop->m()` (ADR-0052 §7): the
        // object is read from the heap `$var->prop` fact. A chain or dynamic name
        // (`prop_fetch_of` returns `None`) falls through to `Dynamic`. The receiver
        // var is never `$this` here — `$this->prop->m()` decomposes as a `$this`
        // property whose object is `prop` (a Prop, not `Receiver::This`), kept out
        // of the guarded `$this` dispatch lane by construction.
        Expression::Access(Access::Property(pa)) => {
            prop_fetch_of(pa.object, &pa.property).map(|(var, prop)| Receiver::Prop { var, prop })
        }
        _ => None,
    }
}

/// A simple property access `$var->prop` decomposed into `(var, prop)` (ADR-0036),
/// or `None` when the receiver is not a bare variable or the selector is not a
/// static identifier (dynamic name `$o->$p`, chain `$a->b->c`, `list()`-lvalue …).
pub(crate) fn prop_fetch_of(object: &Expression<'_>, selector: &ClassLikeMemberSelector<'_>) -> Option<(String, String)> {
    let var = match object.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => strip_dollar(bytes_to_string(dv.name)),
        _ => return None,
    };
    let prop = method_name_of(selector)?;
    Some((var, prop))
}

/// `Class::CASE->value` / `->name` (issue #631): the two properties an enum case
/// has, read straight off the constant fetch.
fn lower_enum_case_prop(
    object: &Expression<'_>,
    selector: &ClassLikeMemberSelector<'_>,
) -> Option<ArgValue> {
    let Expression::Access(Access::ClassConstant(cc)) = object.unparenthesized() else {
        return None;
    };
    let prop = method_name_of(selector).filter(|p| p == "value" || p == "name")?;
    let case = class_const_name(&cc.constant).filter(|n| !n.eq_ignore_ascii_case("class"))?;
    Some(ArgValue::EnumCaseProp { class: trace_static_class(cc.class)?, case, prop })
}

/// The constant `expr` fetches when it is exactly one: `FOO`, `Foo::BAR`, `self::BAR`, a
/// parenthesized one too. `None` for `Foo::class` (a name, not a constant), a dynamic selector
/// and every other expression.
pub(crate) fn const_ref_of(expr: &Expression<'_>) -> Option<ConstRef> {
    match expr.unparenthesized() {
        Expression::ConstantAccess(ca) => Some(ConstRef::Global(name_ref(&ca.name))),
        Expression::Access(Access::ClassConstant(cc)) => {
            let name = class_const_name(&cc.constant)
                .filter(|n| !n.eq_ignore_ascii_case("class"))?;
            Some(ConstRef::Class { class: trace_static_class(cc.class)?, name })
        }
        _ => None,
    }
}

/// The receiver constant and the statically named property of `CONST->prop` (the left-hand
/// side of a const-receiver write, issue #1154), as [`prop_fetch_of`] reads a variable's.
pub(crate) fn const_prop_fetch_of(
    object: &Expression<'_>,
    selector: &ClassLikeMemberSelector<'_>,
) -> Option<(ConstRef, String)> {
    Some((const_ref_of(object)?, method_name_of(selector)?))
}

/// The trace [`StaticClass`] of a static-call class expression.
pub(crate) fn trace_static_class(class: &Expression<'_>) -> Option<StaticClass> {
    match class {
        Expression::Identifier(id) => Some(StaticClass::Named(name_ref(id))),
        Expression::Self_(_) => Some(StaticClass::SelfKw),
        Expression::Static(_) => Some(StaticClass::Static),
        Expression::Parent(_) => Some(StaticClass::Parent),
        _ => None,
    }
}

/// The effect-graph receiver of a method-call object (no `$var` form — the
/// effects pass has no flow environment to resolve a variable's class).
pub(crate) fn effect_recv_of_object(object: &Expression<'_>) -> Option<EffectRecv> {
    match object.unparenthesized() {
        Expression::Variable(Variable::Direct(dv))
            if strip_dollar(bytes_to_string(dv.name)) == "this" =>
        {
            Some(EffectRecv::This)
        }
        Expression::Instantiation(inst) => instantiation_class(inst).map(EffectRecv::ClassName),
        _ => None,
    }
}

/// The effect-graph receiver of a method-call object **including** the ADR-0067
/// declared forms: a never-written variable (`$r->m()`) and a never-written `$this`
/// property read (`$this->repo->m()`). Both are recorded by *name* only — no class
/// here; the effects pass resolves the declared type and decides whether an
/// interface envelope applies, and failure taints exhaustiveness. Proven forms
/// delegate to [`effect_recv_of_object`], which the throw scan also uses.
pub(crate) fn effect_recv_of_object_declared(object: &Expression<'_>, cx: &EffectScanCx) -> Option<EffectRecv> {
    if let Some(recv) = effect_recv_of_object(object) {
        return Some(recv);
    }
    // In an aliased frame no name is provably still its own binding (the same
    // give-up list `RefTarget` reads), so no declared receiver survives it.
    if cx.frame_aliased {
        return None;
    }
    match object.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            // `$this` is handled by `effect_recv_of_object` above; anything else
            // qualifies exactly while the frame never writes it.
            (!cx.writes.writes_var(&name)).then_some(EffectRecv::Var(name))
        }
        Expression::Access(Access::Property(pa)) => {
            let (var, prop) = prop_fetch_of(pa.object, &pa.property)?;
            (var == "this" && !cx.writes.writes_prop(&prop)).then_some(EffectRecv::PropRead(prop))
        }
        _ => None,
    }
}

/// The effect-graph receiver of a static-call class expression (`static::` and
/// dynamic classes are unresolvable → `None`).
pub(crate) fn effect_recv_of_class(class: &Expression<'_>) -> Option<EffectRecv> {
    match class {
        Expression::Identifier(id) => Some(EffectRecv::ClassName(name_ref(id))),
        Expression::Self_(_) => Some(EffectRecv::SelfKw),
        Expression::Parent(_) => Some(EffectRecv::Parent),
        _ => None,
    }
}

/// The [`Callee`] of an instance-method call — [`Callee::Dynamic`] when either
/// half (receiver, method name) is one resolution cannot reason about. The ONE
/// receiver lowering: the statement form, the first-class-callable reference and
/// the value-position [`ArgValue::MethodCall`] all come through here, so a
/// receiver can never be spelled two ways (issue #386).
fn trace_method_callee(object: &Expression<'_>, selector: &ClassLikeMemberSelector<'_>, nullsafe: bool) -> Callee {
    match (trace_recv_of_object(object), method_name_of(selector)) {
        (Some(recv), Some(method)) => Callee::Method { receiver: recv, method, nullsafe },
        _ => Callee::Dynamic,
    }
}

/// The [`Callee`] of a static call — the `::` twin of [`trace_method_callee`],
/// shared by the same three lowerings.
fn trace_static_callee(class: &Expression<'_>, selector: &ClassLikeMemberSelector<'_>) -> Callee {
    match (trace_static_class(class), method_name_of(selector)) {
        (Some(class), Some(method)) => Callee::Static { class, method },
        _ => Callee::Dynamic,
    }
}

/// Lower a method call (`MethodCall` / `NullSafeMethodCall`) into a [`CallExpr`].
/// `nullsafe` marks the `?->` form (see [`Callee::Method`]).
pub(crate) fn lower_method_call(object: &Expression<'_>, selector: &ClassLikeMemberSelector<'_>, list: &mago_syntax::cst::ArgumentList<'_>, span: Span, nullsafe: bool) -> CallExpr {
    let receiver = trace_method_callee(object, selector, nullsafe);
    let LoweredArgs { args, named_args, has_spread, positional_only, arg_conds } =
        lower_argument_list(list);
    CallExpr { callee: None, callee_ref: None, receiver, args, named_args, has_spread, positional_only, span, arg_conds, dynamic_callee: None, receiver_call: None }
}

/// Lower a static method call into a [`CallExpr`].
pub(crate) fn lower_static_call(class: &Expression<'_>, selector: &ClassLikeMemberSelector<'_>, list: &mago_syntax::cst::ArgumentList<'_>, span: Span) -> CallExpr {
    let receiver = trace_static_callee(class, selector);
    let LoweredArgs { args, named_args, has_spread, positional_only, arg_conds } =
        lower_argument_list(list);
    CallExpr { callee: None, callee_ref: None, receiver, args, named_args, has_spread, positional_only, span, arg_conds, dynamic_callee: None, receiver_call: None }
}

/// Lower a method/static call written in **value** position to
/// [`ArgValue::MethodCall`] (issue #386), or [`ArgValue::Other`] when the callee
/// is one no resolution reaches ([`Callee::Dynamic`]) or the argument list
/// carries a **general spread** — whose positional prefix is not the call that
/// was written, so claiming it would be claiming a different call. A spread of an
/// array literal is already flattened by [`lower_argument_list`] and leaves
/// `has_spread` down (issue #616), so it arrives here as an ordinary list.
fn method_call_arg_value(callee: Callee, list: &mago_syntax::cst::ArgumentList<'_>) -> ArgValue {
    if matches!(callee, Callee::Dynamic) {
        return ArgValue::Other;
    }
    let LoweredArgs { args, named_args, has_spread, .. } = lower_argument_values(list);
    if has_spread {
        return ArgValue::Other;
    }
    ArgValue::MethodCall {
        callee,
        args: args.into_iter().map(|a| a.value).collect(),
        named: named_args,
    }
}

/// The value of a method first-class callable whose call has this callee
/// ([`ClosureRef::Method`]).
fn method_ref_value(callee: Callee) -> ArgValue {
    match callee {
        Callee::Static { .. }
        | Callee::Method { receiver: Receiver::This | Receiver::Var(_), .. } => {
            ArgValue::Closure(ClosureRef::Method(Box::new(callee)))
        }
        _ => ArgValue::Other,
    }
}

/// Lower a **method first-class callable** `$o->m(...)` into a reference-"call": a
/// [`CallExpr`] with no positional arguments (`positional_only = false`), so the
/// method-call reverse sweep (ADR-0043 §6) treats it as an unenumerable caller and
/// taints the method rather than promoting it. Receiver construction mirrors
/// [`lower_method_call`].
pub(crate) fn first_class_method_ref(
    object: &Expression<'_>,
    selector: &ClassLikeMemberSelector<'_>,
    span: Span,
) -> CallExpr {
    CallExpr {
        callee: None,
        callee_ref: None,
        receiver: trace_method_callee(object, selector, false),
        args: Vec::new(),
        named_args: Vec::new(),
        has_spread: false,
        positional_only: false,
        span,
        arg_conds: Vec::new(),
        dynamic_callee: None,
        receiver_call: None,
    }
}

/// Lower a **static-method first-class callable** `Foo::m(...)` into a
/// reference-"call" (the static analogue of [`first_class_method_ref`]).
pub(crate) fn first_class_static_ref(
    class: &Expression<'_>,
    selector: &ClassLikeMemberSelector<'_>,
    span: Span,
) -> CallExpr {
    CallExpr {
        callee: None,
        callee_ref: None,
        receiver: trace_static_callee(class, selector),
        args: Vec::new(),
        named_args: Vec::new(),
        has_spread: false,
        positional_only: false,
        span,
        arg_conds: Vec::new(),
        dynamic_callee: None,
        receiver_call: None,
    }
}

/// Lower a `new Class(args...)` instantiation into a constructor [`CallExpr`],
/// or `None` when the class is not statically named.
pub(crate) fn lower_construct_call(inst: &Instantiation<'_>) -> Option<CallExpr> {
    let class = instantiation_class(inst)?;
    let LoweredArgs { args, named_args, has_spread, positional_only, arg_conds } =
        match &inst.argument_list {
            Some(list) => lower_argument_list(list),
            // `new C` / `new C()` with no argument list — zero positional arguments.
            None => LoweredArgs {
                args: Vec::new(),
                named_args: Vec::new(),
                has_spread: false,
                positional_only: true,
                arg_conds: Vec::new(),
            },
        };
    Some(CallExpr {
        callee: None,
        callee_ref: None,
        receiver: Callee::Construct { class },
        args,
        named_args,
        has_spread,
        positional_only,
        span: to_span(inst.span()),
        arg_conds,
        dynamic_callee: None,
        receiver_call: None,
    })
}

/// Lower an expression to an [`ArgValue`] — the shared lowering for call arguments
/// and assignment right-hand sides. Recognizes literals, bare local variables
/// (`$x` → [`ArgValue::Var`]), and calls to a statically-named function
/// (`f(...)` → [`ArgValue::Call`]); everything else is [`ArgValue::Other`].
#[expect(clippy::too_many_lines, reason = "predates the #778 ratchet; split when next reworked")]
pub(crate) fn lower_arg_value(expr: &Expression<'_>) -> ArgValue {
    // `$a[0][0][…]` and long `.` chains recurse once per level (issue #264). Out
    // of headroom the value is `Other` — the unproven answer this lowering
    // already gives every shape it does not model.
    if stack_guard::exhausted() {
        return ArgValue::Other;
    }
    match expr.unparenthesized() {
        Expression::Pipe(p) if lower_pipe::reading() => lower_pipe::with_call(p, lower_arg_value),
        Expression::Literal(lit) => lower_literal(lit),
        Expression::Variable(Variable::Direct(dv)) => {
            ArgValue::Var(strip_dollar(bytes_to_string(dv.name)))
        }
        // A property read `$var->prop` (ADR-0036): only a simple variable receiver
        // and a static property identifier are represented, plus `->value` / `->name`
        // on a written case (issue #631); a chain `$a->b->c` (object is itself an
        // access) or a dynamic name lowers to `Other`.
        Expression::Access(Access::Property(pa)) => match prop_fetch_of(pa.object, &pa.property) {
            Some((var, prop)) => ArgValue::PropFetch { var, prop },
            None => lower_enum_case_prop(pa.object, &pa.property).unwrap_or(ArgValue::Other),
        },
        // A class-constant / enum-case access `Class::NAME` (ADR-0043). The class
        // portion resolves through the same static-class path as `Class::m()`
        // (explicit name or `self`/`static`/`parent`); a dynamic class expr or
        // constant name (`Foo::{$x}`) lowers to `Other`. Unproven until the
        // inference layer reinterprets it against a resolved enum or literal
        // class-constant initializer.
        Expression::Access(Access::ClassConstant(cc)) => {
            match (trace_static_class(cc.class), class_const_name(&cc.constant)) {
                (Some(class), Some(name)) => ArgValue::ClassConst(class, name),
                _ => ArgValue::Other,
            }
        }
        // `clone $var` (ADR-0036): a shallow object copy of a bare variable operand.
        Expression::Clone(c) => match c.object.unparenthesized() {
            Expression::Variable(Variable::Direct(dv)) => {
                ArgValue::Clone(strip_dollar(bytes_to_string(dv.name)))
            }
            _ => ArgValue::Other,
        },
        Expression::Call(Call::Function(fc)) => match fc.function {
            Expression::Identifier(id) => {
                let name = bytes_to_string(id.last_segment());
                let mut args = Vec::new();
                let mut ok = true;
                // Any `...` seen: a plain positional after one is a PHP compile
                // error, so the list is not a call this vocabulary answers about.
                let mut seen_unpacking = false;
                for arg in fc.argument_list.arguments.iter() {
                    match arg {
                        Argument::Positional(p) if p.ellipsis.is_none() => {
                            if seen_unpacking {
                                ok = false;
                                break;
                            }
                            args.push(lower_arg_value(p.value));
                        }
                        // A spread: a literal operand names the arguments it
                        // contributes and flattens at its written position
                        // (issue #616); a general one leaves the count unproven,
                        // and a prefix read as the whole list would be a
                        // different call.
                        Argument::Positional(p) => {
                            seen_unpacking = true;
                            match flatten_spread_operand(&lower_arg_value(p.value)) {
                                Some(values) => args.extend(values),
                                None => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        // Named argument: not modeled — `ArgValue::Call` carries
                        // no named slot, so the call is still recorded but with
                        // no resolvable arguments.
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok { ArgValue::Call(name, args) } else { ArgValue::Other }
            }
            // A call of a callable value (issue #633): of a variable's, or of one written in
            // place.
            callee => {
                let callee = match function_callee(callee).2 {
                    Callee::Dynamic => in_place_callee(callee.unparenthesized())
                        .map_or(Callee::Dynamic, |v| Callee::InPlace(Box::new(v))),
                    callee => callee,
                };
                method_call_arg_value(callee, &fc.argument_list)
            }
        },
        // A method / nullsafe-method / static call in value position (issue #386):
        // the statement vocabulary, carried verbatim. Receiver and static-class
        // lowering are the statement form's own (`trace_method_callee` /
        // `trace_static_callee`), so `$b->m()` written as an argument denotes
        // exactly what `$b->m();` written as a statement denotes.
        Expression::Call(Call::Method(mc)) => {
            method_call_arg_value(trace_method_callee(mc.object, &mc.method, false), &mc.argument_list)
        }
        Expression::Call(Call::NullSafeMethod(mc)) => {
            method_call_arg_value(trace_method_callee(mc.object, &mc.method, true), &mc.argument_list)
        }
        Expression::Call(Call::StaticMethod(sc)) => {
            method_call_arg_value(trace_static_callee(sc.class, &sc.method), &sc.argument_list)
        }
        // `new Foo(...)` — a construction rvalue carrying its class (exact-class env
        // tracking) plus its positional and named arguments (both feed the
        // promoted-property seed). Spread arguments are not represented.
        Expression::Instantiation(inst) => match instantiation_class(inst) {
            Some(class) => match inst.argument_list.as_ref() {
                Some(list) => {
                    let LoweredArgs { args, named_args, .. } = lower_argument_values(list);
                    let args = args.into_iter().map(|a| a.value).collect();
                    ArgValue::New(class, args, named_args)
                }
                None => ArgValue::New(class, Vec::new(), Vec::new()),
            },
            None => ArgValue::Other,
        },
        // Array literals `[...]` and legacy `array(...)`. Both share the same
        // element sequence shape; a spread, an unrepresentable element, or a
        // non-literal key collapses the whole array to `Other`.
        Expression::Array(a) => lower_array_elements(a.elements.iter()),
        Expression::LegacyArray(a) => lower_array_elements(a.elements.iter()),
        // Full ternary `$c ? A : B` (ADR-0031): a conditional value the walk can
        // evaluate. A short-ternary `?:` (`then` absent) widens to `Other`.
        //
        // The value on the true side is the left operand's own value MINUS its
        // falsy members, and issue #625 measured what that subtraction is worth
        // rather than leaving it a guess. Of the six `?:` rows in the reference
        // corpus, a carrier here would win exactly ONE — `12 ?: null`, where the
        // left operand is decided truthy and no subtraction happens at all. The
        // other five are blocked behind two gaps that are not this operator's:
        //
        // * `int<min, -1>|int<1, max>` is a SPLIT integer range. `truthy_narrow`
        //   already declines it in the guard path with the reason in place —
        //   "nonzero is not an interval" — so `$integer ?: 12` would answer the
        //   unsplit `int`, which is wider than the truth.
        // * `12|non-falsy-string` needs a union that keeps a singleton int beside
        //   a refined string. The domain holds the union but widens the int arm:
        //   the same join written as a FULL ternary renders `int<12, 12>|string`
        //   today, so the three `$string ?: 12`-shaped rows would still differ on
        //   the rendering after the subtraction succeeded.
        //
        // One row does not pay for an IR carrier, a lowering, an evaluator and
        // four seams; and both gaps belong to slices of their own, where fixing
        // them lifts every consumer rather than this one operator. So `?:` keeps
        // its refusal, now with a number attached.
        Expression::Conditional(cond) => match cond.then {
            Some(then_expr) => ArgValue::Ternary {
                cond: Box::new(lower_cond(cond.condition)),
                then_span: to_span(then_expr.span()),
                then_val: Box::new(lower_arg_value(then_expr)),
                else_span: to_span(cond.r#else.span()),
                else_val: Box::new(lower_arg_value(cond.r#else)),
            },
            None => ArgValue::Other,
        },
        // Closure expression `function (...) use (...) {...}` (ADR-0033): a closure
        // value naming its own scope (definition-site offset) and by-value captures.
        Expression::Closure(cl) => ArgValue::Closure(ClosureRef::Anonymous {
            def_offset: closure_def_offset(cl),
            captures: closure_use_captures(cl),
        }),
        // Arrow function `fn(...) => expr` (ADR-0033): auto-captures its free
        // variables by value.
        Expression::ArrowFunction(af) => ArgValue::Closure(ClosureRef::Anonymous {
            def_offset: arrow_def_offset(af),
            captures: arrow_free_vars(af),
        }),
        // First-class callable of a method, `$o->m(...)`, or of a static one, `C::m(...)`
        // (issue #1178).
        Expression::PartialApplication(PartialApplication::Method(mpa))
            if mpa.argument_list.is_first_class_callable() =>
        {
            method_ref_value(trace_method_callee(mpa.object, &mpa.method, false))
        }
        Expression::PartialApplication(PartialApplication::StaticMethod(spa))
            if spa.argument_list.is_first_class_callable() =>
        {
            method_ref_value(trace_static_callee(spa.class, &spa.method))
        }
        // First-class callable of a named free function `strtolower(...)`.
        Expression::PartialApplication(PartialApplication::Function(fpa))
            if fpa.argument_list.is_first_class_callable() =>
        {
            match fpa.function {
                Expression::Identifier(id) => {
                    ArgValue::Closure(ClosureRef::FunctionName(name_ref(id)))
                }
                _ => ArgValue::Other,
            }
        }
        // A partial application of a named free function `f(1, ?)` (issue #1154); any other
        // callee, and a shape PHP rejects, is `Other`.
        Expression::PartialApplication(PartialApplication::Function(fpa)) => {
            lower_partial(fpa).map_or(ArgValue::Other, ArgValue::Closure)
        }
        // Unary `-`/`+` on a numeric literal is itself a proven numeric literal
        // (so `-5` is `Int(-5)`, not `Other`). A `!` carries structurally and
        // TOTALLY (issue #625): `!<anything>` is a `bool`, so an operand this
        // vocabulary cannot spell arrives as `ArgValue::Other` inside the
        // negation rather than widening the whole expression — widening is what
        // made `!isset($foo)` answer `unknown` after issue #579 taught the inner
        // half to answer `false`. A **cast** carries the same way (issue #626),
        // for the same reason and with its target attached ([`cast_target`]).
        // Any other operator/operand widens: `~` is arithmetic and stays out
        // under ADR-0028 §3.
        Expression::UnaryPrefix(u) => match (&u.operator, lower_arg_value(u.operand)) {
            (UnaryPrefixOperator::Negation(_), ArgValue::Int(i)) => ArgValue::Int(i.wrapping_neg()),
            (UnaryPrefixOperator::Negation(_), ArgValue::Float(f)) => ArgValue::Float(-f),
            (UnaryPrefixOperator::Plus(_), v @ (ArgValue::Int(_) | ArgValue::Float(_))) => v,
            (UnaryPrefixOperator::Not(_), v) => ArgValue::Not(Box::new(v)),
            (op, v) => match cast_target(op) {
                Some(target) => ArgValue::Cast { target, operand: Box::new(v) },
                None => ArgValue::Other,
            },
        },
        // Null-coalescing `$a ?? $b` (ADR-0052 §6): a conditional value the walk
        // resolves to `clear_null(fact($a)) join fact($b)`. Lowered structurally;
        // an operand the domain cannot spell lowers to `Other`, and the walk then
        // yields no fact (so `$arr['k'] ?? …` manufactures nothing).
        Expression::Binary(b) if b.operator.is_null_coalesce() => {
            ArgValue::Coalesce(
                Box::new(lower_arg_value(b.lhs)),
                Box::new(lower_arg_value(b.rhs)),
                to_span(b.rhs.span()),
            )
        }
        // String concatenation `$a . $b` (issue #59). Structural, like `??` above:
        // an operand's value is an env fact, so the join runs in the walk. Note this
        // is the ONE binary operator lowered as a value — arithmetic still widens to
        // `Other`, because `+`/`-`/`*` carry overflow and int/float promotion
        // questions that byte concatenation does not.
        //
        // Keep unrepresentable operands in the tree; resolution remains silent
        // unless both operands become known.
        Expression::Binary(b) if b.operator.is_concatenation() => {
            ArgValue::Concat(Box::new(lower_arg_value(b.lhs)), Box::new(lower_arg_value(b.rhs)))
        }
        // An interpolated double-quoted string `"a $v b"` (issue #627).
        // Interpolation IS desugared concatenation, so it lowers to the same
        // left-nested `Concat` chain the `.` arm above builds and rides every rung
        // of `eval_concat_fact` for free. Only the `Interpolated` form: a heredoc
        // (`CompositeString::Document`) applies closing-marker indentation
        // stripping that the part values do not record, and a backtick string
        // (`ShellExecute`) runs a shell command and is not a concatenation at all.
        // Both keep widening to [`ArgValue::Other`].
        Expression::CompositeString(CompositeString::Interpolated(is)) if is.prefix.is_none() => {
            lower_interpolation(&is.parts)
        }
        // A comparison in VALUE position (issue #260): `$b = $x > 3;` rather than
        // `if ($x > 3)`. Structural like `.` and `??` above — the SAME `eval_cmp`
        // that decides a guard decides this one. Arithmetic and logical operators
        // still widen to `Other` (Certainty discipline — an unimplemented arm
        // declines).
        Expression::Binary(b) if cmp_op_of(&b.operator).is_some() => {
            let op = ValueOp::Cmp(cmp_op_of(&b.operator).expect("matched above"));
            ArgValue::Binary {
                op,
                lhs: Box::new(lower_arg_value(b.lhs)),
                rhs: Box::new(lower_arg_value(b.rhs)),
            }
        }
        // A bitwise or `|` (issue #615): a **flag combination** such as
        // `FILTER_NULL_ON_FAILURE | FILTER_FORCE_ARRAY`. Structural like the
        // comparison above, and — unlike it — reaching no fact seam: see
        // [`ValueOp::BitOr`] for why a `|` has no honest total floor. It is
        // lowered anyway because an operand this vocabulary cannot represent
        // collapses the WHOLE enclosing array literal to `Other`, so with the
        // combination unrepresented `['flags' => A | B]` was not an array at all
        // and no rule could read even its key.
        Expression::Binary(b) if matches!(b.operator, BinaryOperator::BitwiseOr(_)) => {
            ArgValue::Binary {
                op: ValueOp::BitOr,
                lhs: Box::new(lower_arg_value(b.lhs)),
                rhs: Box::new(lower_arg_value(b.rhs)),
            }
        }
        // A logical connective in VALUE position (issue #625): `$b = $x && $y;`
        // rather than `if ($x && $y)`. Structural like the comparison above, and
        // **total** — PHP has no operator overloading for these, so the result is
        // a `bool` whatever the operands are, and an operand this vocabulary
        // cannot spell stays `Other` INSIDE the connective instead of widening
        // the whole expression.
        //
        // The right operand's extent travels with it, which is why this is
        // `ArgValue::Logical` and not a `ValueOp`: a decided `&&`/`||` proves its
        // right operand never runs (ADR-0052 §6) and the record needs that
        // extent, exactly as `??` does. A comparison never needs one.
        Expression::Binary(b) if logical_op_of(&b.operator).is_some() => ArgValue::Logical {
            op: logical_op_of(&b.operator).expect("matched above"),
            lhs: Box::new(lower_arg_value(b.lhs)),
            rhs: Box::new(lower_arg_value(b.rhs)),
            rhs_span: to_span(b.rhs.span()),
            // The connective as the `if` would lower it: the value seam evaluates it as
            // a condition (issue #1098).
            cond: Box::new(lower_binary_cond(b)),
        },
        // A three-way comparison `<=>` in VALUE position (issue #625). A
        // `ValueOp` rather than a variant of its own because it evaluates both
        // operands unconditionally, as the comparisons above it do; its answer is
        // `-1|0|1` for every operand pairing PHP admits, arrays and objects
        // included (`PINNED_PHP` 8.5.9).
        Expression::Binary(b) if matches!(b.operator, BinaryOperator::Spaceship(_)) => {
            ArgValue::Binary {
                op: ValueOp::Spaceship,
                lhs: Box::new(lower_arg_value(b.lhs)),
                rhs: Box::new(lower_arg_value(b.rhs)),
            }
        }
        // An array/offset read `$base[$key]` (ADR-0049 §7 / S3). Lowered
        // structurally in every rvalue position; the walk fires `offset.missing` /
        // `offset.on-unsupported` **only** at the whitelisted read positions (A7).
        // In an array-*element* position it collapses to `Other` instead (see
        // [`lower_array_elements`]) — an offset read is not a proven element value.
        Expression::ArrayAccess(aa) => ArgValue::OffsetRead {
            base: Box::new(lower_arg_value(aa.array)),
            key: Box::new(lower_arg_value(aa.index)),
        },
        // A bare global-constant fetch (`PREG_SET_ORDER`, `SOME_CONST`) in value
        // position (issue #168). `true`/`false`/`null` lex as literals, not this.
        // Carried with its qualification kind so a consumer can apply the
        // engine-constant discipline (issue #29's `PHP_VERSION_ID` rules).
        Expression::ConstantAccess(ca) => ArgValue::GlobalConst(name_ref(&ca.name)),
        // `isset(…)` in VALUE position (issue #579) — the twin of what issue #414
        // did for the condition side. **Total**: every operand lowers, the two
        // shapes this vocabulary spells to themselves and everything else to
        // `IssetOperand::Unmodelled`, so the expression never widens to `Other`.
        // Declining here would be the defect, not the safe side: `isset` returns a
        // `bool` whatever it tests, and `Other` answers `unknown`.
        //
        // `empty(…)` is NOT lowered here. `lower_cond` models it as `!isset(e) ||
        // !e`, whose second disjunct is a truthiness reading of the operand's
        // value — a question this carrier does not carry, so the construct keeps
        // its `Other` lowering until a slice asks it.
        Expression::Construct(Construct::Isset(iss)) => {
            ArgValue::Isset(iss.values.iter().map(|v| lower_isset_operand(v)).collect())
        }
        _ => ArgValue::Other,
    }
}

/// One operand of a value-position `isset(…)` (issue #579). Total — an operand
/// this vocabulary does not spell is [`IssetOperand::Unmodelled`], never a
/// refusal.
///
/// The key of an offset operand is deliberately **not** required to be a concrete
/// literal, unlike [`const_key_offset`]'s guard reading: A-G4 restricts the guard
/// to a literal key because a tag discrimination is a claim about a written key,
/// while this operand is resolved through the offset family's own key resolution,
/// which proves a variable key or declines it.
fn lower_isset_operand(expr: &Expression<'_>) -> IssetOperand {
    if let Some(var) = bare_var_name(expr) {
        return IssetOperand::Var(var);
    }
    if let Expression::ArrayAccess(aa) = expr.unparenthesized()
        && let Expression::Variable(Variable::Direct(dv)) = aa.array.unparenthesized()
    {
        return IssetOperand::Offset {
            var: strip_dollar(bytes_to_string(dv.name)),
            key: Box::new(lower_arg_value(aa.index)),
        };
    }
    IssetOperand::Unmodelled
}

/// Lower an array-literal element sequence to [`ArgValue::Array`], or
/// [`ArgValue::Other`] when any element defeats representation (a spread `...`, a
/// `list()`-style missing hole, a non-literal key, or an element whose value
/// lowers to `Other`). Nested arrays lower recursively and stay representable.
fn lower_array_elements<'a>(elements: impl Iterator<Item = &'a ArrayElement<'a>>) -> ArgValue {
    let mut items: Vec<(ArrayKey, ArgValue)> = Vec::new();
    for el in elements {
        match el {
            ArrayElement::Value(v) => {
                let value = lower_arg_value(v.value);
                // An offset read is not a proven element value — collapse the whole
                // literal to `Other` exactly as any other unrepresentable element,
                // so `[$a[0]]` never carries an `OffsetRead` into a "concrete array".
                if unrepresentable(&value) {
                    return ArgValue::Other;
                }
                items.push((ArrayKey::Auto, value));
            }
            ArrayElement::KeyValue(kv) => {
                // A key the source does not spell as a literal is CARRIED now (issue
                // #336) rather than collapsing the whole literal — the walk can ask
                // what the key expression is even without knowing which key it lands
                // on. An unrepresentable key expression still collapses.
                let key = match lower_array_key(kv.key) {
                    Some(k) => k,
                    None => match lower_arg_value(kv.key) {
                        e if unrepresentable(&e) => return ArgValue::Other,
                        e => ArrayKey::Expr(Box::new(e)),
                    },
                };
                let value = lower_arg_value(kv.value);
                if unrepresentable(&value) {
                    return ArgValue::Other;
                }
                items.push((key, value));
            }
            // `...$spread`, or a `list()` destructuring hole — not representable.
            ArrayElement::Variadic(_) | ArrayElement::Missing(_) => return ArgValue::Other,
        }
    }
    ArgValue::Array(items)
}

/// Lower an array-literal key expression to a PHP-normalized [`ArrayKey`], or
/// `None` when the key is not a literal (a variable, call, nested array, …). PHP
/// key normalization: integer-like strings fold to `Int`, floats truncate toward
/// zero, `bool`→`int`, `null`→`""`.
pub(crate) fn lower_array_key(expr: &Expression<'_>) -> Option<ArrayKey> {
    match lower_arg_value(expr) {
        ArgValue::Int(i) => Some(ArrayKey::Int(i)),
        ArgValue::Bool(b) => Some(ArrayKey::Int(i64::from(b))),
        ArgValue::Null => Some(ArrayKey::Str(PhpStr::new())),
        // A float key truncates toward zero — but only when the truncated value is
        // actually an `int`. Outside that range PHP does not produce a key at all:
        // it emits "The float … is not representable as an int, cast occurred" (a
        // WARNING, a proven runtime break under the abort posture), and the
        // resulting key is the C wraparound, which Rust's saturating `as` does not
        // reproduce — `9.2e18 as i64` is `i64::MAX` here, `i64::MIN` there. The
        // range test is load-bearing: without it this arm folds to the wrong value.
        // Reachable since issue #62 made an out-of-range integer literal a `Float`.
        ArgValue::Float(f)
            if f.is_finite()
                && f.trunc() >= -9_223_372_036_854_775_808.0
                && f.trunc() < 9_223_372_036_854_775_808.0 =>
        {
            Some(ArrayKey::Int(f.trunc() as i64))
        }
        ArgValue::Str(s) => Some(match php_canonical_int_string(&s) {
            // A byte string is never a canonical integer spelling (every byte of
            // one is an ASCII digit or `-`), so a non-UTF-8 key always lands in
            // the `Str` arm and never disturbs the auto-index counter.
            Some(i) => ArrayKey::Int(i),
            None => ArrayKey::Str(s),
        }),
        // Non-literal key (variable/call/…) or a non-finite float → not provable.
        _ => None,
    }
}

/// Whether a string is a PHP *canonical* decimal integer (the form array keys fold
/// to `int` on): round-trips exactly through `i64` (`"5"` → 5, but `"05"`, `"+5"`,
/// `" 5"`, `"-0"`, and out-of-range values stay strings).
///
/// Public so the offset-read side (ADR-0049 A10) canonicalizes a runtime string key
/// through the **same** primitive the write/lowering side uses, so `$a = [5 => 'x'];
/// $a["5"]` resolves to the present key 5.
#[must_use]
pub fn php_canonical_int_string(s: impl AsRef<[u8]>) -> Option<i64> {
    let s = std::str::from_utf8(s.as_ref()).ok()?;
    let i: i64 = s.parse().ok()?;
    (i.to_string() == s).then_some(i)
}

/// Lower an integer literal from its **source spelling** (issue #62).
///
/// PHP's lexer promotes an integer literal that does not fit `int` to `float`,
/// base-blind: decimal, `0x`, `0b`, `0o`, legacy-octal and underscore-separated
/// spellings all follow it. The decision is on the magnitude, which must come from
/// the text — see the call site for why the parser's `value` cannot answer it.
///
/// Three outcomes:
/// * fits `i64` → [`ArgValue::Int`], the overwhelmingly common case;
/// * fits `u64` but not `i64` → [`ArgValue::Float`], PHP's promotion;
/// * beyond `u64` → a decimal literal still converts exactly (Rust and PHP both
///   round the digit string to the nearest double, so `99999999999999999999` is
///   `1.0E+20` in both); any other base yields [`ArgValue::Other`] — converting a
///   hex/octal/binary literal wider than 64 bits would need big-integer arithmetic
///   for a spelling that essentially never occurs, so silence is a ceiling, not a
///   wrong value.
pub(crate) fn lower_int_literal(raw: &[u8]) -> ArgValue {
    let text = String::from_utf8_lossy(raw);
    // Underscores are digit separators anywhere in the literal (PHP 7.4+).
    let text: String = text.chars().filter(|c| *c != '_').collect();
    let (digits, radix) = match text.as_bytes() {
        [b'0', b'x' | b'X', rest @ ..] => (rest, 16),
        [b'0', b'b' | b'B', rest @ ..] => (rest, 2),
        [b'0', b'o' | b'O', rest @ ..] => (rest, 8),
        // Legacy octal: a leading `0` followed by more digits. Bare `0` is decimal
        // zero, and `0` alone must not fall into the octal arm with empty digits.
        [b'0', rest @ ..] if !rest.is_empty() => (rest, 8),
        all => (all, 10),
    };
    let Ok(digits) = std::str::from_utf8(digits) else { return ArgValue::Other };
    match u64::from_str_radix(digits, radix) {
        Ok(v) => i64::try_from(v).map_or_else(|_| ArgValue::Float(v as f64), ArgValue::Int),
        // Beyond `u64`. Decimal converts exactly the way PHP's does; other bases
        // decline rather than guess.
        Err(_) if radix == 10 => {
            digits.parse::<f64>().map_or(ArgValue::Other, ArgValue::Float)
        }
        Err(_) => ArgValue::Other,
    }
}

/// An interpolated string's parts as a left-nested [`ArgValue::Concat`] chain
/// (issue #627), matching PHP's own left-to-right join.
///
/// **The empty-string seed is load-bearing, not a tidy start value.** `"$a"` is
/// not `$a` — it is `(string) $a`, so a one-expression interpolation must still
/// cross a concatenation for the string cast to happen. Seeding with `''` says
/// exactly that with no special case, and the evaluator's identity rung collapses
/// the node again on the way out.
///
/// A literal part whose escape decoding failed declines the whole string rather
/// than dropping a part — a chain missing a part would be a *wrong* value, not a
/// wider one.
fn lower_interpolation(parts: &Sequence<'_, StringPart<'_>>) -> ArgValue {
    let mut acc = ArgValue::Str(PhpStr::new());
    for part in parts.iter() {
        let part = match part {
            StringPart::Literal(l) => match utf8_loss::restore_part(l) {
                Some(bytes) => ArgValue::Str(php_str_of(bytes)),
                None => return ArgValue::Other,
            },
            StringPart::Expression(e) => lower_arg_value(e),
            StringPart::BracedExpression(b) => lower_arg_value(b.expression),
        };
        acc = ArgValue::Concat(Box::new(acc), Box::new(part));
    }
    acc
}

/// A literal's bytes as a [`PhpStr`], taking an owned buffer without a copy.
fn php_str_of(bytes: Cow<'_, [u8]>) -> PhpStr {
    match bytes {
        Cow::Borrowed(b) => PhpStr::from_bytes(b),
        Cow::Owned(v) => PhpStr::from_vec(v),
    }
}

fn lower_literal(lit: &Literal<'_>) -> ArgValue {
    match lit {
        // An integer literal that does not fit `int` is a **float** in PHP, not a
        // wrapped int (issue #62), for every base alike, so the test is on the
        // parsed value: casting `9223372036854775808` to `i64` would give the wrong
        // value, `i64::MIN`. `PHP_INT_MIN` has no integer-literal spelling at all —
        // it's written `-PHP_INT_MAX - 1`.
        //
        // The parser's own `value` is NOT usable for the overflow decision: it's a
        // `u64` that SATURATES, so `99999999999999999999` arrives as `u64::MAX` —
        // indistinguishable from `0xFFFFFFFFFFFFFFFF` and off PHP's `1.0E+20` by
        // three orders of magnitude. The spelling is re-read instead.
        Literal::Integer(li) => lower_int_literal(li.raw),
        Literal::Float(lf) => ArgValue::Float(lf.value.0),
        // The parser hands over the escape-decoded **bytes** (`"\xC0"` arrives as
        // `[0xC0]`), and a PHP string is a byte string, so they carry through
        // unchanged. Decoding them lossily here was issue #208: it made `"\xC0"`
        // and `"\xD0"` the same value everywhere downstream.
        //
        // A file that was not valid UTF-8 (issue #927) is decoded with U+FFFD for each
        // ill-formed sequence before the parser sees it; `restore_literal` puts the bytes the
        // file actually spells back, so the literal is a byte string of its own rather than
        // the same `"\u{FFFD}"` as every other.
        Literal::String(ls) => utf8_loss::restore_literal(ls)
            .map_or(ArgValue::Other, |bytes| ArgValue::Str(php_str_of(bytes))),
        Literal::True(_) => ArgValue::Bool(true),
        Literal::False(_) => ArgValue::Bool(false),
        Literal::Null(_) => ArgValue::Null,
    }
}

pub(crate) fn is_strict_types_one(item: &DeclareItem<'_>) -> bool {
    item.name.value == b"strict_types"
        && matches!(item.value, Expression::Literal(Literal::Integer(li)) if li.value == Some(1))
}

/// Lower a condition expression to a [`CondExpr`] (ADR-0031). Recognized:
/// `===`/`!==`/`==`/`!=` comparisons, `instanceof`, `!`/`&&`/`||` (incl. the
/// low-precedence `and`/`or`), and bare truthiness. Everything else becomes
/// [`CondExpr::Opaque`] carrying the variables it reads.
pub(crate) fn lower_cond(expr: &Expression<'_>) -> CondExpr {
    // A long `&&` / `||` chain recurses once per conjunct (issue #264). Out of
    // headroom the condition is opaque, and its read set is what the (equally
    // guarded) scan can still reach — which is why the refusal also travels to
    // the caller as a parse error: a partly-walked condition is exactly the case
    // ADR-0079's dam exists for, and the file's other findings are dropped with
    // it rather than drawn from a tree the walk did not finish.
    if stack_guard::exhausted() {
        return CondExpr::Opaque { reads: Vec::new(), writes: Vec::new() };
    }
    match expr.unparenthesized() {
        Expression::Binary(b) => lower_binary_cond(b),
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Not(_)) => {
            CondExpr::Not(Box::new(lower_cond(u.operand)))
        }
        // `($v = G)` with `G` an existence guard is truthy exactly when `G` is
        // (ADR-0104): the opaque write it always was, conjoined with the guard so the
        // branch it opens vouches what `G` vouches and is dead where `G` is decided false.
        Expression::Assignment(a) if a.operator.is_assign() => {
            let opaque = CondExpr::Opaque { reads: cond_reads(expr), writes: cond_writes(expr) };
            let inner = lower_cond(a.rhs);
            if is_guard_call_cond(&inner) {
                CondExpr::And(Box::new(opaque), Box::new(inner), OperandSpan::NONE)
            } else {
                opaque
            }
        }
        // `empty($x['k'])` — PHP's own definition, lowered rather than special-
        // cased: `empty(e)` is true iff `e` is not set OR `e` is falsy, i.e.
        // `!isset(e) || !e`. The narrowing then falls out of the compositional
        // walk with no `empty`-aware code anywhere downstream: the true branch of
        // a disjunction of two negations records nothing (correct — `empty` true
        // leaves both "absent" and "present-falsy" open), and its false branch is
        // De Morgan'd back to `isset(e) && e`, which is exactly the presence
        // promotion `!empty($x['k'])` deserves.
        //
        // A bare `empty($v)` is `!$v` (ADR-0106 §2.9, #1079): `isset($v)` is
        // `$v !== null` and null is falsy, so the `!isset` disjunct adds nothing.
        // Its false side is the truthy side, and its true side narrows nothing,
        // as `!$v`'s does: `empty("0")` is true and `empty("0.0")` false, and
        // "falsy" is not a representable type. That `empty` reads an unbound `$v`
        // without a warning is the presence lane's business, which reads the
        // construct and not this lowering.
        //
        // A property, a dynamic key and every deeper path keep the `Opaque`
        // lowering, the operands `isset` does not model either (A-G4's depth-one
        // projection).
        Expression::Construct(Construct::Empty(e)) => match bare_var_name(e.value) {
            Some(var) => CondExpr::Not(Box::new(CondExpr::Truthy(CondOperand::Var(var)))),
            None => match const_key_offset(e.value) {
                Some((var, key)) => CondExpr::Or(
                    Box::new(CondExpr::Not(Box::new(CondExpr::Isset {
                        var: var.clone(),
                        key: Box::new(key.clone()),
                    }))),
                    Box::new(CondExpr::Not(Box::new(CondExpr::Truthy(CondOperand::Offset {
                        var,
                        key: Box::new(key),
                    })))),
                    OperandSpan::NONE,
                ),
                None => CondExpr::Opaque { reads: cond_reads(expr), writes: cond_writes(expr) },
            },
        },
        // `isset($x['k'])` (ADR-0062 S4) and bare `isset($x)` (issue #414). A
        // multi-argument isset is a conjunction by PHP semantics and lowers to the
        // matching `And` chain, each operand taking whichever form fits it. Anything
        // else — a property, a dynamic key — lowers to `Opaque`.
        //
        // The bare form is `CondExpr::IssetVar` rather than `Opaque` because `isset`
        // is a construct and cannot mutate what it tests: sending it to `Opaque`
        // charged its operand the by-reference conservatism an unmodellable
        // condition owes, which discarded every fact the variable had.
        Expression::Construct(Construct::Isset(iss)) => {
            let operands: Option<Vec<(CondExpr, OperandSpan)>> = iss
                .values
                .iter()
                .map(|v| {
                    const_key_offset(v)
                        .map(|(var, key)| CondExpr::Isset { var, key: Box::new(key) })
                        .or_else(|| bare_var_name(v).map(|var| CondExpr::IssetVar { var }))
                        .map(|c| (c, OperandSpan(to_span(v.span()))))
                })
                .collect();
            match operands {
                Some(parts) if !parts.is_empty() => parts
                    .into_iter()
                    .reduce(|(a, _), (b, span)| {
                        (CondExpr::And(Box::new(a), Box::new(b), span), span)
                    })
                    .map(|(c, _)| c)
                    .expect("non-empty"),
                _ => CondExpr::Opaque { reads: cond_reads(expr), writes: cond_writes(expr) },
            }
        }
        other => match lower_cond_operand(other) {
            // A resolvable call in guard position is retained as `Call` (minimal
            // recognition for `-if-true`/`-if-false` consumption, ADR-0052 §5); every
            // other unmodeled condition stays `Opaque`. `Call` and `Opaque` are
            // interchangeable for the verdict and the invalidation set — the only
            // added behavior is the tag consumption in the branch walk.
            // The whole-condition position keeps the conservative floor: `reads`
            // here is every variable the condition mentions, not the narrower
            // `CondOperand::Other::invalidates` set. Widening this one to match
            // would be a precision change (`if ($o->p)` would stop forgetting
            // `$o`) with its own measurement, and it is not what issue #158 is.
            CondOperand::Other { writes, .. } => {
                let reads = cond_reads(other);
                match named_call(other) {
                    Some(call) => CondExpr::Call { call: Box::new(call), reads, writes },
                    None => CondExpr::Opaque { reads, writes },
                }
            }
            operand => CondExpr::Truthy(operand),
        },
    }
}

/// Whether `cond` is an existence guard call, or the negation of one (the guards
/// [`EXISTENCE_PREDICATES`] names and the member guards `property_exists` and `is_callable`).
pub(crate) fn is_guard_call_cond(cond: &CondExpr) -> bool {
    match cond {
        CondExpr::Call { call, .. } => call.callee.as_deref().is_some_and(|n| {
            let n = n.trim_start_matches('\\');
            EXISTENCE_PREDICATES
                .iter()
                .chain(&["property_exists", "is_callable"])
                .any(|p| n.eq_ignore_ascii_case(p))
        }),
        CondExpr::Not(c) => is_guard_call_cond(c),
        _ => false,
    }
}

/// The [`CmpOp`] a parsed binary operator denotes, or `None` when the operator is
/// not a comparison. The ONE place the syntax-to-`CmpOp` map lives: guard position
/// ([`lower_binary_cond`]) and value position (`lower_arg_value`, issue #260) read
/// the same map, so the two positions can never drift apart on which operators
/// count as comparisons.
fn cmp_op_of(operator: &BinaryOperator<'_>) -> Option<CmpOp> {
    match operator {
        BinaryOperator::Identical(_) => Some(CmpOp::Identical),
        BinaryOperator::NotIdentical(_) => Some(CmpOp::NotIdentical),
        BinaryOperator::Equal(_) => Some(CmpOp::Loose),
        BinaryOperator::NotEqual(_) | BinaryOperator::AngledNotEqual(_) => Some(CmpOp::NotLoose),
        BinaryOperator::LessThan(_) => Some(CmpOp::Lt),
        BinaryOperator::LessThanOrEqual(_) => Some(CmpOp::Le),
        BinaryOperator::GreaterThan(_) => Some(CmpOp::Gt),
        BinaryOperator::GreaterThanOrEqual(_) => Some(CmpOp::Ge),
        _ => None,
    }
}

/// The [`LogicalOp`] a parsed binary operator denotes, or `None` when the operator
/// is not a logical connective. The ONE place the syntax-to-[`LogicalOp`] map
/// lives, for [`cmp_op_of`]'s reason: `&&`/`and` and `||`/`or` differ in
/// precedence only, and a map written twice is a map that can disagree with
/// itself about which spellings are the same operator.
fn logical_op_of(operator: &BinaryOperator<'_>) -> Option<LogicalOp> {
    match operator {
        BinaryOperator::And(_) | BinaryOperator::LowAnd(_) => Some(LogicalOp::And),
        BinaryOperator::Or(_) | BinaryOperator::LowOr(_) => Some(LogicalOp::Or),
        BinaryOperator::LowXor(_) => Some(LogicalOp::Xor),
        _ => None,
    }
}

/// The [`CastTarget`] a parsed unary-prefix operator denotes, or `None` when the
/// operator is not a cast this vocabulary states a conversion for. The ONE place
/// the cast-token map lives, for [`cmp_op_of`]'s reason.
///
/// Every spelling below is measured at `PINNED_PHP` (8.5.9), because the
/// operator token set and `settype`'s type-string set are **not** the same
/// vocabulary and reasoning from one to the other is wrong in both directions:
///
/// * `(binary)"a"` is `"a"` — a working string cast, warning only that it is
///   "Non-canonical cast (binary) is deprecated, use the (string) cast instead"
///   — while `settype($v, 'binary')` is a `ValueError`. It maps to
///   [`CastTarget::String`]. `(integer)`, `(double)` and `(boolean)` carry the
///   same deprecation and convert identically to their canonical spellings.
/// * `(object)1` produces `object(stdClass)#1 { ["scalar"]=> int(1) }`, a value
///   the four-layer domain has no member for, so it widens to [`ArgValue::Other`]
///   exactly as `settype`'s `'object'` declines.
/// * `(real)1` is a **parse error** ("The (real) cast has been removed, use
///   (float) instead"), `(unset)1` a **fatal error** ("The (unset) cast is no
///   longer supported"), and `(void)1` a parse error ("syntax error, unexpected
///   token \"(void)\""). Mago lexes all three anyway, being the tolerant parser
///   it is, so they need an arm here rather than being unreachable: source that
///   spells one cannot run, so there is no behaviour to state and they widen.
///
/// There is no `(null)` cast to map: `(null)1` is a parse error too, which is
/// why [`CastTarget::Null`] is reachable from `settype` alone.
fn cast_target(operator: &UnaryPrefixOperator<'_>) -> Option<CastTarget> {
    match operator {
        UnaryPrefixOperator::IntCast(..) | UnaryPrefixOperator::IntegerCast(..) => {
            Some(CastTarget::Int)
        }
        UnaryPrefixOperator::FloatCast(..) | UnaryPrefixOperator::DoubleCast(..) => {
            Some(CastTarget::Float)
        }
        UnaryPrefixOperator::StringCast(..) | UnaryPrefixOperator::BinaryCast(..) => {
            Some(CastTarget::String)
        }
        UnaryPrefixOperator::BoolCast(..) | UnaryPrefixOperator::BooleanCast(..) => {
            Some(CastTarget::Bool)
        }
        UnaryPrefixOperator::ArrayCast(..) => Some(CastTarget::Array),
        _ => None,
    }
}

/// `(X ?? null) === null` and `(X ?? null) !== null`, either operand order, as the
/// `isset` they are (issues #933, #1079).
///
/// `X ?? null` evaluates to `X` when `X` is set and non-null and to `null` otherwise, so
/// comparing it with `null` asks exactly `isset(X)`; `=== null` is its negation. `X` is a
/// constant-key offset (`Isset`) or a bare variable (`IssetVar`) and nothing else: any
/// other left side keeps the `Cmp` form. Only a literal `null` default lowers — `?? 0`
/// compares a value that no longer says whether `X` was set.
fn coalesce_null_isset(b: &Binary<'_>) -> Option<CondExpr> {
    let negate = match b.operator {
        BinaryOperator::Identical(_) => true,
        BinaryOperator::NotIdentical(_) => false,
        _ => return None,
    };
    let is_null =
        |e: &Expression<'_>| matches!(e.unparenthesized(), Expression::Literal(Literal::Null(_)));
    let coalesced = if is_null(b.rhs) {
        b.lhs
    } else if is_null(b.lhs) {
        b.rhs
    } else {
        return None;
    };
    let Expression::Binary(c) = coalesced.unparenthesized() else { return None };
    if !matches!(c.operator, BinaryOperator::NullCoalesce(_)) || !is_null(c.rhs) {
        return None;
    }
    let isset = const_key_offset(c.lhs)
        .map(|(var, key)| CondExpr::Isset { var, key: Box::new(key) })
        .or_else(|| bare_var_name(c.lhs).map(|var| CondExpr::IssetVar { var }))?;
    Some(if negate { CondExpr::Not(Box::new(isset)) } else { isset })
}

/// Lower a binary-operator condition (comparison / `instanceof` / `&&` / `||`).
pub(crate) fn lower_binary_cond(b: &Binary<'_>) -> CondExpr {
    let op = cmp_op_of(&b.operator);
    if let Some(isset) = coalesce_null_isset(b) {
        return isset;
    }
    if let Some(op) = op {
        let lhs = lower_cond_operand(b.lhs);
        let rhs = lower_cond_operand(b.rhs);
        // Every comparison keeps its `Cmp` form, ordering included (issue #577).
        //
        // Ordering comparisons used to fall back to `Opaque` when either side was
        // unrepresentable, with `count()`/`sizeof()` excepted so the
        // shape-narrowing dispatcher could still read them (issue #272). That arm
        // was never a soundness requirement — since issue #158 a
        // `CondOperand::Other` carries what it may write — and its cost was that
        // an ORDERING comparison forgot every variable the condition mentions
        // while the identity spelling of the same test forgot nothing:
        // `strlen($s) > 0` erased `$s` where `strlen($s) === 0` kept it.
        //
        // Dropping it costs no refinement. `collect_cmp_refine` needs a
        // (variable, literal) pair and an opaque operand is not one, and
        // `operand_values` answers `None` for a `CondOperand::Other`, so such a
        // comparison evaluates `Maybe` either way. What it gains is that
        // invalidation runs through the operand rule — ADR-0070's by-value gate
        // and the pure-question exemption (#575) — instead of the read-set floor,
        // which is the same policy every other condition position already uses.
        //
        // The comment this replaces predicted one further change — that
        // `preg_match($re, $s, $m) > 0` would reach the out-parameter seed the
        // identity spelling reaches. Measured: it does not. The seed is gated
        // further in, so `=== 1` still seeds `$m` and `> 0` still does not, and
        // this arm's removal is exactly the invalidation change and nothing
        // else. Recorded here because the prediction was the reason the arm was
        // kept, and it was wrong.
        return CondExpr::Cmp { op, lhs, rhs };
    }
    match b.operator {
        BinaryOperator::Instanceof(_) => {
            // `operand instanceof Class` — the class is the rhs when a plain name.
            if let Expression::Identifier(id) = b.rhs.unparenthesized() {
                CondExpr::Instanceof { operand: lower_cond_operand(b.lhs), class_ref: name_ref(id) }
            } else {
                // A dynamic class (issue #571). `instanceof` is an operator and
                // writes neither side, so this must not become an `Opaque` whose
                // read set is an invalidation set. `reads` rides along unchanged
                // for `guard_chain_subject`, which is the field's other consumer.
                CondExpr::InstanceofDyn {
                    operand: lower_cond_operand(b.lhs),
                    class: lower_cond_operand(b.rhs),
                    reads: cond_reads(b.lhs),
                }
            }
        }
        BinaryOperator::And(_) | BinaryOperator::LowAnd(_) => CondExpr::And(
            Box::new(lower_cond(b.lhs)),
            Box::new(lower_cond(b.rhs)),
            OperandSpan(to_span(b.rhs.span())),
        ),
        BinaryOperator::Or(_) | BinaryOperator::LowOr(_) => CondExpr::Or(
            Box::new(lower_cond(b.lhs)),
            Box::new(lower_cond(b.rhs)),
            OperandSpan(to_span(b.rhs.span())),
        ),
        // Any other binary operator (arithmetic, `<`, `.`, …): opaque, reading its
        // whole subtree.
        _ => {
            let mut reads = Vec::new();
            collect_read_vars(&Node::Expression(b.lhs), &[], &mut reads);
            collect_read_vars(&Node::Expression(b.rhs), &[], &mut reads);
            let mut writes = Vec::new();
            collect_assign_writes(&Node::Expression(b.lhs), &mut writes);
            collect_assign_writes(&Node::Expression(b.rhs), &mut writes);
            CondExpr::Opaque { reads, writes }
        }
    }
}

/// A bare `$var` and nothing else — the operand shape `isset($var)` tests
/// (issue #414). `None` for a property, an offset, a dynamic name, or any
/// expression that is not exactly one direct variable.
pub(crate) fn bare_var_name(expr: &Expression<'_>) -> Option<String> {
    match expr.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            Some(strip_dollar(bytes_to_string(dv.name)))
        }
        _ => None,
    }
}

/// `$var[<literal>]` — the depth-one constant-key projection ADR-0062 A-G4
/// scopes tag discrimination to. `None` for a non-variable base, a nested
/// access, or a key that is not a concrete literal.
pub(crate) fn const_key_offset(expr: &Expression<'_>) -> Option<(String, ArgValue)> {
    let Expression::ArrayAccess(aa) = expr.unparenthesized() else { return None };
    let Expression::Variable(Variable::Direct(dv)) = aa.array.unparenthesized() else {
        return None;
    };
    let key = lower_arg_value(aa.index);
    key.is_concrete_value().then(|| (strip_dollar(bytes_to_string(dv.name)), key))
}

/// The plain local an **append lvalue** `$var[] = …` names (issue #636), or
/// `None` for anything else.
///
/// Depth one and a direct variable only. `$o->p[] = v` and `$a['k'][] = v` are
/// refused here and stay plain barriers: the first is the aliasing family's
/// (ADR-0063 §2.3), and the second would be a nested-shape update, which
/// [`const_key_offset_path`]'s own nested arm declines for the same reason.
pub(crate) fn append_base(expr: &Expression<'_>) -> Option<String> {
    let Expression::ArrayAppend(aa) = expr.unparenthesized() else { return None };
    match aa.array.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            Some(strip_dollar(bytes_to_string(dv.name)))
        }
        _ => None,
    }
}

/// The base and key path of an offset **lvalue**, depth one or two:
/// `$var[<k>]` → `("var", [k])`, `$var[<lit>][<k>]` → `("var", [k1, k2])`.
/// `None` for an append (`$var[] = …`), a deeper chain, or a non-variable base —
/// each of which stays a plain barrier.
///
/// **The outermost key need not be concrete** (issue #636). `$var[$i] = …` and
/// `$var['k'][$i] = …` lower here too, and the walk decides what an unnamed key
/// costs: [`apply_offset_write`] takes ADR-0062 §4's weakest sound row when
/// [`guard_key`] cannot name it, which is still far above the barrier this
/// returned `None` for. The *inner* key of a depth-two path still must be
/// concrete — it comes from [`const_key_offset`], which A-G4 keeps literal —
/// so `$var[$i]['k'] = …` remains a barrier.
///
/// [`apply_offset_write`]: ../../steins_infer/shapes/fn.apply_offset_write.html
/// [`guard_key`]: ../../steins_infer/shapes/fn.guard_key.html
pub(crate) fn const_key_offset_path(expr: &Expression<'_>) -> Option<(String, Vec<ArgValue>)> {
    let Expression::ArrayAccess(aa) = expr.unparenthesized() else { return None };
    let key = lower_arg_value(aa.index);
    match aa.array.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            Some((strip_dollar(bytes_to_string(dv.name)), vec![key]))
        }
        inner => {
            let (base, mut keys) = const_key_offset(inner).map(|(v, k)| (v, vec![k]))?;
            keys.push(key);
            Some((base, keys))
        }
    }
}

/// Lower a comparison operand: a bare `$var`, a literal, a constant-key
/// projection, or [`CondOperand::Other`].
pub(crate) fn lower_cond_operand(expr: &Expression<'_>) -> CondOperand {
    match expr.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            CondOperand::Var(strip_dollar(bytes_to_string(dv.name)))
        }
        other if const_key_offset(other).is_some() => {
            let (var, key) = const_key_offset(other).expect("checked");
            CondOperand::Offset { var, key: Box::new(key) }
        }
        // A bare constant fetch (issue #29). `true`/`false`/`null` never reach
        // here — they lex as literals and lower through the arm below.
        Expression::ConstantAccess(ca) => CondOperand::Const(name_ref(&ca.name)),
        // A class-constant / enum-case fetch (issue #429), recognized by the same
        // static-class path `lower_arg_value` uses; a dynamic class or constant
        // name falls through to `Other` as it always did.
        Expression::Access(Access::ClassConstant(cc)) => {
            match (trace_static_class(cc.class), class_const_name(&cc.constant)) {
                (Some(class), Some(name)) => CondOperand::ClassConst(class, name),
                _ => lower_cond_operand_other(expr.unparenthesized()),
            }
        }
        other => match lower_arg_value(other) {
            // A scalar literal, or a fully-concrete array literal — the latter lets a
            // `$x === []` / `$x === [1, 2]` guard narrow `$x` to a `Singleton` array
            // (ADR-0049 §7: the `=== []` branch is what proves offset 0 missing). A
            // non-concrete array (an element that is a `Var`/call/offset read) stays
            // `Other`, so nothing unproven is ever treated as a decided literal.
            v if v.is_concrete_value() => CondOperand::Literal(v),
            _ => lower_cond_operand_other(other),
        },
    }
}

/// The [`CondOperand::Other`] floor of [`lower_cond_operand`], with its
/// invalidation bookkeeping. The invalidation set is collected only when the
/// operand can write at all — `$o->p === 1` reads `$o` and rebinds nothing, and
/// forgetting there would be a precision loss with no soundness content
/// (issue #158).
fn lower_cond_operand_other(other: &Expression<'_>) -> CondOperand {
    let node = Node::Expression(other);
    let writers = operand_writers(&node);
    CondOperand::Other {
        call: named_call(other).map(Box::new),
        invalidates: match writers {
            OperandWriters::None => Vec::new(),
            _ => cond_reads(other),
        },
        sites: match writers {
            OperandWriters::Calls => call_invalidation(&node),
            _ => Vec::new(),
        },
        writes: match writers {
            OperandWriters::Any => cond_writes(other),
            _ => Vec::new(),
        },
        reads: cond_reads(other),
        prop: match other {
            Expression::Access(Access::Property(pa)) => prop_fetch_of(pa.object, &pa.property),
            _ => None,
        },
    }
}

/// What, if anything, in an operand subtree can **rebind a variable of the
/// enclosing scope** (issue #158) — the question behind both
/// [`CondOperand::Other`] fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperandWriters {
    /// Nothing can: the operand reads and returns. A property or offset read,
    /// arithmetic, concatenation, a cast, `isset`/`empty`/`print` are all this.
    None,
    /// Only calls and `new` — each may declare a parameter `&$x` and write
    /// through the caller's binding (`preg_match($re, $s, $m)`), and each is
    /// describable by the ADR-0070 by-value evidence.
    Calls,
    /// A writer the by-value evidence does not describe: an assignment in any
    /// form (`($x = f()) === 1`), an increment/decrement prefix or postfix
    /// (`$i++ === 5` — the branch sees the incremented `$i`, never the tested
    /// one), or `eval`/`include`/`require`, which run statements in this very
    /// frame.
    Any,
}

/// Classify an operand subtree's writers. A nested function-like is a separate
/// scope whose body does not run here, exactly as [`collect_read_vars`] treats
/// it (and a closure that *is* invoked is a `Node::Call` at the invocation).
pub(crate) fn operand_writers(node: &Node<'_, '_>) -> OperandWriters {
    match node {
        Node::Assignment(_)
        | Node::UnaryPostfix(_)
        | Node::EvalConstruct(_)
        | Node::IncludeConstruct(_)
        | Node::IncludeOnceConstruct(_)
        | Node::RequireConstruct(_)
        | Node::RequireOnceConstruct(_) => return OperandWriters::Any,
        Node::UnaryPrefix(u) if u.operator.is_increment_or_decrement() => {
            return OperandWriters::Any;
        }
        // Nested scopes are their own concern — their bodies do not run here.
        Node::Function(_)
        | Node::Closure(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return OperandWriters::None,
        _ => {}
    }
    // A call still has to be descended: `f($x = 1)` is both.
    let seen_call = matches!(node, Node::Call(_) | Node::Instantiation(_));
    let mut worst = if seen_call { OperandWriters::Calls } else { OperandWriters::None };
    for child in children(node) {
        match operand_writers(&child) {
            OperandWriters::Any => return OperandWriters::Any,
            OperandWriters::Calls => worst = OperandWriters::Calls,
            OperandWriters::None => {}
        }
    }
    worst
}

/// The bare variables a condition subtree reads (for the opaque-condition read-set
/// rule: a branch guarded by an opaque condition still forgets these on the path
/// that excludes it).
fn cond_reads(expr: &Expression<'_>) -> Vec<String> {
    let mut reads = Vec::new();
    collect_read_vars(&Node::Expression(expr), &[], &mut reads);
    reads
}

/// The variables an assignment or an increment in a condition subtree rebinds
/// (issue #654): the `writes` of [`CondOperand::Other`], [`CondExpr::Call`] and
/// [`CondExpr::Opaque`]. [`collect_assign_writes`] is the statement lowering's own
/// write collector, so a condition and a statement agree on what a write is.
fn cond_writes(expr: &Expression<'_>) -> Vec<String> {
    let mut writes = Vec::new();
    collect_assign_writes(&Node::Expression(expr), &mut writes);
    writes
}

/// Lower a recognized control-flow construct to [`StmtKind::Opaque`]: compute
/// its poison flag and its over-approximated write set (see the variant docs).
pub(crate) fn lower_opaque(s: &Statement<'_>) -> Stmt {
    let node = Node::Statement(s);
    let (writes, reads, poisons, may_return) = opaque_sets(&node);
    Stmt::lowered(StmtKind::Opaque { writes, reads, poisons, may_return }, Vec::new())
}

/// Compute an `Opaque` construct's `(writes, reads, poisons, may_return)` over its
/// subtree. `reads` is every direct variable mentioned that is not already a write
/// — including branch conditions — so a construct that branches on a variable and
/// early-returns invalidates the fall-through binding (soundness; see the
/// [`StmtKind::Opaque`] docs). Nested function-like bodies are not descended.
pub(crate) fn opaque_sets(node: &Node<'_, '_>) -> (Vec<String>, Vec<String>, bool, bool) {
    let poisons = node_poisons(node);
    let may_return = node_may_return(node);
    let mut writes = Vec::new();
    // By-ref conservatism: every variable handed to any call in the subtree.
    collect_call_vars(node, &mut writes);
    // Assignment / increment / foreach-binding / catch-param write targets.
    collect_assign_writes(node, &mut writes);
    // Everything else the subtree merely reads / branches on.
    let mut reads = Vec::new();
    collect_read_vars(node, &writes, &mut reads);
    (writes, reads, poisons, may_return)
}

/// Whether `node`'s subtree contains a `return` statement the walk will not see as
/// a top-level [`StmtKind::Return`] — the load-bearing bit of [`StmtKind::Opaque`]'s
/// `may_return`. Nested function / method / closure / arrow bodies are their own
/// scopes and are not descended (their returns are not this scope's exits).
fn node_may_return(node: &Node<'_, '_>) -> bool {
    // A `try` answers from the per-parse memo (see `memo::TryScan`).
    if let Node::Try(t) = node
        && let Some(hit) =
            memo::try_flag(t, TryScan::MayReturn, || children(node).iter().any(node_may_return))
    {
        return hit;
    }
    match node {
        Node::Return(_) => true,
        Node::Function(_) | Node::Method(_) | Node::Closure(_) | Node::ArrowFunction(_) => false,
        _ => {
            for child in children(node) {
                if node_may_return(&child) {
                    return true;
                }
            }
            false
        }
    }
}

/// The **source reads** a destructuring assignment target performs (issue #288):
/// one key path per target, outermost key first, in source order — see
/// [`StmtKind::Destructure`]. `None` when `lhs` is not a destructuring pattern, or
/// is one this lowering cannot read faithfully.
///
/// PHP's own key rule is the whole derivation: a positional element reads the next
/// auto index (a skipped hole `[, $b]` consumes its index without reading it), a
/// keyed element reads its own key, and a nested pattern reads the outer key AND
/// everything beneath it. Mixing the two spellings is a compile-time fatal in PHP,
/// so a mixed pattern is refused rather than given a derivation no runtime would
/// ever exercise.
pub(crate) fn destructure_reads(lhs: &Expression<'_>) -> Option<Vec<Vec<ArgValue>>> {
    let mut reads = Vec::new();
    destructure_pattern_reads(lhs, &[], &mut reads)?;
    // `[] = $x;` is a fatal, not a read — and a pattern of nothing but holes
    // (`[, ,] = $x;`) reads nothing, so there is no read position to carry.
    (!reads.is_empty()).then_some(reads)
}

/// Walk one destructuring pattern level, appending each target's key path to
/// `out`. `Some(())` only for a pattern every element of which is faithfully
/// readable; see [`destructure_reads`].
fn destructure_pattern_reads(
    pattern: &Expression<'_>,
    prefix: &[ArgValue],
    out: &mut Vec<Vec<ArgValue>>,
) -> Option<()> {
    // Issue #246: a nested pattern walks one frame per level.
    if stack_guard::exhausted() {
        return None;
    }
    let elements: Vec<&ArrayElement<'_>> = match pattern.unparenthesized() {
        Expression::Array(a) => a.elements.iter().collect(),
        Expression::LegacyArray(a) => a.elements.iter().collect(),
        Expression::List(l) => l.elements.iter().collect(),
        _ => return None,
    };
    let mut auto: i64 = 0;
    let mut keyed = false;
    let mut positional = false;
    for element in elements {
        let (key, value) = match element {
            // A hole consumes its index and reads nothing (witnessed at 8.5.9:
            // `[, $b] = [];` warns for key 1 only).
            ArrayElement::Missing(_) => {
                auto = auto.checked_add(1)?;
                positional = true;
                continue;
            }
            ArrayElement::Value(v) => {
                let key = ArgValue::Int(auto);
                auto = auto.checked_add(1)?;
                positional = true;
                (key, v.value)
            }
            ArrayElement::KeyValue(kv) => {
                keyed = true;
                (destructure_key(kv.key)?, kv.value)
            }
            // A spread is not a destructuring target spelling.
            ArrayElement::Variadic(_) => return None,
        };
        if keyed && positional {
            return None;
        }
        let mut path = prefix.to_vec();
        path.push(key);
        // A by-reference target aliases the offset into existence rather than
        // reading it (`[&$a] = $m;` autovivifies `$m[0]` with no warning), so the
        // whole pattern is refused instead of being read as something it is not.
        if let Expression::UnaryPrefix(up) = value.unparenthesized()
            && matches!(up.operator, UnaryPrefixOperator::Reference(_))
        {
            return None;
        }
        out.push(path.clone());
        // A nested pattern reads the outer key (pushed above) and then recurses.
        if matches!(
            value.unparenthesized(),
            Expression::Array(_) | Expression::LegacyArray(_) | Expression::List(_)
        ) {
            destructure_pattern_reads(value, &path, out)?;
        }
    }
    Some(())
}

/// Lower a destructuring pattern's explicit key (`['a' => $x] = $m`) to the literal
/// the read judgment canonicalizes; `None` for any key the lowering cannot prove
/// (a variable, a call, a constant fetch), which refuses the whole pattern.
fn destructure_key(key: &Expression<'_>) -> Option<ArgValue> {
    match lower_arg_value(key) {
        v @ (ArgValue::Int(_) | ArgValue::Str(_) | ArgValue::Bool(_) | ArgValue::Null) => Some(v),
        _ => None,
    }
}
