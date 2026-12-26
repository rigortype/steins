//! Declaration lowering: the file-wide CST walk and the functions, classes,
//! interfaces, traits, enums, methods, properties, parameters and type hints it
//! emits, plus the docblock index (ADR-0029) and the `#[Pure]`/`#[Effect]`
//! attribute recognition (ADR-0018).

use std::collections::HashSet;

use mago_span::HasSpan;
use mago_syntax::cst::{
    Access, AnonymousClass, Argument, ArrayElement, Attribute, BinaryOperator, Class, ClassLikeMember, ClassLikeMemberSelector, Expression,
    Function, FunctionCall, Hint, Identifier, Literal, MagicConstant, Method, MethodBody, Modifier,
    Node, PartialArgument, PlainProperty, Program, Property, PropertyItem, Statement,
    TraitUseAdaptation, TraitUseMethodReference, TraitUseSpecification, TriviaKind,
    UnaryPrefixOperator, UseItems,
};

use crate::ArrayKey;
use crate::ast::{
    AnonClassEdge, ArgValue, CatchClause, ClassAliasEdge, ClassConstDecl, ClassDecl, ClassRef,
    DynamismKind, DynamismSite, EffectEnvelope, EnforcedTop, EnumCaseDecl, FunctionDecl,
    GlobalConstDecl, HintClass, HintShape,
    IncludePath, MethodDecl, NameRef, NativeType, Param, ParamTop, ParamTopKind, PropertyDecl,
    RefKind, ReflectionKind,
    ReflectionSite, RetBoundKeyword, RetBoundKind, ScalarType, Span, StaticClass, TypeMember,
    TraitAlias, TraitProp, Visibility, normalize_const_fqn,
};
use crate::lower_arg_shape::Captures;
use crate::lower_docs;
use crate::lower_effect::{
    EffectScanCx, body_aliased, collect_body_callables, receiver_writes,
};
use crate::lower_expr::{
    class_const_name, instantiation_class, is_strict_types_one, lower_arg_value, lower_call,
    method_name_of, trace_static_class,
};
use crate::lower_pipe;
use crate::lower_site::{
    HintClasses, body_end, param_default_sites, promoted_hook_sites, promoted_reference_sites,
    scan_owner_sites, scope_exit_sites,
};
use crate::names::{
    PREG_FLAG_CONST_NAMES, RefResolver, ctx_of, name_ref, use_binds_php_version_id,
    use_binds_preg_flag_const,
};
use crate::stack_guard;
use crate::tree::Lowered;
use crate::utf8_loss;
use crate::{bytes_to_string, children, strip_dollar, to_span};

// ---------------------------------------------------------------------------
// Lowering (private): walk the Mago CST, emit owned data.
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
#[expect(clippy::too_many_lines, reason = "predates the #778 ratchet; split when next reworked")]
pub(crate) fn walk(
    node: &Node<'_, '_>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
    conditional: bool,
    // Whether the CALL being descended into is reached through anything but the
    // program root, its namespace and the statement's own expression — the
    // statement-level question ADR-0094 §4 asks about `define()`, which
    // `conditional` cannot answer because it advances through the expression
    // spine that every call sits in.
    call_conditional: bool,
    typed_sig: bool,
    out: &mut Lowered,
) {
    lower_docs::collect(node, docs, out);
    match node {
        Node::Function(f) => out.functions.push(lower_function(f, aliases, docs, rc, conditional)),
        // A pipe's call is listed apart; what the pipe holds is walked as written.
        Node::Pipe(p) => lower_pipe::piped_call(p, &mut out.piped_calls),
        Node::FunctionCall(c) => {
            // `class_alias(...)` (ADR-0049 §2): two compile-time names (string literal or
            // `X::class`, issue #36) mint an index alias edge; a runtime-minted name dams
            // instead. Collected file-wide, before the call itself is lowered.
            classify_class_alias(c, rc, out);
            // `define(...)` (ADR-0078, issue #198): same split as `class_alias` above —
            // literal name mints a global constant, computed name dams.
            classify_define(c, call_conditional, out);
            // `dl(...)` (issue #928): a run-time extension load — recorded as a dam site
            // for the `extension_loaded()` fold, whatever its arguments.
            classify_dl(c, out);
            // `func_get_args()` under a typed signature (issue #30, report-only): the
            // declared argument shape is one the body then bypasses.
            if typed_sig
                && let Expression::Identifier(id) = c.function
                && bytes_to_string(id.last_segment()).eq_ignore_ascii_case("func_get_args")
            {
                out.reflection.push(ReflectionSite {
                    kind: ReflectionKind::FuncGetArgsInTypedSignature,
                    span: to_span(c.span()),
                });
            }
            // `define('…PHP_VERSION_ID', …)` with a literal name (issue #29): name-only,
            // over-broad — one hit disables the version-guard fold project-wide.
            if let Expression::Identifier(id) = c.function
                && bytes_to_string(id.last_segment()).eq_ignore_ascii_case(DEFINE_FN)
                && let Some(first) = c.argument_list.arguments.iter().next()
                && let Expression::Literal(Literal::String(ls)) = first.value().unparenthesized()
                && ls.value.is_some_and(|bytes| bytes_to_string(bytes).ends_with("PHP_VERSION_ID"))
            {
                out.php_version_id_declared = true;
            }
            // `define('…PREG_SET_ORDER', …)` and siblings (issue #168): same name-only,
            // over-broad scan — one hit disables the engine-constant flags resolution.
            if let Expression::Identifier(id) = c.function
                && bytes_to_string(id.last_segment()).eq_ignore_ascii_case(DEFINE_FN)
                && let Some(first) = c.argument_list.arguments.iter().next()
                && let Expression::Literal(Literal::String(ls)) = first.value().unparenthesized()
                && ls.value.is_some_and(|bytes| {
                    let name = bytes_to_string(bytes);
                    PREG_FLAG_CONST_NAMES.iter().any(|n| name.ends_with(n))
                })
            {
                out.preg_flag_const_declared = true;
            }
            out.calls.push(lower_call(c));
        }
        // `const PHP_VERSION_ID = …;` (issue #29): a userland twin, name-only, ns-blind.
        Node::Constant(con) => {
            if con.items.iter().any(|i| bytes_to_string(i.name.value) == "PHP_VERSION_ID") {
                out.php_version_id_declared = true;
            }
            // `const PREG_SET_ORDER = …;` and siblings (issue #168): same reading.
            if con
                .items
                .iter()
                .any(|i| PREG_FLAG_CONST_NAMES.contains(&bytes_to_string(i.name.value).as_str()))
            {
                out.preg_flag_const_declared = true;
            }
            // …and the same statement declares global constants (ADR-0078, issue #198),
            // one per item (a class constant is the separate `ClassLikeConstant` node).
            for item in con.items.iter() {
                let name = bytes_to_string(item.name.value);
                let offset = to_span(item.name.span).start;
                // ADR-0094 §4: the VALUE travels with the declaration when it is
                // a literal, so a same-file read can bind it without a sidecar.
                // Anything else — an arithmetic constant expression, an array, a
                // reference to another constant — is `None` and declines.
                let value = Some(lower_arg_value(item.value)).filter(ArgValue::is_literal);
                out.global_const_decls.push(GlobalConstDecl {
                    fqn: normalize_const_fqn(&qualify_const_decl(rc, offset, &name)),
                    span: to_span(item.name.span),
                    value,
                    conditional,
                    init_new: init_new(item.value),
                });
            }
        }
        // `use const … as PHP_VERSION_ID` (issue #29): an unqualified `PHP_VERSION_ID` in
        // this file then names the import, not the engine constant (exact, case-sensitive
        // match). Const imports are otherwise unlowered; this flag is all that's read.
        Node::Use(u) => {
            if use_binds_php_version_id(u) {
                out.php_version_id_aliased = true;
            }
            if use_binds_preg_flag_const(u) {
                out.preg_flag_const_aliased = true;
            }
        }
        // A partial application with placeholders (PHP 8.6, issue #1154) references its
        // function as a value; `f(...)` lowers to one already. A string callee
        // (`'f'(?)`, `'f'(...)`) names a function as a string callable does: fully
        // qualified, whatever the file imports.
        Node::FunctionPartialApplication(fpa) => match fpa.function.unparenthesized() {
            Expression::Identifier(id) => {
                let partial = !fpa.argument_list.is_first_class_callable();
                let refs = if partial { &mut out.partial_function_refs } else { &mut out.function_value_refs };
                refs.push(name_ref(id));
            }
            Expression::Literal(Literal::String(ls)) => {
                if let Some(raw) = utf8_loss::restore_literal(ls)
                    .and_then(|bytes| std::str::from_utf8(&bytes).ok().map(str::to_owned))
                {
                    let raw = raw.trim_start_matches('\\').to_owned();
                    let offset = to_span(ls.span).start;
                    let kind = RefKind::FullyQualified;
                    out.partial_function_refs.push(NameRef { raw, kind, offset });
                }
            }
            _ => {}
        },
        // Reflection-driven invocation, recognized by method name alone (issue #30,
        // report-only guess — see [`ReflectionKind`]).
        Node::MethodCall(mc) => push_reflection_method(&mc.method, to_span(mc.span()), out),
        Node::NullSafeMethodCall(mc) => push_reflection_method(&mc.method, to_span(mc.span()), out),
        // Anonymous class (ADR-0049 A4): edge-only lowering — inheritance refs, no
        // members/FQN. The S6 descendant-closure walk reads these to taint a closure.
        Node::AnonymousClass(ac) => {
            let body = scan_body(ac.members.iter());
            let (properties, hooked_properties) = composed_properties(ac, &body, docs, rc);
            out.anon_class_edges.push(AnonClassEdge {
                parent: ac.extends.as_ref().and_then(|e| e.types.iter().next()).map(name_ref),
                implements: ac
                    .implements
                    .as_ref()
                    .map(|i| i.types.iter().map(name_ref).collect())
                    .unwrap_or_default(),
                declares_destructor: body.declares_destructor,
                used_traits: body.used_traits,
                trait_aliases: body.trait_aliases,
                held_classes: body.held_classes,
                holds_parent: body.holds_parent,
                props: body.props,
                is_readonly: ac.modifiers.iter().any(Modifier::is_readonly),
                properties,
                hooked_properties,
                span: to_span(ac.span()),
            });
            // …and the SAME names are hard refs too (issue #182): a missing parent/
            // interface fatals at the declaring `new`, like a named class fatals at load.
            push_inheritance_refs(ac.extends.as_ref(), ac.implements.as_ref(), out);
        }
        // Class-reference positions verified to break at run time (ADR-0049 §5/S4,
        // widened by issue #182); only explicitly-named classes are collected, so
        // `class.undefined` never fires on self/static/parent/dynamic forms.
        //
        // (a) The original four hard-error expression positions.
        Node::Instantiation(inst) => {
            if let Some(r) = instantiation_class(inst) {
                out.hard_class_refs.push(r);
            }
        }
        Node::StaticMethodCall(sc) => {
            if let Some(StaticClass::Named(r)) = trace_static_class(sc.class) {
                if closure_bind_computed_scope(&r, sc) {
                    out.reflection.push(ReflectionSite {
                        kind: ReflectionKind::ClosureBindComputedScope,
                        span: to_span(sc.span()),
                    });
                }
                out.hard_class_refs.push(r);
            }
        }
        Node::LiteralString(ls) => out.push_name_string(ls),
        // The callee of a static first-class callable or partial application: read, but no
        // hard reference.
        Node::StaticMethodPartialApplication(spa) => {
            if let Some(StaticClass::Named(r)) = trace_static_class(spa.class) {
                out.callable_class_refs.push(r);
            }
        }
        Node::ClassConstantAccess(cc) => {
            // `X::class` is a plain string since PHP 8.0 — never a hard-error site.
            let is_class_const =
                class_const_name(&cc.constant).is_some_and(|n| n.eq_ignore_ascii_case("class"));
            if let Some(StaticClass::Named(r)) = trace_static_class(cc.class) {
                let refs =
                    if is_class_const { &mut out.callable_class_refs } else { &mut out.hard_class_refs };
                refs.push(r);
            }
        }
        Node::StaticPropertyAccess(sp) => {
            if let Some(StaticClass::Named(r)) = trace_static_class(sp.class) {
                out.hard_class_refs.push(r);
            }
        }
        // member absence (ADR-0078, issue #197)
        // Every property-write lvalue, collected wherever the walk visits a node — so a
        // write buried in a sub-expression (`f($o->dyn = 1)`) is seen too. Nested scopes
        // are NOT skipped (unlike `collect_assign_writes`): a closure's property write counts.
        Node::Assignment(a) => out.property_writes.push_lvalue(a.lhs),
        Node::UnaryPrefix(u) => {
            if matches!(
                u.operator,
                UnaryPrefixOperator::PreIncrement(_)
                    | UnaryPrefixOperator::PreDecrement(_)
                    | UnaryPrefixOperator::Reference(_)
            ) {
                out.property_writes.push_lvalue(u.operand);
            }
        }
        Node::UnaryPostfix(u) => out.property_writes.push_lvalue(u.operand),
        // `foreach ($xs as $o->p)` binds the property on every iteration.
        Node::ForeachValueTarget(t) => out.property_writes.push_lvalue(t.value),
        Node::ForeachKeyValueTarget(t) => {
            out.property_writes.push_lvalue(t.key);
            out.property_writes.push_lvalue(t.value);
        }
        // Issue #1050 (S0b): an argument can be a by-reference parameter, which creates the
        // property it names; the callee's by-ref-ness is unknown here, so every argument is
        // a possible NAMED write (never the project-wide dynamic bit).
        Node::PositionalArgument(a) => out.property_writes.push_argument(a.value),
        Node::NamedArgument(a) => out.property_writes.push_argument(a.value),
        // end member absence (ADR-0078, issue #197)
        // A bare constant fetch (ADR-0078, issue #198): the one read position, fatal
        // `Error: Undefined constant "X"` since PHP 8.0 (`php -r`-witnessed on 8.5.9).
        // The grammar excludes `X::CONST`/`__LINE__`/`true`/`false`/`null` by construction;
        // the textual check below is belt-and-braces for the case-insensitive reserved trio.
        Node::ConstantAccess(ca) => {
            let r = name_ref(&ca.name);
            let reserved = !r.raw.contains('\\')
                && ["true", "false", "null"].iter().any(|k| r.raw.eq_ignore_ascii_case(k));
            if !reserved {
                out.const_refs.push(r);
            }
        }
        // (b) Inheritance (issue #182): `extends`/`implements`/trait `use` — every one
        // fatals at CLASS LOAD time, the strongest consequence in the family.
        Node::Class(c) => push_inheritance_refs(c.extends.as_ref(), c.implements.as_ref(), out),
        Node::Interface(i) => push_inheritance_refs(i.extends.as_ref(), None, out),
        Node::Enum(e) => push_inheritance_refs(None, e.implements.as_ref(), out),
        Node::TraitUse(tu) => out.hard_class_refs.extend(tu.trait_names.iter().map(name_ref)),
        // (c) `catch (X $e)` (issue #182): a missing class never matches, silently
        // dead-handling. Reuses `lower_catch_clause` (ADR-0040's caught-name set); a
        // clause with an unresolvable member contributes nothing, not even resolvable arms.
        Node::TryCatchClause(c) => {
            let clause = lower_catch_clause(c);
            if !clause.has_unresolvable {
                out.hard_class_refs.extend(clause.classes);
            }
        }
        // (d) Native type declarations (issue #182): a missing class in a param/return/
        // property type raises `TypeError` on first typed use; built-ins excluded
        // structurally.
        Node::FunctionLikeParameter(p) => {
            if let Some(hint) = &p.hint {
                collect_hint_class_refs(hint, &mut out.hard_class_refs);
            }
        }
        Node::FunctionLikeReturnTypeHint(r) => {
            collect_hint_class_refs(&r.hint, &mut out.hard_class_refs);
        }
        Node::PlainProperty(p) => {
            if let Some(hint) = &p.hint {
                collect_hint_class_refs(hint, &mut out.hard_class_refs);
            }
        }
        Node::HookedProperty(p) => {
            if let Some(hint) = &p.hint {
                collect_hint_class_refs(hint, &mut out.hard_class_refs);
            }
        }
        Node::DeclareItem(d) if is_strict_types_one(d) => out.strict_types = true,
        // Dynamic-code constructs (ADR-0046 §2), collected file-wide, not per-scope.
        Node::EvalConstruct(ec) => {
            out.dynamism.push(DynamismSite { kind: DynamismKind::Eval, span: to_span(ec.span()) });
        }
        Node::IncludeConstruct(ic) => out.dynamism.push(DynamismSite {
            kind: DynamismKind::Include(lower_include_path(ic.value)),
            span: to_span(ic.span()),
        }),
        Node::IncludeOnceConstruct(ic) => out.dynamism.push(DynamismSite {
            kind: DynamismKind::Include(lower_include_path(ic.value)),
            span: to_span(ic.span()),
        }),
        Node::RequireConstruct(rq) => out.dynamism.push(DynamismSite {
            kind: DynamismKind::Include(lower_include_path(rq.value)),
            span: to_span(rq.span()),
        }),
        Node::RequireOnceConstruct(rq) => out.dynamism.push(DynamismSite {
            kind: DynamismKind::Include(lower_include_path(rq.value)),
            span: to_span(rq.span()),
        }),
        _ => {}
    }
    // A function reached only through the program root/namespace is unconditional
    // (ADR-0049 A2i); anything else nested below makes declarations conditional —
    // the same rule the class conditional flag uses.
    let child_conditional = conditional || !is_decl_transparent(node);
    let child_call_conditional = call_conditional || !is_call_transparent(node);
    // The typed-signature flag belongs to the *nearest enclosing* function-like, so
    // every function-like node recomputes it (a nested untyped closure stays untyped).
    let child_typed = match node {
        Node::Function(f) => signature_is_typed(&f.parameter_list, f.return_type_hint.as_ref()),
        Node::Method(m) => signature_is_typed(&m.parameter_list, m.return_type_hint.as_ref()),
        Node::Closure(c) => signature_is_typed(&c.parameter_list, c.return_type_hint.as_ref()),
        Node::ArrowFunction(a) => signature_is_typed(&a.parameter_list, a.return_type_hint.as_ref()),
        _ => typed_sig,
    };
    for child in children(node) {
        walk(&child, aliases, docs, rc, child_conditional, child_call_conditional, child_typed, out);
    }
}

