//! Effect and throw origin scanning over one function-like body (ADR-0018,
//! ADR-0040): the call/output/exit origins the body performs, the receivers and
//! callbacks they act on, and the `throw`/`try`/`catch` structure that decides
//! which throws escape.
//!
//! What remains here is the frame context a site scan reads (`EffectScanCx`) and the
//! helpers it shares with `lower_site`, which lowers the sites themselves once for
//! both lanes.

use std::collections::HashMap;
use std::collections::HashSet;

use mago_span::HasSpan;
use mago_syntax::cst::{
    Access, AnonymousClass, Argument, ArgumentList, ArrayElement, BinaryOperator, ClassLikeMember,
    Expression, FunctionCall, Hint, Literal, Node, PartialApplication, Statement,
    UnaryPrefixOperator, Variable,
};

use crate::ast::{
    ArgLiteral, ArgPlace, ArgValue, CallExpr, CallTarget, CallbackRef, ConstArgs, ConstInt,
    Depth, NameRef, OpaqueConstruct, PlacedArg, RefKind, RefTarget, SUPERGLOBALS, Span,
    StaticClass,
};
use crate::lower_arg_shape::{Captures, FrameBindings, object_free};
use crate::lower_expr::{
    first_class_method_ref, first_class_static_ref, lower_int_literal, lower_method_call,
    lower_static_call, prop_fetch_of,
};
use crate::lower_globals::push_lvalue_globals;
use crate::lower_scope::{arrow_def_offset, closure_def_offset};
use crate::lower_presence::subtree_has_goto;
use crate::lower_receiver::receiver_call;
use crate::lower_stmt::{
    RefBinding, collect_assign_writes, collect_call_vars, collect_direct_vars, node_poisons,
    rebound_names, ref_bindings_of, scan_opaque, unset_names,
};
use crate::names::name_ref;
use crate::utf8_loss;
use crate::{bytes_to_string, children, strip_dollar, to_span};

/// A resolvable [`CallbackRef`] for a callback argument expression (ADR-0033): an
/// inline closure/arrow, a first-class callable, or a string-literal function name.
/// `None` for anything else (`$var`, `[$o, 'm']`, non-literal) — the opaque side.
fn callback_ref_of_arg(expr: &Expression<'_>) -> Option<CallbackRef> {
    match expr.unparenthesized() {
        Expression::Closure(cl) => Some(CallbackRef::Closure(closure_def_offset(cl))),
        Expression::ArrowFunction(af) => Some(CallbackRef::Closure(arrow_def_offset(af))),
        Expression::PartialApplication(PartialApplication::Function(fpa))
            if fpa.argument_list.is_first_class_callable() =>
        {
            match fpa.function {
                Expression::Identifier(id) => Some(CallbackRef::Named(name_ref(id))),
                _ => None,
            }
        }
        Expression::Literal(Literal::String(ls)) => {
            let raw = utf8_loss::literal_name(ls)?;
            // Method string callables (`Foo::m`) are not resolved.
            if raw.contains("::") || raw.is_empty() {
                return None;
            }
            Some(CallbackRef::Named(NameRef {
                raw: raw.trim_start_matches('\\').to_owned(),
                kind: if raw.starts_with('\\') {
                    RefKind::FullyQualified
                } else {
                    RefKind::Unqualified
                },
                offset: to_span(expr.span()).start,
            }))
        }
        _ => None,
    }
}

/// A higher-order call decomposition: `(callee, positional callbacks, arg count)`.
type HigherOrderCall = (NameRef, Vec<(usize, CallbackRef)>, usize);

/// The positional callback arguments of a named-function call, when at least one is a
/// resolvable [`CallbackRef`] (ADR-0033). `None` for a non-named-function call, a
/// named/spread argument, or no resolvable callback.
pub(crate) fn higher_order_of_call(fc: &FunctionCall<'_>) -> Option<HigherOrderCall> {
    let Expression::Identifier(id) = fc.function else { return None };
    let mut callbacks: Vec<(usize, CallbackRef)> = Vec::new();
    let mut pos = 0usize;
    for arg in fc.argument_list.arguments.iter() {
        match arg {
            Argument::Positional(p) if p.ellipsis.is_none() => {
                if let Some(cb) = callback_ref_of_arg(p.value) {
                    callbacks.push((pos, cb));
                }
                pos += 1;
            }
            // A named or spread argument defeats positional callback mapping.
            _ => return None,
        }
    }
    if callbacks.is_empty() {
        return None;
    }
    Some((name_ref(id), callbacks, pos))
}

/// The per-position lvalue-root classification of a named call's arguments
/// (ADR-0063 §2.3). `None` when a named or spread argument defeats positional
/// mapping — see [`crate::ast::EffectOrigin::Call`]'s `arg_targets`.
pub(crate) fn arg_targets_of_call(fc: &FunctionCall<'_>, cx: &EffectScanCx) -> Option<Vec<RefTarget>> {
    let mut targets = Vec::new();
    for arg in fc.argument_list.arguments.iter() {
        match arg {
            Argument::Positional(p) if p.ellipsis.is_none() => {
                targets.push(ref_target_of_arg(p.value, cx));
            }
            _ => return None,
        }
    }
    Some(targets)
}

/// The proven-constant form of a named call's first two positional arguments
/// ([`ConstArgs`], issue #318), its flag-like integers and its literal booleans at
/// positions 2 to 4. Empty when a named or spread argument defeats
/// positional mapping — the same list shapes [`arg_targets_of_call`] withholds.
pub(crate) fn const_args_of_call(fc: &FunctionCall<'_>) -> ConstArgs {
    let mut out = ConstArgs::default();
    for (pos, arg) in fc.argument_list.arguments.iter().enumerate() {
        let Argument::Positional(p) = arg else { return ConstArgs::default() };
        if p.ellipsis.is_some() {
            return ConstArgs::default();
        }
        match pos {
            0 => out.first = const_arg_of(p.value),
            1 => out.second = const_arg_of(p.value),
            // Nothing past position 4 is read; the loop runs on only to catch a
            // named/spread argument further along.
            _ => {}
        }
        if (1..=3).contains(&pos)
            && let Some(int) = const_int_of(p.value)
        {
            out.ints.push((u8::try_from(pos).expect("a position of 1 to 3"), int));
        }
        if (2..=4).contains(&pos)
            && let Some(CallTarget::Bool(flag)) = const_arg_of(p.value)
        {
            out.bools.push((u8::try_from(pos).expect("a position of 2 to 4"), flag));
        }
    }
    out
}

/// [`ConstArgs::literals`] of a call to an encoding-taking builtin: the positions 0 to 5 whose
/// argument is a string, integer, `null`, boolean, float or array literal. Empty for a named or
/// spread argument list, whose positions cannot be read.
pub(crate) fn literals_of_call(fc: &FunctionCall<'_>) -> Vec<(u8, ArgLiteral)> {
    literals_of_args(&fc.argument_list)
}

/// [`literals_of_call`] over any argument list: a `new` or a static call's (ADR-0101 §3.17).
pub(crate) fn literals_of_args(list: &ArgumentList<'_>) -> Vec<(u8, ArgLiteral)> {
    let mut out = Vec::new();
    for (pos, arg) in list.arguments.iter().enumerate() {
        let Argument::Positional(p) = arg else { return Vec::new() };
        if p.ellipsis.is_some() {
            return Vec::new();
        }
        let Ok(position) = u8::try_from(pos) else { continue };
        if position > 5 {
            continue;
        }
        let literal = match p.value.unparenthesized() {
            Expression::Literal(Literal::Null(_)) => Some(ArgLiteral::Null),
            Expression::Literal(Literal::String(ls)) => {
                ls.value.map(|v| ArgLiteral::Str(bytes_to_string(v)))
            }
            Expression::Literal(Literal::True(_) | Literal::False(_) | Literal::Float(_))
            | Expression::Array(_)
            | Expression::LegacyArray(_) => Some(ArgLiteral::Other),
            other => match const_int_of(other) {
                Some(ConstInt::Int(v)) => Some(ArgLiteral::Int(v)),
                _ => None,
            },
        };
        out.extend(literal.map(|l| (position, l)));
    }
    out
}

