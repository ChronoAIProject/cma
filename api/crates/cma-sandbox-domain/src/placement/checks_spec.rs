verus! {

#[verifier::prophetic]
pub open spec fn parent_shard_matches<P: FnOnce() -> u16>(parent_shard: P, shard: u16) -> bool {
    parent_shard.ensures((), shard)
}

// The wrapper computes both observations from a fixed snapshot: the parent
// ID determines one canonical shard and binary search of the bucket slice
// returns one assignment fact. Exclude contracts that permit either answer.
#[verifier::prophetic]
pub open spec fn canonical_shard_unique<P: FnOnce() -> u16>(parent: P) -> bool {
    forall |left: u16, right: u16| parent.ensures((), left) && parent.ensures((), right)
        ==> left == right
}

#[verifier::prophetic]
pub open spec fn bucket_assignment_unique<A: FnOnce(u16) -> bool>(assigned: A, shard: u16) -> bool {
    !(assigned.ensures((shard,), true) && assigned.ensures((shard,), false))
}

#[verifier::prophetic]
pub open spec fn candidate_placement_result<P: FnOnce() -> u16, A: FnOnce(u16) -> bool>(
    scope_revision: u64,
    candidate_revision: u64,
    shard: u16,
    parent_shard: P,
    assigned: A,
    accepted: bool,
) -> bool {
    if scope_revision != candidate_revision {
        !accepted
    } else {
        let wrong_shard = exists|actual: u16| #[trigger] parent_shard.ensures((), actual)
            && actual != shard;
        wrong_shard && !accepted
            || parent_shard_matches(parent_shard, shard) && assigned.ensures((shard,), accepted)
    }
}

pub open spec fn buckets_sorted(buckets: Seq<u16>) -> bool {
    forall |i: int, j: int| 0 <= i < j < buckets.len() ==> #[trigger] buckets[i] <= #[trigger] buckets[j]
}

pub open spec fn bucket_has_shard(buckets: Seq<u16>, shard: u16, from: int, to: int) -> bool {
    exists |i: int| from <= i < to && #[trigger] buckets[i] == shard
}

// On an unsorted slice membership is deliberately undefined by the standard
// library. Preserve the pinned binary-search interval selection for existing
// clients that supply such a slice.
pub open spec fn bucket_search_index(buckets: Seq<u16>, shard: u16, base: int, count: nat) -> int
    decreases count
{
    if count <= 1 {
        base
    } else {
        let middle = base + (count / 2) as int;
        let next = if buckets[middle] <= shard { middle } else { base };
        bucket_search_index(buckets, shard, next, (count - count / 2) as nat)
    }
}

pub open spec fn bucket_assignment_result(buckets: Seq<u16>, shard: u16, result: bool) -> bool {
    &&& result == (buckets.len() > 0 && buckets[bucket_search_index(buckets, shard, 0, buckets.len())] == shard)
    &&& buckets_sorted(buckets) ==> result == bucket_has_shard(buckets, shard, 0, buckets.len() as int)
}

pub open spec fn placement_observation_result(
    current: u64, revision: u64, shard: u16, canonical: u16, buckets: Seq<u16>, result: bool,
) -> bool {
    &&& (current != revision || shard != canonical) ==> !result
    &&& (current == revision && shard == canonical) ==> bucket_assignment_result(buckets, shard, result)
}
}