/// Push every name an inheritance clause pair mentions onto the hard-reference list
/// (issue #182): `extends`/`implements` are `Identifier` sequences in every case
/// (class/interface/enum), always textual — no `extends $x`/`self` — so nothing excludes.
fn push_inheritance_refs(
    extends: Option<&mago_syntax::cst::Extends<'_>>,
    implements: Option<&mago_syntax::cst::Implements<'_>>,
    out: &mut Lowered,
) {
    if let Some(e) = extends {
        out.hard_class_refs.extend(e.types.iter().map(name_ref));
    }
    if let Some(i) = implements {
        out.hard_class_refs.extend(i.types.iter().map(name_ref));
    }
}

/// Collect every class-like name a native type declaration mentions (issue #182), one
/// [`NameRef`] per named arm (`?X`, `X|Y`, `X&Y`, DNF `(A&B)|null`). Built-ins are excluded
/// structurally: each is its own `Hint` variant, so only `Hint::Identifier` names a class.
fn collect_hint_class_refs(hint: &Hint<'_>, out: &mut Vec<NameRef>) {
    match hint {
        Hint::Identifier(id) => out.push(name_ref(id)),
        Hint::Nullable(n) => collect_hint_class_refs(n.hint, out),
        Hint::Union(u) => {
            collect_hint_class_refs(u.left, out);
            collect_hint_class_refs(u.right, out);
        }
        Hint::Intersection(i) => {
            collect_hint_class_refs(i.left, out);
            collect_hint_class_refs(i.right, out);
        }
        Hint::Parenthesized(p) => collect_hint_class_refs(p.hint, out),
        _ => {}
    }
}

/// Whether a function-like signature declares **any** native type hint. Deliberately
/// "any" not "all": one hint is already a shape claim the body can bypass (`func_get_args()`).
fn signature_is_typed(
    params: &mago_syntax::cst::FunctionLikeParameterList<'_>,
    ret: Option<&mago_syntax::cst::FunctionLikeReturnTypeHint<'_>>,
) -> bool {
    ret.is_some() || params.parameters.iter().any(|p| p.hint.is_some())
}

/// Record an `->invoke*()` / `->newInstance*()` reflection site (issue #30), matched
/// on method name only (no receiver type is knowable) — an acknowledged over-inclusion
/// ([`ReflectionKind`]). `__invoke` itself is not matched (prefix is `invoke`, not `_`).
fn push_reflection_method(selector: &ClassLikeMemberSelector<'_>, span: Span, out: &mut Lowered) {
    let Some(name) = method_name_of(selector) else { return };
    // `get(..n)`, never `[..n]`: PHP identifiers can be multibyte, so byte index `n`
    // may not be a char boundary — a mid-character slice isn't the ASCII prefix sought.
    let has_prefix =
        |p: &str| name.get(..p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p));
    let kind = if has_prefix("invoke") {
        ReflectionKind::Invoke
    } else if has_prefix("newInstance") {
        ReflectionKind::NewInstance
    } else {
        return;
    };
    out.reflection.push(ReflectionSite { kind, span });
}

/// Whether `Closure::bind(...)`'s third (scope) argument is computed — anything but
/// a string literal, `X::class`, or `null` — meaning the rebound closure's reachable
/// private/protected surface isn't statically known (issue #30). Named args/`bindTo` excluded.
fn closure_bind_computed_scope(class: &NameRef, sc: &mago_syntax::cst::StaticMethodCall<'_>) -> bool {
    if !class.simple().eq_ignore_ascii_case("Closure")
        || !method_name_of(&sc.method).is_some_and(|m| m.eq_ignore_ascii_case("bind"))
    {
        return false;
    }
    let scope = sc
        .argument_list
        .arguments
        .iter()
        .filter_map(|a| match a {
            Argument::Positional(p) if p.ellipsis.is_none() => Some(p.value),
            _ => None,
        })
        .nth(2);
    scope.is_some_and(|e| !is_literal_class_name(e))
}

/// Whether an expression names a class statically for `Closure::bind`'s scope
/// argument: a string literal, `X::class`, or the `null` unbind.
fn is_literal_class_name(expr: &Expression<'_>) -> bool {
    match expr.unparenthesized() {
        Expression::Literal(Literal::String(_) | Literal::Null(_)) => true,
        Expression::Access(Access::ClassConstant(cc)) => {
            class_const_name(&cc.constant).is_some_and(|n| n.eq_ignore_ascii_case("class"))
        }
        _ => false,
    }
}

/// The proven prefix of a concatenation chain: a literal, `__DIR__`-anchored, or unproven.
enum ConcatVal {
    Str(String),
    DirRel(String),
    Unproven,
}

/// Lower an `include`/`require` path expression to a judgeable [`IncludePath`]
/// (ADR-0046 §2): literals, literal concatenations, and `__DIR__ . '<suffix>'` resolve;
/// everything else is [`IncludePath::Unproven`] (sound default — unprovable is an obstacle).
fn lower_include_path(expr: &Expression<'_>) -> IncludePath {
    match lower_concat(expr) {
        ConcatVal::Str(s) => IncludePath::Literal(s),
        ConcatVal::DirRel(s) => IncludePath::DirRelative(s),
        ConcatVal::Unproven => IncludePath::Unproven,
    }
}

/// Fold a string-concatenation subtree into its proven value: `__DIR__` anchors a
/// directory-relative result, a literal-only chain folds to a literal, else unproven.
fn lower_concat(expr: &Expression<'_>) -> ConcatVal {
    // A long `.` chain recurses once per operand (issue #264); out of headroom, unproven.
    if stack_guard::exhausted() {
        return ConcatVal::Unproven;
    }
    match expr.unparenthesized() {
        // A name lane (include paths, `class_alias` args), not a value lane: looked up
        // in a `String`-keyed universe, so non-UTF-8 bytes are unproven, never lossily
        // decoded (ADR-0080 §2.5). That includes the bytes a file that was not valid UTF-8
        // spells (issue #927): `restore_literal` gives the file's own, so they are
        // non-UTF-8 here too rather than a U+FFFD that spells the same as another path.
        Expression::Literal(Literal::String(ls)) => utf8_loss::restore_literal(ls)
            .and_then(|bytes| std::str::from_utf8(&bytes).ok().map(str::to_owned))
            .map_or(ConcatVal::Unproven, ConcatVal::Str),
        Expression::MagicConstant(MagicConstant::Directory(_)) => ConcatVal::DirRel(String::new()),
        Expression::Binary(b) if b.operator.is_concatenation() => {
            match (lower_concat(b.lhs), lower_concat(b.rhs)) {
                (ConcatVal::Str(l), ConcatVal::Str(r)) => ConcatVal::Str(format!("{l}{r}")),
                (ConcatVal::DirRel(l), ConcatVal::Str(r)) => ConcatVal::DirRel(format!("{l}{r}")),
                _ => ConcatVal::Unproven,
            }
        }
        _ => ConcatVal::Unproven,
    }
}

