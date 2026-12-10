//! The call-edge judgement (ADR-0108, issue #1276): a callee's write, seen from the caller.
//!
//! A write finding names a location relative to the frame that owns it: that frame's
//! `$this` (`writes-this`), its parameter `i` at a depth (`writes-args` with a
//! [`ParamWrite`]), or global state (`writes-global`). Crossing a call edge, the first two
//! are re-placed in the calling frame by the edge's [`Binding`]: PHP binds a by-reference
//! parameter to the argument's lvalue and a by-value parameter to the same object handle,
//! so "the callee writes its parameter `i` at depth `d`" is "the caller writes its argument
//! `i` at depth `d`", and the call site classified that argument at each depth with the
//! table that classifies a write the caller spells itself ([`ArgPlace`]).
//!
//! | callee finding | read from the binding | in the caller |
//! |---|---|---|
//! | any other label, `writes-global` included | nothing | unchanged |
//! | `writes-args`, parameter `i` at depth `d` | every argument bound to `i`, at its place for `d` | by the place, below; nothing if the call supplies no argument for `i` |
//! | `writes-this` | the receiver's place | by the place, below |
//! | `writes-args` naming no parameter | nothing | the gap |
//!
//! | place | in the caller |
//! |---|---|
//! | `Local` | dropped: the frame's own slot, a temporary, a `new` |
//! | `ByRefParam(j)` | `writes-args`, `j`, at the deeper of `d` and the argument's own depth |
//! | `ParamObject(j)` | `writes-args`, `j`, at object depth |
//! | `This` | `writes-this` |
//! | `Superglobal`, `Static`, `Global` | `writes-global` |
//! | `Unplaced`, an unreadable argument list | the gap `unplaced-write` |
//!
//! A translated finding keeps its origin, line, path and attribution, so a report still
//! names the write (`via sort at line 3`). The places are [`super::engine::by_ref_label`]'s
//! table, the one a builtin's by-reference argument is read with, so a write is labelled
//! the same whether the caller spells it or a callee does.
//!
//! Every argument bound to a variadic parameter is judged, not one: a write through the
//! variadic array at a path writes one of them, and the path place of an argument is at
//! least as conservative as its whole one, so reading each at the callee's depth covers
//! whichever is written.

use steins_syntax::{ArgPlace, Depth, RefTarget};

use super::engine::by_ref_label;
use super::{Binding, GapKind};
use crate::purity::{EffectFinding, ParamWrite};

/// Whether a finding is one the edge re-places: `writes-this` or `writes-args`.
pub(crate) fn is_frame_write(finding: &EffectFinding) -> bool {
    matches!(finding.label.as_str(), "writes-this" | "writes-args")
}

/// `finding` crossing one call edge bound by `binding`, seen from the caller: each
/// finding it becomes is pushed to `out`, and the gap is returned where some write lands
/// in a place the binding cannot name. A finding that is not a frame write crosses as it
/// is; one that lands only in the caller's own frame pushes nothing.
pub(crate) fn judge(
    finding: &EffectFinding,
    binding: &Binding,
    out: &mut Vec<EffectFinding>,
) -> Option<GapKind> {
    match finding.label.as_str() {
        "writes-this" => place(finding, binding.recv, Depth::Object, out),
        "writes-args" => {
            let Some(ParamWrite { param, depth }) = finding.write else {
                return Some(GapKind::UnplacedWrite);
            };
            let Some(args) = &binding.args else { return Some(GapKind::UnplacedWrite) };
            let mut gap = None;
            for arg in args.iter().filter(|arg| arg.param == param) {
                let target = at(arg.place, depth);
                gap = gap.or(place(finding, target, depth.max(arg.depth), out));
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

/// The place an argument's write lands at `depth` below the parameter it binds.
const fn at(place: ArgPlace, depth: Depth) -> RefTarget {
    match depth {
        Depth::Whole => place.whole,
        Depth::Path => place.path,
        Depth::Object => place.object,
    }
}

/// `finding` re-placed at `target`, the write reaching `depth` below a by-reference
/// parameter it lands in: pushed when the place names caller-visible state, nothing when
/// it is the caller's own, the gap when it is unplaced.
fn place(
    finding: &EffectFinding,
    target: RefTarget,
    depth: Depth,
    out: &mut Vec<EffectFinding>,
) -> Option<GapKind> {
    let (label, param) = match by_ref_label(target) {
        Ok(Some(labelled)) => labelled,
        Ok(None) => return None,
        Err(gap) => return Some(gap),
    };
    let depth = if matches!(target, RefTarget::ParamObject(_)) { Depth::Object } else { depth };
    let write = param.map(|param| ParamWrite { param, depth });
    out.push(finding.placed(label, write));
    None
}
