//! Calls that pass fewer arguments than their callee requires (issue #1174). PHP throws an
//! `ArgumentCountError` before the body runs, so such a call returns nothing, and a finding
//! made from what its body returns names an error the program never reaches.
//!
//! [`descend`] notes such a call and walks it as it always did. What reads the note is what
//! issue #1174 added; the lanes that read these calls before it stay as they were.
//!
//! | The inner call | PHP | A value it returns |
//! | --- | --- | --- |
//! | passes fewer than the required, by position or by a spread of a literal array | throws | no object at a parameter, nothing at a method's parameter from a function call, no summary of a walk that binds nothing |
//! | passes the required, or more, or its callee is variadic past them | runs | as the body returns it |
//! | names an argument, or spreads an unknown array | either | none, as before |
//!
//! The note covers the calls the walk of a body makes too, on any of its paths: the object
//! `mk()` hands on from a short call, or returns after one, is no more reached.
//!
//! [`descend`]: super::descend

use std::cell::Cell;

use steins_syntax::Param;

use crate::arity::required_param_count;

thread_local! {
    /// Whether a short call was made since the innermost [`watched`] began.
    static SHORT: Cell<bool> = const { Cell::new(false) };
}

/// Note a call of `args` arguments to a callee that declares `params`, if it is short.
pub(super) fn note(params: &[Param], args: usize) {
    if args < required_param_count(params) {
        note_short();
    }
}

/// Note that an answer now replayed was made with a short call.
pub(super) fn note_short() {
    SHORT.set(true);
}

/// Run `read` and say whether it made a short call. One it made counts for what encloses
/// it as well.
pub(crate) fn watched<R>(read: impl FnOnce() -> R) -> (R, bool) {
    /// Gives the enclosing watch its note back on drop, a panic's unwind included.
    struct Outer(bool);
    impl Drop for Outer {
        fn drop(&mut self) {
            SHORT.set(self.0 || SHORT.get());
        }
    }
    let _outer = Outer(SHORT.replace(false));
    let answer = read();
    (answer, SHORT.get())
}
