use cma_operation_runner::shard_router::assignment::{
    jump_advances, jump_key, jump_next, jump_walk, shard_assignments, shard_slot, BUCKETS,
};
use vstd::prelude::*;

verus! {

pub fn check_shard_slot(bucket: u16, member_count: usize) {
    let nobody = shard_slot(bucket, 0);
    let alone = shard_slot(bucket, 1);
    assert(nobody.is_none() && alone == Some(0usize)); // checks shard_slot_result with check_shard_slot in shard_lifecycle::a_slot_stays_below_the_member_count
    if let Some(slot) = shard_slot(bucket, member_count) {
        assert(slot < member_count);
    }
}

/// A walk below one more member ends at the same slot or at the new one.
pub proof fn one_more_member_moves_buckets_only_to_it(key: int, slot: int, count: int)
    requires 0 <= key, 0 <= slot < count,
    ensures ({
        let grown = jump_walk(key, slot, count + 1);
        grown == jump_walk(key, slot, count) || grown == count
    }),
    decreases count - slot,
{
    reveal_with_fuel(jump_walk, 2);
    let next = jump_next(key, slot);
    jump_advances(key, slot);
    if next < count {
        one_more_member_moves_buckets_only_to_it(jump_key(key), next, count);
    } else if next == count {
        jump_advances(jump_key(key), next);
    }
}

pub fn check_shard_assignments(bucket: u16)
    requires bucket < BUCKETS,
{
    let (nobody, nothing) = shard_assignments(0, Some(0));
    let (single, all) = shard_assignments(1, Some(0));
    let (peer, none) = shard_assignments(1, None);
    assert(nobody.is_none() && nothing@.len() == 0 && peer.is_some());
    assert(single matches Some(table) && table@[bucket as int] == 0);
    assert(all@.contains(bucket) && none@.len() == 0) by { // checks shard_assignments_result with check_shard_assignments in shard_lifecycle::every_bucket_has_one_owner_and_a_rank_lists_its_own
        if none@.len() > 0 {
            assert(none@[0] < BUCKETS);
        }
    }
}

}
