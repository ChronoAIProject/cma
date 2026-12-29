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
