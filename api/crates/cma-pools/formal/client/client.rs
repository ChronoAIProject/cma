use cma_pools::{merge_cause, prepared_pass_merge, PreparedPassCause};
use cma_pools::canary_key::{admission_key, is_reserved, operation_id, profile_key};
use cma_pools::released_runtime::{CandidateState, PromotionEvidence, ReleasedLane, ReleasedLaneRecord, ReleasedRuntimeRefusal};
use cma_pools::runtime_pointer::valid_digest;
use cma_pools::selection::{effective_replicas, matches_selected_pool, prefer_cached_pool, SelectedPoolShape};
use cma_pools::warm_pool::{
    decide_admission, validate_status_transition, CandidatePromotionError, LaneRelease, WarmPoolAdmissionDecision,
    WarmPoolAdmissionRequest, WarmPoolAdmissionState, WarmPoolLane, WarmPoolMode, WarmPoolPoint,
    WarmPoolStatus, WarmPoolTransitionError,
    select_promotion_lease, PoolOpKind, PoolOpLease, PromotionLeaseRefusal, WarmPoolTarget,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_prepared_pass_merge() {
    use PreparedPassCause::*;

    let winner = merge_cause(Some(Cutover), Startup);
    assert(winner == Cutover); // checks prepared_pass_merge with check_prepared_pass_merge in pending_pass_keeps_the_higher_priority_cause
}

pub fn check_cache_selection() {
    let tied = prefer_cached_pool(true, 19, Some((true, 19)));
    assert(!tied); // checks cache_selection with check_cache_selection in cache_readiness_precedes_generation_and_ties_keep_the_first_pool
    let ready = prefer_cached_pool(true, 0, Some((false, u64::MAX)));
    let newer = prefer_cached_pool(false, 20, Some((false, 19)));
    assert(ready && newer);
}

pub fn check_replica_count() {
    let high = effective_replicas(23, Some(1001));
    assert(high == 1000); // checks effective_replica_count with check_replica_count in retained_capacity_overrides_default_and_caps_at_one_thousand
    let disabled = effective_replicas(23, Some(0));
    assert(disabled == 0);
}

pub fn check_reserved_canary_key() {
    proof! { reveal_strlit(""); }
    let short = is_reserved("");
    assert(!short); // checks reserved_canary_key with check_reserved_canary_key in canary_namespace_width_and_decoder_are_independent
}

pub fn check_canary_key_parse() {
    proof! { reveal_strlit(""); }
    let short = operation_id("");
    assert(short is None); // checks canary_key_parse with check_canary_key_parse in canary_namespace_width_and_decoder_are_independent
}

pub fn check_canary_profile_key() {
    let key = profile_key("id", "agent");
    assert(key@ == "runtime-canary-profile:"@ + "id"@ + ":"@ + "agent"@); // checks canary_profile_key with check_canary_profile_key in canary_namespace_width_and_decoder_are_independent
}

pub fn check_admission_key() {
    proof! {
        reveal_strlit("");
        reveal_strlit("runtime-canary/");
    }
    let key = admission_key("");
    assert(key@.len() == 256); // checks canary_admission_key with check_admission_key in canary_namespace_width_and_decoder_are_independent
    assert(key@[255] == '.');
}

pub fn check_pointer_digest() {
    proof! { reveal_strlit(""); }
    let empty = valid_digest("");
    assert(!empty); // checks digest_identifier with check_pointer_digest in pointer_digest_requires_exact_lowercase_hex_form
}

pub fn check_captured_lane() {
    let selected = ReleasedLane::Machine.version_in("agent", None);
    assert(selected is None); // checks lane_version with check_captured_lane in captured_release_never_falls_back_between_lanes
}

pub fn check_release_admit(record: &ReleasedLaneRecord)
    requires record.active.revision == 2
{
    let expired = record.admit_release("image", 1);
    assert(expired matches Err(ReleasedRuntimeRefusal::Stale)); // checks release_admission with check_release_admit in released_runtime::a_promotion_makes_admissions_captured_before_it_stale
}

pub fn check_admission_matrix() {
    let mut state = WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault);
    state.is_sole_active_lane_default = true;
    let refused = decide_admission(state, WarmPoolAdmissionRequest::RetireOrDelete);
    assert(refused is Conflict409); // checks pool_admission with check_admission_matrix in warm_pool::matrix::active_sole_lane_default_refuses_retire_or_delete_with_conflict
}

