//! Which call receivers the body around them also tests (ADR-0109 §5, decision
//! D24 of run #1288). `e->m()` on such an `e` is not judged as the assignment it would be:
//! [`crate::lower_receiver`] keeps no receiver for it.
//!
//! `if (method_exists(e(), 'm')) { e()->m(); }` and `if (e()->has('m')) { e()->m(); }` are how a
//! program asks a library for a method it may lack. Where `e()` is known to lack it PHP never
//! enters the branch, and no lane holds what a test on a call proves. So any other use of `e`
//! is taken for a test, whatever reads it, unless plainly nothing does; there is no list of tests
//! to keep complete.
//!
//! `e->m()` is judged when every *other* `e` of the body starts a chain of method calls whose
//! value is dropped: the chain is a statement, or all that a statement prints (D27, issue #1345).
//! No later code reads what is printed, unless the program buffers its output and reads it back.
//!
//! | Another `e` of the body is written | Its value | `e->m()` |
//! | --- | --- | --- |
//! | `e->a();`, `e->a()->b();`, `(e)->a();`, `x \|> e->a(...);` | dropped | judged |
//! | the same chain as a whole operand of `echo` or `<?= ?>`, `echo 1, e->a();`, or of a `print` that is a statement | dropped | judged |
//! | the same chain anywhere else: part of an operand, `echo 'a' . e->a();`, the operand of a `print` something reads, a condition, an operand, an argument, `$t = e->a()`, `return e->a()`, `e->a()->p`, `@e->a()`, a `for` header, an arrow body | read | declined |
//! | a chain with a `?->` in it, `e?->a();` or `e->a()?->b();`: it decides what runs | read | declined |
//! | `e` under no method call: `if (e)`, `e;` and `echo e;` (counted as read), `$t = e`, `f(e)`, `e->p`, `e::X`, `e[0]`, `e->m(...)` | read | declined |
//! | nothing | | judged |
//!
//! A use does not test itself, so whether one is judged depends on the others alone, in any
//! order. With `D` for a dropped chain and `R` for a read one:
//!
//! | The body holds | Judged |
//! | --- | --- |
//! | `D D`, `D D D` | all |
//! | `D R`, `R D`, `D D R`, `D R D`, `R D D` | the `R` |
//! | `R R`, `D R R`, `R D R`, `R R D`, `R R R` | none |
//!
//! A chain is declined from the tested link up: with `if (e->a())`, `e->a()->b()->c()` judges
//! none of its calls: `e` is read there, and so is `e->a()`.
//!
//! A receiver nested in the arguments of more than [`DEEPEST`] others is declined for its cost.
//!
//! # The same `e`
//!
//! The same source text, read without whitespace, comments, letter case, quote style, the `\`
//! that opens a name, a `,` before a `)`, and the `?` of `?->`. Nothing else is folded: `f(1)`
//! and `f(0x1)`, `f([1])` and `f([1,])`, `f([])` and `f(array())`, a heredoc and its quoted
//! twin, a positional and a named argument, `(new C)->a()` and `(new C())->a()`, an imported
//! name and its qualified one all differ. Texts are compared by hash; a collision declines.
//!
//! # What it does not see
//!
//! A test written with another spelling, on an alias (`$that = $this`), in a helper the body
//! calls or in the caller, or through a pipe (`1 |> f(...)` for `f(1)`) leaves the receiver
//! judged. So does a dropped chain that never returns: after `e->fail();` with `fail(): never`,
//! `e->m();` is dead code and is judged. So does printed output read back:
//! `ob_start(); echo e->has('m'); if (ob_get_clean()) { e->m(); }`.
//!
//! # What runs before `e` does
//!
//! One walk answers a second question about each receiver: whether the statement runs code after
//! it starts (after the lower link, in a chain) and before `e` is entered, so in what stands
//! left of `e` or in its arguments ([`runs_code_first`]). Any expression may but a literal, a
//! variable, a constant, an array without a spread, `f(...)`, and a closure that is only created.
//! An `echo` converts each operand to a string before it evaluates the next, so there a variable
//! or a constant counts too: it may hold an object with a `__toString` ([`prints_quietly`]).
//!
//! # The body
//!
//! The outermost function, method or property hook around `e`, with every function, closure and
//! class nested in it. What lies outside any is one body, the file's.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use mago_span::HasSpan;
use mago_syntax::cst::{
    Access, Expression, Literal, Node, PartialApplication, Pipe, Program, UnaryPrefix,
    UnaryPrefixOperator,
};

