//! What a statement's own evaluation does to the frame's locals ([`LocalUses`],
//! ADR-0110): which plain locals it writes in an embedded expression, which it hands
//! to a call and at which argument, how often it mentions each of them, and how many
//! calls it runs.
//!
//! One scan answers all of it, over the expressions the statement evaluates itself:
//! a structured construct's sub-traces carry their own records, and its header's is on
//! [`Header::eval`]. A nested function-like body is another frame and is not entered,
//! except that the by-value captures of a closure and the body of an arrow function read
//! the frame's locals at creation, so they count as mentions.
//!
//! | Written in an expression | Recorded |
//! | --- | --- |
//! | `$v = e`, `$v op= e`, `$v ??= e`, `++$v`, `$v--` | `$v` written |
//! | `$v[k] = e`, `$v[] = e` | `$v` written, at the chain's root |
//! | `[$v, 'k' => $w] = e`, `list($v) = e` | every variable of the pattern written |
//! | `$GLOBALS['v'] = e` | `v` written |
//! | `f($v)`, `f($v[k])`, `f(n: $v)`, `f(...$v)`, the same for `$o->m`, `C::m`, `new C`, `$f` | `$v` handed |
//! | `new class($v) {…}` | `$v` handed, unless the class writes a constructor that takes it by value |
//! | `f($v, ?)` | `$v` handed to a callee that keeps it |
//! | `$o->p = e`, `C::$p .= e`, `$GLOBALS['v'] = e`, `$a[k] = e`, `[$o->p] = e`, `foreach (e as $o->p)` | a slot write |
//! | `settype($o->p, …)`, `sort($a[k])` | a slot handed |
//! | `yield $v` | `$v` handed to the consumer, which a by-reference generator lets write it |
//! | the statement's own target (`$v = e;`, `$v .= e;`) | not written: the write lands after every read |
//!
//! [`Header::eval`]: crate::ast::Header::eval

use std::collections::HashMap;

use mago_span::HasSpan;
use mago_syntax::cst::{
    AnonymousClass, Argument, ArgumentList, ClassLikeMember, Expression,
    FunctionLikeParameterList, Node, PartialArgument, PartialArgumentList, Statement,
    TraitUseSpecification, UnaryPrefixOperator, Variable,
};

use crate::ast::{
    Handed, HandedSlot, HandedTo, LocalUse, LocalUses, SlotTo, SlotWrite, Stmt,
};
use crate::lower_effect::{AnonymousConstructor, anonymous_class_constructor};
use crate::lower_expr::instantiation_class;
use crate::lower_globals::{GlobalsKey, argument_globals, globals_fetch};
use crate::lower_stmt::collect_direct_vars;
use crate::names::name_ref;
use crate::{bytes_to_string, children, strip_dollar, to_span};

/// Fill [`Stmt::uses`] of a statement `lower_stmt` lowered. A structured construct
/// evaluates only its headers, which carry their own record; every other statement is
/// read whole, an `Opaque` one with the statements inside it.
pub(crate) fn fill_statement_uses(stmt: &mut Stmt, s: &Statement<'_>) {
    if stmt.kind.is_structured() {
        return;
    }
    stmt.uses = match s {
        Statement::Expression(es) => statement_uses(es.expression),
        Statement::Unset(_) => {
            let mut scan = Scan { own_unset: true, ..Scan::default() };
            scan.node(&Node::Statement(s));
            scan.finish()
        }
        _ => uses_of(&[Node::Statement(s)]),
    };
}

/// The record of an expression evaluated as a statement: its own top-level assignment
/// target is written after every read, so it is no embedded write, and under a plain `=`
/// it is no read either.
pub(crate) fn statement_uses(expr: &Expression<'_>) -> Option<Box<LocalUses>> {
    let mut scan = Scan::default();
    match expr.unparenthesized() {
        Expression::Assignment(a) => {
            let plain_local = a.operator.is_assign()
                && matches!(a.lhs.unparenthesized(), Expression::Variable(Variable::Direct(_)));
            if !plain_local {
                scan.node(&Node::Expression(a.lhs));
            }
            scan.slot(a.lhs, true);
            scan.node(&Node::Expression(a.rhs));
        }
        Expression::UnaryPrefix(u) if is_step(&u.operator) => {
            scan.slot(u.operand, true);
            scan.node(&Node::Expression(u.operand));
        }
        Expression::UnaryPostfix(u) => {
            scan.slot(u.operand, true);
            scan.node(&Node::Expression(u.operand));
        }
        _ => scan.node(&Node::Expression(expr)),
    }
    scan.finish()
}

