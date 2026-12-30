pub use checks::{accepts_candidate, accepts_observed, candidate_placement_result, placement_observation_result, bucket_assigned, bucket_assignment_result, buckets_sorted, bucket_has_shard};

verus! {

pub open spec fn cursor_placement_result(scope: u64, cursor: u64, accepted: bool) -> bool {
    accepted == (scope == cursor)
}

pub open spec fn observed_scope_result(
    scope: &WorkScope<'_>, revision: u64, shard: u16, canonical: u16, result: bool,
) -> bool {
    placement_observation_result(scope.placement_revision, revision, shard, canonical, scope.buckets@, result)
}

}