/// The patterns of a `preg_*` call's **array literal** first argument ([`ConstArgs::patterns`]):
/// the string-literal values of a list, or, with `keys`, the string-literal keys of a map
/// (`preg_replace_callback_array`). `None` when the argument is not an array literal, when any
/// element is a spread, a hole, a computed value or (with `keys`) a key that is no string
/// literal, and when the call has a named or spread argument.
pub(crate) fn pattern_list_of(fc: &FunctionCall<'_>, keys: bool) -> Option<Vec<String>> {
    let positional = |a: &Argument<'_>| matches!(a, Argument::Positional(p) if p.ellipsis.is_none());
    if !fc.argument_list.arguments.iter().all(positional) {
        return None;
    }
    let Argument::Positional(first) = fc.argument_list.arguments.iter().next()? else { return None };
    let elements: Vec<&ArrayElement<'_>> = match first.value.unparenthesized() {
        Expression::Array(a) => a.elements.iter().collect(),
        Expression::LegacyArray(a) => a.elements.iter().collect(),
        _ => return None,
    };
    let string = |expr: &Expression<'_>| match expr.unparenthesized() {
        Expression::Literal(Literal::String(ls)) => Some(bytes_to_string(ls.value?)),
        _ => None,
    };
    elements
        .into_iter()
        .map(|element| match element {
            ArrayElement::Value(v) if !keys => string(v.value),
            ArrayElement::KeyValue(kv) => string(if keys { kv.key } else { kv.value }),
            _ => None,
        })
        .collect()
}

/// One argument expression as a [`ConstInt`], or `None` when it is anything
/// other than integer literals, bare global constants and their `|` (ADR-0099
/// §3.3).
pub(crate) fn const_int_of(expr: &Expression<'_>) -> Option<ConstInt> {
    match expr.unparenthesized() {
        Expression::Literal(Literal::Integer(li)) => match lower_int_literal(li.raw) {
            ArgValue::Int(v) => Some(ConstInt::Int(v)),
            _ => None,
        },
        // A negative literal: `ctype_alpha(-1)`, a position the catalog reads as an integer.
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Negation(_)) => {
            match const_int_of(u.operand)? {
                ConstInt::Int(v) => v.checked_neg().map(ConstInt::Int),
                _ => None,
            }
        }
        Expression::ConstantAccess(ca) => {
            let name = name_ref(&ca.name);
            if name.raw.contains('\\') {
                return None;
            }
            Some(if name.kind == RefKind::FullyQualified {
                ConstInt::Global(name.raw)
            } else {
                ConstInt::Const(name.raw)
            })
        }
        Expression::Binary(b) if matches!(b.operator, BinaryOperator::BitwiseOr(_)) => {
            let mut terms = Vec::new();
            for side in [b.lhs, b.rhs] {
                match const_int_of(side)? {
                    ConstInt::Or(inner) => terms.extend(inner),
                    term => terms.push(term),
                }
            }
            Some(ConstInt::Or(terms))
        }
        _ => None,
    }
}

/// One argument expression as a [`CallTarget`], or `None` when not written in source.
fn const_arg_of(expr: &Expression<'_>) -> Option<CallTarget> {
    match expr.unparenthesized() {
        // The parser hands escape-decoded bytes; a stream target is a path/URL/wrapper name,
        // so a lossy decode of non-UTF-8 bytes can only lose a narrowing, never invent
        // a scheme.
        Expression::Literal(Literal::String(ls)) => {
            Some(CallTarget::Literal(bytes_to_string(ls.value?)))
        }
        // The return-mode flag (issue #352). PHP's `true`/`false` are keywords to
        // the lexer, case-insensitively, so they never reach the `ConstantAccess`
        // arm below however they are spelled.
        Expression::Literal(Literal::True(_)) => Some(CallTarget::Bool(true)),
        Expression::Literal(Literal::False(_)) => Some(CallTarget::Bool(false)),
        Expression::ConstantAccess(ca) => {
            let name = name_ref(&ca.name);
            (!name.raw.contains('\\')).then_some(CallTarget::ConstFetch(name.raw))
        }
        _ => None,
    }
}

/// Classify one argument expression's **lvalue root** ([`RefTarget`]). The path is
/// peeled first: offsets and appends (`$v['k']`, `$v[]`) lead to the root they are
/// written through, and the target is the root's, with one rule for a peeled path.
/// An offset or append on an object runs its `ArrayAccess` methods, and an
/// `&offsetGet` lands the write wherever its reference points; an offset on an array
/// lands in an element, which may be a reference the caller handed in. So a peeled
/// path is [`RefTarget::Local`] only where the root is a temporary shown to hold no
/// object at any depth; elsewhere a root the frame cannot vouch for is unplaced.
///
/// | root | written whole | through `['k']`, `[]` or a chain of them |
/// |---|---|---|
/// | `$v`, a frame local, no aliasing construct | Local: its own slot | Unplaced: an object or a reference element |
/// | `$p`, a by-value parameter | Local: the frame's copy | Unplaced: the caller's object, or a reference element |
/// | `$p`, a by-reference parameter | ByRefParam: the caller's binding | ByRefParam: reached from the caller's binding |
/// | `$this` | This (PHP refuses to rebind it) | This: its `ArrayAccess` methods |
/// | `$this->p` | This | This (an object `p` holds, too: the residue below) |
/// | `$o->p`, `$o` a by-value parameter no statement writes, no aliasing construct | ParamObject: the caller's object (ADR-0108) | ParamObject |
/// | `$o->p`, any other object's property | Unplaced: the object is shared (#1261) | Unplaced |
/// | `$this->p->q` | Unplaced: the object `p` holds is shared | Unplaced |
/// | `Foo::$p`, `self::$p`, `static::$p` | Static: shared by every call | Static |
/// | a superglobal, `$GLOBALS['k']` | Superglobal | Superglobal |
/// | a `global` or `static` name, a frame whose aliasing constructs are those and the bindings below | Global: the shared cell | Global |
/// | `$v` bound by `foreach (E as [$k =>] &$v)`, `[&$v] = E;`, `['k' => &$v] = E;`, where it holds | `E[k]`'s place: [`ref_target_at`] of `E` at Path | the same |
/// | `$v` bound by `$v = &E;`, where it holds | `E`'s place | `E[k]`'s place |
/// | a bound `$v` where its binding need not hold, or bound twice, `unset` where it holds, a by-ref param, a `global`/`static` name, bound to a bound name's root | Unplaced: the binding met depends on the path taken | Unplaced |
/// | any other name of a frame binding a name as above | as in a frame with no aliasing construct | the same |
/// | any other name of a frame with another aliasing construct, or with only `global`/`static` | Unplaced: any name may be rebound | Unplaced |
/// | a by-ref param the frame also binds with `global` or `static` | Unplaced: statement order decides | Unplaced |
/// | `$$v`, `${expr}` | Unplaced (the frame is aliasing, too) | Unplaced |
/// | a call or method-call result | Unplaced: it may return a reference | Unplaced |
/// | a temporary ([`is_temporary`]) | Local: no binding holds it | Local if [`object_free`], else Unplaced |
///
/// A `global` or `static` statement *after* the write leaves it in the local the name
/// still was; `writes-global` over-approximates that, soundly. The residue under
/// `$this->p[…]` and `Foo::$p[…]`: an `ArrayAccess` object the property holds is
/// written, which other holders may share; the label names the state the path starts
/// from, and the offset itself is the `operator-array-access` gap.
///
/// **A name the frame binds by reference** (issue #1277, ADR-0108 §10) is read where its
/// binding must hold: inside the `foreach` body, or in the statements after a binding
/// statement of the frame's own list (one in a branch or a loop is "another aliasing
/// construct"). A frame with a `goto` reads no binding. The region × form × depth table,
/// with `E` = `$this->rows` (each cell a test in `steins-infer`'s `ref_bindings.rs`):
///
/// | form | region | `$v` | `$v[0]` | `$v->p` |
/// |---|---|---|---|---|
/// | `foreach (E as &$v)`, `foreach (E as $k => &$v)` | the body, a branch in it | This | This | Unplaced: the object an element holds is shared |
/// | the same | after the loop, before it, the other branch of an `if` around it | Unplaced | Unplaced | Unplaced |
/// | `$v = &E;` | a later statement, a branch in one | This | This | Unplaced ([`object_place`] of `E`) |
/// | `[&$v] = E;`, `['k' => &$v] = E;` | a later statement, a branch in one | This | This | Unplaced |
/// | any statement form | an earlier statement | Unplaced | Unplaced | Unplaced |
///
/// The depth a write through a bound name reaches below `E`'s root composes the name's
/// own depth below that root with the write's below the name, as a call edge composes an
/// argument's ([`placed_depth`]): `sort($v)` over `foreach ($rows as &$v)` writes
/// `$rows` at `Path`.
///
/// [`ref_target_at`] asks the same table one or two depths further down (issue #1275).
fn ref_target_of_arg(expr: &Expression<'_>, cx: &EffectScanCx) -> RefTarget {
    ref_target_at(expr, Depth::Whole, cx)
}