use crate::ast::Span;
use crate::lower_expr::class_const_name;
use crate::{children, to_span};

thread_local! {
    static TESTED: RefCell<HashSet<Span>> = RefCell::new(HashSet::new());
    static LATE: RefCell<HashSet<Span>> = RefCell::new(HashSet::new());
}

/// Holds the declined receivers of one file while it is lowered.
pub(crate) struct Scope;

impl Scope {
    pub(crate) fn enter(program: &Program<'_>, source: &str) -> Self {
        let mut uses = Uses::default();
        uses.visit(&Node::Program(program), Role::Other);
        LATE.set(uses.late);
        TESTED.set(tested_receivers(uses.found, program, source));
        Scope
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        TESTED.take();
        LATE.take();
    }
}

/// Whether another use in its body reads the receiver at `span`.
pub(crate) fn is_tested(span: Span) -> bool {
    TESTED.with_borrow(|t| t.contains(&span))
}

/// Whether the statement runs code before it enters the receiver at `span`.
pub(crate) fn runs_code_first(span: Span) -> bool {
    LATE.with_borrow(|l| l.contains(&span))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The expression of a statement.
    Statement,
    /// A whole operand of an `echo` or a `<?= ?>`, or of a `print` that is a statement.
    Printed,
    /// The receiver of a method call whose chain is a statement or is printed whole.
    Dropped,
    /// The receiver of any other method call.
    Read,
    /// Anything else.
    Other,
}

impl Role {
    fn is_receiver(self) -> bool {
        matches!(self, Role::Dropped | Role::Read)
    }
}

/// How many receivers a receiver may stand in the arguments of and still be judged. Binding
/// one scans its arguments, so `f(f(…)->m())->m()` costs its length times this, not its square.
const DEEPEST: u32 = 16;

struct Use {
    body: u32,
    depth: u32,
    span: Span,
    role: Role,
}

fn tested_receivers(mut uses: Vec<Use>, program: &Program<'_>, source: &str) -> HashSet<Span> {
    // Only a body with a receiver has anything to decline.
    let bodies: HashSet<u32> =
        uses.iter().filter(|u| u.role.is_receiver()).map(|u| u.body).collect();
    uses.retain(|u| bodies.contains(&u.body));
    if uses.is_empty() {
        return HashSet::new();
    }
    let comments: Vec<Span> = program
        .trivia
        .iter()
        .filter(|t| t.kind.is_comment())
        .map(|t| to_span(t.span))
        .collect();
    let text = Text::of(source.as_bytes(), &comments, &uses);
    // The uses that test a spelling.
    let mut tests: HashMap<(u32, Spelling), u32> = HashMap::new();
    for u in uses.iter().filter(|u| u.role != Role::Dropped) {
        *tests.entry((u.body, text.spelling(u.span))).or_default() += 1;
    }
    uses.iter()
        .filter(|u| u.role.is_receiver())
        .filter(|u| {
            let all = tests.get(&(u.body, text.spelling(u.span))).copied().unwrap_or(0);
            all > u32::from(u.role == Role::Read) || u.depth > DEEPEST
        })
        .map(|u| u.span)
        .collect()
}

/// Every call a file writes, by body and by what it is there.
#[derive(Default)]
struct Uses {
    found: Vec<Use>,
    body: u32,
    bodies: u32,
    /// How many receivers the node visited stands in the arguments of.
    depth: u32,
    /// The receivers of [`runs_code_first`].
    late: HashSet<Span>,
    /// Where the statement around the node visited starts.
    statement: u32,
    /// One past where the last-starting expression that may run code starts, of those visited
    /// to their end.
    ran: u32,
}

