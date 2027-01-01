//! Exact linear message admission for a single conversation predecessor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The complete message metadata must fit the pair bound and both scalar limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linear_metadata_rule(pairs, result)))]
pub fn linear_metadata(pairs: &[(usize, usize)]) -> bool {
    if pairs.len() > 16 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pairs.len() <= 16,
            forall|i: int| 0 <= i < index ==> (#[trigger] pairs@[i]).0 <= 64 && pairs@[i].1 <= 512,
        decreases pairs.len() - index
    ))]
    while index < pairs.len() {
        let (key, value) = pairs[index];
        if key > 64 || value > 512 {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A new turn is anchored to exactly the requested predecessor, including the first turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linear_predecessor_rule(latest, previous, result)))]
pub fn linear_predecessor(latest: Option<u64>, previous: Option<u64>) -> bool {
    match (latest, previous) {
        (Some(latest), Some(previous)) => latest == previous,
        (None, None) => true,
        _ => false,
    }
}