/// Where a write lands that reaches `depth` below `expr` (issue #1275): at
/// [`Depth::Whole`] the expression as written, which is [`ref_target_of_arg`]'s table;
/// at [`Depth::Path`] through one more offset, the table's right-hand column; at
/// [`Depth::Object`] a property of the object the expression holds ([`object_place`]),
/// and at [`Depth::Deep`] the same object: a deep write a callee reports through a
/// parameter reaches it only below a property of the object the parameter holds.
pub(crate) fn ref_target_at(expr: &Expression<'_>, depth: Depth, cx: &EffectScanCx) -> RefTarget {
    if depth >= Depth::Object {
        return object_place(expr, cx);
    }
    let mut cur = expr.unparenthesized();
    let mut peeled = depth == Depth::Path;
    loop {
        match cur {
            Expression::ArrayAccess(aa) => cur = aa.array.unparenthesized(),
            Expression::ArrayAppend(aa) => cur = aa.array.unparenthesized(),
            _ => break,
        }
        peeled = true;
    }
    match cur {
        Expression::Variable(Variable::Direct(dv)) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            if name == "this" {
                return RefTarget::This;
            }
            // A name the frame binds by reference (issue #1277), where the binding holds.
            if let Some(bound) = cx.bound.get(&name) {
                return match bound.at(to_span(dv.span()).start) {
                    Some((place, _)) if peeled => place.path,
                    Some((place, _)) => place.whole,
                    None => RefTarget::Unplaced,
                };
            }
            match variable_target(&name, cx) {
                RefTarget::Local if peeled => RefTarget::Unplaced,
                target => target,
            }
        }
        Expression::Access(Access::Property(pa)) if is_this_expr(pa.object) => RefTarget::This,
        // U2 (ADR-0108): a property of the object a never-written by-value parameter holds,
        // and paths under it, is the caller's object.
        Expression::Access(Access::Property(pa)) => match object_place(pa.object, cx) {
            target @ RefTarget::ParamObject(_) => target,
            _ => RefTarget::Unplaced,
        },
        Expression::Access(Access::StaticProperty(_)) => RefTarget::Static,
        expr if is_temporary(expr) && (!peeled || object_free(expr)) => RefTarget::Local,
        _ => RefTarget::Unplaced,
    }
}

/// Where a write to a property of the object `expr` holds lands (issue #1275): the
/// place of a receiver, and of an argument at [`Depth::Object`].
///
/// | `expr` | place |
/// |---|---|
/// | `$this` | This |
/// | a by-value parameter no statement writes, no aliasing construct | ParamObject: the caller's object |
/// | `new C(...)` | Fresh: nothing held the object before, but its properties may hold what the constructor stored |
/// | a temporary shown to hold no object | Local: no object is written |
/// | anything else, a local holding an object included | Unplaced |
///
/// "No statement writes" is [`FrameBindings::unrebound_param`]: an assignment, `++`, a
/// `foreach` or `catch` binding, `unset`, or an argument of a call the scan cannot
/// resolve rules the name out. A bare argument of a resolvable call is the half only
/// callee resolution answers (a by-ref parameter rebinds it), so a [`RefTarget::ParamObject`]
/// here holds until the resolver finds such a call.
pub(crate) fn object_place(expr: &Expression<'_>, cx: &EffectScanCx) -> RefTarget {
    match expr.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => {
            let name = strip_dollar(bytes_to_string(dv.name));
            if name == "this" {
                return RefTarget::This;
            }
            if let Some(bound) = cx.bound.get(&name) {
                let place = bound.at(to_span(dv.span()).start);
                return place.map_or(RefTarget::Unplaced, |(place, _)| place.object);
            }
            match cx.value_params.get(&name) {
                Some(&index) if cx.bindings.unrebound_param(&name) => {
                    RefTarget::ParamObject(index)
                }
                _ => RefTarget::Unplaced,
            }
        }
        Expression::Instantiation(_) => RefTarget::Fresh,
        expr if is_temporary(expr) && object_free(expr) => RefTarget::Local,
        _ => RefTarget::Unplaced,
    }
}

/// How far below its root an argument expression reaches ([`PlacedArg::depth`], ADR-0108
/// §2), read from the outside in:
///
/// | expression | depth |
/// |---|---|
/// | `$a`, a call, a temporary | Whole |
/// | `$a['k']`, `$a[]`, a chain of them | Path |
/// | `$o->p`, `$this->p`, `$o?->p` over a root that is no property or offset | Object |
/// | `$o->p['k']`, `$o->p[]`, `$o->p->q`, `$a['k']->p` | Deep |
pub(crate) fn written_depth(expr: &Expression<'_>) -> Depth {
    let mut cur = expr.unparenthesized();
    let mut peeled = false;
    loop {
        match cur {
            Expression::ArrayAccess(aa) => cur = aa.array.unparenthesized(),
            Expression::ArrayAppend(aa) => cur = aa.array.unparenthesized(),
            Expression::Access(Access::Property(pa)) => return property_depth(pa.object, peeled),
            Expression::Access(Access::NullSafeProperty(pa)) => {
                return property_depth(pa.object, peeled);
            }
            _ => return if peeled { Depth::Path } else { Depth::Whole },
        }
        peeled = true;
    }
}

/// [`written_depth`] at a property access over `object`, `peeled` when an offset or
/// append was written below the property: the property itself is [`Depth::Object`] only
/// where nothing is written below it and its object is no property or offset.
fn property_depth(object: &Expression<'_>, peeled: bool) -> Depth {
    let nested = matches!(
        object.unparenthesized(),
        Expression::ArrayAccess(_)
            | Expression::ArrayAppend(_)
            | Expression::Access(Access::Property(_) | Access::NullSafeProperty(_))
    );
    if peeled || nested { Depth::Deep } else { Depth::Object }
}

/// One argument expression, placed at each depth ([`PlacedArg`]).
pub(crate) fn placed_arg(
    name: Option<String>,
    expr: &Expression<'_>,
    cx: &EffectScanCx,
) -> PlacedArg {
    let place = ArgPlace {
        whole: ref_target_at(expr, Depth::Whole, cx),
        path: ref_target_at(expr, Depth::Path, cx),
        object: ref_target_at(expr, Depth::Object, cx),
    };
    PlacedArg { name, depth: placed_depth(expr, cx), place }
}

/// [`written_depth`] measured from the root the write lands in: below a name the frame
/// binds by reference, where the binding holds, from the root of what it is bound to
/// ([`EffectScanCx::bound`]), composed as a call edge composes an argument's depth with
/// its callee's (`compose` in `steins-infer`'s `site/edge.rs`).
fn placed_depth(expr: &Expression<'_>, cx: &EffectScanCx) -> Depth {
    let depth = written_depth(expr);
    let Some(Expression::Variable(Variable::Direct(dv))) = root_of(expr) else { return depth };
    let name = strip_dollar(bytes_to_string(dv.name));
    match cx.bound.get(&name).and_then(|bound| bound.at(to_span(dv.span()).start)) {
        Some((_, base)) => compose(base, depth),
        None => depth,
    }
}

/// The depth below a root of a write `inner` below an expression that itself reaches
/// `outer` below that root: the table `compose` in `steins-infer`'s `site/edge.rs` reads
/// at a call edge (ADR-0108 §2).
const fn compose(outer: Depth, inner: Depth) -> Depth {
    match (outer, inner) {
        (Depth::Whole, depth) | (depth, Depth::Whole) => depth,
        (Depth::Path, Depth::Path) => Depth::Path,
        _ => Depth::Deep,
    }
}