impl Uses {
    /// `role` is what the call `node` is, in parentheses or not, if it is one.
    fn visit(&mut self, node: &Node<'_, '_>, role: Role) {
        match node {
            Node::Expression(e) => {
                self.each(&children(node), role);
                if may_run_code(e) {
                    self.runs(node);
                }
            }
            Node::Parenthesized(_) | Node::Call(_) => self.each(&children(node), role),
            Node::Statement(_) | Node::ArrowFunction(_) | Node::Closure(_) => self.extent(node),
            Node::VariadicArrayElement(_) => self.spread(node),
            Node::PositionalArgument(a) if a.ellipsis.is_some() => self.spread(node),
            Node::ExpressionStatement(_) => self.each(&children(node), Role::Statement),
            Node::Echo(_) | Node::EchoTag(_) => self.echo(node),
            Node::Construct(_) => self.each(&children(node), role),
            Node::PrintConstruct(_) if role == Role::Statement => {
                self.each(&children(node), Role::Printed);
            }
            Node::FunctionCall(_) | Node::StaticMethodCall(_) => {
                self.push(node, role);
                self.depth += u32::from(role.is_receiver());
                self.each(&children(node), Role::Other);
                self.depth -= u32::from(role.is_receiver());
                self.enter(node, None, role);
            }
            Node::MethodCall(mc) => {
                self.push(node, role);
                self.member(mc.object, node, receiver_in(role), role);
            }
            Node::NullSafeMethodCall(mc) => {
                self.push(node, role);
                self.member(mc.object, node, Role::Read, role);
            }
            Node::Pipe(p) => self.pipe(p, role),
            Node::Function(_) | Node::Method(_) | Node::PropertyHook(_) if self.body == 0 => {
                self.bodies += 1;
                self.body = self.bodies;
                self.each(&children(node), Role::Other);
                self.body = 0;
            }
            _ => self.each(&children(node), Role::Other),
        }
    }

    /// `echo a, b` evaluates and prints `a`, then `b`; printing an object converts it.
    fn echo(&mut self, node: &Node<'_, '_>) {
        for child in children(node) {
            self.visit(&child, Role::Printed);
            if matches!(child, Node::Expression(e) if !prints_quietly(e)) {
                self.runs(&child);
            }
        }
    }

    fn pipe(&mut self, p: &Pipe<'_>, role: Role) {
        self.visit(&Node::Expression(p.input), Role::Other);
        match p.callable.unparenthesized() {
            Expression::PartialApplication(PartialApplication::Method(mpa))
                if mpa.argument_list.is_first_class_callable() =>
            {
                let call = Node::MethodPartialApplication(mpa);
                self.member(mpa.object, &call, receiver_in(role), role);
            }
            _ => self.visit(&Node::Expression(p.callable), Role::Other),
        }
    }

    /// A statement, or a closure, whose creation runs none of it.
    fn extent(&mut self, node: &Node<'_, '_>) {
        let (statement, ran) = (self.statement, self.ran);
        self.statement = to_span(node.span()).start;
        self.each(&children(node), Role::Other);
        self.statement = statement;
        if !matches!(node, Node::Statement(_)) {
            self.ran = ran;
        }
    }

    /// `...e` runs what `e` iterates.
    fn spread(&mut self, node: &Node<'_, '_>) {
        self.each(&children(node), Role::Other);
        self.runs(node);
    }

    /// `node`, visited to its end, may run code.
    fn runs(&mut self, node: &Node<'_, '_>) {
        self.ran = self.ran.max(to_span(node.span()).start + 1);
    }

    /// The parts of the member call `node`, itself `role`, on `object`, which is `under` there.
    fn member(&mut self, object: &Expression<'_>, node: &Node<'_, '_>, under: Role, role: Role) {
        let receiver = object.span();
        for child in children(node) {
            if child.span() == receiver {
                self.visit(&child, under);
            } else {
                self.depth += u32::from(role.is_receiver());
                self.visit(&child, Role::Other);
                self.depth -= u32::from(role.is_receiver());
            }
        }
        self.enter(node, Some(object), role);
    }

    /// The call `node` is entered: its operands and arguments have been visited.
    fn enter(&mut self, node: &Node<'_, '_>, object: Option<&Expression<'_>>, role: Role) {
        let from = match object.map(Expression::unparenthesized) {
            Some(under @ Expression::Call(_)) => to_span(under.span()).end,
            _ => self.statement,
        };
        if role.is_receiver() && self.ran > from {
            self.late.insert(to_span(node.span()));
        }
    }

    fn each(&mut self, nodes: &[Node<'_, '_>], role: Role) {
        for node in nodes {
            self.visit(node, role);
        }
    }

    fn push(&mut self, node: &Node<'_, '_>, role: Role) {
        self.found.push(Use { body: self.body, depth: self.depth, span: to_span(node.span()), role });
    }
}

/// Whether evaluating `e`, its operands aside, may run code the file writes.
fn may_run_code(e: &Expression<'_>) -> bool {
    !matches!(
        e,
        Expression::Literal(_)
            | Expression::Variable(_)
            | Expression::Identifier(_)
            | Expression::ConstantAccess(_)
            | Expression::MagicConstant(_)
            | Expression::Access(Access::ClassConstant(_))
            | Expression::Self_(_)
            | Expression::Static(_)
            | Expression::Parent(_)
            | Expression::Array(_)
            | Expression::LegacyArray(_)
            | Expression::PartialApplication(_)
            | Expression::Closure(_)
            | Expression::ArrowFunction(_)
            | Expression::Parenthesized(_)
            | Expression::UnaryPrefix(UnaryPrefix { operand: Expression::Literal(_), .. })
    )
}