pub fn check_transition() {
    let refused = validate_status_transition(WarmPoolStatus::Retired, WarmPoolStatus::Preparing, 0);
    assert(refused matches Err(WarmPoolTransitionError::TerminalTombstoneImmutable)); // checks pool_transition with check_transition in warm_pool::status_transitions_enforce_directed_graph_and_invariant_i2
}

pub fn check_pool_promotion() {
    let empty = LaneRelease::bootstrap(WarmPoolLane::Agent);
    proof! {
        reveal_strlit("new");
        reveal_strlit("runtime-b");
    }
    let stage = empty.stage_candidate("new".to_owned(), "runtime-b".to_owned(), 100);
    assert(stage is Ok);
    let (staged, preempted) = stage.unwrap();
    assert(preempted is None);
    let stale = staged.promote_candidate("other", 0, 100);
    assert(stale matches Err(CandidatePromotionError::StaleReleaseSeq)); // checks promotion_result with check_pool_promotion in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
    let success = staged.promote_candidate("new", 1, 100);
    assert(success is Ok);
    let (active, previous) = success.unwrap();
    assert(active.active_default_pool_id matches Some(id) && id@ == "new"@);
    assert(active.candidate is None && previous is None && active.release_seq == 1);
}

pub fn check_release_sequence(lane: &LaneRelease)
    requires lane.release_seq == 9223372036854775807,
{
    let next = lane.next_release_seq();
    assert(next is Err); // checks release_successor with check_release_sequence in warm_pool::lane_release_sequence_exhaustion_preserves_the_selected_pool
}

pub fn check_release_bootstrap() {
    proof! {
        reveal_strlit("runtime:latest");
        assert("runtime:latest".spec_bytes().len() == 14) by (compute);
    }
    let missing_pin = ReleasedLaneRecord::bootstrap(ReleasedLane::Machine, "runtime:latest".to_owned(), "t");
    assert(missing_pin matches Err(ReleasedRuntimeRefusal::Invalid)); // checks release_bootstrap with check_release_bootstrap in released_runtime::bootstrap_requires_a_pinned_image
}

pub fn check_release_observe(record: &ReleasedLaneRecord)
    requires record.frozen,
{
    let refused = record.observe("image".to_owned(), "new".to_owned(), "t");
    assert(refused matches Err(ReleasedRuntimeRefusal::Frozen)); // checks observe_release with check_release_observe in released_runtime::freeze_fences_promotion_across_an_explicit_reenable
}

pub fn check_release_settle(record: &ReleasedLaneRecord)
    requires !record.frozen, record.candidate.is_none(),
{
    let refused = record.settle("old", CandidateState::Ready);
    assert(refused matches Err(ReleasedRuntimeRefusal::Stale)); // checks release_settlement with check_release_settle in released_runtime::observing_the_active_image_clears_the_candidate_and_repeats_are_idempotent
}

pub fn check_release_enable(record: &ReleasedLaneRecord)
    requires record.frozen, record.revision == u64::MAX,
{
    let refused = record.enable_following();
    assert(refused matches Err(ReleasedRuntimeRefusal::Invalid)); // checks enable_release with check_release_enable in released_runtime::frozen_clear_and_counter_exhaustion_keep_exact_refusals
}

