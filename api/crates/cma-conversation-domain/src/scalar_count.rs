//! Bounded length of public text in Unicode scalars.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scalar_count_spec.rs");

// Rule — Count the Unicode scalars of a text and stop at the supplied bound.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures bounded_scalar_count_rule(text, limit, count)))]
pub fn bounded_scalar_count(text: &str, limit: usize) -> usize {
    let mut characters = text.chars();
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            count <= limit,
            count + characters.remaining().len() == text@.len(),
        ensures
            count == if text@.len() <= limit { text@.len() as int } else { limit as int },
        decreases limit - count,
    ))]
    while count < limit {
        if characters.next().is_none() {
            break;
        }
        count += 1;
    }
    count
}
