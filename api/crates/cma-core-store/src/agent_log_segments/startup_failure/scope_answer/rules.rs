//! Which answers wait for a look at the operation, and what the look decides.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The answer of a rule that looks at stored facts only.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeAnswer<T> {
    /// The operation is not asked for.
    Final(T),
    /// Both answers are ready. Only whether the operation is still current is missing.
    IfCurrent { current: T, lapsed: T },
}

/// The look decides between the two prepared answers and changes neither.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_scope_choice_rule(current, lapsed, is_current, answer),
))]
pub fn chosen<T>(current: T, lapsed: T, is_current: bool) -> T {
    if is_current {
        current
    } else {
        lapsed
    }
}