/// The expression an lvalue is rooted at: offsets, appends and property fetches peeled.
fn root_of<'a, 'arena>(expr: &'a Expression<'arena>) -> Option<&'a Expression<'arena>> {
    let mut cur = expr.unparenthesized();
    loop {
        cur = match cur {
            Expression::ArrayAccess(aa) => aa.array.unparenthesized(),
            Expression::ArrayAppend(aa) => aa.array.unparenthesized(),
            Expression::Access(Access::Property(pa)) => pa.object.unparenthesized(),
            Expression::Access(Access::NullSafeProperty(pa)) => pa.object.unparenthesized(),
            Expression::Variable(Variable::Direct(_)) => return Some(cur),
            _ => return None,
        };
    }
}

/// Whether a by-reference argument with this root is a **temporary**: a value no
/// binding holds, so a write into it is gone with the call. PHP refuses most of
/// these outright (`sort([3, 1])` is an `Error`) and writes the rest into a
/// temporary slot with a notice (`sort($a = [3, 1])`); no caller can observe either.
/// A call is not one, since a function may return a reference.
fn is_temporary(expr: &Expression<'_>) -> bool {
    matches!(
        expr,
        Expression::Binary(_)
            | Expression::UnaryPrefix(_)
            | Expression::UnaryPostfix(_)
            | Expression::Literal(_)
            | Expression::CompositeString(_)
            | Expression::Assignment(_)
            | Expression::Conditional(_)
            | Expression::Array(_)
            | Expression::LegacyArray(_)
            | Expression::AnonymousClass(_)
            | Expression::Closure(_)
            | Expression::ArrowFunction(_)
            | Expression::ConstantAccess(_)
            | Expression::Match(_)
            | Expression::Clone(_)
            | Expression::Instantiation(_)
            | Expression::MagicConstant(_)
            | Expression::Access(Access::ClassConstant(_))
    )
}

/// The [`RefTarget`] of a plain `$name` root ([`ref_target_of_arg`]).
///
/// A by-reference parameter `$a` is [`RefTarget::ByRefParam`] only where nothing in the
/// frame may bind the name to anything but the caller's variable (issue #1277). Read
/// without statement order, each cause below makes it Unplaced at **every** occurrence; the
/// region rule for a bound name's `unset` (ADR-0108 §10) does not reach a parameter.
///
/// | entry point ↓ / cause → | none | `unset($a)` anywhere | `$a = &E` anywhere | `foreach (.. as &$a)`, `[&$a] = E` at any depth | `global $a`, `static $a` | another `&`, `extract()`, `$$v` |
/// |---|---|---|---|---|---|---|
/// | a by-ref builtin's argument (`sort($a)`, `sort($a[0])`) | ByRefParam | Unplaced | Unplaced | Unplaced | Unplaced | ByRefParam: the residue |
/// | the root of a binding's source (`foreach ($a as &$v)`, `$v = &$a`, `[&$v] = $a`) | ByRefParam | Unplaced | Unplaced | Unplaced | Unplaced | the frame reads no binding |
/// | [`object_place`] (`sort($a->p)`) | Unplaced: no by-ref param holds a `ParamObject` | Unplaced | Unplaced | Unplaced | Unplaced | Unplaced |
/// | an assignment through it (`$a = v`, [`ref_target_at`] from `param_write`) | ByRefParam | Unplaced | Unplaced (`param_write` reads the aliased frame too) | Unplaced | Unplaced | Unplaced (`param_write`) |
///
/// The causes are [`EffectScanCx::rebound`] and, for a `global`/`static` name of an
/// aliased frame, [`EffectScanCx::shared_names`].
fn variable_target(name: &str, cx: &EffectScanCx) -> RefTarget {
    if SUPERGLOBALS.contains(&name) {
        return RefTarget::Superglobal;
    }
    let shared = cx.shared_names.as_ref().map(|names| names.contains(name));
    // A by-ref parameter aliases the *caller's* binding: writing it is caller-observable.
    // One the frame may bind to something else first (the table above) is the caller's or
    // not by statement order, which this scan does not read.
    if let Some(&index) = cx.byref_params.get(name) {
        return if shared == Some(true) || cx.rebound.contains(name) {
            RefTarget::Unplaced
        } else {
            RefTarget::ByRefParam(index)
        };
    }
    if !cx.frame_aliased {
        return RefTarget::Local;
    }
    // In an aliased frame no name is provably frame-private (`$a = &$b`, `extract()`,
    // `$$v` can rebind anything); proving *which* names survive is a dataflow question
    // this structural scan doesn't ask (ADR-0001 give-up discipline). The exceptions are
    // the frames whose only such constructs are `global $name;`, `static $name;` and the
    // reference bindings [`EffectScanCx::bound`] reads: such a name writes the shared
    // cell, or the local it was before the statement ran, so `writes-global` covers it;
    // and where the frame binds some name by reference, every name neither imported nor
    // bound is placed as in a frame with no aliasing construct (issue #1277).
    match shared {
        Some(true) => RefTarget::Global,
        Some(false) if cx.binds_refs => RefTarget::Local,
        _ => RefTarget::Unplaced,
    }
}

/// A name the frame binds by reference ([`EffectScanCx::bound`]).
#[derive(Debug, Clone, Copy)]
struct BoundName {
    /// Where the binding must hold ([`RefBinding::holds`]).
    holds: Span,
    /// Where a write to the name lands while it holds, at each depth below the name, and
    /// how deep below that root the name itself is; `None` where the name is unplaced
    /// everywhere.
    place: Option<(ArgPlace, Depth)>,
}

impl BoundName {
    /// The place of an occurrence of the name at byte offset `at`: `None` outside the
    /// region the binding must hold in.
    fn at(self, at: u32) -> Option<(ArgPlace, Depth)> {
        self.place.filter(|_| within(self.holds, at))
    }
}

/// Whether byte offset `at` falls inside `span`.
const fn within(span: Span, at: u32) -> bool {
    span.start <= at && at < span.end
}

/// The per-frame context the site scan consults: the ADR-0033
/// callback-resolution map, plus the two facts by-ref out-parameter coloring
/// needs about the enclosing frame (ADR-0063 §2.3).
pub(crate) struct EffectScanCx {
    /// Body-local single-assignment `$var → CallbackRef` map (ADR-0033).
    pub(crate) locals: HashMap<String, CallbackRef>,
    /// Names bound by a by-ref parameter, with the parameter's index: writes through them
    /// are caller-observable.
    byref_params: HashMap<String, u16>,
    /// The by-value, non-variadic parameters, with their indices: the object one holds is
    /// the caller's while the frame never writes the name ([`object_place`]).
    value_params: HashMap<String, u16>,
    /// The names the frame binds to shared state with `global` or `static`, when such
    /// statements of plain names and the reference bindings of [`Self::bound`] are the
    /// frame's only give-up constructs ([`frame_refs`]); `None` otherwise.
    shared_names: Option<HashSet<String>>,
    /// The names such a frame binds by reference (issue #1277): placed at the root of what
    /// they are bound to where the binding must hold, and unplaced elsewhere.
    bound: HashMap<String, BoundName>,
    /// Whether such a frame binds any name by reference: its other names are then placed
    /// as in a frame with no aliasing construct.
    binds_refs: bool,
    /// The by-reference parameters the frame may bind to something other than the
    /// caller's variable ([`rebound_names`]): each is unplaced at every occurrence.
    rebound: HashSet<String>,
    /// Whether the frame carries any construct defeating "this name is frame-private"
    /// — `global`, `static`, `$$v`, `extract`/`compact`, `eval`, `include`, a reference
    /// assignment, or by-ref `use (&$x)`. Exactly the ADR-0001 give-up list ([`scan_opaque`]).
    pub(crate) frame_aliased: bool,
    /// What this frame writes, for the ADR-0067 declared-receiver gate.
    pub(crate) writes: ReceiverWrites,
    /// Whether the frame is a `__construct` body, whose writes to `$this`'s own
    /// properties are exempt from [`crate::ast::StateConstruct::PropertyWrite`]
    /// ([`property_write_span`]). Only a method sets it: a closure or arrow
    /// function defined in a constructor is a frame of its own.
    pub(crate) constructor: bool,
    /// The frame's declared return type as the resolver reads it, when it spells a `string`
    /// member ([`crate::lower_site::return_hint_text`]): a `return <expr>` is then a coercion
    /// site (ADR-0099 §4.3's Coerce row). `None` for a frame with no such type.
    pub(crate) returns: Option<String>,
    /// What the frame's variables are shown to hold, for the [`crate::ast::ArgShape`] of a
    /// bare variable argument; opaque until [`Self::with_body`] builds it.
    pub(crate) bindings: FrameBindings,
    /// The variables of the frame that may hold a value to drop (ADR-0100 §7);
    /// empty until [`Self::with_body`] reads the frame.
    pub(crate) drops: crate::lower_site::DropSubjects,
}

