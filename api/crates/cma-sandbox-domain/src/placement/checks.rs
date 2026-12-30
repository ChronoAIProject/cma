#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checks_spec.rs");

// Rule — Accept current work whose recorded shard equals the parent shard and is assigned to this scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        scope_revision == candidate_revision ==> parent_shard.requires(())
            && canonical_shard_unique(parent_shard),
        scope_revision == candidate_revision && parent_shard_matches(parent_shard, shard)
            ==> assigned.requires((shard,)) && bucket_assignment_unique(assigned, shard),
    ensures candidate_placement_result(
        scope_revision, candidate_revision, shard, parent_shard, assigned, result,
    ),
))]
pub fn accepts_candidate(
    scope_revision: u64,
    candidate_revision: u64,
    shard: u16,
    parent_shard: impl FnOnce() -> u16,
    assigned: impl FnOnce(u16) -> bool,
) -> bool {
    scope_revision == candidate_revision && shard == parent_shard() && assigned(shard)
}

// Rule — Check all placement inputs after the canonical parent shard is supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_observation_result(
    current, revision, shard, canonical, buckets@, result,
)))]
pub fn accepts_observed(
    current: u64,
    revision: u64,
    shard: u16,
    canonical: u16,
    buckets: &[u16],
) -> bool {
    accepts_candidate(
        current,
        revision,
        shard,
        #[cfg_attr(verus_keep_ghost, verus_spec(actual: u16 => ensures actual == canonical))]
        || canonical,
        #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool =>
            ensures bucket_assignment_result(buckets@, candidate_shard, accepted),
        ))]
        |candidate_shard| bucket_assigned(buckets, candidate_shard),
    )
}

// Rule — Test membership in sorted placement buckets, retaining the binary-search path on unsorted historical inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_assignment_result(buckets@, shard, result)))]
pub fn bucket_assigned(buckets: &[u16], shard: u16) -> bool {
    let mut base = 0;
    let mut size = buckets.len();
    if size == 0 {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= size <= buckets.len(),
            base + size <= buckets.len(),
            bucket_search_index(buckets@, shard, 0, buckets@.len()) ==
                bucket_search_index(buckets@, shard, base as int, size as nat),
            buckets_sorted(buckets@) ==> (
                bucket_has_shard(buckets@, shard, 0, buckets.len() as int) ==
                bucket_has_shard(buckets@, shard, base as int, (base + size) as int)
            ),
        decreases size
    ))]
    while size > 1 {
        let half = size / 2;
        let middle = base + half;
        if buckets[middle] <= shard {
            base = middle;
        }
        size -= half;
    }
    buckets[base] == shard
}