/// The global functions recognized by name as minting a class, constant or extension at run
/// time: [`classify_class_alias`], [`classify_define`] and [`classify_dl`] match on these, and
/// the short-tag retry (`short_tags.rs`, issue #1234) reads the same list, so a file region
/// that calls one is never read as inline HTML. A new name-recognized dam site goes here.
pub(crate) const CLASS_ALIAS_FN: &str = "class_alias";
pub(crate) const DEFINE_FN: &str = "define";
pub(crate) const DL_FN: &str = "dl";
pub(crate) const NAME_MINTING_FNS: [&str; 3] = [CLASS_ALIAS_FN, DEFINE_FN, DL_FN];

/// Classify a `class_alias(...)` call (ADR-0049 §2): two **compile-time** class names
/// mint an index [`ClassAliasEdge`]; a runtime-only name (variable, call, computed
/// string) dams as [`DynamismKind::ClassAlias`]. Only the global `class_alias`
/// (unqualified/fully-qualified) is recognized — `Foo\class_alias` differs. The
/// compile-time set (via [`lower_alias_name`]) also accepts `X::class` (issue #36).
fn classify_class_alias(c: &FunctionCall<'_>, rc: &RefResolver, out: &mut Lowered) {
    let Expression::Identifier(id) = c.function else { return };
    if !matches!(id, Identifier::Local(_) | Identifier::FullyQualified(_)) {
        return;
    }
    if !bytes_to_string(id.last_segment()).eq_ignore_ascii_case(CLASS_ALIAS_FN) {
        return;
    }
    let span = to_span(c.span());

    // The first two positional (non-spread) arguments must both name a class at compile
    // time; anything else (named/spread/runtime-minted) dams. Already index-key normalized.
    let mut names: Vec<String> = Vec::new();
    let mut clean = true;
    for arg in c.argument_list.arguments.iter() {
        if names.len() >= 2 {
            break;
        }
        match arg {
            Argument::Positional(p) if p.ellipsis.is_none() => match lower_alias_name(p.value, rc) {
                Some(s) => names.push(s),
                None => {
                    clean = false;
                    break;
                }
            },
            _ => {
                clean = false;
                break;
            }
        }
    }

    if clean && names.len() == 2 {
        // `class_alias($class, $alias)` — arg 0 is the existing class, arg 1 resolves to it.
        out.class_alias_edges.push(ClassAliasEdge {
            alias_fqn: names[1].clone(),
            target_fqn: names[0].clone(),
            span,
        });
    } else {
        out.dynamism.push(DynamismSite { kind: DynamismKind::ClassAlias, span });
    }
}

/// Classify a `define(...)` call (ADR-0078, issue #198), the constant-side twin of
/// [`classify_class_alias`]: a compile-time name mints a [`GlobalConstDecl`]; a runtime-
/// only name dams as [`DynamismKind::DefineDynamic`]. Two differences from `class_alias`:
/// the name is NOT resolved against namespace/`use` (`define('FOO',1)` in `namespace App;`
/// declares global `FOO`, not `App\FOO` — `php -r`-witnessed on 8.5.9), and `X::class` isn't
/// accepted. Callee recognition matches `class_alias`'s (unqualified/fully-qualified only).
fn classify_define(c: &FunctionCall<'_>, conditional: bool, out: &mut Lowered) {
    let Expression::Identifier(id) = c.function else { return };
    if !matches!(id, Identifier::Local(_) | Identifier::FullyQualified(_)) {
        return;
    }
    if !bytes_to_string(id.last_segment()).eq_ignore_ascii_case(DEFINE_FN) {
        return;
    }
    let span = to_span(c.span());
    // The name is the FIRST positional (non-spread) argument; a named/spread one dams.
    let literal = match c.argument_list.arguments.iter().next() {
        Some(Argument::Positional(p)) if p.ellipsis.is_none() => {
            match lower_concat(p.value.unparenthesized()) {
                ConcatVal::Str(s) => Some(s),
                _ => None,
            }
        }
        _ => None,
    };
    // The value is the SECOND positional argument, and only a literal one binds
    // (ADR-0094 §4). A named or spread argument in either position is not a
    // shape this reader models, so the value declines while the NAME still
    // declares — existence and value are separate claims.
    let second = match c.argument_list.arguments.iter().nth(1) {
        Some(Argument::Positional(p)) if p.ellipsis.is_none() => Some(p.value.unparenthesized()),
        _ => None,
    };
    let value = second.map(lower_arg_value).filter(ArgValue::is_literal);
    let init_new = second.and_then(init_new);
    match literal {
        Some(name) => out.global_const_decls.push(GlobalConstDecl {
            fqn: normalize_const_fqn(name.trim()),
            span,
            value,
            conditional,
            init_new,
        }),
        None => out.dynamism.push(DynamismSite { kind: DynamismKind::DefineDynamic, span }),
    }
}

/// A global constant's initializer when it is a `new` of a statically named class
/// ([`GlobalConstDecl::init_new`], issue #1154), lowered as a local assignment lowers it.
fn init_new(value: &Expression<'_>) -> Option<ArgValue> {
    Some(declared_value(value)).filter(|v| matches!(v, ArgValue::New(..)))
}

/// Classify a `dl(...)` call (issue #928): any call of the global `dl` is an
/// [`DynamismKind::ExtensionLoad`] site. Callee recognition is `\dl` or an unqualified
/// `dl` (a qualified twin is another function); the arguments are irrelevant, since
/// which extension loads is a run-time value.
fn classify_dl(c: &FunctionCall<'_>, out: &mut Lowered) {
    let Expression::Identifier(id) = c.function else { return };
    if !matches!(id, Identifier::Local(_) | Identifier::FullyQualified(_)) {
        return;
    }
    // The whole name, not its last segment: `\Other\dl()` is another function.
    if bytes_to_string(id.value()).trim_start_matches('\\').eq_ignore_ascii_case(DL_FN) {
        out.dynamism
            .push(DynamismSite { kind: DynamismKind::ExtensionLoad, span: to_span(c.span()) });
    }
}

/// The FQN a `const NAME = …;` statement at `offset` declares: namespace joined to
/// the name, or the name alone globally. Case is preserved; [`normalize_const_fqn`] folds it.
fn qualify_const_decl(rc: &RefResolver, offset: u32, name: &str) -> String {
    let ns = &ctx_of(rc.contexts, rc.regions, offset).namespace;
    if ns.is_empty() { name.to_owned() } else { format!("{ns}\\{name}") }
}

/// Lower one `class_alias` argument to the normalized index-key FQN it names at
/// **compile time**, or `None` when only known at run time (dams — ADR-0049 §2).
/// Two shapes qualify, normalized *differently*:
///
/// - a **string literal** (or literal-only concat): the full FQN as written — PHP
///   doesn't resolve it against `use`/namespace, so neither does [`normalize_alias_fqn`].
/// - **`X::class`** (issue #36): a compile-time string since PHP 8.0 (no autoload,
///   class need not exist), so it must not dam. Its spelling IS resolved via the
///   same [`RefResolver`] every class reference uses.
///
/// Not widened past those two: `self`/`parent::class` are lexically knowable but this
/// walk has no enclosing-class context, and `static::class` is late-bound — all three
/// dam, like any variable/call/concatenation ([`lower_concat`] folds only literals/`__DIR__`).
fn lower_alias_name(expr: &Expression<'_>, rc: &RefResolver) -> Option<String> {
    let expr = expr.unparenthesized();
    // `X::class` — an explicitly-named class only (`self`/`static`/`parent`/dynamic
    // exprs fall through to the literal path, which rejects them).
    if let Expression::Access(Access::ClassConstant(cc)) = expr
        && class_const_name(&cc.constant).is_some_and(|n| n.eq_ignore_ascii_case("class"))
    {
        return match cc.class {
            Expression::Identifier(id) => {
                Some(normalize_alias_fqn(&rc.class_display_fqn(&name_ref(id))))
            }
            _ => None,
        };
    }
    match lower_concat(expr) {
        ConcatVal::Str(s) => Some(normalize_alias_fqn(&s)),
        _ => None,
    }
}

/// Normalize a `class_alias` class name to the index key shape: trimmed, leading `\`
/// stripped, lowercased. Applied to an already-resolved name, so no context lookup here.
fn normalize_alias_fqn(s: &str) -> String {
    s.trim().trim_start_matches('\\').to_ascii_lowercase()
}

/// Whether a body's statements make the function a generator.
fn has_yield<'a, 'arena: 'a>(
    mut statements: impl Iterator<Item = &'a mago_syntax::cst::Statement<'arena>>,
) -> bool {
    statements.any(|s| crate::lower_scope::node_is_generator(&Node::Statement(s)))
}

fn lower_function(
    f: &Function<'_>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
    conditional: bool,
) -> FunctionDecl {
    let mut sites = Vec::new();
    let cx = EffectScanCx::new(
        &f.parameter_list,
        collect_body_callables(f.body.statements.iter()),
        body_aliased(f.body.statements.iter()),
        receiver_writes(f.body.statements.iter()),
    )
    .importing(f.body.statements.iter())
    .returning(f.return_type_hint.as_ref().map(|r| &r.hint))
    .generator(has_yield(f.body.statements.iter()))
    .with_body(&f.parameter_list, Captures::None, f.body.statements.iter().map(Node::Statement));
    param_default_sites(&f.parameter_list, &cx, &mut sites);
    for s in f.body.statements.iter() {
        scan_owner_sites(&Node::Statement(s), &cx, &mut sites);
    }
    scope_exit_sites(&cx, body_end(f.body.span()), &mut sites);

    FunctionDecl {
        name: bytes_to_string(f.name.value),
        fqn: String::new(), // filled in `parse` from the enclosing namespace ctx
        params: lower_params(&f.parameter_list, rc),
        ret: f.return_type_hint.as_ref().and_then(|r| lower_hint(&r.hint, rc)),
        ret_top: f
            .return_type_hint
            .as_ref()
            .and_then(|r| declared_enforced_top(&r.hint, f.body.statements.as_slice())),
        ret_span: f.return_type_hint.as_ref().map(|r| to_span(r.hint.span())),
        span: to_span(f.name.span()),
        body_span: to_span(f.body.span()),
        effect_envelope: attrs_effect_envelope(&f.attribute_lists, aliases),
        no_discard: no_discard_of(&f.attribute_lists, rc, f.return_type_hint.as_ref()),
        sites,
        docblock: docs.preceding(to_span(f.span()).start),
        docblock_span: docs.preceding_span(to_span(f.span()).start),
        conditional,
    }
}

/// Lower a parameter list to owned [`Param`]s (shared by functions and methods).
pub(crate) fn lower_params(list: &mago_syntax::cst::FunctionLikeParameterList<'_>, rc: &RefResolver) -> Vec<Param> {
    list.parameters
        .iter()
        .map(|p| Param {
            name: strip_dollar(bytes_to_string(p.variable.name)),
            ty: p.hint.as_ref().and_then(|h| lower_hint(h, rc)),
            top: p.hint.as_ref().and_then(param_top),
            // The syntactic answer, kept beside the modeling one (issue #200).
            hint_span: p.hint.as_ref().map(|h| to_span(h.span())),
            variadic: p.is_variadic(),
            by_ref: p.is_reference(),
            has_null_default: p.default_value.as_ref().is_some_and(|d| matches!(fold_default(d.value), Fold::Null)),
            has_default: p.default_value.is_some(),
            default: p
                .default_value
                .as_ref()
                .map(|d| declared_value(d.value))
                .filter(|v| !matches!(v, ArgValue::Other)),
            span: to_span(p.span()),
        })
        .collect()
}

/// What a parameter default folds to at compile time, as far as `null` is concerned.
enum Fold {
    Null,
    /// A scalar literal, with its truthiness.
    Scalar(bool),
    /// An unkeyed list literal of foldable elements.
    List(Vec<Fold>),
    /// Anything PHP does not fold here (a user constant, a call, a keyed or spread array).
    Unknown,
}

impl Fold {
    fn truthy(&self) -> Option<bool> {
        match self {
            Fold::Null => Some(false),
            Fold::Scalar(t) => Some(*t),
            Fold::List(items) => Some(!items.is_empty()),
            Fold::Unknown => None,
        }
    }
}

