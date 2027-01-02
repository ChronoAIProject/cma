//! Exact selection from the complete decoded observation query.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_query_policy_spec.rs");

// Rule — Select the sole exact decoded key over the complete observation query.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures observation_unique_query_index_rule(keys@, requested, selected)))]
pub fn observation_unique_query_index(keys: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    let mut selected = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            observation_unique_query_prefix(keys@, index as int, requested, selected),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if keys[index] == requested {
            if let Some(_earlier) = selected {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(keys@[_earlier as int]@ == requested@);
                    assert(keys@[index as int]@ == requested@);
                    assert(!observation_unique_query_prefix(keys@, keys@.len() as int, requested, Some(_earlier))) by {
                        assert(0 <= index < keys@.len());
                    };
                    assert(!observation_single_query_match(keys@, keys@.len() as int, requested));
                }
                return None;
            }
            selected = Some(index);
        }
        index += 1;
    }
    selected
}