/// Where assigning to each of `targets` lands, a plain local aside.
pub(crate) fn target_slots<'e, 'a: 'e>(
    targets: impl Iterator<Item = &'e Expression<'a>>,
) -> Vec<SlotWrite> {
    let mut scan = Scan::default();
    targets.for_each(|t| scan.slot(t, false));
    scan.slots
}

/// The record of the expressions a header evaluates, or of a whole statement.
pub(crate) fn uses_of(nodes: &[Node<'_, '_>]) -> Option<Box<LocalUses>> {
    let mut scan = Scan::default();
    for node in nodes {
        scan.node(node);
    }
    scan.finish()
}

fn is_step(op: &UnaryPrefixOperator<'_>) -> bool {
    matches!(op, UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_))
}

#[derive(Default)]
struct Scan {
    names: Vec<LocalUse>,
    mentions: HashMap<String, u32>,
    calls: u32,
    takes_frame: bool,
    slots: Vec<SlotWrite>,
    /// The statement is an `unset`, so what it unsets is gone on every path past it.
    own_unset: bool,
}

impl Scan {
    fn finish(mut self) -> Option<Box<LocalUses>> {
        for u in &mut self.names {
            u.mentions = self.mentions.get(&u.name).copied().unwrap_or(0);
        }
        let blank = self.names.is_empty() && self.slots.is_empty() && self.calls == 0;
        (!blank || self.takes_frame).then(|| {
            Box::new(LocalUses {
                names: self.names,
                calls: self.calls,
                takes_frame: self.takes_frame,
                slots: self.slots,
            })
        })
    }

    fn entry(&mut self, name: String) -> &mut LocalUse {
        let at = self.names.iter().position(|u| u.name == name).unwrap_or_else(|| {
            self.names.push(LocalUse {
                name,
                mentions: 0,
                written: false,
                unset: false,
                handed: Vec::new(),
            });
            self.names.len() - 1
        });
        &mut self.names[at]
    }

    fn mention(&mut self, name: String) {
        *self.mentions.entry(name).or_default() += 1;
    }

    fn node(&mut self, node: &Node<'_, '_>) {
        match node {
            Node::DirectVariable(dv) => self.mention(strip_dollar(bytes_to_string(dv.name))),
            // `$GLOBALS['v']` mentions global `v`.
            Node::Expression(e @ Expression::ArrayAccess(_)) => {
                if let Some(GlobalsKey::Literal(name)) = globals_fetch(e) {
                    self.mention(name);
                }
            }
            Node::Assignment(a) => self.write(a.lhs),
            Node::UnaryPrefix(u) if is_step(&u.operator) => self.write(u.operand),
            Node::UnaryPostfix(u) => self.write(u.operand),
            Node::Unset(u) => {
                for target in u.values.iter() {
                    if let Expression::Variable(Variable::Direct(dv)) = target.unparenthesized() {
                        let own = self.own_unset;
                        let entry = self.entry(strip_dollar(bytes_to_string(dv.name)));
                        entry.unset |= own;
                        entry.written |= !own;
                    }
                }
            }
            Node::FunctionCall(c) => {
                let to = match c.function {
                    Expression::Identifier(id) => {
                        let last = bytes_to_string(id.last_segment());
                        self.takes_frame |= last.eq_ignore_ascii_case("get_defined_vars");
                        HandedTo::Function(name_ref(id))
                    }
                    _ => match c.function.unparenthesized() {
                        Expression::Variable(Variable::Direct(dv)) => {
                            HandedTo::Value(strip_dollar(bytes_to_string(dv.name)))
                        }
                        _ => HandedTo::Unknown,
                    },
                };
                self.call(&c.argument_list, &to);
            }
            Node::MethodCall(c) => {
                self.call(&c.argument_list, &HandedTo::Method(to_span(c.span())));
            }
            Node::NullSafeMethodCall(c) => {
                self.call(&c.argument_list, &HandedTo::Method(to_span(c.span())));
            }
            Node::StaticMethodCall(c) => {
                self.call(&c.argument_list, &HandedTo::Method(to_span(c.span())));
            }
            Node::Instantiation(i) => {
                let to = instantiation_class(i).map_or(HandedTo::Unknown, HandedTo::New);
                match &i.argument_list {
                    Some(list) => self.call(list, &to),
                    None => self.calls += 1,
                }
            }
            Node::AnonymousClass(ac) => {
                self.anonymous_class(ac);
                return;
            }
            // `f($v, ?)` binds its written arguments when it builds the closure, which then
            // holds a by-reference one.
            Node::PartialArgumentList(list) => self.kept(list),
            Node::YieldValue(y) => {
                if let Some(value) = y.value {
                    self.hand(value, &HandedTo::Yield, HandedSlot::Unknown);
                }
            }
            Node::YieldPair(y) => self.hand(y.value, &HandedTo::Yield, HandedSlot::Unknown),
            Node::ForeachValueTarget(t) => self.write(t.value),
            Node::ForeachKeyValueTarget(t) => {
                self.write(t.key);
                self.write(t.value);
            }
            Node::Pipe(_)
            | Node::EvalConstruct(_)
            | Node::IncludeConstruct(_)
            | Node::IncludeOnceConstruct(_)
            | Node::RequireConstruct(_)
            | Node::RequireOnceConstruct(_) => self.calls += 1,
            Node::Closure(c) => {
                if let Some(clause) = &c.use_clause {
                    for v in clause.variables.iter() {
                        self.mention(strip_dollar(bytes_to_string(v.variable.name)));
                    }
                }
                return;
            }
            Node::ArrowFunction(f) => {
                self.captured(&Node::Expression(f.expression));
                return;
            }
            Node::Function(_)
            | Node::Class(_)
            | Node::Interface(_)
            | Node::Trait(_)
            | Node::Enum(_) => return,
            _ => {}
        }
        for child in children(node) {
            self.node(&child);
        }
    }

