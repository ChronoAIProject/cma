//! Strict ordering of observed Sandbox child identifiers across pages.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lineage_cursor_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_lineage_cursor_rule(previous, current, valid)))]
pub fn recovery_lineage_cursor_advances(previous: Option<&[u8]>, current: &[u8]) -> bool {
    let Some(prior) = previous else {
        return true;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant previous == Some(prior), index <= prior.len(), index <= current.len(),
            forall |i: int| 0 <= i < index ==> prior@[i] == current@[i],
        decreases prior.len() - index,
    ))]
    while index < prior.len() && index < current.len() {
        if prior[index] != current[index] {
            let advances = prior[index] < current[index];
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                lexicographic_pivot(prior@, current@, index as int);
                assert(lexicographically_before(prior@, current@) == advances);
                assert(recovery_lineage_cursor_rule(previous, current, advances));
            }
            return advances;
        }
        index += 1;
    }
    prior.len() < current.len()
}
