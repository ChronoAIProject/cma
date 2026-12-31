use cma_sandbox_domain::placement::{
    accepts_candidate, candidate_placement_result, cursor_placement_result, ScopedCursor, WorkScope,
};

verus! {

pub fn check_cursor_placement(scope: &WorkScope<'_>, cursor: &ScopedCursor<u32>) {
    let accepted = scope.accepts_cursor(cursor);
    let ghost older = cursor.placement_revision < scope.placement_revision;
    let ghost newer = cursor.placement_revision > scope.placement_revision;
    assert(accepted == !(older || newer)); // checks cursor_placement_result with check_cursor_placement in placement_cases::cursor_requires_the_exact_placement_revision

    assert(cursor_placement_result(42, 42, true));
    assert(!cursor_placement_result(42, 43, true));
    assert(!cursor_placement_result(42, 41, true));
    assert(cursor_placement_result(0, 0, true));
    assert(cursor_placement_result(u64::MAX, u64::MAX, true));
}

pub fn check_candidate_placement(
    scope_revision: u64,
    candidate_revision: u64,
    shard: u16,
    canonical_shard: u16,
    bucket_is_assigned: bool,
) {
    let parent = || -> (actual: u16)
        requires scope_revision == candidate_revision
        ensures actual == canonical_shard
    { canonical_shard };
    let assigned = |query: u16| -> (actual: bool)
        requires scope_revision == candidate_revision && shard == canonical_shard && query == shard
        ensures actual == bucket_is_assigned
    { bucket_is_assigned };
    let result = accepts_candidate(scope_revision, candidate_revision, shard, parent, assigned);
    let ghost refused = candidate_revision < scope_revision || candidate_revision > scope_revision
        || canonical_shard != shard || !bucket_is_assigned;
    assert(!result == refused) by { // checks candidate_placement_result with check_candidate_placement in placement_cases::candidate_requires_revision_parent_shard_and_assignment
        if scope_revision == candidate_revision {
            assert forall|actual: u16| #[trigger] parent.ensures((), actual)
                implies actual == canonical_shard by {};
        }
    };
}

pub fn check_candidate_placement_edges() {
    let parent = || -> (actual: u16) ensures actual == 1023 { 1023 };
    let assigned = |query: u16| -> (actual: bool)
        ensures actual == (query == 1023)
    { query == 1023 };
    let unassigned = |_query: u16| -> (actual: bool) ensures !actual { false };
    assert(candidate_placement_result(42, 42, 1023, parent, assigned, true));
    assert(!candidate_placement_result(42, 41, 1023, parent, assigned, true));
    assert(!candidate_placement_result(42, 43, 1023, parent, assigned, true));
    assert(candidate_placement_result(42, 42, 1024, parent, assigned, false)) by {
        assert(parent.ensures((), 1023u16));
    };
    assert(!candidate_placement_result(42, 42, 1024, parent, assigned, true));
    assert(!candidate_placement_result(42, 42, 1023, parent, unassigned, true));
}

pub fn check_bucket_assignment(input: &[u16], shard: u16) {
    use cma_sandbox_domain::placement::{bucket_assigned, buckets_sorted};
    let buckets = [2u16, 4, 9];
    let assigned = bucket_assigned(&buckets, 4);
    let absent = bucket_assigned(&buckets, 5);
    assert(buckets_sorted(buckets@));
    assert(assigned && !absent);

    let assigned_input = bucket_assigned(input, shard);
    assert(buckets_sorted(input@) ==> assigned_input == input@.contains(shard)); // checks bucket_assignment_result with check_bucket_assignment in placement_cases::candidate_requires_revision_parent_shard_and_assignment
}

pub fn check_placement_observation(current: u64, revision: u64, shard: u16, canonical: u16, input: &[u16]) {
    use cma_sandbox_domain::placement::{accepts_observed, bucket_assignment_result, buckets_sorted};
    let buckets = [2u16, 4, 9];
    let accepted = accepts_observed(42, 42, 4, 4, &buckets);
    let stale = accepts_observed(42, 41, 4, 4, &buckets);
    let foreign_shard = accepts_observed(42, 42, 4, 2, &buckets);
    let unassigned = accepts_observed(42, 42, 5, 5, &buckets);
    assert(buckets_sorted(buckets@));
    assert(accepted && !stale && !foreign_shard && !unassigned);

    let observed = accepts_observed(current, revision, shard, canonical, input);
    assert((current != revision || shard != canonical) ==> !observed); // checks placement_observation_result with check_placement_observation in placement_cases::candidate_requires_revision_parent_shard_and_assignment
    assert((current == revision && shard == canonical) ==> bucket_assignment_result(input@, shard, observed));
}

pub fn check_accepts_placement(
    scope: &cma_sandbox_domain::placement::WorkScope<'_>, revision: u64, shard: u16, canonical: u16,
)
    requires cma_sandbox_domain::placement::buckets_sorted(scope.buckets@),
{
    let admitted = scope.accepts_placement(revision, shard, canonical);
    assert(admitted == (scope.placement_revision == revision && shard == canonical && scope.buckets@.contains(shard))); // checks observed_scope_result with check_accepts_placement in placement_cases::candidate_requires_revision_parent_shard_and_assignment
    let buckets = [8u16];
    let fixed = cma_sandbox_domain::placement::WorkScope {
        member_instance_id: "worker", protocol: 7, buckets: &buckets, placement_revision: 3,
    };
    let accepted = fixed.accepts_placement(3, 8, 8);
    assert(accepted);
    let refused = fixed.accepts_placement(4, 8, 8);
    assert(!refused);
}

}
