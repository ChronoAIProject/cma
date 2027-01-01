#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("order_spec.rs");

// Rule — Compare the exact Agent bytes in the neighboring validated snapshot identities.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures snapshot_agent_order_rule(previous@, next@, ordered)))]
pub fn snapshot_agent_before(previous: &[u8], next: &[u8]) -> bool {
    let common = previous.len().min(next.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            common <= previous.len(),
            common <= next.len(),
            common == previous.len() || common == next.len(),
            index <= common,
            forall |i: int| 0 <= i < index ==> #[trigger] previous@[i] == next@[i],
        decreases common - index,
    ))]
    while index < common {
        let past = previous[index];
        let current = next[index];
        if past != current {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let previous = previous@;
                let next = next@;
                let index = index as int;
                let common = if previous.len() <= next.len() { previous.len() } else { next.len() };
                if previous[index] < next[index] {
                    assert(exists |i: int| 0 <= i < common && #[trigger] previous[i] < next[i]
                        && forall |j: int| 0 <= j < i ==> #[trigger] previous[j] == next[j]) by {
                        assert(0 <= index < common);
                        assert(previous[index] < next[index]);
                    };
                } else {
                    assert forall |i: int| 0 <= i < common && #[trigger] previous[i] < next[i]
                        implies !(forall |j: int| 0 <= j < i ==> #[trigger] previous[j] == next[j]) by {
                        assert(i > index);
                        assert(previous[index] != next[index]);
                    }
                    assert(!(forall |j: int| 0 <= j < common ==> #[trigger] previous[j] == next[j]));
                }
            }
            return past < current;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(snapshot_agent_order_rule(previous@, next@, previous@.len() < next@.len()));
    }
    previous.len() < next.len()
}
