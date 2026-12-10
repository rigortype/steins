//! The call-edge tables of [`super::edge`] (ADR-0108 §2), one test per cell: the depth
//! composition `a ⊕ d`, and what a write is in the caller by the place it lands at and
//! how deep below it.

use steins_syntax::{Depth, RefTarget};

use super::edge::{Landing, compose, land};
use crate::purity::WriteAt;

use Depth::{Deep, Object, Path, Whole};

#[test]
fn the_depth_composition_table() {
    // Rows: the argument's own depth `a`; columns: the callee's depth `d`.
    let table = [
        (Whole, [Whole, Path, Object, Deep]),
        (Path, [Path, Path, Deep, Deep]),
        (Object, [Object, Deep, Deep, Deep]),
        (Deep, [Deep, Deep, Deep, Deep]),
    ];
    for (a, row) in table {
        for (d, expected) in [Whole, Path, Object, Deep].into_iter().zip(row) {
            assert_eq!(compose(a, d), expected, "{a:?} ⊕ {d:?}");
        }
    }
}

const fn args(param: u16, depth: Depth) -> Landing {
    Landing::Label("writes-args", Some(WriteAt { param: Some(param), depth }))
}

const fn this(depth: Depth) -> Landing {
    Landing::Label("writes-this", Some(WriteAt { param: None, depth }))
}

const GLOBAL: Landing = Landing::Label("writes-global", None);

/// One `#[test]` per cell of the place table.
macro_rules! cells {
    ($($name:ident: $target:expr, $depth:expr => $expected:expr;)*) => {
        $(
            #[test]
            fn $name() {
                assert_eq!(land($target, $depth), $expected);
            }
        )*
    };
}

cells! {
    local_whole: RefTarget::Local, Whole => Landing::Dropped;
    local_path: RefTarget::Local, Path => Landing::Dropped;
    local_object: RefTarget::Local, Object => Landing::Dropped;
    local_deep: RefTarget::Local, Deep => Landing::Dropped;

    fresh_whole: RefTarget::Fresh, Whole => Landing::Dropped;
    fresh_path: RefTarget::Fresh, Path => Landing::Gap;
    fresh_object: RefTarget::Fresh, Object => Landing::Dropped;
    fresh_deep: RefTarget::Fresh, Deep => Landing::Gap;

    by_ref_param_whole: RefTarget::ByRefParam(2), Whole => args(2, Whole);
    by_ref_param_path: RefTarget::ByRefParam(2), Path => args(2, Path);
    by_ref_param_object: RefTarget::ByRefParam(2), Object => args(2, Object);
    by_ref_param_deep: RefTarget::ByRefParam(2), Deep => args(2, Deep);

    param_object_whole: RefTarget::ParamObject(1), Whole => args(1, Object);
    param_object_path: RefTarget::ParamObject(1), Path => args(1, Deep);
    param_object_object: RefTarget::ParamObject(1), Object => args(1, Object);
    param_object_deep: RefTarget::ParamObject(1), Deep => args(1, Deep);

    this_whole: RefTarget::This, Whole => this(Object);
    this_path: RefTarget::This, Path => this(Deep);
    this_object: RefTarget::This, Object => this(Object);
    this_deep: RefTarget::This, Deep => this(Deep);

    superglobal_whole: RefTarget::Superglobal, Whole => GLOBAL;
    superglobal_path: RefTarget::Superglobal, Path => GLOBAL;
    superglobal_object: RefTarget::Superglobal, Object => GLOBAL;
    superglobal_deep: RefTarget::Superglobal, Deep => GLOBAL;

    static_whole: RefTarget::Static, Whole => GLOBAL;
    static_path: RefTarget::Static, Path => GLOBAL;
    static_object: RefTarget::Static, Object => GLOBAL;
    static_deep: RefTarget::Static, Deep => GLOBAL;

    global_whole: RefTarget::Global, Whole => GLOBAL;
    global_path: RefTarget::Global, Path => GLOBAL;
    global_object: RefTarget::Global, Object => GLOBAL;
    global_deep: RefTarget::Global, Deep => GLOBAL;

    unplaced_whole: RefTarget::Unplaced, Whole => Landing::Gap;
    unplaced_path: RefTarget::Unplaced, Path => Landing::Gap;
    unplaced_object: RefTarget::Unplaced, Object => Landing::Gap;
    unplaced_deep: RefTarget::Unplaced, Deep => Landing::Gap;
}