/// Fold a parameter default far enough to tell whether PHP evaluates it to `null` at compile
/// time, which makes the parameter implicitly nullable (issue #1023).
///
/// The rule: a default folds to a value only if PHP's compile-time constant evaluation accepts
/// every sub-expression it actually evaluates; one [`Fold::Unknown`] there makes the whole
/// default Unknown. A sub-expression that is dropped before evaluation is not looked at. A user
/// constant (`= N` with `const N = null`) is never substituted at compile time, so it is Unknown.
/// Each rule is witnessed on PHP 8.5.9 in a namespace with `const N = null`.
///
/// | form | rule |
/// |---|---|
/// | `null`, `\null` (any case) | Null |
/// | `true`/`false`, `\true`/`\false`, int, float, string literal | Scalar, with its truthiness |
/// | any other constant, call, variable, ... | Unknown |
/// | `(e)` | as `e` |
/// | `l ?? r` | `l` Unknown: Unknown; `l` Null: `r` (`null ?? N` is a `TypeError`); else `l` (`1 ?? N` is `1`, `r` is dropped) |
/// | `c ?: r` | `c` Unknown: Unknown; `c` truthy: `c` (`1 ?: N` is `1`); else `r` |
/// | `c ? t : e` | `c` Unknown: Unknown; else only the taken branch counts (`true ? null : N` is `null`, `N ? 1 : null` is a `TypeError`) |
/// | `[a, b, ...]` | a list; Unknown if **any** element is Unknown, taken or not (`[N, null][1]`, `[N] ? null : 1`), or if keyed, spread or with a hole |
/// | `list[i]` | `list` a list and `i` an int literal in range: that element; else Unknown |
fn fold_default(e: &Expression<'_>) -> Fold {
    match e.unparenthesized() {
        Expression::Literal(Literal::Null(_)) => Fold::Null,
        Expression::Literal(Literal::True(_)) => Fold::Scalar(true),
        Expression::Literal(Literal::False(_)) => Fold::Scalar(false),
        Expression::Literal(Literal::Integer(li)) => Fold::Scalar(li.value != Some(0)),
        Expression::Literal(Literal::Float(lf)) => Fold::Scalar(lf.value.0 != 0.0),
        Expression::Literal(Literal::String(ls)) => {
            ls.value.map_or(Fold::Unknown, |v| Fold::Scalar(!(v.is_empty() || v == b"0")))
        }
        // `\null` lexes as a constant fetch, and so do the other keywords when qualified.
        Expression::ConstantAccess(ca) => match bytes_to_string(ca.name.value()).as_str() {
            n if n.eq_ignore_ascii_case("\\null") => Fold::Null,
            n if n.eq_ignore_ascii_case("\\true") => Fold::Scalar(true),
            n if n.eq_ignore_ascii_case("\\false") => Fold::Scalar(false),
            _ => Fold::Unknown,
        },
        Expression::Array(a) => fold_list(a.elements.iter()),
        Expression::LegacyArray(a) => fold_list(a.elements.iter()),
        Expression::ArrayAccess(aa) => match (fold_default(aa.array), aa.index.unparenthesized()) {
            (Fold::List(mut items), Expression::Literal(Literal::Integer(li))) => {
                match li.value.and_then(|i| usize::try_from(i).ok()) {
                    Some(i) if i < items.len() => items.swap_remove(i),
                    _ => Fold::Unknown,
                }
            }
            _ => Fold::Unknown,
        },
        Expression::Binary(b) if matches!(b.operator, BinaryOperator::NullCoalesce(_)) => {
            match fold_default(b.lhs) {
                Fold::Null => fold_default(b.rhs),
                other => other,
            }
        }
        Expression::Conditional(c) => {
            let cond = fold_default(c.condition);
            match (cond.truthy(), c.then) {
                (Some(true), Some(then)) => fold_default(then),
                (Some(true), None) => cond,
                (Some(false), _) => fold_default(c.r#else),
                (None, _) => Fold::Unknown,
            }
        }
        _ => Fold::Unknown,
    }
}

fn fold_list<'a>(elements: impl Iterator<Item = &'a ArrayElement<'a>>) -> Fold {
    let mut items = Vec::new();
    for el in elements {
        match el {
            ArrayElement::Value(v) => match fold_default(v.value) {
                Fold::Unknown => return Fold::Unknown,
                item => items.push(item),
            },
            _ => return Fold::Unknown,
        }
    }
    Fold::List(items)
}

/// Lower every `class`/`interface`/`enum`/`trait` declaration reachable from `node`
/// (ADR-0043 enums; ADR-0049 §5 trait names). `conditional` (ADR-0049 A2i) starts
/// `false` at the program root, turning `true` under any non-namespace/program node.
pub(crate) fn lower_classes(
    node: &Node<'_, '_>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
) -> Vec<ClassDecl> {
    let mut out = Vec::new();
    lower_classes_into(node, aliases, docs, rc, false, &mut out);
    out
}

fn lower_classes_into(
    node: &Node<'_, '_>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
    conditional: bool,
    out: &mut Vec<ClassDecl>,
) {
    match node {
        Node::Class(c) => out.push(lower_class(c, aliases, docs, rc, conditional)),
        Node::Interface(i) => out.push(lower_interface(i, aliases, docs, rc, conditional)),
        Node::Enum(e) => out.push(lower_enum(e, aliases, docs, rc, conditional)),
        Node::Trait(t) => out.push(lower_trait(t, aliases, docs, rc, conditional)),
        _ => {}
    }
    // A declaration reached only through a plain namespace/program node is
    // unconditional; anything else below it makes nested declarations conditional.
    let child_conditional = conditional || !is_decl_transparent(node);
    for child in children(node) {
        lower_classes_into(&child, aliases, docs, rc, child_conditional, out);
    }
}

/// Whether descending through `node` keeps a declaration **unconditional** (ADR-0049
/// A2i): the program root, namespace nodes, the `Statement` wrapper, and a `Block`
/// are transparent; every other node (control flow, function/method body) taints it.
///
/// The `Block` is the braced namespace body (`namespace A { … }`, issue #973), which
/// PHP compiles as a declaration scope exactly as `namespace A;` is. A bare `{ … }`
/// at file level is admitted by the same rule: PHP's `zend_compile_top_stmt` recurses
/// into a statement list, so its functions are hoisted too (verified on PHP 8.5). A
/// `Block` under `if`, a loop, or a function body is still reached through a tainting
/// parent, so it stays conditional.
/// Whether descending through `node` keeps a **call** unconditional — everything
/// [`is_decl_transparent`] admits, plus the expression spine a statement's own
/// call sits in.
///
/// A separate predicate rather than a widening of that one: A2i is about
/// DECLARATIONS, none of which is ever reached through an expression, and
/// widening the shared rule to reach `define()` would move a verdict for
/// declarations that have nothing to do with this. `if ($c) define('X', 1);`
/// still passes through `Node::If` and its block, and `$a = define('X', 1);`
/// through `Node::Assignment` — neither is transparent under either rule.
fn is_call_transparent(node: &Node<'_, '_>) -> bool {
    is_decl_transparent(node)
        || matches!(node, Node::ExpressionStatement(_) | Node::Expression(_) | Node::Call(_))
}

fn is_decl_transparent(node: &Node<'_, '_>) -> bool {
    matches!(
        node,
        Node::Program(_)
            | Node::Statement(_)
            | Node::Namespace(_)
            | Node::NamespaceBody(_)
            | Node::NamespaceImplicitBody(_)
            | Node::Block(_)
    )
}

/// What a class-like body's members say, by name, about the destructor an instance
/// runs when it is dropped and the traits it imports (ADR-0100 §7, issue #882). An
/// anonymous class's members are not lowered, so this reads the member list itself.
#[derive(Default)]
pub(crate) struct BodyDestructor {
    /// Every trait the body's `use` statements name, as written.
    pub(crate) used_traits: Vec<NameRef>,
    /// Whether a `use` statement carries an adaptation (`insteadof` or `as`), which the
    /// trait composition declines on (ADR-0105).
    pub(crate) trait_adapted: bool,
    /// The names those adaptations give.
    pub(crate) trait_aliases: Vec<TraitAlias>,
    /// A `__destruct` method, or a trait adaptation that names a method `__destruct`
    /// (`use T { bye as __destruct; }`, which makes `bye` the destructor).
    pub(crate) declares_destructor: bool,
    /// A `__set` method, or a trait adaptation that names a method `__set`.
    pub(crate) declares_magic_set: bool,
    /// The classes the non-static properties, promoted constructor parameters
    /// included, are hinted with, as written.
    pub(crate) held_classes: Vec<NameRef>,
    /// Whether one of those hints is `self`, or `parent`.
    pub(crate) holds_self: bool,
    pub(crate) holds_parent: bool,
    /// Each property and promoted constructor parameter by name and hint, which a trait
    /// carries to the classes that import it.
    pub(crate) props: Vec<TraitProp>,
}

/// One property of a body, read off its member list.
fn trait_prop(name: String, hint: Option<&mago_syntax::cst::Hint<'_>>, modifiers: &[Modifier<'_>], hooked: bool) -> TraitProp {
    let held = held_by(hint);
    TraitProp {
        name,
        hint_classes: held.names,
        hint_self: held.has_self,
        hint_parent: held.has_parent,
        is_static: modifiers.iter().any(Modifier::is_static),
        readonly: modifiers.iter().any(Modifier::is_readonly),
        hooked,
        private: modifiers.iter().any(Modifier::is_private),
    }
}

/// Read a body's members for [`BodyDestructor`]. Nested class-likes are other
/// bodies; only this one's own members count.
pub(crate) fn scan_body<'a, 'arena: 'a>(
    members: impl Iterator<Item = &'a ClassLikeMember<'arena>>,
) -> BodyDestructor {
    let mut out = BodyDestructor::default();
    let mut held = HintClasses::default();
    for member in members {
        match member {
            ClassLikeMember::Method(m) => {
                let name = bytes_to_string(m.name.value);
                out.declares_destructor |= name.eq_ignore_ascii_case("__destruct");
                out.declares_magic_set |= name.eq_ignore_ascii_case("__set");
                if name.eq_ignore_ascii_case("__construct") {
                    for p in m.parameter_list.parameters.iter() {
                        if p.is_promoted_property() {
                            let mods: Vec<Modifier<'_>> = p.modifiers.iter().cloned().collect();
                            let var = strip_dollar(bytes_to_string(p.variable.name));
                            out.props.push(trait_prop(var, p.hint.as_ref(), &mods, p.hooks.is_some()));
                        }
                        if let Some(hint) = &p.hint
                            && p.is_promoted_property()
                            && !p.modifiers.iter().any(Modifier::is_static)
                        {
                            held.read(hint);
                        }
                    }
                }
            }
            ClassLikeMember::Property(Property::Plain(p)) => {
                let mods: Vec<Modifier<'_>> = p.modifiers.iter().cloned().collect();
                for item in p.items.iter() {
                    let var = match item {
                        PropertyItem::Abstract(a) => a.variable.name,
                        PropertyItem::Concrete(c) => c.variable.name,
                    };
                    out.props.push(trait_prop(strip_dollar(bytes_to_string(var)), p.hint.as_ref(), &mods, false));
                }
                if let Some(hint) = &p.hint
                    && !p.modifiers.iter().any(Modifier::is_static)
                {
                    held.read(hint);
                }
            }
            ClassLikeMember::Property(Property::Hooked(h)) => {
                let mods: Vec<Modifier<'_>> = h.modifiers.iter().cloned().collect();
                let name = match &h.item {
                    PropertyItem::Abstract(a) => a.variable.name,
                    PropertyItem::Concrete(c) => c.variable.name,
                };
                let var = strip_dollar(bytes_to_string(name));
                out.props.push(trait_prop(var, h.hint.as_ref(), &mods, true));
                if let Some(hint) = &h.hint
                    && !h.modifiers.iter().any(Modifier::is_static)
                {
                    held.read(hint);
                }
            }
            ClassLikeMember::TraitUse(tu) => {
                out.used_traits.extend(tu.trait_names.iter().map(name_ref));
                if let TraitUseSpecification::Concrete(spec) = &tu.specification {
                    out.trait_adapted |= !spec.adaptations.is_empty();
                    for alias in spec.adaptations.iter().filter_map(trait_alias) {
                        out.declares_destructor |= alias.alias.eq_ignore_ascii_case("__destruct");
                        out.declares_magic_set |= alias.alias.eq_ignore_ascii_case("__set");
                        out.trait_aliases.push(alias);
                    }
                }
            }
            _ => {}
        }
    }
    out.held_classes = held.names;
    out.holds_self = held.has_self;
    out.holds_parent = held.has_parent;
    out
}