impl EffectScanCx {
    /// Build the context for a function-like frame: parameter list, callback map,
    /// aliasing verdict, and receiver-write set (ADR-0067).
    pub(crate) fn new(
        params: &mago_syntax::cst::FunctionLikeParameterList<'_>,
        locals: HashMap<String, CallbackRef>,
        frame_aliased: bool,
        writes: ReceiverWrites,
    ) -> Self {
        let mut byref_params = HashMap::new();
        let mut value_params = HashMap::new();
        for (index, p) in params.parameters.iter().enumerate() {
            let Ok(index) = u16::try_from(index) else { break };
            let name = strip_dollar(bytes_to_string(p.variable.name));
            if p.is_reference() {
                byref_params.insert(name, index);
            } else if p.ellipsis.is_none() {
                value_params.insert(name, index);
            }
        }
        let bindings = FrameBindings::opaque();
        let drops = crate::lower_site::DropSubjects::new();
        Self {
            locals,
            byref_params,
            value_params,
            shared_names: None,
            bound: HashMap::new(),
            binds_refs: false,
            rebound: HashSet::new(),
            frame_aliased,
            writes,
            constructor: false,
            returns: None,
            bindings,
            drops,
        }
    }

    /// A generator's `return` is the value `Generator::getReturn()` hands back, which no return
    /// type converts: such a frame has no return site.
    pub(crate) fn generator(mut self, is_generator: bool) -> Self {
        if is_generator {
            self.returns = None;
        }
        self
    }

    /// `__toString` has an implicit `: string` return type (witnessed: `return new S` converts).
    pub(crate) fn implicit_to_string(mut self, method: &[u8]) -> Self {
        if self.returns.is_none() && method.eq_ignore_ascii_case(b"__tostring") {
            self.returns = Some("string".to_owned());
        }
        self
    }

    /// Record the names an aliased frame binds with `global` or `static`, and those it
    /// binds by reference ([`frame_refs`]). A frame that is not aliased has nothing to
    /// place this way.
    pub(crate) fn importing<'a, 'arena: 'a>(
        mut self,
        statements: impl Iterator<Item = &'a Statement<'arena>>,
    ) -> Self {
        let statements: Vec<_> = statements.collect();
        self.note_rebinds(statements.iter().map(|s| Node::Statement(s)));
        if !self.frame_aliased {
            return self;
        }
        if let Some(refs) = frame_refs(&statements) {
            self.shared_names = Some(refs.shared);
            self.binds_refs = !refs.bindings.is_empty();
            self.bound = self.bound_names(&refs.bindings, &refs.unset);
        }
        self
    }

    /// Record which by-reference parameters `body` may rebind ([`Self::rebound`]). Read
    /// before any name is placed, by [`Self::importing`], and again by [`Self::with_body`]
    /// for a frame that imports nothing (an arrow function).
    fn note_rebinds<'a, 'arena: 'a>(&mut self, body: impl Iterator<Item = Node<'a, 'arena>>) {
        if self.byref_params.is_empty() {
            return;
        }
        let mut names = HashSet::new();
        body.for_each(|node| rebound_names(&node, &mut names));
        names.retain(|name| self.byref_params.contains_key(name));
        self.rebound.extend(names);
    }

    /// Place every name `bindings` bind (issue #1277): at the root of what it is bound to,
    /// one offset below it for an element binding, where the binding holds. A name is
    /// unplaced everywhere when two constructs bind it, an `unset` inside the region its
    /// binding holds in unbinds it there (one outside it, after a loop, does not), it is a
    /// by-reference parameter or a `global`/`static` name, or what it is bound to is
    /// rooted at a bound name: in each the binding a write meets depends on the path taken.
    fn bound_names(
        &self,
        bindings: &[RefBinding<'_, '_>],
        unset: &[(String, u32)],
    ) -> HashMap<String, BoundName> {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for b in bindings {
            *count.entry(b.name.as_str()).or_default() += 1;
        }
        let root_bound = |b: &RefBinding<'_, '_>| match root_of(b.source) {
            Some(Expression::Variable(Variable::Direct(dv))) => {
                count.contains_key(strip_dollar(bytes_to_string(dv.name)).as_str())
            }
            _ => false,
        };
        let shared = self.shared_names.as_ref();
        bindings
            .iter()
            .map(|b| {
                let unplaced = count[b.name.as_str()] > 1
                    || unset.iter().any(|(name, at)| *name == b.name && within(b.holds, *at))
                    || self.byref_params.contains_key(&b.name)
                    || shared.is_some_and(|names| names.contains(&b.name))
                    || root_bound(b);
                let place = (!unplaced).then(|| self.binding_place(b));
                (b.name.clone(), BoundName { holds: b.holds, place })
            })
            .collect()
    }

    /// Where a write to the name `b` binds lands while it holds, at each depth below the
    /// name, and how deep below that root the name itself is: `$v = &E` is `E`, an element
    /// binding is one offset below `E`, and the object an element holds is shared.
    fn binding_place(&self, b: &RefBinding<'_, '_>) -> (ArgPlace, Depth) {
        let source = b.source;
        if b.element {
            let at = ref_target_at(source, Depth::Path, self);
            let place = ArgPlace { whole: at, path: at, object: RefTarget::Unplaced };
            (place, compose(written_depth(source), Depth::Path))
        } else {
            let place = ArgPlace {
                whole: ref_target_at(source, Depth::Whole, self),
                path: ref_target_at(source, Depth::Path, self),
                object: object_place(source, self),
            };
            (place, written_depth(source))
        }
    }

    /// Record the frame's return type ([`Self::returns`]) from its declaration.
    pub(crate) fn returning(mut self, hint: Option<&Hint<'_>>) -> Self {
        self.returns = hint.and_then(crate::lower_site::return_hint_text);
        self
    }

    /// Mark the frame as a `__construct` body ([`Self::constructor`]).
    pub(crate) const fn in_constructor(mut self, constructor: bool) -> Self {
        self.constructor = constructor;
        self
    }

    /// Summarize what `body` stores into the frame's variables
    /// ([`FrameBindings`]); an aliasing frame keeps the opaque summary.
    pub(crate) fn with_body<'a, 'arena: 'a>(
        mut self,
        params: &mago_syntax::cst::FunctionLikeParameterList<'_>,
        captures: Captures<'_>,
        body: impl Iterator<Item = Node<'a, 'arena>> + Clone,
    ) -> Self {
        self.drops = crate::lower_site::drop_subjects(params, body.clone(), self.constructor);
        self.note_rebinds(body.clone());
        if !self.frame_aliased {
            self.bindings = FrameBindings::new(params, captures, body);
        }
        self
    }
}

/// What a frame **writes**, for the ADR-0067 declared-receiver gate: a receiver keeps
/// its declaration's effect envelope only while its binding is still the one declared,
/// so any write anywhere in the body — assignment, increment, `foreach`/`catch` binding,
/// or a by-ref-capable call — disqualifies **every** use of that name (pre-ADR-0067 taint).
#[derive(Debug, Default)]
pub(crate) struct ReceiverWrites {
    /// Variable names (no `$`) the body may write, over-approximated.
    vars: HashSet<String>,
    /// `$this->…` property names the body may write, over-approximated.
    props: HashSet<String>,
    /// Treat *every* name as written — a frame the gate doesn't model (a closure/
    /// arrow body, or one where `$this` escapes to another name).
    all: bool,
}

impl ReceiverWrites {
    /// The verdict for a frame the gate does not model: nothing is stable.
    pub(crate) fn poisoned() -> Self {
        Self { vars: HashSet::new(), props: HashSet::new(), all: true }
    }

    pub(crate) fn writes_var(&self, name: &str) -> bool {
        self.all || self.vars.contains(name)
    }

    pub(crate) fn writes_prop(&self, name: &str) -> bool {
        self.all || self.props.contains(name)
    }
}

