//! The fold's target gate (issue #1158): a fold answers by the **runtime's** minor, so
//! a call whose answer moved between minors cannot stand for a declared target that
//! lies wholly on the other side of the move — after `numeric_answer_moved_at_8_0`,
//! the same decision made for `is_numeric` in `cond.rs`.
//!
//! The mover is the trim family, measured across 8.5 to 8.6 (15,446 calls of every
//! name the fold may evaluate, compared on 8.5.10 and 8.6.0): `trim`, `ltrim`,
//! `rtrim` and `chop` strip `\f` under the default mask from 8.6 on and keep it
//! before, so the answer moves only when a `\f` sits in a trimmed position
//! (`rtrim("x\f")`; not `trim("a\fb")`, not any call with an explicit mask).
//!
//! The gate acts in one case only: a **readable** declared target that lies **wholly
//! on the other side** of [`MOVER_STEP`] from a **known** runtime minor. Then the
//! trim is asked again with the mask the target's side defaults to, spelled out
//! (`trim("\fx", " \t\n\r\0\x0b\f")`), so the engine's answer is the target's. Every
//! other case folds as asked:
//!
//! * no target, an unreadable declaration (`"<8.6"` has no floor), or no runtime minor
//!   to compare: nothing says the runtime is not a version the project runs on;
//! * a target that **straddles** the step (`>=8.4`, `^8.5`): the runtime is a version
//!   the project admits, so its answer is one the project can see. Declining here would
//!   make both arms of a `PHP_VERSION_ID`-guarded pair live and report a branch that
//!   runs on no version, so a straddling range is left to the version-guard folding;
//! * a target on the runtime's own side;
//! * a layout whose governing roots do not all declare a readable target on one side
//!   of the step (`ProjectLayout::php_targets_agree_across`): the layout speaks with the
//!   outermost root's declaration, which would be applied to a sibling project's files
//!   that declare the other side.
//!
//! A decline alone would not silence anything: a branch under an undecided guard is
//! live, so the gate folds the target's answer rather than declining.
//!
//! **Left out on purpose.** `array_filter` with an invalid `$mode` also moved (a
//! `ValueError` from 8.6 on, a value before). It stays on the base behaviour: declining
//! it adds a finding the base does not report. A throw that is certain on the target
//! should end the path, which is a separate follow-up, not this gate's job.
//!
//! **What was not measured.** The 8.4 step: no 8.4 engine was at hand. A target below
//! 8.5 gets the 8.5 mask on the strength of the documented default (the mask has been
//! the six bytes of `MASK_BEFORE_STEP` since PHP 4), and no other mover at 8.4 is
//! assumed or ruled out.

use steins_domain::PhpStr;
use steins_syntax::ArgValue;

use crate::fold_args::DeclaredPhp;

/// The first minor at which the trim family changed its answer.
pub(crate) const MOVER_STEP: (u16, u16) = (8, 6);

/// The default trim mask before [`MOVER_STEP`]: space, `\t`, `\n`, `\r`, NUL, `\v`.
const MASK_BEFORE_STEP: &[u8] = b" \t\n\r\0\x0b";

/// The arguments to ask the engine instead of `args`, when `args` is a call to
/// the trim family that [`answer_moved_at_step`] flagged and the declared target
/// lies wholly on the other side of [`MOVER_STEP`] from the known `runtime`; `None`
/// folds `args` as asked.
pub(crate) fn target_answer_args(
    args: &[ArgValue],
    runtime: Option<(u16, u16)>,
    declared: DeclaredPhp<'_>,
) -> Option<Vec<ArgValue>> {
    let DeclaredPhp::Read(t) = declared else { return None };
    let target_from_step = if t.ceiling.is_some_and(|c| c < MOVER_STEP) {
        false
    } else if t.floor >= MOVER_STEP {
        true
    } else {
        return None;
    };
    if (runtime? >= MOVER_STEP) == target_from_step {
        return None;
    }
    let mut mask = MASK_BEFORE_STEP.to_vec();
    if target_from_step {
        mask.push(0x0c);
    }
    let mut asked = args.to_vec();
    asked.push(ArgValue::Str(PhpStr::from_vec(mask)));
    Some(asked)
}

/// Whether `name(args)` is a trim whose default-mask answer differs between a minor
/// before [`MOVER_STEP`] and one from it on: a `\f` in a trimmed position, no explicit
/// mask. (A non-literal argument cannot fold at all, so it is no mover here.)
pub(crate) fn answer_moved_at_step(name: &str, args: &[ArgValue]) -> bool {
    let is = |n: &str| name.eq_ignore_ascii_case(n);
    if !(is("trim") || is("ltrim") || is("rtrim") || is("chop")) || args.len() != 1 {
        return false;
    }
    let (left, right) = (!is("rtrim") && !is("chop"), !is("ltrim"));
    let ArgValue::Str(s) = &args[0] else { return false };
    let bytes = s.as_bytes();
    kept(bytes, left, right, false) != kept(bytes, left, right, true)
}