/// The name `T::m as n` gives; `None` for an `insteadof`, and an `as` that gives only a
/// visibility.
fn trait_alias(adaptation: &TraitUseAdaptation<'_>) -> Option<TraitAlias> {
    let TraitUseAdaptation::Alias(rule) = adaptation else { return None };
    let method = match &rule.method_reference {
        TraitUseMethodReference::Identifier(name) => name,
        TraitUseMethodReference::Absolute(of) => &of.method_name,
    };
    Some(TraitAlias {
        method: bytes_to_string(method.value),
        alias: bytes_to_string(rule.alias.as_ref()?.value),
    })
}

/// The members of a class or trait body, lowered alike (ADR-0105): a trait's members are
/// the own members of every class that imports them.
#[derive(Default)]
struct BodyMembers {
    methods: Vec<MethodDecl>,
    properties: Vec<PropertyDecl>,
    consts: Vec<(String, ArgValue)>,
    const_visibility: Vec<(String, Visibility)>,
    const_decls: Vec<ClassConstDecl>,
    hooked_properties: Vec<String>,
    uses_traits: bool,
}

/// Lower the methods, properties and constants of a class, trait or enum body.
fn lower_body_members<'a, 'arena: 'a>(
    members: impl Iterator<Item = &'a ClassLikeMember<'arena>>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
) -> BodyMembers {
    let mut out = BodyMembers::default();
    for member in members {
        match member {
            ClassLikeMember::Method(m) => {
                // A constructor's promoted params are properties too (ADR-0036).
                if bytes_to_string(m.name.value).eq_ignore_ascii_case("__construct") {
                    lower_promoted_params(m, rc, &mut out.properties);
                }
                out.methods.push(lower_method(m, aliases, docs, rc));
            }
            ClassLikeMember::Property(Property::Plain(p)) => {
                lower_plain_property(p, docs, rc, &mut out.properties);
            }
            // Hooked properties are virtual/computed, not heap-tracked/checked as stored
            // values — only their NAME is kept, so member-existence checks aren't fooled
            // (ADR-0078, issue #185).
            ClassLikeMember::Property(Property::Hooked(h)) => {
                out.hooked_properties.push(item_name(&h.item));
            }
            ClassLikeMember::Constant(k) => {
                lower_class_consts(
                    k,
                    docs,
                    rc,
                    &mut out.consts,
                    &mut out.const_visibility,
                    &mut out.const_decls,
                );
            }
            ClassLikeMember::TraitUse(_) => out.uses_traits = true,
            _ => {}
        }
    }
    out
}

/// The name a property item declares, without the leading `$`.
fn item_name(item: &PropertyItem<'_>) -> String {
    strip_dollar(bytes_to_string(match item {
        PropertyItem::Abstract(a) => a.variable.name,
        PropertyItem::Concrete(c) => c.variable.name,
    }))
}

/// The properties an anonymous class's body declares, and the names of its hooked ones, when
/// the body imports a trait they are composed with ([`AnonClassEdge::properties`]).
fn composed_properties(
    ac: &AnonymousClass<'_>,
    body: &BodyDestructor,
    docs: &DocIndex,
    rc: &RefResolver,
) -> (Vec<PropertyDecl>, Vec<String>) {
    let (mut properties, mut hooked) = (Vec::new(), Vec::new());
    if body.used_traits.is_empty() {
        return (properties, hooked);
    }
    for member in ac.members.iter() {
        match member {
            ClassLikeMember::Method(m)
                if bytes_to_string(m.name.value).eq_ignore_ascii_case("__construct") =>
            {
                lower_promoted_params(m, rc, &mut properties);
            }
            ClassLikeMember::Property(Property::Plain(p)) => {
                lower_plain_property(p, docs, rc, &mut properties);
            }
            ClassLikeMember::Property(Property::Hooked(h)) => hooked.push(item_name(&h.item)),
            _ => {}
        }
    }
    (properties, hooked)
}

/// Lower a `trait` declaration (ADR-0105): its methods, properties and constants are
/// lowered as a class's are, and a class that imports the trait holds them through the
/// per-universe composition `steins_infer` computes, never by copy. The trait also joins
/// the class-like index by name (ADR-0049 §5): sharing an FQN with a class makes both
/// `Ambiguous`.
fn lower_trait(
    t: &mago_syntax::cst::Trait<'_>,
    aliases: &SteinsAttrAliases,
    docs: &DocIndex,
    rc: &RefResolver,
    conditional: bool,
) -> ClassDecl {
    let body = scan_body(t.members.iter());
    let members = lower_body_members(t.members.iter(), aliases, docs, rc);
    ClassDecl {
        name: bytes_to_string(t.name.value),
        fqn: String::new(), // filled in `parse` from the enclosing namespace ctx
        display: String::new(),
        is_final: false,
        is_abstract: false,
        is_readonly: false,
        is_interface: false,
        is_enum: false,
        is_trait: true,
        conditional,
        enum_backing: None,
        enum_cases: Vec::new(),
        parent: None,
        implements: Vec::new(),
        methods: members.methods,
        properties: members.properties,
        consts: members.consts,
        const_visibility: members.const_visibility,
        const_decls: members.const_decls,
        hooked_properties: members.hooked_properties,
        interface_properties: Vec::new(),
        allows_dynamic_properties: false,
        // The obstacle bit stays off for a trait: what it imports is the composition's
        // to read, through `used_traits`.
        uses_traits: false,
        used_traits: body.used_traits,
        trait_adapted: body.trait_adapted,
        trait_aliases: body.trait_aliases,
        declares_destructor: body.declares_destructor,
        declares_magic_set: body.declares_magic_set,
        held_classes: body.held_classes,
        holds_self: body.holds_self,
        holds_parent: body.holds_parent,
        trait_props: body.props,
        // A trait's `@template`, `@method` and `@property` tags read as a class's do: its
        // members are lowered, and a magic tag on it obstructs every class importing it.
        docblock: docs.preceding(to_span(t.span()).start),
        docblock_span: docs.preceding_span(to_span(t.span()).start),
        span: to_span(t.name.span()),
        extent: decl_extent(to_span(t.span()), docs),
    }
}

fn lower_class(c: &Class<'_>, aliases: &SteinsAttrAliases, docs: &DocIndex, rc: &RefResolver, conditional: bool) -> ClassDecl {
    let parent = c
        .extends
        .as_ref()
        .and_then(|e| e.types.iter().next())
        .map(name_ref);
    let implements: Vec<NameRef> = c
        .implements
        .as_ref()
        .map(|i| i.types.iter().map(name_ref).collect())
        .unwrap_or_default();

    let body = scan_body(c.members.iter());
    let members = lower_body_members(c.members.iter(), aliases, docs, rc);

    ClassDecl {
        name: bytes_to_string(c.name.value),
        fqn: String::new(), // filled in `parse` from the enclosing namespace ctx
        display: String::new(),
        is_final: c.modifiers.iter().any(Modifier::is_final),
        is_abstract: c.modifiers.iter().any(Modifier::is_abstract),
        is_readonly: c.modifiers.iter().any(Modifier::is_readonly),
        is_interface: false,
        is_enum: false,
        is_trait: false,
        conditional,
        enum_backing: None,
        enum_cases: Vec::new(),
        parent,
        implements,
        methods: members.methods,
        properties: members.properties,
        consts: members.consts,
        const_visibility: members.const_visibility,
        const_decls: members.const_decls,
        hooked_properties: members.hooked_properties,
        interface_properties: Vec::new(),
        // member absence (ADR-0078, issue #197)
        allows_dynamic_properties: attrs_allow_dynamic_properties(&c.attribute_lists),
        // end member absence (ADR-0078, issue #197)
        uses_traits: members.uses_traits,
        used_traits: body.used_traits,
        trait_adapted: body.trait_adapted,
        trait_aliases: body.trait_aliases,
        declares_destructor: body.declares_destructor,
        declares_magic_set: body.declares_magic_set,
        held_classes: Vec::new(),
        holds_self: false,
        holds_parent: false,
        trait_props: Vec::new(),
        // Class-level docblock (whole declaration incl. attributes/modifiers) — read
        // for `@template` names that shadow same-named classes in member docblocks (issue #5).
        docblock: docs.preceding(to_span(c.span()).start),
        docblock_span: docs.preceding_span(to_span(c.span()).start),
        span: to_span(c.name.span()),
        extent: decl_extent(to_span(c.span()), docs),
    }
}

/// Lower a `const NAME = <expr>[, …];` class-member declaration into `(name, value)`
/// pairs, keeping only **literal** initializers (ADR-0043 §2) — absence in `out` means
/// "no proven literal", not "no such constant". `vis` gets every name + visibility
/// (ADR-0078 #185) regardless — the one list whose absence means the constant truly
/// doesn't exist. `decls` gets each name's declaration shape (ADR-0078 #200): PHP 8.3's
/// native constant-type span + docblock, shared across `const A = 1, B = 2;`.
fn lower_class_consts(
    k: &mago_syntax::cst::ClassLikeConstant<'_>,
    docs: &DocIndex,
    rc: &RefResolver,
    out: &mut Vec<(String, ArgValue)>,
    vis: &mut Vec<(String, Visibility)>,
    decls: &mut Vec<ClassConstDecl>,
) {
    let visibility = visibility_of(&k.modifiers);
    // untyped surface (ADR-0078, issue #200)
    let hint_span = k.hint.as_ref().map(|h| to_span(h.span()));
    let docblock = docs.preceding(to_span(k.span()).start);
    // end untyped surface (ADR-0078, issue #200)
    let override_attr = attrs_mark_override(&k.attribute_lists, rc);
    for item in k.items.iter() {
        let name = bytes_to_string(item.name.value);
        vis.push((name.clone(), visibility));
        decls.push(ClassConstDecl {
            name: name.clone(),
            hint_span,
            docblock: docblock.clone(),
            span: to_span(item.name.span()),
            init: crate::lower_arg_shape::const_init(item.value),
            override_attr,
        });
        let v = declared_value(item.value);
        if !matches!(v, ArgValue::Other) {
            out.push((name, v));
        }
    }
}

/// [`lower_arg_value`] for a **declaration's** value: a constant, a default or an
/// enum case's backing. Such a value is read from other files, and the names inside
/// it resolve where it is read, so an enum case's `->value` / `->name` there stays
/// unlowered (issue #631).
fn declared_value(expr: &Expression<'_>) -> ArgValue {
    let mut value = lower_arg_value(expr);
    decline_case_props(&mut value);
    value
}

/// Turn every [`ArgValue::EnumCaseProp`] a constant expression can hold into
/// [`ArgValue::Other`].
fn decline_case_props(value: &mut ArgValue) {
    match value {
        ArgValue::EnumCaseProp { .. } => *value = ArgValue::Other,
        ArgValue::Array(items) => {
            for (key, v) in items {
                if let ArrayKey::Expr(k) = key {
                    decline_case_props(k);
                }
                decline_case_props(v);
            }
        }
        ArgValue::New(_, args, named) => {
            args.iter_mut().for_each(decline_case_props);
            named.iter_mut().for_each(|n| decline_case_props(&mut n.value));
        }
        ArgValue::Concat(a, b) | ArgValue::Coalesce(a, b, _) => {
            decline_case_props(a);
            decline_case_props(b);
        }
        ArgValue::Binary { lhs, rhs, .. } | ArgValue::Logical { lhs, rhs, .. } => {
            decline_case_props(lhs);
            decline_case_props(rhs);
        }
        ArgValue::OffsetRead { base, key } => {
            decline_case_props(base);
            decline_case_props(key);
        }
        ArgValue::Ternary { then_val, else_val, .. } => {
            decline_case_props(then_val);
            decline_case_props(else_val);
        }
        ArgValue::Not(v) | ArgValue::Cast { operand: v, .. } => decline_case_props(v),
        _ => {}
    }
}

/// The read-visibility a modifier sequence declares; defaults to `Public` (PHP semantics).
fn visibility_of(modifiers: &mago_syntax::cst::Sequence<'_, Modifier<'_>>) -> Visibility {
    if modifiers.iter().any(Modifier::is_private) {
        Visibility::Private
    } else if modifiers.iter().any(Modifier::is_protected) {
        Visibility::Protected
    } else {
        Visibility::Public
    }
}

/// Whether a modifier sequence narrows a property's write side (`private(set)`,
/// `protected(set)`).
fn set_restricted(modifiers: &mago_syntax::cst::Sequence<'_, Modifier<'_>>) -> bool {
    modifiers.iter().any(|m| m.is_private_set() || m.is_protected_set())
}