/// Collect a statement body's [`ReceiverWrites`]. Variables reuse the existing
/// over-approximating collectors (assignment/increment/binding lvalues, plus any
/// variable handed to a call), joined with [`collect_frame_rebinds`] for constructs
/// those collectors miss; properties get the same treatment via [`collect_this_prop_writes`].
pub(crate) fn receiver_writes<'a, 'arena>(statements: impl Iterator<Item = &'a Statement<'arena>>) -> ReceiverWrites
where
    'arena: 'a,
{
    let mut vars: Vec<String> = Vec::new();
    let mut w = ReceiverWrites::default();
    for s in statements {
        let node = Node::Statement(s);
        collect_assign_writes(&node, &mut vars);
        collect_call_vars(&node, &mut vars);
        collect_frame_rebinds(&node, &mut vars);
        collect_this_prop_writes(&node, &mut w);
    }
    w.vars = vars.into_iter().collect();
    w
}

/// The two ways a frame's *binding* changes without an assignment the shared
/// collectors see — both count as writes for the declared-receiver gate:
///
/// * a **by-ref closure capture**, `use (&$r)`: the closure can rebind `$r` whenever
///   called, so it's written unconditionally. A by-value `use ($r)`/arrow capture
///   is a copy and rebinds nothing.
/// * a **`global $r;`** statement, rebinding to the interpreter's global — legal
///   even when `$r` is a parameter.
///
/// Over-collection is sound (falls back to pre-ADR-0067 taint). Descends into nested
/// closures (own binding) but not named function/class-like declarations.
fn collect_frame_rebinds(node: &Node<'_, '_>, out: &mut Vec<String>) {
    match node {
        Node::Closure(cl) => {
            if let Some(use_clause) = &cl.use_clause {
                for v in use_clause.variables.iter() {
                    if v.ampersand.is_some() {
                        let name = strip_dollar(bytes_to_string(v.variable.name));
                        if !out.contains(&name) {
                            out.push(name);
                        }
                    }
                }
            }
        }
        Node::Global(g) => {
            for v in g.variables.iter() {
                if let Variable::Direct(dv) = v {
                    let name = strip_dollar(bytes_to_string(dv.name));
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
        Node::Function(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => {}
    }
    for child in children(node) {
        collect_frame_rebinds(&child, out);
    }
}

/// Record every `$this->prop` a subtree may **write** (poisoning the whole property
/// set when `$this` escapes into another binding). Mirrors [`collect_assign_writes`]'s
/// traversal but **descends into closures/arrow functions** — a non-static one shares
/// the enclosing `$this`. Descending into a `static function(){}` over-collects (sound);
/// named function/class-like declarations, whose `$this` is foreign, are not descended.
fn collect_this_prop_writes(node: &Node<'_, '_>, w: &mut ReceiverWrites) {
    match node {
        Node::Assignment(a) => {
            collect_this_props(&Node::Expression(a.lhs), &mut w.props);
            // `$x = $this;` — every property is writable through the other name.
            if is_this_expr(a.rhs) {
                w.all = true;
            }
            collect_this_prop_writes(&Node::Expression(a.rhs), w);
            return;
        }
        Node::UnaryPrefix(u) => {
            if matches!(
                u.operator,
                UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_)
            ) {
                collect_this_props(&Node::Expression(u.operand), &mut w.props);
            }
        }
        Node::UnaryPostfix(u) => collect_this_props(&Node::Expression(u.operand), &mut w.props),
        Node::ForeachValueTarget(t) => {
            collect_this_props(&Node::Expression(t.value), &mut w.props);
            return;
        }
        Node::ForeachKeyValueTarget(t) => {
            collect_this_props(&Node::Expression(t.key), &mut w.props);
            collect_this_props(&Node::Expression(t.value), &mut w.props);
            return;
        }
        Node::Unset(u) => {
            for v in u.values.iter() {
                collect_this_props(&Node::Expression(v), &mut w.props);
            }
        }
        // An argument may be taken by reference, so handing a property to a call counts
        // as a write here — and handing `$this` itself escapes entirely.
        Node::FunctionCall(c) => note_argument_escapes(&c.argument_list, w),
        Node::MethodCall(c) => note_argument_escapes(&c.argument_list, w),
        Node::NullSafeMethodCall(c) => note_argument_escapes(&c.argument_list, w),
        Node::StaticMethodCall(c) => note_argument_escapes(&c.argument_list, w),
        // A foreign `$this` — this is a foreign world; closures/arrows share ours instead.
        Node::Function(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return,
        _ => {}
    }
    for child in children(node) {
        collect_this_prop_writes(&child, w);
    }
}

/// Record one call's argument list into the declared-receiver write set.
fn note_argument_escapes(list: &mago_syntax::cst::ArgumentList<'_>, w: &mut ReceiverWrites) {
    for arg in list.arguments.iter() {
        let value = arg.value().unparenthesized();
        if is_this_expr(value) {
            w.all = true;
        }
        collect_this_props(&Node::Expression(value), &mut w.props);
    }
}

/// Collect every `$this->prop` property name in a subtree (over-collection is
/// intended: this feeds write positions, where forgetting more is sound).
fn collect_this_props(node: &Node<'_, '_>, out: &mut HashSet<String>) {
    if let Node::PropertyAccess(pa) = node
        && let Some((var, prop)) = prop_fetch_of(pa.object, &pa.property)
        && var == "this"
    {
        out.insert(prop);
    }
    for child in children(node) {
        collect_this_props(&child, out);
    }
}

/// Whether an expression is exactly `$this`.
fn is_this_expr(expr: &Expression<'_>) -> bool {
    matches!(
        expr.unparenthesized(),
        Expression::Variable(Variable::Direct(dv)) if strip_dollar(bytes_to_string(dv.name)) == "this"
    )
}

/// Whether any statement of a frame carries an ADR-0001 give-up-list construct —
/// the [`EffectScanCx::frame_aliased`] verdict for a statement body.
pub(crate) fn body_aliased<'a, 'arena>(statements: impl Iterator<Item = &'a Statement<'arena>>) -> bool
where
    'arena: 'a,
{
    statements.into_iter().any(|s| node_poisons(&Node::Statement(s)))
}

/// What a frame binds that write placement reads ([`frame_refs`]).
pub(crate) struct FrameRefs<'a, 'arena> {
    /// The plain names its `global` and `static` statements bind to shared state.
    pub(crate) shared: HashSet<String>,
    /// Its reference bindings ([`ref_bindings_of`]).
    pub(crate) bindings: Vec<RefBinding<'a, 'arena>>,
    /// The plain names an `unset` of the frame unbinds, with the `unset`'s offset, when the
    /// frame binds any name by reference.
    pub(crate) unset: Vec<(String, u32)>,
}

/// What a frame binds, when its `global` and `static` statements of plain variables
/// (`global $a, $b;`, `static $seen = [];`) and the reference bindings
/// [`ref_bindings_of`] reads are its **only** ADR-0001 give-up constructs (issue #1277).
/// `None` when any other construct is there (an array literal's `['k' => &$x]`,
/// `$this->r = &$x`, `use (&$x)`, a binding nested in a branch or a loop, `extract()`,
/// `$$v`, ...), a `global $$v`, a `goto` beside a reference binding, or no construct at
/// all. Under that condition no name but a `global`/`static` or bound one can be rebound;
/// a `global`/`static` one is bound to the shared cell or, before its statement runs, to
/// the frame, and a bound one is placed where its binding must hold.
pub(crate) fn frame_refs<'a, 'arena: 'a>(
    statements: &[&'a Statement<'arena>],
) -> Option<FrameRefs<'a, 'arena>> {
    let mut bindings = Vec::new();
    for s in statements {
        ref_bindings_of(s, &mut bindings);
    }
    let recognised: HashSet<Span> = bindings.iter().map(|b| b.site).collect();
    let mut shared = HashSet::new();
    let mut any = false;
    for s in statements {
        let node = Node::Statement(s);
        let mut sites = Vec::new();
        scan_opaque(&node, &mut sites, false);
        let mut spans = HashSet::new();
        for site in &sites {
            match site.construct {
                OpaqueConstruct::Global | OpaqueConstruct::StaticVar => {
                    spans.insert(site.span);
                }
                OpaqueConstruct::ReferenceAssign | OpaqueConstruct::ReferenceBinding
                    if recognised.contains(&site.span) => {}
                _ => return None,
            }
        }
        any |= !sites.is_empty();
        if !spans.is_empty() && !collect_shared_names(&node, &spans, &mut shared) {
            return None;
        }
    }
    let mut unset = Vec::new();
    if !bindings.is_empty() {
        // A `goto` can enter a region past its binding, or re-enter code before it.
        if statements.iter().any(|s| subtree_has_goto(&Node::Statement(s))) {
            return None;
        }
        for s in statements {
            unset_names(&Node::Statement(s), &mut unset);
        }
    }
    any.then_some(FrameRefs { shared, bindings, unset })
}

/// Collect the plain names of every `global` or `static` statement under `node` whose
/// span is one of `spans` (the frame's own, as [`scan_opaque`] found them). `false` when
/// a `global` imports a name written at run time (`global $$v`).
fn collect_shared_names(
    node: &Node<'_, '_>,
    spans: &HashSet<Span>,
    out: &mut HashSet<String>,
) -> bool {
    match node {
        Node::Global(g) if spans.contains(&to_span(g.span())) => {
            for v in g.variables.iter() {
                let Variable::Direct(dv) = v else { return false };
                out.insert(strip_dollar(bytes_to_string(dv.name)));
            }
            true
        }
        Node::Static(st) if spans.contains(&to_span(st.span())) => {
            for item in st.items.iter() {
                out.insert(strip_dollar(bytes_to_string(item.variable().name)));
            }
            true
        }
        _ => children(node).iter().all(|child| collect_shared_names(child, spans, out)),
    }
}

/// The bare callee variable name of a `$fn(...)` dynamic function call, if the
/// callee is a direct variable (`$fn`); `None` for other dynamic callees.
pub(crate) fn direct_var_callee(fc: &FunctionCall<'_>) -> Option<String> {
    match fc.function.unparenthesized() {
        Expression::Variable(Variable::Direct(dv)) => Some(strip_dollar(bytes_to_string(dv.name))),
        _ => None,
    }
}

/// A body-local single-assignment map `var → CallbackRef` (ADR-0033): a variable
/// written **exactly once** in the body, to a resolvable callback literal (closure /
/// first-class callable / string-literal function name), resolves a later `$var()`
/// call to that callback. Multiple writes exclude it (ambiguous → opaque taint). A
/// conditional single assignment still counts — structural, not path-sensitive.
pub(crate) fn collect_body_callables<'a, 'arena>(
    statements: impl Iterator<Item = &'a Statement<'arena>>,
) -> HashMap<String, CallbackRef>
where
    'arena: 'a,
{
    let mut candidates: HashMap<String, CallbackRef> = HashMap::new();
    let mut writes: HashMap<String, usize> = HashMap::new();
    let mut passed: Vec<String> = Vec::new();
    for s in statements {
        let node = Node::Statement(s);
        collect_callable_assigns(&node, &mut candidates, &mut writes);
        // A variable handed to any call may be rebound by reference (by-ref
        // conservatism, matching the value-env's invalidation) — treat it as an
        // extra write so its callback resolution is dropped (sound).
        collect_call_vars(&node, &mut passed);
    }
    for v in passed {
        *writes.entry(v).or_insert(0) += 1;
    }
    candidates.into_iter().filter(|(v, _)| writes.get(v).copied() == Some(1)).collect()
}

/// Recursively count per-variable writes and record `$v = <callback>` candidates
/// over a CST subtree, NOT descending into nested closures/functions/classes
/// (their assignments are a separate scope). A write is any direct-variable
/// assignment lvalue, increment/decrement, or `foreach`/`catch` binding.
fn collect_callable_assigns(
    node: &Node<'_, '_>,
    candidates: &mut HashMap<String, CallbackRef>,
    writes: &mut HashMap<String, usize>,
) {
    match node {
        Node::Assignment(a) => {
            // Count every direct-variable write target in the lvalue.
            let mut targets = Vec::new();
            collect_direct_vars(&Node::Expression(a.lhs), &mut targets);
            push_lvalue_globals(a.lhs, &mut targets);
            for t in &targets {
                *writes.entry(t.clone()).or_insert(0) += 1;
            }
            // A plain `$v = <callback>` records a candidate for `$v`.
            if a.operator.is_assign()
                && let Expression::Variable(Variable::Direct(dv)) = a.lhs.unparenthesized()
                && let Some(cb) = callback_ref_of_arg(a.rhs)
            {
                candidates.insert(strip_dollar(bytes_to_string(dv.name)), cb);
            }
            // The rhs may itself contain writes (a nested assignment).
            collect_callable_assigns(&Node::Expression(a.rhs), candidates, writes);
            return;
        }
        Node::UnaryPrefix(u) => {
            if matches!(
                u.operator,
                UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_)
            ) {
                let mut t = Vec::new();
                collect_direct_vars(&Node::Expression(u.operand), &mut t);
                push_lvalue_globals(u.operand, &mut t);
                for v in t {
                    *writes.entry(v).or_insert(0) += 1;
                }
            }
        }
        Node::UnaryPostfix(u) => {
            let mut t = Vec::new();
            collect_direct_vars(&Node::Expression(u.operand), &mut t);
            push_lvalue_globals(u.operand, &mut t);
            for v in t {
                *writes.entry(v).or_insert(0) += 1;
            }
        }
        Node::ForeachValueTarget(t) => {
            let mut vs = Vec::new();
            collect_direct_vars(&Node::Expression(t.value), &mut vs);
            push_lvalue_globals(t.value, &mut vs);
            for v in vs {
                *writes.entry(v).or_insert(0) += 1;
            }
        }
        Node::ForeachKeyValueTarget(t) => {
            let mut vs = Vec::new();
            collect_direct_vars(&Node::Expression(t.key), &mut vs);
            collect_direct_vars(&Node::Expression(t.value), &mut vs);
            push_lvalue_globals(t.key, &mut vs);
            push_lvalue_globals(t.value, &mut vs);
            for v in vs {
                *writes.entry(v).or_insert(0) += 1;
            }
        }
        Node::TryCatchClause(c) => {
            if let Some(v) = &c.variable {
                *writes.entry(strip_dollar(bytes_to_string(v.name))).or_insert(0) += 1;
            }
        }
        // Nested scopes are their own concern — do not descend.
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
        collect_callable_assigns(&child, candidates, writes);
    }
}

/// The constructor a `new class(...) {...}` expression runs, as the effect and
/// throw scans both read it (issues #804, #849).
pub(crate) enum AnonymousConstructor {
    /// The class body is never indexed, so a constructor it may bring — its
    /// own, or one a trait it uses supplies — is unseen, and taints like a
    /// dynamic `new`.
    Unseen,
    /// With neither, the constructor is the parent's, if the class extends one.
    Inherited(StaticClass),
    /// And there is none at all otherwise.
    None,
}

/// Read the [`AnonymousConstructor`] off an anonymous class's members and
/// `extends`.
pub(crate) fn anonymous_class_constructor(ac: &AnonymousClass<'_>) -> AnonymousConstructor {
    let own_constructor = ac.members.iter().any(|m| match m {
        ClassLikeMember::Method(m) => {
            bytes_to_string(m.name.value).eq_ignore_ascii_case("__construct")
        }
        ClassLikeMember::TraitUse(_) => true,
        _ => false,
    });
    if own_constructor {
        return AnonymousConstructor::Unseen;
    }
    match ac.extends.as_ref().and_then(|e| e.types.iter().next()) {
        Some(parent) => AnonymousConstructor::Inherited(StaticClass::Named(name_ref(parent))),
        None => AnonymousConstructor::None,
    }
}

/// Whether a direct variable's spelled name (`$` included) is one of the
/// [`SUPERGLOBALS`]. PHP spells them case-sensitively, and a variable variable
/// cannot reach one inside a function-like, so the direct spelling is all there is.
pub(crate) fn is_superglobal(name: &[u8]) -> bool {
    name.strip_prefix(b"$").is_some_and(|n| SUPERGLOBALS.iter().any(|s| s.as_bytes() == n))
}

/// Where `node` writes an instance property, if it does
/// ([`crate::ast::StateConstruct::PropertyWrite`]): the written lvalue's span. A `&` binding
/// counts, since a later write through the alias lands in the property; that
/// includes a by-reference `foreach` over a property, whose elements the loop
/// variable aliases.
///
/// `constructor` is ADR-0055's constructor-creation exemption (point 13, #313) as ADR-0108
/// §4 narrows it, applied to **exhaustiveness only**: inside a `__construct` body, a write
/// that replaces or rearranges a slot of `$this` whole is initialization of an object no
/// caller held, so it records nothing. The call edge drops a fresh object's whole-property
/// writes on the same ground ([`crate::ast::RefTarget::Fresh`]), so the exemption covers
/// exactly what leaves the slot its own and nothing that could make it the caller's:
///
/// | form, base literally `$this`, in a constructor | recorded |
/// |---|---|
/// | `$this->p = v`, `op=`, `??=`, `++`/`--` | no: the slot's own value |
/// | `foreach (.. as $this->p)`, `[$this->a, $this->b] = v`, by value | no |
/// | `$this->p[] = v`, one append straight on the property | no: the slot's own array |
/// | `$this->p = &$x`, `$this->p['k'] = &$x`, `[&$this->p] = v`, `foreach (.. as &$this->p)` | yes: binds the slot |
/// | `$this->p['k'] = v`, `op=`, `++`, `$this->p['k'][] = v` | yes: may write through a reference element |
/// | `foreach ($this->p as &$v)`, `$r = &$this->p` | yes: aliases the slot or its elements |
/// | `unset($this->p)`, `unset($this->p['k'])` | yes |
///
/// A by-reference promoted parameter binds its slot before the first statement
/// ([`promoted_reference_spans`]). `$self = $this; $self->p = …` (the base is not
/// literally `$this`), a write to another object's property, and a `$this` write in a
/// closure or arrow function defined in the constructor, which can run after
/// construction, stay recorded.
pub(crate) fn property_write_span(node: &Node<'_, '_>, constructor: bool) -> Option<mago_span::Span> {
    let written = |e: &Expression<'_>, exempt: Exempt| writes_property(e, exempt).then(|| e.span());
    let slot = if constructor { Exempt::Slot } else { Exempt::None };
    match node {
        Node::Assignment(a) => {
            let binds = matches!(
                a.rhs.unparenthesized(),
                Expression::UnaryPrefix(u)
                    if matches!(u.operator, UnaryPrefixOperator::Reference(_))
            );
            let exempt = match (constructor, binds) {
                (true, false) if a.operator.is_assign() => Exempt::SlotOrAppend,
                (true, false) => Exempt::Slot,
                _ => Exempt::None,
            };
            written(a.lhs, exempt)
        }
        Node::UnaryPrefix(u) => match u.operator {
            UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_) => {
                written(u.operand, slot)
            }
            UnaryPrefixOperator::Reference(_) => written(u.operand, Exempt::None),
            _ => None,
        },
        // `$x++` / `$x--`, the only postfix operators, write their operand.
        Node::UnaryPostfix(u) => written(u.operand, slot),
        // An `unset` is never exempt: a whole property leaves the slot undefined, and an
        // offset may write through a reference element below it.
        Node::Unset(u) => u.values.iter().find_map(|v| written(v, Exempt::None)),
        Node::Foreach(fe) => {
            let target = &fe.target;
            let by_ref = target.value().is_reference();
            let aliased = if by_ref { written(fe.expression, Exempt::None) } else { None };
            let value = if by_ref { Exempt::None } else { slot };
            aliased
                .or_else(|| target.key().and_then(|k| written(k, slot)))
                .or_else(|| written(target.value(), value))
        }
        _ => None,
    }
}

/// The spans of a constructor's by-reference promoted parameters (ADR-0108 §4): each binds
/// its property's slot to the caller's variable before the first statement runs, as
/// `$this->p = &$p` would, so each is a [`crate::ast::StateConstruct::PropertyWrite`].
pub(crate) fn promoted_reference_spans(
    params: &mago_syntax::cst::FunctionLikeParameterList<'_>,
) -> Vec<mago_span::Span> {
    params
        .parameters
        .iter()
        .filter(|p| p.is_promoted_property() && p.is_reference())
        .map(HasSpan::span)
        .collect()
}

/// Which writes through `$this` a constructor's [`property_write_span`] leaves
/// unrecorded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Exempt {
    /// None: every property write is recorded.
    None,
    /// `$this->p` written whole.
    Slot,
    /// `$this->p` written whole, or one append straight on it (`$this->p[] = v`).
    SlotOrAppend,
}

