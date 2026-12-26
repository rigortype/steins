//! What the constructor a `new` runs may have written (issue #1290).
//!
//! The body is read off its lowering and judged by an allowlist, the constructor's side of
//! the rule in [`crate::uninitialized`]: every statement, condition and value must be one of
//! those below, and anything else gives up every slot. None of them runs project code, so no
//! `$this` leaves the frame, by a method, a callback, a magic method or `debug_backtrace()`.
//!
//! | Construct | Allowed |
//! | --- | --- |
//! | `$this->p = e;`, a read of `$this->p` | `p` declared, reached without a hook; it drops `p` |
//! | `$x = e;` | `$x` is no parameter |
//! | `if`, `return`, `throw`, `exit` | the branches and conditions are allowed too |
//! | `===`, `!`, `&&`, `\|\|`, `instanceof`, `isset($x)`, truthiness, `? :`, `??` | always |
//! | `.`, `==`, `<`, `\|`, `<=>`, a cast | the operands are proven no object |
//! | `f(e)`, a whole statement or right-hand side | a [foldable] builtin that takes no callable, over arguments proven no object |
//!
//! *Proven no object* is a literal, a parameter with a scalar type, or an operator over
//! those. An object turned into a string runs `__toString()`; so may an assignment to a
//! `string` property, or an argument for a `string` parameter, in a file without `strict_types`.
//!
//! [foldable]: steins_catalog::foldable

use std::collections::{HashMap, HashSet};

use steins_syntax::{
    ArgValue, CallExpr, CmpOp, CondExpr, CondOperand, Header, HintShape, MethodDecl, NamedArg,
    Param, PropertyDecl, Stmt, StmtKind, ValueOp, Visibility,
};

use super::Slot;
use crate::cx::Cx;
use crate::project::FnResolution;

/// The names of the properties the constructor of `class` may have written, or `None` where
/// it does anything the allowlist does not hold. `args` and `named` are those of the `new`,
/// in the file of `cx`.
pub(super) fn written(
    cx: &Cx,
    class: &str,
    slots: &HashMap<&str, Slot>,
    args: &[ArgValue],
    named: &[NamedArg],
) -> Option<HashSet<String>> {
    let Some(ctor) = cx.find_ctor_held(class) else { return Some(HashSet::new()) };
    if ctor.imported() {
        return None;
    }
    let scope = cx.method_scope(ctor.file, &ctor.owner.fqn, &ctor.decl.name)?;
    let open = |p: &Param| p.by_ref || has_open_default(p);
    if scope.poisoned || scope.is_generator || ctor.decl.params.iter().any(open) {
        return None;
    }
    let mut body = Body {
        site: cx.at(ctor.file),
        class,
        decl: ctor.decl,
        own: &ctor.owner.properties,
        slots,
        touched: HashSet::new(),
    };
    if !cx.strict() && !body.binds_no_object_to_a_string(args, named) {
        return None;
    }
    for p in ctor.owner.properties.iter().filter(|p| p.promoted) {
        body.property(&p.name)?;
    }
    body.trace(&scope.stmts).then_some(body.touched)
}

/// Whether a parameter's default may run code: any but a literal.
fn has_open_default(p: &Param) -> bool {
    p.has_default && !p.default.as_ref().is_some_and(is_literal)
}

fn is_literal(v: &ArgValue) -> bool {
    match v {
        ArgValue::Int(_)
        | ArgValue::Float(_)
        | ArgValue::Str(_)
        | ArgValue::Bool(_)
        | ArgValue::Null => true,
        ArgValue::Array(items) => items.iter().all(|(key, v)| {
            !matches!(key, steins_syntax::ArrayKey::Expr(_)) && is_literal(v)
        }),
        _ => false,
    }
}

struct Body<'a, 's> {
    /// The lookups, from the constructor's file.
    site: Cx<'a>,
    /// The class of the `new`.
    class: &'s str,
    decl: &'a MethodDecl,
    /// The properties of the class that declares the constructor.
    own: &'a [PropertyDecl],
    slots: &'s HashMap<&'s str, Slot<'a>>,
    touched: HashSet<String>,
}

