//! The call-edge judgement (ADR-0108, issue #1276): a callee's write, seen from the caller.
//!
//! A write finding names a location relative to the frame that owns it: that frame's
//! `$this` (`writes-this`, with a depth), its parameter `i` at a depth (`writes-args`
//! with a [`WriteAt`]), or global state (`writes-global`). Crossing a call edge, the
//! first two are re-placed in the calling frame by the edge's [`Binding`]: PHP binds a
//! by-reference parameter to the argument's lvalue and a by-value parameter to the same
//! object handle, so "the callee writes its parameter `i` at depth `d`" is "the caller
//! writes its argument `i` at depth `d` below the argument", and the call site classified
//! that argument at each depth with the table that classifies a write the caller spells
//! itself ([`ArgPlace`]).
//!
//! | callee finding | read from the binding | lands at | how deep |
//! |---|---|---|---|
//! | any other label, `writes-global` included | nothing | unchanged | - |
//! | `writes-this` at `d` (`Deep` when it names none) | the receiver's place | the place | `d` |
//! | `writes-args`, parameter `i` at `d`, `i` not variadic | each argument bound to `i`: its place at `d` (`Deep` reads the object place) | the place | `a ⊕ d`, `a` the argument's own depth |
//! | `writes-args`, the variadic parameter, `d` = `Whole` | nothing: the array is the callee's own | dropped | - |
//! | `writes-args`, the variadic parameter, below it | every argument bound to it: Local at its path place (and object place, at `Object` or below) | dropped where all are, else the gap, never a finding | - |
//! | `writes-args` naming no parameter, or an unreadable argument list | nothing | the gap | - |
//!
//! An argument the call does not supply binds nothing, so a write to its parameter is
//! dropped. A `Deep` write below a parameter reads the argument's object place: such a
//! write reaches its parameter only below a property of the object the parameter holds,
//! since a path through a by-value parameter and a property of a by-reference one are
//! unplaced where they are written.
//!
//! The depth composition [`compose`], `a ⊕ d`: the argument reaching `a` below its root
//! and the callee writing `d` below the parameter.
//!
//! | `a` \ `d` | `Whole` | `Path` | `Object` | `Deep` |
//! |---|---|---|---|---|
//! | `Whole` | `Whole` | `Path` | `Object` | `Deep` |
//! | `Path` | `Path` | `Path` | `Deep` | `Deep` |
//! | `Object` | `Object` | `Deep` | `Deep` | `Deep` |
//! | `Deep` | `Deep` | `Deep` | `Deep` | `Deep` |
//!
//! What a write is in the caller, by the place it lands at and how deep below it
//! ([`land`]); the receiver's write and an argument's read the same table:
//!
//! | place | `Whole` | `Path` | `Object` | `Deep` |
//! |---|---|---|---|---|
//! | `Local` | dropped | dropped | dropped | dropped |
//! | `Fresh` | dropped | gap | dropped | gap |
//! | `ByRefParam(j)` | `writes-args` `j` `Whole` | `writes-args` `j` `Path` | `writes-args` `j` `Object` | `writes-args` `j` `Deep` |
//! | `ParamObject(j)` | `writes-args` `j` `Object` | `writes-args` `j` `Deep` | `writes-args` `j` `Object` | `writes-args` `j` `Deep` |
//! | `This` | `writes-this` `Object` | `writes-this` `Deep` | `writes-this` `Object` | `writes-this` `Deep` |
//! | `Superglobal` | `writes-global` | `writes-global` | `writes-global` | `writes-global` |
//! | `Static` | `writes-global` | `writes-global` | `writes-global` | `writes-global` |
//! | `Global` | `writes-global` | `writes-global` | `writes-global` | `writes-global` |
//! | `Unplaced` | gap | gap | gap | gap |
//!
//! `Local` is a place the classifier vouches holds nothing a caller sees at the depth it
//! was asked about. `Fresh` is a `new` object: a write that replaces or rearranges one of
//! its slots whole stays in it, since a slot is the object's own unless code that ran on
//! the object bound it, and that code is a callee of this frame whose row carries the
//! binding as a gap (ADR-0108 §4, §6); a write through an offset of it runs its
//! `ArrayAccess` methods, and a write below a slot lands in whatever the constructor
//! stored, which may be the caller's reference or object. A write into the caller's
//! object or `$this` is at least a property written whole (`Object`), and through an
//! offset of it the object's `ArrayAccess` methods, so a `Path` there is `Deep`.
//!
//! A translated finding keeps its origin, line, path and attribution, so a report still
//! names the write (`via sort at line 3`).

use steins_syntax::{ArgPlace, Depth, RefTarget};

use super::{Binding, BoundArg, GapKind};
use crate::purity::{EffectFinding, WriteAt};

/// Whether a finding is one the edge re-places: `writes-this` or `writes-args`.
pub(crate) fn is_frame_write(finding: &EffectFinding) -> bool {
    matches!(finding.label.as_str(), "writes-this" | "writes-args")
}