    /// The names an arrow function's body reads from the frame.
    fn captured(&mut self, node: &Node<'_, '_>) {
        if let Node::DirectVariable(dv) = node {
            self.mention(strip_dollar(bytes_to_string(dv.name)));
        }
        for child in children(node) {
            self.captured(&child);
        }
    }

    fn write(&mut self, lhs: &Expression<'_>) {
        let mut names = Vec::new();
        assigned_locals(lhs, &mut names);
        for name in names {
            self.entry(name).written = true;
        }
        self.slot(lhs, false);
    }

    /// Record where an assignment to `lhs` lands, beyond a plain embedded local.
    fn slot(&mut self, lhs: &Expression<'_>, last: bool) {
        let to = match lhs.unparenthesized() {
            Expression::Array(_) | Expression::LegacyArray(_) | Expression::List(_) => {
                for child in children(&Node::Expression(lhs.unparenthesized())) {
                    self.pattern(&child, last);
                }
                return;
            }
            Expression::Variable(Variable::Direct(dv)) => {
                if !last {
                    return;
                }
                SlotTo::Local(strip_dollar(bytes_to_string(dv.name)))
            }
            e @ (Expression::ArrayAccess(_) | Expression::ArrayAppend(_)) => {
                // Under `$GLOBALS` the written slot is a global's own cell.
                match offset_root(e).filter(|n| argument_globals(e).is_none() && n != "GLOBALS") {
                    Some(base) => {
                        let (inner, append) = match e {
                            Expression::ArrayAccess(a) => (a.array, false),
                            Expression::ArrayAppend(a) => (a.array, true),
                            _ => return,
                        };
                        let nested = !matches!(inner.unparenthesized(), Expression::Variable(_));
                        SlotTo::Element { base, append: append && !nested, nested }
                    }
                    None => SlotTo::Held,
                }
            }
            _ => SlotTo::Held,
        };
        self.slots.push(SlotWrite { to, last });
    }

    /// Every place a destructuring pattern writes. A key that reads a place counts as one.
    fn pattern(&mut self, node: &Node<'_, '_>, last: bool) {
        if let Node::Expression(
            e @ (Expression::Variable(_)
            | Expression::ArrayAccess(_)
            | Expression::ArrayAppend(_)
            | Expression::Access(_)),
        ) = node
        {
            self.slot(e, last);
            return;
        }
        for child in children(node) {
            self.pattern(&child, last);
        }
    }

    fn call(&mut self, list: &ArgumentList<'_>, to: &HandedTo) {
        self.calls += 1;
        // An unpacked argument fills an unknown number of positions, itself included.
        let mut unpacked = false;
        for (at, arg) in list.arguments.iter().enumerate() {
            let slot = match arg {
                Argument::Named(n) => HandedSlot::Named(bytes_to_string(n.name.value)),
                Argument::Positional(p) => {
                    unpacked |= p.ellipsis.is_some();
                    if unpacked { HandedSlot::Unknown } else { HandedSlot::Position(at as u32) }
                }
            };
            self.hand(arg.value(), to, slot);
        }
    }

    fn kept(&mut self, list: &PartialArgumentList<'_>) {
        for arg in list.arguments.iter() {
            let value = match arg {
                PartialArgument::Positional(p) => p.value,
                PartialArgument::Named(n) => n.value,
                _ => continue,
            };
            self.hand(value, &HandedTo::Unknown, HandedSlot::Unknown);
        }
    }

    fn hand(&mut self, value: &Expression<'_>, to: &HandedTo, slot: HandedSlot) {
        if matches!(
            value.unparenthesized(),
            Expression::ArrayAccess(_) | Expression::ArrayAppend(_) | Expression::Access(_)
        ) {
            let handed = Handed { to: to.clone(), slot: slot.clone() };
            self.slots.push(SlotWrite { to: SlotTo::Handed(handed), last: false });
        }
        if let Some(name) = offset_root(value) {
            self.entry(name).handed.push(Handed { to: to.clone(), slot });
        }
    }