/// The classes a property's native hint names, which the drop sites read apart from
/// the lowered type (ADR-0100 §7).
fn held_by(hint: Option<&mago_syntax::cst::Hint<'_>>) -> HintClasses {
    let mut held = HintClasses::default();
    if let Some(hint) = hint {
        held.read(hint);
    }
    held
}

/// Read a native hint as [`HintShape`] stores it.
fn hint_shape(hint: &Hint<'_>) -> HintShape {
    let mut out = HintShape::default();
    hint_shape_into(hint, &mut out);
    out
}

fn hint_shape_into(hint: &Hint<'_>, out: &mut HintShape) {
    match hint {
        Hint::Null(_) => out.builtins |= HintShape::NULL,
        Hint::False(_) => out.builtins |= HintShape::FALSE,
        Hint::True(_) => out.builtins |= HintShape::TRUE,
        Hint::Bool(_) => out.builtins |= HintShape::FALSE | HintShape::TRUE,
        Hint::Integer(_) => out.builtins |= HintShape::INT,
        Hint::Float(_) => out.builtins |= HintShape::FLOAT,
        Hint::String(_) => out.builtins |= HintShape::STRING,
        Hint::Array(_) => out.builtins |= HintShape::ARRAY,
        Hint::Object(_) => out.builtins |= HintShape::OBJECT,
        Hint::Mixed(_) => out.builtins |= HintShape::MIXED,
        Hint::Iterable(k) => {
            out.builtins |= HintShape::ARRAY;
            out.classes.push(vec![HintClass::Named(NameRef {
                raw: "Traversable".to_owned(),
                kind: RefKind::FullyQualified,
                offset: to_span(k.span()).start,
            })]);
        }
        Hint::Nullable(n) => {
            out.builtins |= HintShape::NULL;
            hint_shape_into(n.hint, out);
        }
        Hint::Union(u) => {
            hint_shape_into(u.left, out);
            hint_shape_into(u.right, out);
        }
        Hint::Parenthesized(p) => hint_shape_into(p.hint, out),
        Hint::Identifier(_) | Hint::Self_(_) | Hint::Parent(_) | Hint::Intersection(_) => {
            let mut conjuncts = Vec::new();
            out.refused |= !intersection_into(hint, &mut conjuncts);
            out.classes.push(conjuncts);
        }
        Hint::Callable(_) | Hint::Static(_) | Hint::Void(_) | Hint::Never(_) => out.refused = true,
    }
}

/// Collect the class names an intersection holds; `false` when a conjunct is no class name.
fn intersection_into(hint: &Hint<'_>, out: &mut Vec<HintClass>) -> bool {
    match hint {
        Hint::Identifier(id) => out.push(HintClass::Named(name_ref(id))),
        Hint::Self_(_) | Hint::Parent(_) => out.push(HintClass::Relative),
        Hint::Parenthesized(p) => return intersection_into(p.hint, out),
        Hint::Intersection(i) => {
            return intersection_into(i.left, out) && intersection_into(i.right, out);
        }
        _ => return false,
    }
    true
}

/// Lower a plain property declaration (possibly multi-item `public int $a, $b;`)
/// into one [`PropertyDecl`] per declared variable (ADR-0036).
fn lower_plain_property(p: &PlainProperty<'_>, docs: &DocIndex, rc: &RefResolver, out: &mut Vec<PropertyDecl>) {
    let readonly = p.modifiers.iter().any(Modifier::is_readonly);
    let is_static = p.modifiers.iter().any(Modifier::is_static);
    let visibility = visibility_of(&p.modifiers);
    let ty = p.hint.as_ref().and_then(|h| lower_hint(h, rc));
    let hint_span = p.hint.as_ref().map(|h| to_span(h.span()));
    let held = held_by(p.hint.as_ref());
    let shape = p.hint.as_ref().map(hint_shape);
    let docblock = docs.preceding(to_span(p.span()).start);
    let span = to_span(p.span());
    let override_attr = attrs_mark_override(&p.attribute_lists, rc);
    for item in p.items.iter() {
        let (name, has_default, default) = match item {
            PropertyItem::Abstract(a) => (strip_dollar(bytes_to_string(a.variable.name)), false, None),
            PropertyItem::Concrete(ci) => {
                let v = declared_value(ci.value);
                let default = (!matches!(v, ArgValue::Other)).then_some(v);
                (strip_dollar(bytes_to_string(ci.variable.name)), true, default)
            }
        };
        out.push(PropertyDecl {
            name,
            ty: ty.clone(),
            hint_span,
            hint_classes: held.names.clone(),
            hint_self: held.has_self,
            hint_parent: held.has_parent,
            hint_shape: shape.clone(),
            readonly,
            is_static,
            visibility,
            set_restricted: set_restricted(&p.modifiers),
            has_default,
            default,
            promoted: false,
            hooked: false,
            override_attr,
            docblock: docblock.clone(),
            span,
        });
    }
}

/// Lower a constructor's promoted parameters into [`PropertyDecl`]s (ADR-0036).
/// A parameter is promoted iff it carries a modifier (visibility / `readonly`).
fn lower_promoted_params(m: &Method<'_>, rc: &RefResolver, out: &mut Vec<PropertyDecl>) {
    for p in m.parameter_list.parameters.iter() {
        if !p.is_promoted_property() {
            continue;
        }
        let readonly = p.modifiers.iter().any(Modifier::is_readonly);
        let visibility = visibility_of(&p.modifiers);
        let ty = p.hint.as_ref().and_then(|h| lower_hint(h, rc));
        let held = held_by(p.hint.as_ref());
        let has_default = p.default_value.is_some();
        let default = p
            .default_value
            .as_ref()
            .map(|d| declared_value(d.value))
            .filter(|v| !matches!(v, ArgValue::Other));
        out.push(PropertyDecl {
            name: strip_dollar(bytes_to_string(p.variable.name)),
            ty,
            hint_span: p.hint.as_ref().map(|h| to_span(h.span())),
            hint_classes: held.names,
            hint_self: held.has_self,
            hint_parent: held.has_parent,
            hint_shape: p.hint.as_ref().map(hint_shape),
            readonly,
            is_static: false,
            visibility,
            set_restricted: set_restricted(&p.modifiers),
            has_default,
            default,
            promoted: true,
            // A hook on a promoted param (PHP 8.4) makes every write/read go through
            // arbitrary code — bind no fact (FP class 16). `readonly`+hook is a PHP fatal.
            hooked: p.hooks.is_some(),
            override_attr: attrs_mark_override(&p.attribute_lists, rc),
            docblock: None,
            span: to_span(p.span()),
        });
    }
}

/// Lower an `interface` declaration to a [`ClassDecl`] with `is_interface = true`
/// (ADR-0033 Liskov): methods carry effect envelopes/`@throws` docblocks as abstract
/// signatures. `extends` (interfaces can extend several) splits into `parent`+`implements`.
fn lower_interface(i: &mago_syntax::cst::Interface<'_>, aliases: &SteinsAttrAliases, docs: &DocIndex, rc: &RefResolver, conditional: bool) -> ClassDecl {
    let mut extended: Vec<NameRef> =
        i.extends.as_ref().map(|e| e.types.iter().map(name_ref).collect()).unwrap_or_default();
    let parent = if extended.is_empty() { None } else { Some(extended.remove(0)) };

    let mut methods = Vec::new();
    let mut consts = Vec::new();
    let mut const_visibility = Vec::new();
    let mut const_decls = Vec::new();
    let mut interface_properties = Vec::new();
    for member in i.members.iter() {
        match member {
            ClassLikeMember::Method(m) => methods.push(lower_method(m, aliases, docs, rc)),
            ClassLikeMember::Constant(k) => {
                let (vis, decls) = (&mut const_visibility, &mut const_decls);
                lower_class_consts(k, docs, rc, &mut consts, vis, decls);
            }
            // PHP 8.4: an interface may require a property (`public int $x { get; }`).
            ClassLikeMember::Property(p) => {
                let items: Vec<&PropertyItem<'_>> = match p {
                    Property::Plain(p) => p.items.iter().collect(),
                    Property::Hooked(h) => vec![&h.item],
                };
                interface_properties.extend(items.into_iter().map(|item| {
                    strip_dollar(bytes_to_string(match item {
                        PropertyItem::Abstract(a) => a.variable.name,
                        PropertyItem::Concrete(c) => c.variable.name,
                    }))
                }));
            }
            _ => {}
        }
    }

    let declares_destructor = methods.iter().any(|m| m.name.eq_ignore_ascii_case("__destruct"));
    ClassDecl {
        name: bytes_to_string(i.name.value),
        fqn: String::new(),
        display: String::new(),
        is_final: false,
        is_abstract: false,
        is_readonly: false,
        is_interface: true,
        is_enum: false,
        is_trait: false,
        conditional,
        enum_backing: None,
        enum_cases: Vec::new(),
        parent,
        implements: extended,
        methods,
        properties: Vec::new(),
        consts,
        const_visibility,
        const_decls,
        hooked_properties: Vec::new(),
        interface_properties,
        // An interface's properties are requirements, never storage, so it can never be open.
        allows_dynamic_properties: false,
        uses_traits: false,
        used_traits: Vec::new(),
        trait_adapted: false,
        trait_aliases: Vec::new(),
        declares_destructor,
        declares_magic_set: false,
        held_classes: Vec::new(),
        holds_self: false,
        holds_parent: false,
        trait_props: Vec::new(),
        // Class-level docblock — `@template` names shadow same-named classes in the
        // interface's method docblocks (issue #5).
        docblock: docs.preceding(to_span(i.span()).start),
        docblock_span: docs.preceding_span(to_span(i.span()).start),
        span: to_span(i.name.span()),
        extent: decl_extent(to_span(i.span()), docs),
    }
}

/// Lower an `enum` declaration to a [`ClassDecl`] with `is_enum = true` (ADR-0043).
/// Implicitly `final`, cannot extend; joins the class index for subtyping. `implements`
/// feeds the is-a oracle (plus implicit `UnitEnum`/`BackedEnum`); cases + backing scalar
/// are recorded for value reasoning. Its methods and constants lower as a class's do
/// (ADR-0105), and so do the traits it imports.
fn lower_enum(e: &mago_syntax::cst::Enum<'_>, aliases: &SteinsAttrAliases, docs: &DocIndex, rc: &RefResolver, conditional: bool) -> ClassDecl {
    let implements: Vec<NameRef> = e
        .implements
        .as_ref()
        .map(|i| i.types.iter().map(name_ref).collect())
        .unwrap_or_default();

    // Backing scalar: only `int`/`string` are legal; anything else records no backing.
    let enum_backing = e.backing_type_hint.as_ref().and_then(|b| match &b.hint {
        Hint::Integer(_) => Some(ScalarType::Int),
        Hint::String(_) => Some(ScalarType::String),
        _ => None,
    });

    let mut enum_cases = Vec::new();
    for member in e.members.iter() {
        if let ClassLikeMember::EnumCase(case) = member {
            let (name_id, value) = match &case.item {
                mago_syntax::cst::EnumCaseItem::Unit(u) => (&u.name, None),
                mago_syntax::cst::EnumCaseItem::Backed(b) => {
                    let v = declared_value(b.value);
                    (&b.name, (!matches!(v, ArgValue::Other)).then_some(v))
                }
            };
            enum_cases.push(EnumCaseDecl {
                name: bytes_to_string(name_id.value),
                value,
                span: to_span(case.span()),
                override_attr: attrs_mark_override(&case.attribute_lists, rc),
            });
        }
    }
    let body = scan_body(e.members.iter());
    let members = lower_body_members(e.members.iter(), aliases, docs, rc);

    ClassDecl {
        name: bytes_to_string(e.name.value),
        fqn: String::new(),
        display: String::new(),
        is_final: true, // enums are implicitly final in PHP
        is_abstract: false,
        is_readonly: false,
        is_interface: false,
        is_enum: true,
        is_trait: false,
        conditional,
        enum_backing,
        enum_cases,
        parent: None,
        implements,
        methods: members.methods,
        // An enum cannot declare a property, dynamic or otherwise.
        properties: Vec::new(),
        consts: members.consts,
        const_visibility: members.const_visibility,
        const_decls: members.const_decls,
        hooked_properties: Vec::new(),
        interface_properties: Vec::new(),
        allows_dynamic_properties: false,
        uses_traits: members.uses_traits,
        used_traits: body.used_traits,
        trait_adapted: body.trait_adapted,
        trait_aliases: body.trait_aliases,
        // …nor a destructor: PHP refuses one on an enum, imported or declared.
        declares_destructor: false,
        declares_magic_set: false,
        held_classes: Vec::new(),
        holds_self: false,
        holds_parent: false,
        trait_props: Vec::new(),
        docblock: docs.preceding(to_span(e.span()).start),
        docblock_span: docs.preceding_span(to_span(e.span()).start),
        span: to_span(e.name.span()),
        extent: decl_extent(to_span(e.span()), docs),
    }
}