/// Whether evaluating and printing `e` plainly runs no code: a literal, a signed number, a magic
/// constant or `X::class` on a written name, in parentheses or not. (`true`, `false` and `null`
/// are literals.)
fn prints_quietly(e: &Expression<'_>) -> bool {
    match e.unparenthesized() {
        Expression::Literal(_) | Expression::MagicConstant(_) => true,
        Expression::UnaryPrefix(UnaryPrefix {
            operator: UnaryPrefixOperator::Plus(_) | UnaryPrefixOperator::Negation(_),
            operand: Expression::Literal(Literal::Integer(_) | Literal::Float(_)),
        }) => true,
        Expression::Access(Access::ClassConstant(c)) => {
            matches!(
                c.class,
                Expression::Identifier(_)
                    | Expression::Self_(_)
                    | Expression::Static(_)
                    | Expression::Parent(_)
            ) && class_const_name(&c.constant).is_some_and(|n| n.eq_ignore_ascii_case("class"))
        }
        _ => false,
    }
}

/// The role of the receiver of a method call that is `role` itself.
fn receiver_in(role: Role) -> Role {
    match role {
        Role::Statement | Role::Printed | Role::Dropped => Role::Dropped,
        Role::Read | Role::Other => Role::Read,
    }
}

/// A span's normalised length and hash.
type Spelling = (u32, u64);

/// The normalised text's length and hash up to each end of each use, so that a span is spelled
/// in constant time and a chain of `n` calls in `n` steps.
struct Text(HashMap<u32, Spelling>);

/// The modulus `2^61 - 1` and base of the rolling hash.
const M: u64 = (1 << 61) - 1;
const B: u64 = 0x0123_4567_89ab_cdef;

#[expect(clippy::cast_possible_truncation, reason = "a residue below 2^61")]
fn mul(a: u64, b: u64) -> u64 {
    (u128::from(a) * u128::from(b) % u128::from(M)) as u64
}

impl Text {
    fn of(source: &[u8], comments: &[Span], uses: &[Use]) -> Self {
        let mut ends: Vec<u32> = uses.iter().flat_map(|u| [u.span.start, u.span.end]).collect();
        ends.sort_unstable();
        ends.dedup();
        let mut at = HashMap::with_capacity(ends.len());
        let mut ends = ends.into_iter().peekable();
        let mut comments = comments.iter().peekable();
        let (mut length, mut hash) = (0u32, 0u64);
        // What the text was before a `,`, for the `)` that may follow it.
        let mut before_comma: Option<Spelling> = None;
        for (i, &byte) in source.iter().enumerate() {
            let offset = u32::try_from(i).unwrap_or(u32::MAX);
            while ends.next_if(|e| *e <= offset).is_some_and(|e| {
                at.insert(e, (length, hash));
                true
            }) {}
            if ends.peek().is_none() {
                break;
            }
            while comments.next_if(|c| c.end <= offset).is_some() {}
            let commented = comments.peek().is_some_and(|c| c.start <= offset);
            let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
            let skipped = commented
                || byte.is_ascii_whitespace()
                || (byte == b'?' && source[i + 1..].starts_with(b"->"))
                || (byte == b'\\' && !(i > 0 && word(source[i - 1])));
            if skipped {
                continue;
            }
            if byte == b')' && let Some(before) = before_comma {
                (length, hash) = before;
            }
            before_comma = (byte == b',').then_some((length, hash));
            let byte = if byte == b'"' { b'\'' } else { byte.to_ascii_lowercase() };
            hash = (mul(hash, B) + u64::from(byte) + 1) % M;
            length += 1;
        }
        for e in ends {
            at.insert(e, (length, hash));
        }
        Text(at)
    }

    fn spelling(&self, span: Span) -> Spelling {
        let of = |offset: u32| self.0.get(&offset).copied().unwrap_or_default();
        let ((from, before), (to, all)) = (of(span.start), of(span.end));
        let length = to.saturating_sub(from);
        (length, (all + M - mul(before, power(length))) % M)
    }
}

/// `B` to the `n`.
fn power(mut n: u32) -> u64 {
    let (mut base, mut out) = (B, 1);
    while n > 0 {
        if n & 1 == 1 {
            out = mul(out, base);
        }
        base = mul(base, base);
        n >>= 1;
    }
    out
}
