//! Assign the durable shard buckets to an ordered member list.

use crate::shard_lifecycle::shard_jump_step;

const _: () = assert!(cma_types::SHARD_BUCKET_COUNT as usize == BUCKETS);

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("assignment_spec.rs");

/// The number of durable shard buckets, independent of the member count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BUCKETS: usize = 1024;

/// Rule — Walk the jump recurrence of Lamping and Veach to the last slot below the member count. No members own nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_slot_result(bucket, member_count, result)))]
pub fn shard_slot(bucket: u16, member_count: usize) -> Option<usize> {
    if member_count == 0 || member_count > u32::MAX as usize {
        return None;
    }
    let mut key = bucket as u64;
    let mut slot = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            slot < member_count <= u32::MAX,
            jump_walk(key as int, slot as int, member_count as int)
                == jump_walk(bucket as int, 0, member_count as int),
        decreases member_count - slot,
    ))]
    loop {
        let (updated, jump) = shard_jump_step(key, slot as u64);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            jump_step_agrees(key, slot as u64, (updated, jump));
        }
        if jump >= member_count as u64 {
            return Some(slot);
        }
        key = updated;
        slot = jump as usize;
    }
}

/// Rule — Give every bucket its slot and list the buckets of the local rank in ascending order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_assignments_result(member_count, local_rank, result.0, result.1@)))]
pub fn shard_assignments(
    member_count: usize,
    local_rank: Option<usize>,
) -> (Option<[usize; BUCKETS]>, Vec<u16>) {
    let mut table = [0; BUCKETS];
    let mut assigned: Vec<u16> = Vec::new();
    let mut bucket: u16 = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bucket <= BUCKETS,
            table@.len() == BUCKETS,
            bucket > 0 ==> 0 < member_count <= u32::MAX,
            forall |i: int| 0 <= i < bucket ==> (#[trigger] table@[i]) < member_count
                && table@[i] == jump_walk(i, 0, member_count as int),
            local_buckets(table@, bucket as int, local_rank, assigned@),
        decreases BUCKETS - bucket,
    ))]
    while (bucket as usize) < BUCKETS {
        let Some(slot) = shard_slot(bucket, member_count) else {
            return (None, Vec::new());
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            local_buckets_extend(table@, bucket, slot, local_rank, assigned@);
        }
        table[bucket as usize] = slot;
        if let Some(rank) = local_rank {
            if rank == slot {
                assigned.push(bucket);
            }
        }
        bucket += 1;
    }
    (Some(table), assigned)
}