impl Body<'_, '_> {
    /// Record the use of `$this->name` and answer the declaration it reaches, or `None`
    /// where it may run code: a hook, or a magic method for a property that is not declared
    /// or not accessible.
    fn property(&mut self, name: &str) -> Option<&PropertyDecl> {
        self.touched.insert(name.to_owned());
        let is_private = |p: &&PropertyDecl| p.visibility == Visibility::Private;
        let private = self.own.iter().filter(is_private).find(|p| p.name == name);
        let slot = self.slots.get(name).filter(|s| !s.hidden).map(|s| s.decl);
        let decl = private.or(slot.filter(|d| d.visibility != Visibility::Private))?;
        let hooked = decl.hooked || self.site.class_body_hooked(self.class, name);
        (!hooked && !decl.is_static).then_some(decl)
    }

    fn trace(&mut self, stmts: &[Stmt]) -> bool {
        stmts.iter().all(|s| self.stmt(s))
    }

    fn stmt(&mut self, s: &Stmt) -> bool {
        // Leaving by a throw or an exit binds no object.
        if matches!(s.kind, StmtKind::Throw { .. } | StmtKind::Exit { .. }) {
            return true;
        }
        let calls = |n: u32| s.uses.as_ref().map_or(0, |u| u.calls) == n;
        if s.suspends || s.piped.is_some() || s.writes_through.is_some() {
            return false;
        }
        match &s.kind {
            StmtKind::Assign { var, value, call, .. } => {
                !self.decl.params.iter().any(|p| p.name == *var)
                    && match call {
                        Some(call) => calls(1) && self.builtin(call),
                        None => calls(0) && self.value(value),
                    }
            }
            StmtKind::PropAssign { target_var, prop, value, value_call, .. } => {
                let (allowed, no_object) = match value_call {
                    Some(call) => (calls(1) && self.builtin(call), true),
                    None => (calls(0) && self.value(value), self.no_object(value)),
                };
                let strict = self.site.strict();
                target_var == "this"
                    && allowed
                    && self
                        .property(prop)
                        .is_some_and(|p| no_object || strict || !may_convert_to_string(p))
            }
            StmtKind::Call(call) => calls(1) && self.builtin(call),
            StmtKind::Return { value, call: None, .. } => {
                let text = self.site.tree().source_slice(s.span);
                calls(0) && (text == Some("return;") || self.value(value))
            }
            StmtKind::If { cond, then_trace, elseifs, else_trace, heads } => {
                heads.iter().all(is_quiet)
                    && self.cond(cond)
                    && self.trace(then_trace)
                    && elseifs.iter().all(|(c, t)| self.cond(c) && self.trace(t))
                    && else_trace.as_ref().is_none_or(|t| self.trace(t))
            }
            _ => false,
        }
    }

    fn cond(&mut self, c: &CondExpr) -> bool {
        match c {
            CondExpr::Cmp { op, lhs, rhs } => {
                let identity = matches!(op, CmpOp::Identical | CmpOp::NotIdentical);
                [lhs, rhs].into_iter().all(|o| {
                    self.operand(o) && (identity || self.operand_is_no_object(o))
                })
            }
            CondExpr::Truthy(o) | CondExpr::Instanceof { operand: o, .. } => self.operand(o),
            CondExpr::Not(c) => self.cond(c),
            CondExpr::And(a, b, _) | CondExpr::Or(a, b, _) => self.cond(a) && self.cond(b),
            CondExpr::IssetVar { var } => var != "this",
            _ => false,
        }
    }

    fn operand(&mut self, o: &CondOperand) -> bool {
        match o {
            CondOperand::Var(v) => v != "this",
            CondOperand::Literal(v) => is_literal(v),
            CondOperand::Other { prop: Some((var, name)), .. } => {
                var == "this" && self.property(name).is_some()
            }
            _ => false,
        }
    }

    fn operand_is_no_object(&self, o: &CondOperand) -> bool {
        match o {
            CondOperand::Var(v) => self.is_scalar_param(v),
            CondOperand::Literal(v) => is_literal(v),
            _ => false,
        }
    }