/// Whether an lvalue's write lands in an instance property. Offsets peel down to
/// the base written through (`$o->p[] = …` and `$o->p['k'] = …` write `$o->p`),
/// a property access there is the write (`$a[0]->p = …` included), and a
/// destructuring pattern asks each of its targets. An offset's *index* is a read.
/// `exempt` leaves out the constructor's own slot writes of [`property_write_span`],
/// decided per target: only `$this->p` itself, and under [`Exempt::SlotOrAppend`] one
/// append on it, never a path through it.
fn writes_property(lvalue: &Expression<'_>, exempt: Exempt) -> bool {
    let each = |element: &ArrayElement<'_>| element_writes_property(element, exempt);
    let this_slot = |e: &Expression<'_>| {
        matches!(
            e.unparenthesized(),
            Expression::Access(Access::Property(pa)) if is_this_expr(pa.object)
        )
    };
    let top = lvalue.unparenthesized();
    if exempt != Exempt::None && this_slot(top) {
        return false;
    }
    if exempt == Exempt::SlotOrAppend
        && let Expression::ArrayAppend(ap) = top
        && this_slot(ap.array)
    {
        return false;
    }
    let mut cur = top;
    loop {
        cur = match cur {
            Expression::ArrayAccess(aa) => aa.array.unparenthesized(),
            Expression::ArrayAppend(ap) => ap.array.unparenthesized(),
            Expression::Access(Access::Property(_) | Access::NullSafeProperty(_)) => return true,
            Expression::Array(a) => return a.elements.iter().any(each),
            Expression::LegacyArray(a) => return a.elements.iter().any(each),
            Expression::List(l) => return l.elements.iter().any(each),
            _ => return false,
        };
    }
}