fn lower_method(m: &Method<'_>, aliases: &SteinsAttrAliases, docs: &DocIndex, rc: &RefResolver) -> MethodDecl {
    // A hooked promoted parameter runs its hook before the first statement.
    let mut sites = promoted_hook_sites(&m.parameter_list);
    if m.name.value.eq_ignore_ascii_case(b"__construct") {
        sites.extend(promoted_reference_sites(&m.parameter_list));
    }
    if let MethodBody::Concrete(block) = &m.body {
        let cx = EffectScanCx::new(
            &m.parameter_list,
            collect_body_callables(block.statements.iter()),
            body_aliased(block.statements.iter()),
            receiver_writes(block.statements.iter()),
        )
        .importing(block.statements.iter())
        .in_constructor(m.name.value.eq_ignore_ascii_case(b"__construct"))
        .returning(m.return_type_hint.as_ref().map(|r| &r.hint))
        .implicit_to_string(m.name.value)
        .generator(has_yield(block.statements.iter()))
        .with_body(&m.parameter_list, Captures::None, block.statements.iter().map(Node::Statement));
        param_default_sites(&m.parameter_list, &cx, &mut sites);
        for s in block.statements.iter() {
            scan_owner_sites(&Node::Statement(s), &cx, &mut sites);
        }
        scope_exit_sites(&cx, body_end(block.span()), &mut sites);
    }

    let visibility = visibility_of(&m.modifiers);

    let name = bytes_to_string(m.name.value);
    let is_constructor = name.eq_ignore_ascii_case("__construct");

    MethodDecl {
        name,
        params: lower_params(&m.parameter_list, rc),
        ret: m.return_type_hint.as_ref().and_then(|r| lower_hint(&r.hint, rc)),
        ret_top: m.return_type_hint.as_ref().and_then(|r| {
            declared_enforced_top(&r.hint, match &m.body {
                MethodBody::Concrete(block) => block.statements.as_slice(),
                MethodBody::Abstract(_) => &[],
            })
        }),
        ret_bound_keyword: m.return_type_hint.as_ref().and_then(|r| ret_bound_keyword(&r.hint)),
        ret_span: m.return_type_hint.as_ref().map(|r| to_span(r.hint.span())),
        span: to_span(m.name.span()),
        body_span: match &m.body {
            MethodBody::Concrete(block) => Some(to_span(block.span())),
            // Abstract and interface methods have a `;` where a block would be.
            MethodBody::Abstract(_) => None,
        },
        effect_envelope: attrs_effect_envelope(&m.attribute_lists, aliases),
        no_discard: no_discard_of(&m.attribute_lists, rc, m.return_type_hint.as_ref()),
        sites,
        visibility,
        is_static: m.modifiers.iter().any(Modifier::is_static),
        is_final: m.modifiers.iter().any(Modifier::is_final),
        is_abstract: m.is_abstract(),
        is_constructor,
        override_attr: attrs_mark_override(&m.attribute_lists, rc),
        docblock: docs.preceding(to_span(m.span()).start),
        docblock_span: docs.preceding_span(to_span(m.span()).start),
        extent: decl_extent(to_span(m.span()), docs),
    }
}

/// The extent of a declaration (issue #15): from its adopted docblock, else its first token
/// (attributes and modifiers included), through its closing brace or `;`.
fn decl_extent(node: Span, docs: &DocIndex<'_>) -> Span {
    let start = docs.preceding_span(node.start).map_or(node.start, |d| d.start.min(node.start));
    Span { start, end: node.end }
}

/// Recognize a bare `self`/`static`/`parent` return hint (or its `?`-nullable),
/// recording its keyword shape (ADR-0043 amendment §2); anything else returns `None`.
/// Runs at method lowering (no class context) — the FQN-stamping pass resolves the bound.
fn ret_bound_keyword(hint: &Hint<'_>) -> Option<RetBoundKeyword> {
    match hint {
        Hint::Static(_) => Some(RetBoundKeyword { kind: RetBoundKind::Static, nullable: false }),
        Hint::Self_(_) => Some(RetBoundKeyword { kind: RetBoundKind::SelfKw, nullable: false }),
        Hint::Parent(_) => Some(RetBoundKeyword { kind: RetBoundKind::Parent, nullable: false }),
        // `?self` / `?static` / `?parent`: the nullable of a bare keyword. Any
        // other nullable inner shape falls through to `None` via the inner call.
        Hint::Nullable(n) => {
            let mut kw = ret_bound_keyword(n.hint)?;
            kw.nullable = true;
            Some(kw)
        }
        _ => None,
    }
}

/// An index of the file's `/** … */` docblock trivia, letting a declaration adopt
/// the docblock immediately preceding its head (ADR-0029) — associated only when
/// whitespace alone separates them; a wrong association would be a wrong contract,
/// so the rule is deliberately strict.
pub(crate) struct DocIndex<'a> {
    source: &'a str,
    /// `(span, text)` of each docblock in source order: full file span + exact source text.
    blocks: Vec<(Span, String)>,
    /// Every comment in source order, a docblock with its place in [`Self::blocks`].
    comments: Vec<(Span, Option<usize>)>,
}

impl<'a> DocIndex<'a> {
    pub(crate) fn build(source: &'a str, program: &Program<'_>) -> Self {
        let blocks = program
            .trivia
            .iter()
            .filter(|t| matches!(t.kind, TriviaKind::DocBlockComment))
            .map(|t| (to_span(t.span), bytes_to_string(t.value)))
            .collect();
        let mut docblocks = 0..;
        let comments = program
            .trivia
            .iter()
            .filter(|t| !matches!(t.kind, TriviaKind::WhiteSpace))
            .map(|t| {
                let doc = matches!(t.kind, TriviaKind::DocBlockComment);
                (to_span(t.span), doc.then(|| docblocks.next()).flatten())
            })
            .collect();
        Self { source, blocks, comments }
    }

    /// The docblock PHP's reflection reads for a declaration whose first token is at `first`
    /// (see [`crate::lower_docs`]), and whether it is the one [`Self::preceding`] gives: the
    /// last between there and `upto`, else the last before it that only comments part from it.
    pub(crate) fn reflected(&self, first: u32, upto: u32) -> Option<(&str, bool)> {
        let text = |doc: usize| self.blocks[doc].1.as_str();
        let before = |at: u32| &self.comments[..self.comments.partition_point(|c| c.0.start < at)];
        let own = before(upto).iter().rev().take_while(|c| c.0.start >= first);
        if let Some(doc) = own.filter_map(|c| c.1).next() {
            return Some((text(doc), false));
        }
        let mut at = first;
        for (span, doc) in before(first).iter().rev() {
            let gap = self.source.get(span.end as usize..at as usize)?;
            if !gap.chars().all(char::is_whitespace) {
                return None;
            }
            if let Some(doc) = *doc {
                return Some((text(doc), at == first));
            }
            at = span.start;
        }
        None
    }

    /// The docblock preceding `decl_start` (whitespace-only gap), as `(span, text)`.
    fn preceding_block(&self, decl_start: u32) -> Option<(Span, &String)> {
        let mut best: Option<(Span, &String)> = None;
        for (span, text) in &self.blocks {
            if span.end <= decl_start && best.is_none_or(|(bs, _)| span.end > bs.end) {
                best = Some((*span, text));
            }
        }
        let (span, text) = best?;
        let gap = self.source.get(span.end as usize..decl_start as usize)?;
        gap.chars().all(char::is_whitespace).then_some((span, text))
    }

    /// The text of the docblock immediately preceding `decl_start`, if any.
    pub(crate) fn preceding(&self, decl_start: u32) -> Option<String> {
        self.preceding_block(decl_start).map(|(_, text)| text.clone())
    }

    /// The file span of the docblock immediately preceding `decl_start`, if any.
    pub(crate) fn preceding_span(&self, decl_start: u32) -> Option<Span> {
        self.preceding_block(decl_start).map(|(span, _)| span)
    }
}

/// The canonical, case-folded identity of `Steins\Pure`: leading `\` stripped, lowercased.
const PURE_CLASS: &str = "steins\\pure";

/// The canonical, case-folded identity of the `Steins\Effect` class (ADR-0018).
const EFFECT_CLASS: &str = "steins\\effect";

/// The local names a file's `use` statements bind to `Steins\Pure`/`Steins\Effect`
/// (lowercased), so a bare or aliased attribute resolves ([`collect_steins_aliases`]).
#[derive(Default)]
pub(crate) struct SteinsAttrAliases {
    pure: HashSet<String>,
    effect: HashSet<String>,
}

