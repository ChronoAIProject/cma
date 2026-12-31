verus! {

/// The next key of the 64-bit linear congruential generator.
#[verifier::opaque]
pub open spec fn jump_key(key: int) -> int {
    (2_862_933_555_777_941_757 * key + 1) % 18_446_744_073_709_551_616
}

/// The next slot after `slot`: (slot + 1) * 2^31 / (1 + the upper 31 bits of the next key).
#[verifier::opaque]
pub open spec fn jump_next(key: int, slot: int) -> int {
    (2_147_483_648 * (1 + slot)) / (1 + jump_key(key) / 8_589_934_592)
}

/// The last slot below `count` that the recurrence reaches from `slot`.
pub open spec fn jump_walk(key: int, slot: int, count: int) -> int
    decreases count - slot,
{
    let next = jump_next(key, slot);
    if next <= slot || next >= count { slot } else { jump_walk(jump_key(key), next, count) }
}

/// Every jump goes to a later slot, so the walk ends.
pub proof fn jump_advances(key: int, slot: int)
    requires 0 <= key, 0 <= slot,
    ensures jump_key(key) >= 0, jump_next(key, slot) > slot,
{
    reveal(jump_key);
    reveal(jump_next);
    let width = 1 + jump_key(key) / 8_589_934_592;
    assert(1 <= width <= 2_147_483_648);
    assert(jump_next(key, slot) >= slot + 1) by (nonlinear_arith)
        requires
            1 <= width <= 2_147_483_648, 0 <= slot,
            jump_next(key, slot) == (2_147_483_648 * (1 + slot)) / width;
}

/// One 64-bit step is the recurrence while the slot stays below 2^32.
pub proof fn jump_step_agrees(key: u64, slot: u64, step: (u64, u64))
    requires slot < u32::MAX, crate::shard_lifecycle::shard_jump_step_result(key, slot, step),
    ensures step.0 == jump_key(key as int), step.1 == jump_next(key as int, slot as int), step.1 > slot,
{
    reveal(jump_key);
    reveal(jump_next);
    jump_advances(key as int, slot as int);
}

pub open spec fn shard_slot_result(bucket: u16, member_count: usize, slot: Option<usize>) -> bool {
    &&& (slot is Some <==> 0 < member_count <= u32::MAX)
    &&& (slot matches Some(slot) ==> slot < member_count
        && slot == jump_walk(bucket as int, 0, member_count as int))
}

/// `assigned` lists in ascending order exactly the first `end` buckets whose slot is the local rank.
pub open spec fn local_buckets(
    table: Seq<usize>, end: int, local_rank: Option<usize>, assigned: Seq<u16>,
) -> bool {
    &&& forall |left: int, right: int| 0 <= left < right < assigned.len() ==>
        #[trigger] assigned[left] < #[trigger] assigned[right]
    &&& forall |index: int| 0 <= index < assigned.len() ==>
        (#[trigger] assigned[index]) < end && local_rank == Some(table[assigned[index] as int])
    &&& forall |bucket: u16| bucket < end && local_rank == Some(#[trigger] table[bucket as int]) ==>
        assigned.contains(bucket)
}

/// The next bucket joins the list exactly when its slot is the local rank.
pub proof fn local_buckets_extend(
    table: Seq<usize>, end: u16, slot: usize, local_rank: Option<usize>, assigned: Seq<u16>,
)
    requires end < table.len(), local_buckets(table, end as int, local_rank, assigned),
    ensures local_buckets(
        table.update(end as int, slot), end + 1, local_rank,
        if local_rank == Some(slot) { assigned.push(end) } else { assigned },
    ),
{
    let grown = table.update(end as int, slot);
    let list = if local_rank == Some(slot) { assigned.push(end) } else { assigned };
    assert forall |index: int| 0 <= index < list.len() implies
        (#[trigger] list[index]) < end + 1 && local_rank == Some(grown[list[index] as int]) by {
        if index < assigned.len() {
            assert(list[index] == assigned[index]);
        }
    }
    assert forall |bucket: u16| bucket < end + 1 && local_rank == Some(#[trigger] grown[bucket as int]) implies
        list.contains(bucket) by {
        if bucket < end {
            assert(grown[bucket as int] == table[bucket as int]);
            let index = choose |index: int| 0 <= index < assigned.len() && assigned[index] == bucket;
            assert(list[index] == bucket);
        } else {
            assert(list[assigned.len() as int] == bucket);
        }
    }
}

pub open spec fn shard_assignments_result(
    member_count: usize, local_rank: Option<usize>, table: Option<[usize; BUCKETS]>, assigned: Seq<u16>,
) -> bool {
    &&& (table is Some <==> 0 < member_count <= u32::MAX)
    &&& (table is None ==> assigned.len() == 0)
    &&& (table matches Some(table) ==> {
        &&& forall |bucket: u16| bucket < BUCKETS ==>
            shard_slot_result(bucket, member_count, Some(#[trigger] table@[bucket as int]))
        &&& local_buckets(table@, BUCKETS as int, local_rank, assigned)
    })
}

}
