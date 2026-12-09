//! Partial applications as closure values (PHP 8.6, issue #1154).
//!
//! The vocabulary is in the tree ([`steins_syntax::ClosureRef::Partial`]); nothing here
//! reads it yet. [`build_partial_val`] is the seam [`crate::heap::build_closure_val`]
//! delegates a partial application to, so the slices that give one a value land here.
//!
//! The stub is unreachable today: `bind_value` in `assign.rs` filters
//! [`ClosureRef::Partial`] out before it calls `build_closure_val`, so a variable bound to one
//! stays as unbound as it was when the value lowered to `Other`. The slice that gives a
//! partial application a value (A2) must remove that check.

use std::collections::HashMap;

use steins_syntax::ClosureRef;

use crate::cx::Cx;
use crate::env::{ClosureVal, Known};

/// The [`ClosureVal`] a partial application binds at its creation site. Declines: no
/// partial application is a closure value yet, so a variable bound to one holds no fact.
pub(crate) fn build_partial_val(
    _cx: &Cx,
    _cref: &ClosureRef,
    _line: u32,
    _env: &HashMap<String, Known>,
) -> Option<ClosureVal> {
    None
}
