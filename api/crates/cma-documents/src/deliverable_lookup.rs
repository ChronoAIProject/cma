//! Select the earliest reference matching the requested deliverable ID.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_lookup_spec.rs");

/// Select the first successful equality observation in retained answer order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|index: usize| index < length ==> #[trigger] matches.requires((index,)),
    ensures deliverable_lookup_result(length, matches, result)
))]
pub fn first_matching_reference<F: Fn(usize) -> bool>(length: usize, matches: F) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length,
            forall|candidate: usize| candidate < length ==> #[trigger] matches.requires((candidate,)),
            forall|prior: usize| prior < index ==> #[trigger] matches.ensures((prior,), false),
        decreases length - index
    ))]
    while index < length {
        if matches(index) {
            return Some(index);
        }
        index += 1;
    }
    None
}
