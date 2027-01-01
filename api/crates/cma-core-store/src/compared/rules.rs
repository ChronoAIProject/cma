//! Keep both compared values in the decision when the proof cannot read their type.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The value that was read, the one that is expected, and the comparison of their type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Compared<'a, L, R, F> {
    pub actual: &'a L,
    pub expected: &'a R,
    pub equal: F,
}

// Rule — The answer is the one of the comparison on exactly these two values.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires one_answer(values),
    ensures compared_values_rule(values, same),
))]
pub fn same_values<'a, L, R, F: Fn(&'a L, &'a R) -> bool>(values: Compared<'a, L, R, F>) -> bool {
    let Compared {
        actual,
        expected,
        equal,
    } = values;
    equal(actual, expected)
}
