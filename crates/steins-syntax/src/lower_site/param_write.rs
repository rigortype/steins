//! The writes through a by-reference parameter's name (ADR-0108 S4, issue #1278): a
//! statement that assigns, increments, destructures into, iterates into, catches into or
//! unsets below the name writes the caller's variable, which PHP bound to the parameter.
//! Each is a [`ConstructKind::ParamWrite`] site, placed as a by-reference builtin argument
//! is ([`ref_target_at`]), so the edge judges a caller's argument the same way whether the
//! callee hands its parameter to `sort` or assigns it.
//!
//! | form | depth | frame with no aliasing construct | aliasing frame (`$a = &$x` included) | `unset($a)` anywhere in the frame | variadic `&...$a` |
//! |---|---|---|---|---|---|
//! | `$a = v`, `[$a] = v`, `list('k' => $a) = v`, `foreach (.. as $a)` or `as $a => ..`, `catch (E $a)` | Whole | `ByRefParam(j)` | Unplaced | Unplaced | none: the callee's own array |
//! | `$a op= v`, `$a ??= v`, `++`/`--` | Whole | `ByRefParam(j)` | Unplaced | Unplaced | none |
//! | `$a['k'] = v`, `$a[] = v`, `op=`, `++`, `[$a['k']] = v`, a `foreach` target below `$a` | Path | `ByRefParam(j)` | Unplaced | Unplaced | Unplaced: an offset writes an argument, an append or an `unset` the callee's own array |
//! | `unset($a['k'])` | Path | `ByRefParam(j)` | Unplaced | Unplaced | Unplaced |
//! | `use (&$a)` of a closure whose body writes `$a` by one of the forms above | - | Unplaced | Unplaced | Unplaced | Unplaced |
//! | `unset($a)` | - | none: it unbinds the name | none | none | none |
//! | `$a = &$x`, `foreach (.. as &$a)`, `[&$a] = v` | - | none: binds the name, and makes the frame aliasing | none | none | none |
//! | `$a->p = v` and paths under it | - | none here: the property-write construct | - | - | - |
//! | a by-value parameter, a local, `$GLOBALS['a']` | - | none | none | none | none |
//!
//! A write in a branch or a loop is placed as one in straight-line code: a summary lists
//! what some run may do. An unaliased frame is what ADR-0107 S3's table vouches for; an
//! aliasing frame may have rebound the name before the write (PHP 8.6: after
//! `$a = &$b; $a = [7]` the caller's variable is unchanged), and so may `unset($a)` (after
//! `unset($a); $a = [9]` it is unchanged too), so both are the gap `unplaced-write`, read
//! without statement order. `global $a` and `static $a` are aliasing constructs. A write
//! to a property of the object the parameter holds is the existing
//! [`crate::ast::StateConstruct::PropertyWrite`] gap.

use std::collections::BTreeMap;

use mago_span::HasSpan;
use mago_syntax::cst::{
    ArrayElement, Closure, Expression, FunctionLikeParameterList, Node, UnaryPostfixOperator,
    UnaryPrefixOperator, Variable,
};

use super::SiteScope;
use crate::ast::{ConstructKind, Depth, ParamWriteForm as Form, RefTarget, SiteKind, SiteOrigin};
use crate::lower_effect::ref_target_at;
use crate::{bytes_to_string, children, stack_guard, strip_dollar, to_span};

/// One by-reference parameter of a frame.
#[derive(Debug, Clone, Copy)]
struct ByRefName {
    variadic: bool,
    /// Whether some `unset($a)` of the frame unbinds the name.
    unset: bool,
}

/// A frame's by-reference parameters, by name, read before its sites are.
#[derive(Debug, Default)]
pub(crate) struct ByRefNames {
    names: BTreeMap<String, ByRefName>,
}