    /// A `new class(…) {…}`: its arguments belong to this frame, its body does not. A
    /// constructor the class writes is read here, so an argument it takes by value is not
    /// handed; one it inherits is named for the reader that holds the index.
    fn anonymous_class(&mut self, ac: &AnonymousClass<'_>) {
        let brings_none = matches!(anonymous_class_constructor(ac), AnonymousConstructor::None);
        self.calls += u32::from(!brings_none);
        let own = own_constructor(ac);
        let to = if own.is_some() || adapts_a_trait(ac) {
            HandedTo::Unknown
        } else {
            HandedTo::Anonymous(to_span(ac.span()))
        };
        let mut unpacked = false;
        for (at, arg) in ac.argument_list.iter().flat_map(|l| l.arguments.iter()).enumerate() {
            let Some(value) = partial_argument_value(arg) else { continue };
            let slot = match arg {
                PartialArgument::Named(n) => HandedSlot::Named(bytes_to_string(n.name.value)),
                PartialArgument::Positional(p) if p.ellipsis.is_none() && !unpacked => {
                    HandedSlot::Position(at as u32)
                }
                _ => {
                    unpacked = true;
                    HandedSlot::Unknown
                }
            };
            if !brings_none && own.is_none_or(|params| fills_a_reference(params, &slot)) {
                self.hand(value, &to, slot);
            }
            self.node(&Node::Expression(value));
        }
    }
}

fn partial_argument_value<'a, 'arena>(
    arg: &'a PartialArgument<'arena>,
) -> Option<&'a Expression<'arena>> {
    match arg {
        PartialArgument::Positional(p) => Some(p.value),
        PartialArgument::Named(n) => Some(n.value),
        _ => None,
    }
}

/// The parameters of the constructor an anonymous class writes itself.
fn own_constructor<'a, 'arena>(
    ac: &'a AnonymousClass<'arena>,
) -> Option<&'a FunctionLikeParameterList<'arena>> {
    ac.members.iter().find_map(|m| match m {
        ClassLikeMember::Method(m)
            if bytes_to_string(m.name.value).eq_ignore_ascii_case("__construct") =>
        {
            Some(&m.parameter_list)
        }
        _ => None,
    })
}

/// Whether an anonymous class's `use` renames or excludes a trait's method, which may make
/// any of them the constructor.
fn adapts_a_trait(ac: &AnonymousClass<'_>) -> bool {
    ac.members.iter().any(|m| {
        matches!(m, ClassLikeMember::TraitUse(tu)
            if matches!(&tu.specification, TraitUseSpecification::Concrete(c)
                if !c.adaptations.is_empty()))
    })
}

/// Whether an argument in `slot` fills a by-reference parameter of `list`.
fn fills_a_reference(list: &FunctionLikeParameterList<'_>, slot: &HandedSlot) -> bool {
    let params = &list.parameters;
    let tail = params.iter().last().filter(|p| p.ellipsis.is_some());
    let filled = match slot {
        HandedSlot::Position(at) => params.iter().nth(*at as usize).or(tail),
        HandedSlot::Named(name) => params
            .iter()
            .find(|p| strip_dollar(bytes_to_string(p.variable.name)) == *name)
            .or(tail),
        HandedSlot::Unknown => params.iter().find(|p| p.ampersand.is_some()),
    };
    filled.is_some_and(|p| p.ampersand.is_some())
}

/// The locals an assignment to `lhs` rebinds (the module's table).
fn assigned_locals(lhs: &Expression<'_>, out: &mut Vec<String>) {
    match lhs.unparenthesized() {
        Expression::Array(_) | Expression::LegacyArray(_) | Expression::List(_) => {
            collect_direct_vars(&Node::Expression(lhs), out);
        }
        other => out.extend(offset_root(other)),
    }
}

/// The local a variable or an offset chain is rooted at (`$v`, `$v['k'][]`), a
/// `$GLOBALS['v']` fetch included; `None` for a property or a call result.
fn offset_root(expr: &Expression<'_>) -> Option<String> {
    if let Some(GlobalsKey::Literal(name)) = argument_globals(expr) {
        return Some(name);
    }
    let mut e = expr.unparenthesized();
    loop {
        match e {
            Expression::ArrayAccess(aa) => e = aa.array.unparenthesized(),
            Expression::ArrayAppend(aa) => e = aa.array.unparenthesized(),
            Expression::Variable(Variable::Direct(dv)) => {
                return Some(strip_dollar(bytes_to_string(dv.name)));
            }
            _ => return None,
        }
    }
}