    fn value(&mut self, v: &ArgValue) -> bool {
        match v {
            ArgValue::Var(name) => name != "this",
            ArgValue::PropFetch { var, prop } => var == "this" && self.property(prop).is_some(),
            ArgValue::Array(items) => items.iter().all(|(key, v)| {
                !matches!(key, steins_syntax::ArrayKey::Expr(_)) && self.value(v)
            }),
            ArgValue::Ternary { cond, then_val, else_val, .. } => {
                self.cond(cond) && self.value(then_val) && self.value(else_val)
            }
            ArgValue::Coalesce(a, b, _) => self.value(a) && self.value(b),
            ArgValue::Not(v) => self.value(v),
            ArgValue::Binary { op: ValueOp::Cmp(CmpOp::Identical | CmpOp::NotIdentical), lhs, rhs } => {
                self.value(lhs) && self.value(rhs)
            }
            _ => self.no_object(v),
        }
    }

    /// Whether `v` is a value allowed anywhere that is no object and holds none.
    fn no_object(&self, v: &ArgValue) -> bool {
        match v {
            ArgValue::Var(name) => self.is_scalar_param(name),
            ArgValue::Concat(a, b)
            | ArgValue::Coalesce(a, b, _)
            | ArgValue::Binary { lhs: a, rhs: b, .. } => self.no_object(a) && self.no_object(b),
            ArgValue::Not(v) | ArgValue::Cast { operand: v, .. } => self.no_object(v),
            _ => is_literal(v),
        }
    }

    /// Whether `name` is a parameter that holds no object. No parameter is assigned and none
    /// is by reference, so what its type says holds for the whole body.
    ///
    /// Admitted: `int`, `float`, `string`, `bool`, `false`, `true`, their unions, and `null`
    /// beside any of them. Refused: a class name or an intersection, which are instances, and
    /// `array` (`==` and `<=>` compare its elements), `iterable`, `callable`, `object`,
    /// `mixed` and `self`, which alone or in a union lower to no native type at all.
    fn is_scalar_param(&self, name: &str) -> bool {
        self.decl.params.iter().any(|p| {
            p.name == name && !p.variadic && p.ty.as_ref().is_some_and(|ty| !ty.has_instance())
        })
    }

    fn builtin(&self, call: &CallExpr) -> bool {
        let quiet = |r| match self.site.resolve_function_with(r, &steins_catalog::foldable) {
            FnResolution::Builtin(name) => {
                steins_catalog::foldable(&name) && steins_catalog::callback_carriers(&name).is_empty()
            }
            _ => false,
        };
        call.callee_ref.as_ref().is_some_and(quiet)
            && call.positional_only
            && !call.has_spread
            && call.args.iter().all(|a| self.no_object(&a.value))
    }

    /// Whether every parameter whose type mentions `string` is given a literal. The lowered
    /// `new` does not say that it spreads an array, so an omitted one is not enough.
    fn binds_no_object_to_a_string(&self, args: &[ArgValue], named: &[NamedArg]) -> bool {
        self.decl.params.iter().enumerate().all(|(i, p)| {
            let hint = p.hint_span.and_then(|s| self.site.tree().source_slice(s));
            let string = p.hint_span.is_some()
                && hint.is_none_or(|h| h.to_ascii_lowercase().contains("string"));
            let given = args
                .get(i)
                .or_else(|| named.iter().find(|n| n.name == p.name).map(|n| &n.value));
            !string || (!p.variadic && given.is_some_and(is_literal))
        })
    }
}

/// Whether a header records nothing the lowered condition does not spell.
fn is_quiet(head: &Header) -> bool {
    head.eval.as_deref().is_none_or(|s| {
        !s.suspends
            && s.piped.is_none()
            && s.writes_through.is_none()
            && s.uses.as_ref().is_none_or(|u| u.calls == 0)
    })
}

/// Whether PHP may turn an object into a string to store it in `p`.
fn may_convert_to_string(p: &PropertyDecl) -> bool {
    p.hint_span.is_some()
        && p.hint_shape.as_ref().is_none_or(|h| h.refused || h.builtins & HintShape::STRING != 0)
}