impl ByRefNames {
    /// Read `params` and, when one is by reference, which of them `body` unsets whole.
    pub(crate) fn new<'a, 'arena: 'a>(
        params: &FunctionLikeParameterList<'_>,
        body: impl Iterator<Item = Node<'a, 'arena>>,
    ) -> Self {
        let mut names = BTreeMap::new();
        for p in params.parameters.iter().filter(|p| p.is_reference()) {
            let name = strip_dollar(bytes_to_string(p.variable.name));
            names.insert(name, ByRefName { variadic: p.is_variadic(), unset: false });
        }
        let mut frame = Self { names };
        if !frame.names.is_empty() {
            body.for_each(|node| frame.note_unsets(&node));
        }
        frame
    }

    /// Mark each name an `unset` of the frame unbinds. A nested scope's `unset` is its own.
    fn note_unsets(&mut self, node: &Node<'_, '_>) {
        if stack_guard::exhausted() {
            return;
        }
        match node {
            Node::Unset(u) => {
                for value in u.values.iter() {
                    if let Expression::Variable(Variable::Direct(dv)) = value.unparenthesized()
                        && let Some(entry) =
                            self.names.get_mut(&strip_dollar(bytes_to_string(dv.name)))
                    {
                        entry.unset = true;
                    }
                }
                return;
            }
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
        children(node).iter().for_each(|c| self.note_unsets(c));
    }

    fn get(&self, name: &str) -> Option<ByRefName> {
        self.names.get(name).copied()
    }

    fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// The [`ConstructKind::ParamWrite`] sites `node` is, if it is any: appended without
/// consuming the node, since the generic walk still has its children to visit.
pub(super) fn visit(node: &Node<'_, '_>, sx: &SiteScope<'_>, out: &mut Vec<SiteOrigin>) {
    let names = &sx.cx.drops.by_ref;
    if names.is_empty() {
        return;
    }
    let mut written: Vec<(Form, &Expression<'_>)> = Vec::new();
    match node {
        // `$a = &$x` binds the name and writes nothing through it.
        Node::Assignment(a) if a.rhs.is_reference() => {}
        Node::Assignment(a) if a.operator.is_assign() => {
            let form = if is_pattern(a.lhs) { Form::Destructure } else { Form::Assign };
            targets(a.lhs, &mut |e| written.push((form, e)));
        }
        Node::Assignment(a) => written.push((Form::CompoundAssign, a.lhs)),
        Node::UnaryPrefix(u) => match u.operator {
            UnaryPrefixOperator::PreIncrement(_) => written.push((Form::Increment, u.operand)),
            UnaryPrefixOperator::PreDecrement(_) => written.push((Form::Decrement, u.operand)),
            _ => {}
        },
        Node::UnaryPostfix(u) => match u.operator {
            UnaryPostfixOperator::PostIncrement(_) => written.push((Form::Increment, u.operand)),
            UnaryPostfixOperator::PostDecrement(_) => written.push((Form::Decrement, u.operand)),
        },
        // `unset($a)` unbinds the name ([`ByRefNames`]); only a path below it is written.
        Node::Unset(u) => {
            let paths = u.values.iter().filter(|v| written_depth(v) == Depth::Path);
            written.extend(paths.map(|v| (Form::Unset, &**v)));
        }
        Node::Foreach(fe) => {
            if let Some(key) = fe.target.key() {
                targets(key, &mut |e| written.push((Form::Foreach, e)));
            }
            // `foreach (.. as &$a)` binds the name, as `$a = &$x` does.
            targets(fe.target.value(), &mut |e| written.push((Form::Foreach, e)));
        }
        Node::Try(t) => {
            for clause in t.catch_clauses.iter() {
                if let Some(dv) = &clause.variable {
                    push_catch(dv, names, sx, out);
                }
            }
        }
        Node::Closure(cl) => captures(cl, names, sx, out),
        _ => {}
    }
    let mut placed: Vec<(RefTarget, Depth)> = Vec::new();
    for (form, target) in written {
        let Some((place, depth)) = place_of(target, names, sx) else { continue };
        if placed.contains(&(place, depth)) {
            continue;
        }
        placed.push((place, depth));
        let kind = SiteKind::Construct(ConstructKind::ParamWrite { form, place, depth });
        out.push(sx.site(to_span(target.span()), kind));
    }
}

/// A `catch (E $a)` binding a by-reference parameter's name: a write of the whole name.
fn push_catch(
    dv: &mago_syntax::cst::DirectVariable<'_>,
    names: &ByRefNames,
    sx: &SiteScope<'_>,
    out: &mut Vec<SiteOrigin>,
) {
    let name = strip_dollar(bytes_to_string(dv.name));
    let Some(entry) = names.get(&name) else { return };
    let place = match whole_place(entry, sx) {
        Some(Placed::ByCaller) => {
            let variable = Expression::Variable(Variable::Direct(dv.clone()));
            ref_target_at(&variable, Depth::Whole, sx.cx)
        }
        Some(Placed::Unplaced) => RefTarget::Unplaced,
        None => return,
    };
    let (form, depth) = (Form::Catch, Depth::Whole);
    let kind = SiteKind::Construct(ConstructKind::ParamWrite { form, place, depth });
    out.push(sx.site(to_span(dv.span()), kind));
}

/// The gap at a closure's `use (&$a)` of a by-reference parameter whose body writes the
/// name: the closure writes the caller's variable whenever it runs, and its own row
/// cannot tell the capture from a local.
fn captures(cl: &Closure<'_>, names: &ByRefNames, sx: &SiteScope<'_>, out: &mut Vec<SiteOrigin>) {
    let Some(use_clause) = &cl.use_clause else { return };
    for v in use_clause.variables.iter().filter(|v| v.ampersand.is_some()) {
        let name = strip_dollar(bytes_to_string(v.variable.name));
        if names.get(&name).is_none() {
            continue;
        }
        if cl.body.statements.iter().any(|s| writes_name(&Node::Statement(s), &name)) {
            let (form, place, depth) = (Form::Capture, RefTarget::Unplaced, Depth::Whole);
            let kind = SiteKind::Construct(ConstructKind::ParamWrite { form, place, depth });
            out.push(sx.site(to_span(v.span()), kind));
        }
    }
}

/// Whether a closure body writes `name` by one of the forms [`visit`] reads, or unsets or
/// rebinds it, or hands it on to a nested closure by reference.
fn writes_name(node: &Node<'_, '_>, name: &str) -> bool {
    if stack_guard::exhausted() {
        return true;
    }
    let mut hit = false;
    let mut check = |e: &Expression<'_>| hit |= root_name(e).is_some_and(|(n, _)| n == name);
    match node {
        Node::Assignment(a) => targets(a.lhs, &mut check),
        Node::UnaryPrefix(u) => match u.operator {
            UnaryPrefixOperator::PreIncrement(_) | UnaryPrefixOperator::PreDecrement(_) => {
                check(u.operand);
            }
            _ => {}
        },
        Node::UnaryPostfix(u) => check(u.operand),
        Node::Unset(u) => u.values.iter().for_each(|v| check(v)),
        Node::Foreach(fe) => {
            fe.target.key().into_iter().for_each(|k| targets(k, &mut check));
            targets(fe.target.value(), &mut check);
        }
        Node::TryCatchClause(c) => {
            let caught = c.variable.as_ref().map(|dv| strip_dollar(bytes_to_string(dv.name)));
            hit |= caught.as_deref() == Some(name);
        }
        Node::Closure(cl) => {
            let by_ref = cl.use_clause.iter().flat_map(|u| u.variables.iter());
            return by_ref
                .filter(|v| v.ampersand.is_some())
                .any(|v| strip_dollar(bytes_to_string(v.variable.name)) == name)
                && cl.body.statements.iter().any(|s| writes_name(&Node::Statement(s), name));
        }
        Node::Function(_)
        | Node::ArrowFunction(_)
        | Node::AnonymousClass(_)
        | Node::Class(_)
        | Node::Interface(_)
        | Node::Trait(_)
        | Node::Enum(_) => return false,
        _ => {}
    }
    hit || children(node).iter().any(|c| writes_name(c, name))
}

/// Where a write that `target` makes lands, and how deep below the parameter: `None` where
/// its root is no by-reference parameter of the frame, or a variadic one written whole.
fn place_of(
    target: &Expression<'_>,
    names: &ByRefNames,
    sx: &SiteScope<'_>,
) -> Option<(RefTarget, Depth)> {
    let (name, depth) = root_name(target)?;
    let entry = names.get(&name)?;
    let placed = match depth {
        Depth::Whole => whole_place(entry, sx)?,
        _ if entry.variadic || entry.unset || sx.cx.frame_aliased => Placed::Unplaced,
        _ => Placed::ByCaller,
    };
    Some(match placed {
        // The classifier a by-reference builtin argument is read with.
        Placed::ByCaller => (ref_target_at(target, Depth::Whole, sx.cx), depth),
        Placed::Unplaced => (RefTarget::Unplaced, depth),
    })
}

/// How the table's states read a whole write.
enum Placed {
    ByCaller,
    Unplaced,
}

/// A whole write of a by-reference parameter: the caller's variable in a frame that cannot
/// have rebound the name, the gap where it may have, nothing for a variadic one.
fn whole_place(entry: ByRefName, sx: &SiteScope<'_>) -> Option<Placed> {
    if entry.variadic {
        None
    } else if entry.unset || sx.cx.frame_aliased {
        Some(Placed::Unplaced)
    } else {
        Some(Placed::ByCaller)
    }
}

/// The plain variable a write target is rooted at, and whether it is written whole or
/// through offsets and appends. `None` for any other root (a property, `$$v`, a call).
fn root_name(target: &Expression<'_>) -> Option<(String, Depth)> {
    let mut cur = target.unparenthesized();
    let mut depth = Depth::Whole;
    loop {
        cur = match cur {
            Expression::ArrayAccess(aa) => aa.array.unparenthesized(),
            Expression::ArrayAppend(ap) => ap.array.unparenthesized(),
            Expression::Variable(Variable::Direct(dv)) => {
                return Some((strip_dollar(bytes_to_string(dv.name)), depth));
            }
            _ => return None,
        };
        depth = Depth::Path;
    }
}

/// [`root_name`]'s depth alone: [`Depth::Path`] for a written offset or append.
fn written_depth(target: &Expression<'_>) -> Depth {
    root_name(target).map_or(Depth::Whole, |(_, depth)| depth)
}

/// Whether an assignment's left side is a destructuring pattern.
fn is_pattern(lvalue: &Expression<'_>) -> bool {
    matches!(
        lvalue.unparenthesized(),
        Expression::Array(_) | Expression::LegacyArray(_) | Expression::List(_)
    )
}

/// Each target a write to `lvalue` stores into: the lvalue itself, or every target of a
/// destructuring pattern, nested ones included. A key is a read, and a target bound by
/// reference (`[&$a] = $src`) binds the name rather than writing it.
fn targets<'e>(lvalue: &'e Expression<'e>, each: &mut impl FnMut(&'e Expression<'e>)) {
    if stack_guard::exhausted() {
        return;
    }
    let elements = match lvalue.unparenthesized() {
        Expression::Array(a) => &a.elements,
        Expression::LegacyArray(a) => &a.elements,
        Expression::List(l) => &l.elements,
        Expression::UnaryPrefix(u) if matches!(u.operator, UnaryPrefixOperator::Reference(_)) => {
            return;
        }
        target => return each(target),
    };
    for element in elements.iter() {
        match element {
            ArrayElement::KeyValue(kv) => targets(kv.value, each),
            ArrayElement::Value(v) => targets(v.value, each),
            ArrayElement::Variadic(_) | ArrayElement::Missing(_) => {}
        }
    }
}