/// What a default-mask trim keeps of `bytes`, with `\f` in the mask (`form_feed`,
/// from [`MOVER_STEP`] on) or out of it.
fn kept(bytes: &[u8], left: bool, right: bool, form_feed: bool) -> &[u8] {
    let strips = |b: &u8| MASK_BEFORE_STEP.contains(b) || (form_feed && *b == 0x0c);
    let mut kept = bytes;
    if left {
        kept = &kept[kept.iter().take_while(|b| strips(b)).count()..];
    }
    if right {
        kept = &kept[..kept.len() - kept.iter().rev().take_while(|b| strips(b)).count()];
    }
    kept
}

#[cfg(test)]
mod tests {
    use steins_db::{PhpTarget, PhpTargetSource};
    use steins_syntax::ArgValue;

    use super::*;

    fn s(v: &str) -> ArgValue {
        ArgValue::Str(v.into())
    }

    fn moved(name: &str, args: &[ArgValue]) -> bool {
        answer_moved_at_step(name, args)
    }

    #[test]
    fn a_form_feed_in_a_trimmed_position_moves_the_trim_family() {
        assert!(moved("rtrim", &[s("x\x0c")]));
        assert!(moved("chop", &[s("x \x0c")]));
        assert!(moved("ltrim", &[s("\x0cx")]));
        assert!(moved("trim", &[s("\x0c\x0cx")]));
        assert!(moved("TRIM", &[s("\x0c")]));
        assert!(moved("trim", &[s(" \x0c ")]));
    }

    #[test]
    fn a_trim_with_no_form_feed_in_a_trimmed_position_keeps_its_answer() {
        assert!(!moved("trim", &[s("a\x0cb")]));
        assert!(!moved("rtrim", &[s("x ")]));
        assert!(!moved("rtrim", &[s("\x0cx")]), "the leading side is not rtrim's");
        assert!(!moved("ltrim", &[s("x\x0c")]), "the trailing side is not ltrim's");
        assert!(!moved("trim", &[s("")]));
        assert!(!moved("trim", &[ArgValue::Int(7)]));
    }

    #[test]
    fn an_explicit_mask_and_other_names_keep_their_answer() {
        assert!(!moved("trim", &[s("\x0cx"), s(" ")]));
        assert!(!moved("rtrim", &[s("x\x0c"), s("\x0c")]));
        assert!(!moved("trim", &[s("x"), ArgValue::Var("m".to_owned())]));
        assert!(!moved("strlen", &[s("\x0c")]));
        let a = ArgValue::Array(vec![]);
        assert!(!moved("array_filter", &[a, ArgValue::Null, ArgValue::Int(5)]), "left out");
    }

    fn target(floor: (u16, u16), ceiling: Option<(u16, u16)>) -> PhpTarget {
        PhpTarget { floor, ceiling, source: PhpTargetSource::Require, raw: String::new() }
    }

    fn masked(from_step: bool) -> Option<Vec<ArgValue>> {
        let mut mask = MASK_BEFORE_STEP.to_vec();
        if from_step {
            mask.push(0x0c);
        }
        Some(vec![s("\x0cx"), ArgValue::Str(PhpStr::from_vec(mask))])
    }

    fn plan(runtime: Option<(u16, u16)>, declared: DeclaredPhp<'_>) -> Option<Vec<ArgValue>> {
        target_answer_args(&[s("\x0cx")], runtime, declared)
    }

    #[test]
    fn the_gate_acts_only_on_a_readable_target_wholly_across_the_step_from_a_known_runtime() {
        let (e84, e85) = (target((8, 4), Some((8, 4))), target((8, 5), Some((8, 5))));
        let (e86, from86) = (target((8, 6), Some((8, 6))), target((8, 6), None));
        let read = DeclaredPhp::Read;
        assert_eq!(plan(Some((8, 6)), read(&e85)), masked(false), "runtime 8.6, target 8.5");
        assert_eq!(plan(Some((8, 6)), read(&e84)), masked(false), "runtime 8.6, target 8.4");
        assert_eq!(plan(Some((8, 5)), read(&e86)), masked(true), "runtime 8.5, target 8.6");
        assert_eq!(plan(Some((8, 5)), read(&from86)), masked(true), "`>=8.6`");
        assert_eq!(plan(Some((8, 7)), read(&e85)), masked(false), "runtime past the step");
        assert_eq!(plan(Some((8, 6)), read(&e86)), None, "the target is the runtime");
        assert_eq!(plan(Some((8, 5)), read(&e85)), None);
        assert_eq!(plan(Some((8, 7)), read(&from86)), None);
    }

    #[test]
    fn a_straddling_target_an_unreadable_declaration_or_no_runtime_folds_as_asked() {
        let (caret85, ge84) = (target((8, 5), Some((8, u16::MAX))), target((8, 4), None));
        let e85 = target((8, 5), Some((8, 5)));
        for runtime in [(8, 5), (8, 6)] {
            assert_eq!(plan(Some(runtime), DeclaredPhp::Read(&caret85)), None);
            assert_eq!(plan(Some(runtime), DeclaredPhp::Read(&ge84)), None);
            assert_eq!(plan(Some(runtime), DeclaredPhp::Unreadable), None);
            assert_eq!(plan(Some(runtime), DeclaredPhp::Undeclared), None);
        }
        assert_eq!(plan(None, DeclaredPhp::Read(&e85)), None, "no runtime minor to compare");
    }
}