/// Normalize an attribute/use identifier vs [`PURE_CLASS`]: strip leading `\`, lowercase.
fn normalize_class(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

/// Collect the local names (lowercased) a file's `use` statements bind to
/// `Steins\Pure`/`Steins\Effect`, so bare or aliased attributes resolve (`use
/// Steins\Pure;` binds `pure`; `use Steins\Effect as X;` binds `x`). Only plain
/// `use A\B[ as C];` is lowered, not grouped `use A\{B};` — a miss only fails to
/// recognize an envelope, the conservative side.
pub(crate) fn collect_steins_aliases(node: &Node<'_, '_>) -> SteinsAttrAliases {
    let mut aliases = SteinsAttrAliases::default();
    collect_steins_aliases_into(node, &mut aliases);
    aliases
}

fn collect_steins_aliases_into(node: &Node<'_, '_>, out: &mut SteinsAttrAliases) {
    if let Node::Use(u) = node
        && let UseItems::Sequence(seq) = &u.items
    {
        for item in seq.items.iter() {
            let full = normalize_class(&bytes_to_string(item.name.value()));
            let set = if full == PURE_CLASS {
                &mut out.pure
            } else if full == EFFECT_CLASS {
                &mut out.effect
            } else {
                continue;
            };
            // The bound local name: the explicit alias, else the last segment.
            let local = match &item.alias {
                Some(a) => bytes_to_string(a.identifier.value),
                None => bytes_to_string(item.name.last_segment()),
            };
            set.insert(local.to_ascii_lowercase());
        }
    }
    for child in children(node) {
        collect_steins_aliases_into(&child, out);
    }
}

/// Recognize a `#[\Steins\Pure]` or `#[\Steins\Effect(...)]` envelope attribute on a
/// function/method declaration, returning the resolved [`EffectEnvelope`]. Deliberately
/// conservative: matches only a fully-/qualified `\Steins\Pure`/`\Steins\Effect`, or a
/// bare/aliased name a `use Steins\Pure[ as X];` import binds. Case-insensitive.
/// `#[\Steins\Effect(...)]` arguments must be **plain string literals**; any non-literal
/// argument makes the whole attribute *unrecognized*. Both attributes on one declaration
/// contradict; **Pure wins** (empty upper bound), silently.
// member absence (ADR-0078, issue #197)
/// Whether an attribute list carries PHP's own `#[AllowDynamicProperties]` (ADR-0078,
/// issue #197) — see [`ClassDecl::allows_dynamic_properties`] for what it licenses.
fn attrs_allow_dynamic_properties(
    attribute_lists: &mago_syntax::cst::Sequence<'_, mago_syntax::cst::AttributeList<'_>>,
) -> bool {
    attribute_lists.iter().any(|list| {
        list.attributes
            .iter()
            .any(|attr| normalize_class(&bytes_to_string(attr.name.value())) == "allowdynamicproperties")
    })
}
// end member absence (ADR-0078, issue #197)

/// Whether an attribute list carries PHP's own `#[\Override]` (issue #1184): an
/// attribute whose name resolves as a class name does — through the enclosing
/// namespace and its `use` imports — to the global `Override`. A namespaced
/// `#[Override]` with no import names `Ns\Override` and is not it (PHP 8.6 runs
/// such a method clean).
fn attrs_mark_override(
    attribute_lists: &mago_syntax::cst::Sequence<'_, mago_syntax::cst::AttributeList<'_>>,
    rc: &RefResolver,
) -> bool {
    attribute_lists.iter().any(|list| {
        list.attributes.iter().any(|attr| {
            rc.class_display_fqn(&name_ref(&attr.name))
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("Override")
        })
    })
}

fn attrs_effect_envelope(
    attribute_lists: &mago_syntax::cst::Sequence<'_, mago_syntax::cst::AttributeList<'_>>,
    aliases: &SteinsAttrAliases,
) -> Option<EffectEnvelope> {
    let mut pure_span: Option<Span> = None;
    let mut effect: Option<(Vec<String>, Span)> = None;

    for list in attribute_lists.iter() {
        for attr in list.attributes.iter() {
            let norm = normalize_class(&bytes_to_string(attr.name.value()));
            let is_pure = match attr.name {
                Identifier::Local(_) => aliases.pure.contains(&norm),
                Identifier::Qualified(_) | Identifier::FullyQualified(_) => norm == PURE_CLASS,
            };
            let is_effect = match attr.name {
                Identifier::Local(_) => aliases.effect.contains(&norm),
                Identifier::Qualified(_) | Identifier::FullyQualified(_) => norm == EFFECT_CLASS,
            };

            if is_pure {
                pure_span.get_or_insert_with(|| to_span(attr.span()));
            } else if is_effect
                && effect.is_none()
                && let Some(labels) = effect_attr_labels(attr)
            {
                // Recognized only when *all* arguments are string literals; else `None`.
                effect = Some((labels, to_span(attr.span())));
            }
        }
    }

    // Pure wins the contradiction (empty upper bound is the tighter bound).
    if let Some(span) = pure_span {
        return Some(EffectEnvelope { labels: Vec::new(), span });
    }
    effect.map(|(labels, span)| EffectEnvelope { labels, span })
}

/// Whether a function-like carries `#[\NoDiscard]` on a declaration PHP compiles: one
/// declared `: void` or `: never` is a compile fatal ("A void function does not return
/// a value, but #[\NoDiscard] requires a return value"), so it is read as without it.
fn no_discard_of(
    attribute_lists: &mago_syntax::cst::Sequence<'_, mago_syntax::cst::AttributeList<'_>>,
    rc: &RefResolver,
    hint: Option<&mago_syntax::cst::FunctionLikeReturnTypeHint<'_>>,
) -> bool {
    use crate::ast::RetHintKind::{Never, Void};
    let returns_nothing = hint
        .is_some_and(|r| matches!(crate::lower_scope::classify_ret_hint(&r.hint), Void | Never));
    !returns_nothing && attrs_name(attribute_lists, rc, "NoDiscard")
}

/// Whether an attribute list carries the engine attribute `global` (`NoDiscard`,
/// issue #1185): an attribute whose name resolves as a class name does — through the
/// enclosing namespace and its `use` imports — to that global class. A namespaced
/// `#[NoDiscard]` with no import names `Ns\NoDiscard` and is not it (PHP 8.6 runs
/// such a call clean).
fn attrs_name(
    attribute_lists: &mago_syntax::cst::Sequence<'_, mago_syntax::cst::AttributeList<'_>>,
    rc: &RefResolver,
    global: &str,
) -> bool {
    attribute_lists.iter().any(|list| {
        list.attributes.iter().any(|attr| {
            rc.class_display_fqn(&name_ref(&attr.name))
                .trim_start_matches('\\')
                .eq_ignore_ascii_case(global)
        })
    })
}

/// The effect labels declared by a recognized `#[\Steins\Effect(...)]` attribute, or
/// `None` when any argument isn't a plain string literal. No/empty args yield an empty
/// label set (same tight bound as `Pure`).
fn effect_attr_labels(attr: &Attribute<'_>) -> Option<Vec<String>> {
    let Some(list) = attr.argument_list.as_ref() else {
        return Some(Vec::new());
    };
    let mut labels = Vec::new();
    for arg in list.arguments.iter() {
        let PartialArgument::Positional(p) = arg else {
            return None; // named / placeholder / variadic-placeholder → unrecognized
        };
        if p.ellipsis.is_some() {
            return None; // spread argument → unrecognized
        }
        match p.value.unparenthesized() {
            // `?` widens an undecodable literal to unrecognized, like a non-string arg. A
            // label over non-UTF-8 bytes stays an (unknown) label, in its escaped spelling.
            Expression::Literal(Literal::String(ls)) => labels.push(utf8_loss::literal_label(ls)?),
            _ => return None, // constant / concatenation / non-string literal → unrecognized
        }
    }
    Some(labels)
}

/// Lower a `catch (A|B $e)` clause to its caught classes plus bound variable
/// (ADR-0040). A caught-type member that is not a plain class name marks the
/// clause `has_unresolvable` (→ absorption `Maybe`).
pub(crate) fn lower_catch_clause(c: &mago_syntax::cst::TryCatchClause<'_>) -> CatchClause {
    let mut classes = Vec::new();
    let mut has_unresolvable = false;
    lower_catch_hint(&c.hint, &mut classes, &mut has_unresolvable);
    let var = c.variable.as_ref().map(|v| strip_dollar(bytes_to_string(v.name)));
    CatchClause { classes, var, has_unresolvable }
}

/// Flatten a catch type hint (a plain class or a `|`-union of them) into class
/// [`NameRef`]s; any non-identifier member sets `unresolvable`.
fn lower_catch_hint(hint: &Hint<'_>, classes: &mut Vec<NameRef>, unresolvable: &mut bool) {
    match hint {
        Hint::Identifier(id) => classes.push(name_ref(id)),
        Hint::Union(u) => {
            lower_catch_hint(u.left, classes, unresolvable);
            lower_catch_hint(u.right, classes, unresolvable);
        }
        Hint::Parenthesized(p) => lower_catch_hint(p.hint, classes, unresolvable),
        _ => *unresolvable = true,
    }
}

/// Lower a type hint to a [`NativeType`] (single scalar, `?T`, or a union of the
/// four scalars + `false`/`true`/`null`), or `None` for unsupported types. A single
/// non-scalar member anywhere (`array`, `mixed`, `iterable`, `callable`, `object`,
/// an intersection, `self`/`static`/`parent`, `void`/`never`) collapses the whole
/// hint to `None` (silent; zero-FP).
pub(crate) fn lower_hint(hint: &Hint<'_>, rc: &RefResolver) -> Option<NativeType> {
    let mut members = Vec::new();
    let mut nullable = false;
    lower_hint_into(hint, rc, &mut members, &mut nullable)?;
    // A hint with no non-null members (standalone `null`) is not modeled.
    if members.is_empty() {
        return None;
    }
    Some(NativeType { members, nullable })
}

/// Accumulate a hint's members into `members`, recording `null` in `nullable`.
/// Returns `None` (propagated up) the moment any part is a type Steins does not
/// model, collapsing the whole hint to silence.
fn lower_hint_into(
    hint: &Hint<'_>,
    rc: &RefResolver,
    members: &mut Vec<TypeMember>,
    nullable: &mut bool,
) -> Option<()> {
    match hint {
        Hint::Integer(_) => members.push(TypeMember::Scalar(ScalarType::Int)),
        Hint::Float(_) => members.push(TypeMember::Scalar(ScalarType::Float)),
        Hint::String(_) => members.push(TypeMember::Scalar(ScalarType::String)),
        Hint::Bool(_) => members.push(TypeMember::Scalar(ScalarType::Bool)),
        Hint::False(_) => members.push(TypeMember::BoolLiteral(false)),
        Hint::True(_) => members.push(TypeMember::BoolLiteral(true)),
        Hint::Null(_) => *nullable = true,
        // A class / interface / enum name (ADR-0043): resolve to its FQN and join
        // the union as an `Instance` member — lowercase-normalized for matching,
        // source-cased for diagnostics. `self`/`static`/`parent` are their own hint
        // variants, not `Hint::Identifier`, and stay in the silence arm below
        // because late-static binding is unsupported (ADR-0043).
        Hint::Identifier(id) => {
            let display = rc.class_display_fqn(&name_ref(id));
            members.push(TypeMember::Instance { fqn: display.to_ascii_lowercase(), display });
        }
        Hint::Nullable(n) => {
            *nullable = true;
            lower_hint_into(n.hint, rc, members, nullable)?;
        }
        Hint::Union(u) => {
            lower_hint_into(u.left, rc, members, nullable)?;
            lower_hint_into(u.right, rc, members, nullable)?;
        }
        Hint::Parenthesized(p) => lower_hint_into(p.hint, rc, members, nullable)?,
        // An intersection of object types (`A&B&…`, ADR-0043): collect every
        // conjunct's resolved class into one conjunctive `InstanceInter` member.
        // Any non-class conjunct collapses the whole hint to silence via the `?`.
        Hint::Intersection(_) => {
            let mut classes = Vec::new();
            collect_intersection_classes(hint, rc, &mut classes)?;
            members.push(TypeMember::InstanceInter(classes));
        }
        // `array`, `mixed`, `iterable`, `callable`, `object`, `self`/`static`/
        // `parent`, `void`/`never` → silence.
        _ => return None,
    }
    Some(())
}

/// The [`EnforcedTop`] a **bare** `array`/`object`/`iterable` hint names (issue #603),
/// or `None` for every other hint — including `?array` and `array|null`, whose whole
/// point is that the envelope has a second half [`EnforcedTop`] cannot spell. Recurses
/// through parentheses only, as [`lower_hint`]'s own leaves do.
pub(crate) fn enforced_top(hint: &Hint<'_>) -> Option<EnforcedTop> {
    match hint {
        Hint::Array(_) => Some(EnforcedTop::Array),
        Hint::Object(_) => Some(EnforcedTop::Object),
        Hint::Iterable(_) => Some(EnforcedTop::Iterable),
        Hint::Parenthesized(p) => enforced_top(p.hint),
        _ => None,
    }
}

/// The [`ParamTop`] a parameter hint names (ADR-0043's 2026-10-11 amendment): a bare
/// `array`/`object`/`iterable`/`callable`, or one widened by `null` through `?T`,
/// `T|null` or `null|T`, through parentheses. `None` for every other hint — a union
/// of a top with a scalar or a class included, which the value relation declines.
pub(crate) fn param_top(hint: &Hint<'_>) -> Option<ParamTop> {
    let mut nullable = false;
    let kind = param_top_kind(hint, &mut nullable)?;
    Some(ParamTop { kind, nullable })
}

/// The top leaf of [`param_top`], recording a `null` widening in `nullable`.
fn param_top_kind(hint: &Hint<'_>, nullable: &mut bool) -> Option<ParamTopKind> {
    match hint {
        Hint::Array(_) => Some(ParamTopKind::Array),
        Hint::Object(_) => Some(ParamTopKind::Object),
        Hint::Iterable(_) => Some(ParamTopKind::Iterable),
        Hint::Callable(_) => Some(ParamTopKind::Callable),
        Hint::Parenthesized(p) => param_top_kind(p.hint, nullable),
        Hint::Nullable(n) => {
            *nullable = true;
            param_top_kind(n.hint, nullable)
        }
        Hint::Union(u) => match (u.left, u.right) {
            (Hint::Null(_), other) | (other, Hint::Null(_)) => {
                *nullable = true;
                param_top_kind(other, nullable)
            }
            _ => None,
        },
        _ => None,
    }
}

/// [`enforced_top`] of a *declaration's* return hint, which is `None` for a **generator**
/// whatever the hint says (issue #128, the guard [`crate::ast::Scope::is_generator`] earns
/// on the scope side). A body that `yield`s hands the caller a `Generator`, and the hint
/// describes THAT — so `: iterable`'s `array` half is a claim no generator call can
/// satisfy, and the `return` statements the top would bound are `getReturn()` values PHP
/// never checks against it.
///
/// Taken on the declaration rather than in the arm lane because `FunctionDecl` and
/// `MethodDecl` carry no generator bit: withholding the top at the one place it is
/// recorded guards every reader of it at once.
fn declared_enforced_top(hint: &Hint<'_>, body: &[Statement<'_>]) -> Option<EnforcedTop> {
    if body.iter().any(|s| crate::lower_scope::node_is_generator(&Node::Statement(s))) {
        return None;
    }
    enforced_top(hint)
}

/// Accumulate the resolved classes of an intersection hint into `out`. Recurses
/// through nested `Intersection`/`Parenthesized` nodes; each leaf must be a
/// class/interface identifier (PHP forbids scalar/`null` intersection members).
/// Returns `None` — collapsing the whole hint to silence — the moment a leaf is
/// anything other than a class name.
fn collect_intersection_classes(
    hint: &Hint<'_>,
    rc: &RefResolver,
    out: &mut Vec<ClassRef>,
) -> Option<()> {
    match hint {
        Hint::Intersection(i) => {
            collect_intersection_classes(i.left, rc, out)?;
            collect_intersection_classes(i.right, rc, out)?;
        }
        Hint::Parenthesized(p) => collect_intersection_classes(p.hint, rc, out)?,
        Hint::Identifier(id) => {
            let display = rc.class_display_fqn(&name_ref(id));
            out.push(ClassRef { fqn: display.to_ascii_lowercase(), display });
        }
        _ => return None,
    }
    Some(())
}
