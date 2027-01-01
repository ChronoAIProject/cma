use cma_sandbox_adapter::snapshot_agent_before;
use vstd::prelude::*;

verus! {

pub fn check_snapshot_agent_order(
    previous: &[u8], next: &[u8], first_difference: usize,
    short: &[u8], long: &[u8],
)
    requires
        first_difference < previous.len(),
        first_difference < next.len(),
        previous@[first_difference as int] != next@[first_difference as int],
        forall |i: int| 0 <= i < first_difference ==> #[trigger] previous@[i] == next@[i],
        short@ == seq![97u8],
        long@ == seq![97u8, 45u8],
{
    let ordered = snapshot_agent_before(previous, next);
    assert(ordered == (previous@[first_difference as int] < next@[first_difference as int])) by { // checks snapshot_agent_order_rule with snapshot_order::check_snapshot_agent_order in snapshot_export::snapshot_export_conversation_authority_is_bounded_and_ordered
        if ordered {
            let difference = choose |i: int| 0 <= i < previous@.len()
                && i < next@.len() && #[trigger] previous@[i] < next@[i]
                && forall |j: int| 0 <= j < i ==> #[trigger] previous@[j] == next@[j];
            assert(difference == first_difference);
        } else if previous@[first_difference as int] < next@[first_difference as int] {
            assert(exists |i: int| 0 <= i < previous@.len()
                && i < next@.len() && #[trigger] previous@[i] < next@[i]
                && forall |j: int| 0 <= j < i ==> #[trigger] previous@[j] == next@[j]) by {
                assert(previous@[first_difference as int] < next@[first_difference as int]);
            };
        }
    }
    let prefix = snapshot_agent_before(short, long);
    let reversed = snapshot_agent_before(long, short);
    let duplicate = snapshot_agent_before(short, short);
    assert(prefix && !reversed && !duplicate);
}

}