/// `finding` crossing one call edge bound by `binding`, seen from the caller: each
/// finding it becomes is pushed to `out`, and the gap is returned where some write lands
/// in a place the binding cannot name. A finding that is not a frame write crosses as it
/// is; one that lands only where no caller sees it pushes nothing.
pub(crate) fn judge(
    finding: &EffectFinding,
    binding: &Binding,
    out: &mut Vec<EffectFinding>,
) -> Option<GapKind> {
    match finding.label.as_str() {
        "writes-this" => {
            let depth = finding.write.map_or(Depth::Deep, |w| w.depth);
            settle(finding, land(binding.recv, depth), out)
        }
        "writes-args" => {
            let Some(WriteAt { param: Some(param), depth }) = finding.write else {
                return Some(GapKind::UnplacedWrite);
            };
            let Some(args) = &binding.args else { return Some(GapKind::UnplacedWrite) };
            let bound = args.iter().filter(|arg| arg.param == param);
            if binding.variadic == Some(param) {
                return variadic(bound, depth);
            }
            let mut gap = None;
            for arg in bound {
                let landing = land(at(arg.place, depth), compose(arg.depth, depth));
                gap = gap.or(settle(finding, landing, out));
            }
            gap
        }
        _ => {
            out.push(finding.clone());
            None
        }
    }
}

/// Whether some write of `findings` crossing the edge `binding` binds lands where the
/// binding cannot place it: the strict floor's own gap at that call (ADR-0108).
pub(crate) fn unplaced<'f>(
    findings: impl IntoIterator<Item = &'f EffectFinding>,
    binding: &Binding,
) -> bool {
    let mut scratch = Vec::new();
    findings.into_iter().filter(|f| is_frame_write(f)).any(|f| {
        scratch.clear();
        judge(f, binding, &mut scratch).is_some()
    })
}

/// The depth below the caller's root of a write the callee makes `callee` below a
/// parameter bound to an argument that reaches `arg` below that root (ADR-0108 §2).
pub(crate) const fn compose(arg: Depth, callee: Depth) -> Depth {
    match (arg, callee) {
        (Depth::Whole, depth) | (depth, Depth::Whole) => depth,
        (Depth::Path, Depth::Path) => Depth::Path,
        _ => Depth::Deep,
    }
}

/// What a write landing at a place, at a depth below it, is in the caller ([`land`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Landing {
    /// No caller sees it: no finding.
    Dropped,
    /// A finding with this label, and where it lands in the caller's frame.
    Label(&'static str, Option<WriteAt>),
    /// The place is unknown: the gap `unplaced-write`.
    Gap,
}

/// The module table's second half: a write landing at `target`, `depth` below it.
pub(crate) const fn land(target: RefTarget, depth: Depth) -> Landing {
    // Into an object a caller sees, a write is at least a property written whole, and an
    // offset on the object runs its `ArrayAccess` methods.
    let object = match depth {
        Depth::Whole | Depth::Object => Depth::Object,
        Depth::Path | Depth::Deep => Depth::Deep,
    };
    match target {
        RefTarget::Local => Landing::Dropped,
        RefTarget::Fresh => match depth {
            Depth::Whole | Depth::Object => Landing::Dropped,
            Depth::Path | Depth::Deep => Landing::Gap,
        },
        RefTarget::ByRefParam(j) => {
            Landing::Label("writes-args", Some(WriteAt { param: Some(j), depth }))
        }
        RefTarget::ParamObject(j) => {
            Landing::Label("writes-args", Some(WriteAt { param: Some(j), depth: object }))
        }
        RefTarget::This => {
            Landing::Label("writes-this", Some(WriteAt { param: None, depth: object }))
        }
        RefTarget::Superglobal | RefTarget::Static | RefTarget::Global => {
            Landing::Label("writes-global", None)
        }
        RefTarget::Unplaced => Landing::Gap,
    }
}

/// A write to the callee's variadic parameter (ADR-0108 §2): the array is the callee's own,
/// so a write of it whole writes no argument; a write below it reaches the argument at an
/// index the finding does not carry, so it is dropped only where every argument bound to
/// the parameter is Local where it could land, and is otherwise the gap, never a finding.
fn variadic<'a>(mut bound: impl Iterator<Item = &'a BoundArg>, depth: Depth) -> Option<GapKind> {
    if depth == Depth::Whole {
        return None;
    }
    let local = |arg: &BoundArg| {
        arg.place.path == RefTarget::Local
            && (depth < Depth::Object || arg.place.object == RefTarget::Local)
    };
    (!bound.all(local)).then_some(GapKind::UnplacedWrite)
}

/// The place an argument's write lands at `depth` below the parameter it binds; `Deep`
/// reads the object place (the module doc says why).
const fn at(place: ArgPlace, depth: Depth) -> RefTarget {
    match depth {
        Depth::Whole => place.whole,
        Depth::Path => place.path,
        Depth::Object | Depth::Deep => place.object,
    }
}

/// `finding` as `landing` makes it in the caller: pushed under its new label, nothing, or
/// the gap.
fn settle(
    finding: &EffectFinding,
    landing: Landing,
    out: &mut Vec<EffectFinding>,
) -> Option<GapKind> {
    match landing {
        Landing::Dropped => None,
        Landing::Label(label, write) => {
            out.push(finding.placed(label, write));
            None
        }
        Landing::Gap => Some(GapKind::UnplacedWrite),
    }
}