pub fn check_release_freeze(record: &ReleasedLaneRecord)
    requires !record.frozen, record.revision == u64::MAX,
{
    let refused = record.freeze();
    assert(refused matches Err(ReleasedRuntimeRefusal::Invalid)); // checks freeze_release with check_release_freeze in released_runtime::frozen_clear_and_counter_exhaustion_keep_exact_refusals
}

pub fn check_release_clear(record: &ReleasedLaneRecord)
    requires !record.frozen,
{
    let refused = record.clear_frozen_candidate();
    assert(refused matches Err(ReleasedRuntimeRefusal::Stale)); // checks clear_release with check_release_clear in released_runtime::frozen_clear_and_counter_exhaustion_keep_exact_refusals
}

pub fn check_release_promote(record: &ReleasedLaneRecord, evidence: &PromotionEvidence)
    requires record.frozen,
{
    let refused = record.promote(evidence, "t");
    assert(refused matches Err(ReleasedRuntimeRefusal::Frozen)); // checks promote_release with check_release_promote in released_runtime::freeze_fences_promotion_across_an_explicit_reenable
}

pub fn check_lease_successor() {
    proof! {
        reveal_strlit("op");
        reveal_strlit("member");
    }
    let fresh = PoolOpLease::successor(None, "op".to_owned(), PoolOpKind::ResizePool, "member".to_owned(), 0);
    assert(fresh is Some); // checks lease_successor with check_lease_successor in warm_pool::pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire
}

pub fn check_lease_renewal() {
    proof! {
        reveal_strlit("op");
        reveal_strlit("member");
    }
    let lease = PoolOpLease::successor(None, "op".to_owned(), PoolOpKind::PrepareCandidate, "member".to_owned(), 0).unwrap();
    let renewed = lease.renew(5000);
    assert(renewed is None); // checks lease_renewal with check_lease_renewal in warm_pool::admission_constructor_and_durable_lease_defaults
}

pub fn check_failpoint_label() {
    let point = WarmPoolPoint::parse("wp.lane.before_promote");
    assert(point matches Some(WarmPoolPoint::LaneBeforePromote)); // checks point_parse with check_failpoint_label in qualification_labels_and_pool_operation_budgets_are_stable
}

pub fn check_promotion_custody() {
    let missing = select_promotion_lease(None, Some(1), "a");
    assert(missing matches Err(PromotionLeaseRefusal::Superseded)); // checks promotion_lease_action with check_promotion_custody in promotion_custody_checks_the_fence_before_selecting_the_owner
}

pub fn check_selected_pool(target: &WarmPoolTarget) {
    let empty_cpu = matches_selected_pool(WarmPoolLane::Agent, "pool", Some("runtime"), target, "runtime", SelectedPoolShape {
        id: "pool", image: "runtime", cpu_millis: 0, memory_mib: 10,
    });
    assert(!empty_cpu); // checks selected_pool_matches with check_selected_pool in captured_selection_checks_identity_shape_and_resources
}

proof fn prepared_pass_merge_literals() {
    use PreparedPassCause::*;

    assert(prepared_pass_merge(None, SafetyTick, SafetyTick));
    assert(!prepared_pass_merge(None, SafetyTick, Reflector));
    assert(prepared_pass_merge(Some(SafetyTick), Reflector, Reflector));
    assert(!prepared_pass_merge(Some(SafetyTick), Reflector, SafetyTick));
    assert(prepared_pass_merge(Some(Reflector), Relay, Relay));
    assert(prepared_pass_merge(Some(Relay), Startup, Startup));
    assert(prepared_pass_merge(Some(Startup), Cutover, Cutover));
    assert(prepared_pass_merge(Some(Cutover), Consumption, Consumption));
    assert(prepared_pass_merge(Some(Consumption), Cutover, Consumption));
    assert(!prepared_pass_merge(Some(Consumption), Cutover, Cutover));
    assert(prepared_pass_merge(Some(Consumption), Consumption, Consumption));
}

}
