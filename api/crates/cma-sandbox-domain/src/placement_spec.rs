pub use checks::{accepts_candidate, accepts_observed, candidate_placement_result, placement_observation_result, bucket_assigned, bucket_assignment_result, buckets_sorted, bucket_has_shard};

verus! {

pub open spec fn cursor_placement_result(scope: u64, cursor: u64, accepted: bool) -> bool {
    accepted == (scope == cursor)
}

}