/// [`writes_property`] for one destructuring target; a key is a read, and a target a
/// destructuring binds by reference (`[&$this->p] = $src`) is never exempt.
fn element_writes_property(element: &ArrayElement<'_>, exempt: Exempt) -> bool {
    let slot = if exempt == Exempt::None { Exempt::None } else { Exempt::Slot };
    match element {
        ArrayElement::KeyValue(kv) => writes_property(kv.value, slot),
        ArrayElement::Value(v) => writes_property(v.value, slot),
        ArrayElement::Variadic(_) | ArrayElement::Missing(_) => false,
    }
}

/// Walk a body subtree, appending every instance/static method call as a
/// [`CallExpr`] (ADR-0043 §6 comprehensive method-call surface). Mirrors
/// the site scan's traversal discipline: descends control flow and
/// sub-expressions (`foo($this->m($x))` is captured) but not nested
/// function/closure/class-like bodies, their own scopes. Dynamic receivers/
/// selectors are still recorded ([`Callee::Dynamic`]) so the sweep can taint them.
/// Constructor calls are omitted — the constructor is magic, never a transform
/// candidate.
pub(crate) fn scan_method_calls(node: &Node<'_, '_>, out: &mut Vec<CallExpr>) {
    match node {
        Node::MethodCall(mc) => out.push(CallExpr {
            receiver_call: receiver_call(mc.object, &mc.method, false),
            ..lower_method_call(
                mc.object,
                &mc.method,
                &mc.argument_list,
                to_span(mc.span()),
                false,
            )
        }),
        Node::NullSafeMethodCall(mc) => out.push(CallExpr {
            receiver_call: receiver_call(mc.object, &mc.method, true),
            ..lower_method_call(
                mc.object,
                &mc.method,
                &mc.argument_list,
                to_span(mc.span()),
                true,
            )
        }),
        Node::StaticMethodCall(sc) => {
            out.push(lower_static_call(sc.class, &sc.method, &sc.argument_list, to_span(sc.span())));
        }
        // A method/static **first-class callable** — `$o->m(...)`, `Foo::m(...)` (PHP
        // 8.1) — is not a call but a reference to the method as a value, making its
        // callers unenumerable exactly as `[$o, 'm']` does. Lowers to
        // [`ArgValue::Other`], invisible to the value scan; recorded here as a
        // non-positional reference-"call" so the reverse sweep taints the method
        // instead of promoting it. Constructor first-class callables cannot exist.
        Node::MethodPartialApplication(mpa) => {
            out.push(first_class_method_ref(mpa.object, &mpa.method, to_span(mpa.span())));
        }
        Node::StaticMethodPartialApplication(spa) => {
            out.push(first_class_static_ref(spa.class, &spa.method, to_span(spa.span())));
        }
        // Nested scopes are their own concern — do not descend.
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
        scan_method_calls(&child, out);
    }
}
