use cma_pools::prepared_ready_age::{
    finish_prepared_ready_search, first_prepared_refresh, plan_prepared_ready_age,
    plan_prepared_ready_claim_step, PreparedReadyAge, PreparedReadyClaimStep, PreparedReadyRefresh,
    PreparedReadySearch, PreparedReceiverObservation,
};
use cma_pools::armed_wake::{wake_registration, WakeWait};
use cma_pools::qualification_read::qualified_target_id;
use cma_pools::prepared_plan_set::{prepared_lane_config, prepared_machine_config, prepared_release_plan, PreparedPlans};
use cma_pools::admin_view::{admin_lane_matches, project as project_admin_view, serves_lane as serves_admin_lane, AdminWatch};
use cma_pools::mutation_permit_bridge::{permit_admission_args, permit_read_target, permit_settlement_args, MutationRequest};
use cma_pools::warm_pool::PoolMutationPermit;
use cma_pools::abort_cleanup::{abort_cleanup_action, AbortCleanupAction};
use cma_pools::canary_key::{admission_key, is_reserved, operation_id, profile_key};
use cma_pools::checked::{
    advance_custody, budget_ms, copy_lane_lease, digest_bytes, effect_identity, lease_expiry,
    next_signed_u64, pinned_image, require_non_empty, require_sha256_hex, require_signed_u64,
    validate_with_shard,
};
use cma_pools::custody::{current_fence, decide, has_provider_margin, remaining_ms, Refusal};
use cma_pools::legacy_drain::{legacy_pool_can_drain, legacy_selected_pool};
use cma_pools::prepare_reconcile::{
    pool_needs_convergence, prepare_reconcile, preparing_first_lane, preparing_lane_matches,
    PreparingAction, PreparingLane, PreparingMode, PreparingObservation, PreparingTarget,
};
use cma_pools::prepared_completion::{
    complete_step, PreparedCompletion, PreparedCompletionState, PreparedFailureKind,
};
use cma_pools::promotion_writes::{
    distinct_predecessor, observed_drain_status, plan_activation, plan_drain, plan_writes,
    valid_request, ActivationRefusal, PromotionDrain, PromotionWrite,
};
use cma_pools::provider_authority::{authority_verdict, observe_provider_authority, refuse_authority, split_authority_read, Authority};
use cma_pools::release_step::{active_candidate_deadline_ms, next_sleep_ms, LaneStep};
use cma_pools::released_runtime::{
    CandidateState, PromotionEvidence, ReleasedLane, ReleasedLaneRecord, ReleasedRuntimeRefusal,
};
use cma_pools::runtime_pointer::valid_digest;
use cma_pools::selection::{
    effective_replicas, matches_selected_pool, plan_operator_selection, plan_previous_pool,
    prefer_cached_pool, PreviousPoolAction, SelectedPoolShape,
};
use cma_pools::warm_pool::{
    decide_admission, select_promotion_lease, validate_status_transition, CandidatePromotionError,
    LaneCandidateRelease, LaneRelease, LaneReleaseStatus, PoolClaimLease, PoolOpKind, PoolOpLease,
    PromotionLeaseRefusal, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
    WarmPoolAdmissionState, WarmPoolLane, WarmPoolMode, WarmPoolModelError, WarmPoolPoint,
    WarmPoolStatus, WarmPoolTarget, WarmPoolTransitionError,
};
use cma_pools::{
    lease_custody, lease_identity, merge_cause, prepared_pass_merge, PreparedPassCause,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_lane_step_label() {
    let current = LaneStep::Current.label();
    let lost = LaneStep::Lost.label();
    assert(current@ == "current"@ && lost@ == "lost"@); // checks lane_step_label_rule with check_lane_step_label in release_step_labels_and_deadlines_are_stable
}

pub fn check_lane_candidate_deadline() {
    let staged = Ok::<LaneStep, u8>(LaneStep::Staged { pool_id: String::new() });
    let promoted = Ok::<LaneStep, u8>(LaneStep::Promoted {
        pool_id: String::new(), superseded_pool_id: None,
    });
    let ordinary = active_candidate_deadline_ms(Some(9), &staged, 20);
    let limited = active_candidate_deadline_ms(Some(9), &staged, i64::MAX - 10);
    let cleared = active_candidate_deadline_ms(Some(9), &promoted, 20);
    let retained = active_candidate_deadline_ms(Some(9), &Err(6u8), 20);
    assert(ordinary == Some(900_020i64) && limited == Some(i64::MAX) && cleared.is_none() && retained == Some(9i64)); // checks lane_candidate_deadline_rule with check_lane_candidate_deadline in release_step_labels_and_deadlines_are_stable
}

pub fn check_lane_sleep() {
    let absent = next_sleep_ms(0, None);
    let short = next_sleep_ms(100, Some(110));
    let ordinary = next_sleep_ms(100, Some(600));
    let future = next_sleep_ms(i64::MIN, Some(i64::MAX));
    let overdue = next_sleep_ms(i64::MAX, Some(i64::MIN));
    assert(absent == 30_000 && short == 50 && ordinary == 500 && future == 30_000 && overdue == 50); // checks lane_sleep_rule with check_lane_sleep in release_step_labels_and_deadlines_are_stable
}

pub fn check_pool_needs_convergence() {
    let missing = pool_needs_convergence(true, false, false, None, 0);
    let current = pool_needs_convergence(true, false, false, Some(0), 0);
    let leased = pool_needs_convergence(true, true, false, Some(0), 0);
    assert(missing && !current && leased); // checks pool_needs_convergence_rule with check_pool_needs_convergence in preparing_convergence_uses_binding_and_exact_replica_observation
}

pub fn check_preparing_action() {
    let target = PreparingTarget {
        id: "target", machine: false, mode: PreparingMode::LaneDefault,
        desired_replicas: 0, operator_replicas: Some(0), bound: true,
        leased: false, reconcile_requested: false, last_fence: 7,
    };
    let watch = PreparingObservation {
        observed: true, deleting: false, matches_binding: true,
        desired_replicas: 0, ready_replicas: 0, fence: Some(6),
    };
    let lanes = [PreparingLane {
        machine: false, candidate_id: None, active_id: Some("active"),
    }];
    proof! {
        assert(preparing_lane_matches(&lanes, &target, 0));
        assert(preparing_first_lane(&lanes, &target, 0));
        assert forall |i: int| #[trigger] preparing_first_lane(&lanes, &target, i)
            implies i == 0 by {}
    }
    let unread = prepare_reconcile(&target, Some(watch), &lanes, None);
    let confirmed = prepare_reconcile(&target, Some(watch), &lanes, Some(true));
    let refused = prepare_reconcile(&target, Some(watch), &lanes, Some(false));
    let no_watch = prepare_reconcile(&target, None, &lanes, None);
    assert(unread is ConfirmBoundZero && confirmed == PreparingAction::Activate(Some(false)) && refused is Steady && no_watch is Steady); // checks preparing_action_rule with check_preparing_action in preparing_respects_lane_and_provider_fence
}

pub fn check_prepared_completion() {
    use PreparedCompletion::*;
    use PreparedCompletionState::*;
    use PreparedFailureKind::*;

    let ready = complete_step(Preparing, Ok((Ready, 41u8)));
    let progressing = complete_step(Preparing, Ok((Bootstrapping, 42u8)));
    let retry = complete_step::<u8>(Bootstrapping, Err(NativeClaimNotReady));
    let retire = complete_step::<u8>(Ready, Err(Unavailable));
    let permanent = complete_step::<u8>(Preparing, Err(Other));
    let ghost publishes = ready == (Publish { value: 41u8, after_seconds: 5 })
        && progressing == (Publish { value: 42u8, after_seconds: 0 });
    let ghost waits = retry == (Retry { after_seconds: 5 });
    let ghost retires = retire == (Retire { after_seconds: 30 })
        && permanent == (Retire { after_seconds: 30 });
    assert(publishes && waits && retires); // checks prepared_completion_rule with check_prepared_completion in prepared_completion_preserves_publication_and_retry_timing
}

pub fn check_abort_cleanup_action() {
    let acknowledged = abort_cleanup_action::<u8, u8>(Ok(5));
    let failed = abort_cleanup_action::<u8, u8>(Err(41));
    assert(acknowledged is WakeOutbox && failed == AbortCleanupAction::Deferred(41u8)); // checks abort_cleanup_action_rule with check_abort_cleanup_action in abort_cleanup_wakes_only_after_acknowledgement
}

pub fn check_legacy_selected_pool() {
    let first = legacy_selected_pool(&[(true, Some("machine")), (false, Some("first")), (false, Some("later"))], false);
    let no_selected = legacy_selected_pool(&[(false, None), (false, Some("later"))], false);
    let absent = legacy_selected_pool(&[(true, Some("machine"))], false);
    assert(first == Some("first") && no_selected.is_none() && absent.is_none()); // checks legacy_selected_pool_rule with check_legacy_selected_pool in legacy_lane_selection_keeps_the_first_record
}

pub fn check_legacy_drain() {
    let empty = legacy_pool_can_drain(0, "old", None);
    let absent = legacy_pool_can_drain(1, "old", None);
    let inactive = legacy_pool_can_drain(1, "old", Some((0, "old")));
    let active = legacy_pool_can_drain(1, "old", Some((1, "old")));
    let different = legacy_pool_can_drain(1, "old", Some((0, "new")));
    assert(empty && !absent && !inactive && active && different); // checks legacy_drain_rule with check_legacy_drain in legacy_pool_drain_preserves_nonzero_demand_until_a_distinct_selection
}

pub fn check_prepared_ready_claim_step() {
    use PreparedReadyAge::*;
    use PreparedReceiverObservation::*;
    let lease = plan_prepared_ready_claim_step(Fresh, 10, None, Unread::<u64>);
    let hold = plan_prepared_ready_claim_step(Fresh, 10, Some(11), Held { fence: 3, token: 8u64 });
    let claim = plan_prepared_ready_claim_step(Fresh, 10, Some(10), Held { fence: 3, token: 8u64 });
    let stale = plan_prepared_ready_claim_step(Refuse, 10, Some(11), Missing::<u64>);
    let refresh = plan_prepared_ready_claim_step(Refresh, 10, Some(10), Held { fence: 3, token: 8u64 });
    assert(claim matches PreparedReadyClaimStep::Claim { fence, token } && fence == 3 && token == 8); // checks prepared_ready_claim_step_rule as prepared-ready-claim-step with check_prepared_ready_claim_step in prepared_ready_claim_step_preserves_the_exact_receiver
    assert(lease is ReadLease && hold is Busy && stale is RefuseProof && refresh is Refresh);
}

pub fn check_first_prepared_refresh() {
    let keep = first_prepared_refresh(Some(7u64));
    let record = first_prepared_refresh(None::<u64>);
    assert(keep matches PreparedReadyRefresh::Keep(first) && first == 7); // checks first_prepared_refresh_rule as first-prepared-refresh with check_first_prepared_refresh in prepared_ready_search_retains_the_first_refresh
    assert(record is Record);
}

pub fn check_finish_prepared_ready_search() {
    let refresh = finish_prepared_ready_search(Some(9u64), true, 1u64);
    let busy = finish_prepared_ready_search(None::<u64>, true, 1u64);
    let miss = finish_prepared_ready_search(None::<u64>, false, 4u64);
    assert(refresh matches PreparedReadySearch::Refresh(request) && request == 9); // checks finish_prepared_ready_search_rule as finish-prepared-ready-search with check_finish_prepared_ready_search in prepared_ready_search_retains_the_first_refresh
    assert(busy is Busy && (miss matches PreparedReadySearch::Miss(reason) && reason == 4));
}

pub fn check_prepared_ready_age(now: u64, updated: u64, available: bool) {
    let future = plan_prepared_ready_age(100, 101, true);
    let fresh = plan_prepared_ready_age(100, 55, false);
    let refresher = plan_prepared_ready_age(100, 54, true);
    let missing = plan_prepared_ready_age(100, 54, false);
    assert(future is Refuse && fresh is Fresh && refresher is Refresh && missing is Refuse); // checks prepared_ready_age_rule as prepared-ready-age with check_prepared_ready_age in prepared_ready_age_refuses_future_and_requires_a_stale_refresher
    let result = plan_prepared_ready_age(now, updated, available);
    assert(result is Fresh ==> updated <= now);
}

pub fn check_wake_registration<T>(source: Option<T>) {
    let defined = wake_registration(Some(71u64));
    assert(defined matches WakeWait::Registered(value) && value == 71); // checks wake_registration_rule with check_wake_registration in armed_pool_wake_retains_a_change_before_first_poll
    let absent = wake_registration::<u64>(None);
    assert(absent is Never);
    let observed = wake_registration(source);
    assert(match observed { WakeWait::Registered(value) => source == Some(value), WakeWait::Never => source.is_none() });
}

pub fn check_qualified_target_id(pool_id: &str) {
    let exact = qualified_target_id("pool-with-tombstone");
    assert(exact@ == "pool-with-tombstone"@); // checks qualified_target_id_rule with check_qualified_target_id in qualification_target_read_preserves_raw_bytes
    let arbitrary = qualified_target_id(pool_id);
    assert(arbitrary@ == pool_id@);
}

pub fn check_prepared_lane_config() {
    let disabled = prepared_lane_config(0, "agent", WarmPoolLane::Agent);
    let machine = prepared_lane_config(2, "machine", WarmPoolLane::Machine);
    assert(disabled.is_none() && machine.is_some()); // checks prepared_lane_config_rule with check_prepared_lane_config in prepared_lane_plans_keep_first_error_and_exact_slice
    assert(machine matches Some(config) && config.runtime_image == Some("machine")
        && (config.machine_environment matches Some((key, value))
            && key@ == "CMA_MACHINE_INCLUDED"@ && value@ == "1"@));
    let agent = prepared_lane_config(1, "agent", WarmPoolLane::Agent);
    assert(agent matches Some(config) && config.runtime_image.is_none()
        && config.machine_environment.is_none());
}

pub fn check_prepared_machine_config() {
    let missing = prepared_machine_config(1, None);
    let absent = prepared_machine_config(0, None);
    assert((missing matches Err(error) && error@ == "prepared Machine image missing"@) && absent matches Ok(None)); // checks prepared_machine_config_rule with check_prepared_machine_config in prepared_lane_plans_keep_first_error_and_exact_slice
    let present = prepared_machine_config(1, Some("machine"));
    assert(present matches Ok(Some(config)) && config.image@ == "machine"@);
}

pub fn check_prepared_release_plan<P>(plans: &PreparedPlans<P>, lane: WarmPoolLane) {
    let sample = PreparedPlans { agent: Some(7u8), machine: Some(11u8) };
    let machine = prepared_release_plan(&sample, WarmPoolLane::Machine);
    assert(machine matches Some(value) && *value == 11u8); // checks prepared_release_plan_rule with check_prepared_release_plan in prepared_lane_plans_keep_first_error_and_exact_slice
    let sample = PreparedPlans { agent: Some(7u8), machine: None };
    let unconfigured = prepared_release_plan(&sample, WarmPoolLane::Machine);
    assert(unconfigured.is_none());
    let selected = prepared_release_plan(plans, lane);
    assert(match selected { Some(value) => if lane is Agent { plans.agent == Some(*value) } else { plans.machine == Some(*value) }, None => if lane is Agent { plans.agent.is_none() } else { plans.machine.is_none() } });
}

pub fn check_admin_view(target: &WarmPoolTarget)
    requires target.status is Retired,
{
    let watch = Some(AdminWatch { observed: false, desired: 7, ready: 3 });
    let view = project_admin_view(target, false, true, watch, Some("stored failure"), &[]);
    assert(view.status@ == "disabled"@ && (view.retirement_status matches Some(label) && label@ == "drained"@)); // checks admin_view_rule with check_admin_view in admin_pool_view_preserves_status_priority_and_watch_counts
    assert(view.provider_target == Some(7) && view.ready.is_none() && !view.observed);
    assert((view.error matches Some(error) && error@ == "stored failure"@) && !view.current_runtime);
}

pub fn check_admin_serves_lane() {
    proof! { reveal_strlit("active-pool"); reveal_strlit("other-pool"); }
    let mut lane = LaneRelease::bootstrap(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some("active-pool".to_owned());
    let lanes = [lane];
    assert(admin_lane_matches(&lanes, "active-pool"@, 0));
    assert(forall |i: int| #[trigger] admin_lane_matches(&lanes, "other-pool"@, i) ==> false);
    let serving = serves_admin_lane(&lanes, "active-pool");
    let other = serves_admin_lane(&lanes, "other-pool");
    let absent = serves_admin_lane(&[], "active-pool");
    assert(serving && !other && !absent); // checks admin_serves_lane_rule with check_admin_serves_lane in admin_pool_view_preserves_status_priority_and_watch_counts
}

pub fn check_permit_admission_fields(lease: &PoolOpLease, permit: &PoolMutationPermit) {
    let request = MutationRequest {
        pool_id: "pool-a",
        lease,
        permit,
        margin_ms: 2500,
        now_ms: 10_000,
    };
    let args = permit_admission_args(&request);
    assert(args.0@ == "pool-a"@ && args.3 == 2500 && args.4 == 10_000); // checks permit_admission_fields with check_permit_admission_fields in provider_mutation_permit_bridge_forwards_exactly_once
    assert(args.1 == lease && args.2 == permit);
}

pub fn check_permit_settlement_fields(pool: &str, permit: &str) {
    let exact = permit_settlement_args("pool-a", "permit-b");
    assert(exact.0@ == "pool-a"@ && exact.1@ == "permit-b"@); // checks permit_settlement_fields with check_permit_settlement_fields in provider_mutation_permit_bridge_forwards_exactly_once
    let args = permit_settlement_args(pool, permit);
    assert(args.0@ == pool@ && args.1@ == permit@);
}

pub fn check_permit_read_field(pool: &str) {
    let exact = permit_read_target("pool-c");
    assert(exact@ == "pool-c"@); // checks permit_read_field with check_permit_read_field in provider_mutation_permit_bridge_forwards_exactly_once
    let args = permit_read_target(pool);
    assert(args@ == pool@);
}

pub fn check_authority_observation(target: &WarmPoolTarget, lease: &PoolOpLease)
    requires target.status is Retired, target.op_lease.is_none(),
{
    let failed = observe_provider_authority(Err(&7u8), lease, 10);
    let absent = observe_provider_authority::<u8>(Ok(None), lease, 10);
    assert(failed.refusal == Some(Refusal::ReadFailed) && absent.refusal == Some(Refusal::TargetAbsent)); // checks authority_observation_rule with check_authority_observation in provider_authority_keeps_receipt_and_refusal_order
    assert(failed.current_fence.is_none() && failed.remaining_ms.is_none());
    assert(absent.current_fence.is_none() && absent.remaining_ms.is_none());
    let retired = observe_provider_authority::<u8>(Ok(Some((target, 17))), lease, 10);
    assert(retired.refusal == Some(Refusal::Retired));
    assert(retired.current_fence == Some(17) && retired.remaining_ms.is_none());
}

pub fn check_authority_payload<R, E>(record: R, error: E) {
    let failed = split_authority_read::<u8, _>(Err(7u64));
    assert(failed.0.is_none() && failed.1 == Some(7)); // checks authority_read_payload_rule with check_authority_payload in provider_authority_keeps_receipt_and_refusal_order
    let absent = split_authority_read::<u8, u64>(Ok(None));
    assert(absent.0.is_none() && absent.1.is_none());
    let present = split_authority_read::<_, E>(Ok(Some(record)));
    assert(present.0 == Some(record) && present.1.is_none());
    let rejected = split_authority_read::<R, _>(Err(error));
    assert(rejected.0.is_none() && rejected.1 == Some(error));
}

pub fn check_authority_refusal<R, E, S>(authority: Authority<R, E, S>, fallback: Refusal) {
    let before = Authority::<u8, u64, i64> {
        source: "read",
        refusal: Some(Refusal::ReadFailed),
        record: None,
        error: Some(7),
        current_fence: None,
        remaining_ms: None,
        read_at: 11,
    };
    let refused = refuse_authority(before, Refusal::AdmissionRefused);
    assert(refused.refusal == Some(Refusal::ReadFailed)); // checks authority_refusal_rule with check_authority_refusal in provider_authority_keeps_receipt_and_refusal_order
    assert(refused.error == Some(7) && refused.read_at == 11);
    let result = refuse_authority(authority, fallback);
    assert(match authority.refusal {
        None => result.refusal == Some(fallback),
        Some(previous) => result.refusal == Some(previous),
    });
    assert(result.record == authority.record && result.error == authority.error
        && result.source@ == authority.source@ && result.read_at == authority.read_at
        && result.current_fence == authority.current_fence
        && result.remaining_ms == authority.remaining_ms);
}

pub fn check_authority_verdict(authority: &Authority<u8, u64, i64>) {
    let held = Authority::<u8, u64, i64> {
        source: "read",
        refusal: None,
        record: Some(9),
        error: None,
        current_fence: Some(1),
        remaining_ms: Some(5000),
        read_at: 11,
    };
    let tag = authority_verdict(held.refusal);
    assert(tag@ == "held"@); // checks authority_verdict_rule with check_authority_verdict in provider_authority_keeps_receipt_and_refusal_order
    let refused = refuse_authority(held, Refusal::AdmissionRefused);
    let tag = authority_verdict(refused.refusal);
    assert(tag@ == "admission_refused"@);
    let tag = authority_verdict(authority.refusal);
    assert((tag@ == "held"@) == authority.refusal.is_none());
}

pub fn check_custody_label() {
    let tag = Refusal::RetirementStarted.as_str();
    assert(tag@ == "retirement_started"@); // checks custody_refusal_label with check_custody_label in promotion_writes::custody_telemetry_preserves_the_nine_refusal_labels
}

pub fn check_custody_fence(lease: &PoolOpLease, last_fence: u64)
    requires lease_identity(lease).2 == 7,
{
    let read = current_fence(3, Some(lease));
    assert(read == 7); // checks custody_fence with check_custody_fence in promotion_writes::custody_refuses_in_order_and_keeps_the_half_lease_boundary
    let settled = current_fence(9, None);
    assert(settled == 9);
    let current = current_fence(last_fence, Some(lease));
    assert(current >= last_fence && current >= 7);
}

pub fn check_custody_remaining(until: i64, now: i64) {
    let saturated = remaining_ms(i64::MAX, i64::MIN);
    assert(saturated == i64::MAX); // checks custody_remaining with check_custody_remaining in promotion_writes::custody_refuses_in_order_and_keeps_the_half_lease_boundary
    let overdue = remaining_ms(i64::MIN, i64::MAX);
    assert(overdue == i64::MIN);
    let within = remaining_ms(5000, 2501);
    assert(within == 2499);
    let remaining = remaining_ms(until, now);
    assert((remaining < 0) == (until < now));
}

pub fn check_custody_margin(less: i64, more: i64)
    requires less <= more,
{
    let exact = has_provider_margin(2500);
    let below = has_provider_margin(2499);
    assert(exact && !below); // checks custody_margin with check_custody_margin in promotion_writes::custody_refuses_in_order_and_keeps_the_half_lease_boundary
    let first = has_provider_margin(less);
    let second = has_provider_margin(more);
    assert(first ==> second);
}

pub fn check_provider_custody(pool: &WarmPoolTarget, lease: &PoolOpLease)
    requires pool.status is Retired,
{
    let retired = decide(Some((pool, u64::MAX)), lease, i64::MAX);
    assert(retired == Err(Refusal::Retired)); // checks provider_write_custody with check_provider_custody in promotion_writes::custody_refuses_in_order_and_keeps_the_half_lease_boundary
    let missing = decide(None, lease, 0);
    assert(missing == Err(Refusal::TargetAbsent));
}

pub fn check_live_provider_custody(pool: &WarmPoolTarget, lease: &PoolOpLease)
    requires pool.status is Active, pool.op_lease.is_some(),
        lease_identity(&(pool.op_lease->Some_0)).0 == lease_identity(lease).0,
        lease_identity(&(pool.op_lease->Some_0)).2 == lease_identity(lease).2,
        lease_custody(&(pool.op_lease->Some_0)).1 == 5000,
{
    let exact = decide(Some((pool, 0)), lease, 2500);
    let below = decide(Some((pool, 0)), lease, 2501);
    assert(exact == Ok(()) && below == Err(Refusal::LeaseLapsing));
}

pub fn check_promotion_request() {
    proof! {
        reveal_strlit("candidate");
        reveal_strlit("member");
        reveal_strlit("");
    }
    let exact = valid_request("candidate", "member", 0);
    let negative = valid_request("candidate", "member", -1);
    let absent = valid_request("candidate", "", 0);
    assert(exact && !negative && !absent); // checks promotion_request with check_promotion_request in promotion_writes::promotion_snapshot_checks_identity_and_status_before_assigning_writes
}

pub fn check_promotion_activation(pool: &WarmPoolTarget)
    requires pool.status is Preparing, pool.mode is LaneDefault, !pool.lane_machine,
{
    let written = plan_activation(WarmPoolLane::Agent, pool, "active", "active");
    let wrong_lane = plan_activation(WarmPoolLane::Machine, pool, "active", "active");
    assert(written == Ok(Some(WarmPoolStatus::Preparing)) && wrong_lane == Err(ActivationRefusal::WrongTarget)); // checks promotion_activation with check_promotion_activation in promotion_writes::promotion_snapshot_checks_identity_and_status_before_assigning_writes
}

pub fn check_distinct_predecessor() {
    proof! {
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let different = distinct_predecessor(Some("old"), "new");
    let same = distinct_predecessor(Some("new"), "new");
    assert(different matches Some(id) && id@ == "old"@ && same is None); // checks promotion_predecessor with check_distinct_predecessor in promotion_writes::promotion_snapshot_checks_identity_and_status_before_assigning_writes
}

pub fn check_observed_drain(pool: &WarmPoolTarget)
    requires pool.pool_id@ == "old"@, pool.status is Active,
{
    proof! {
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let old = observed_drain_status("old", pool);
    let new = observed_drain_status("new", pool);
    assert(old == Some(WarmPoolStatus::Active) && new is None); // checks promotion_drain_status with check_observed_drain in promotion_writes::promotion_snapshot_checks_identity_and_status_before_assigning_writes
}

pub fn check_promotion_cooldown() {
    let planned = plan_drain("old", WarmPoolStatus::Active, 900, 120_000);
    let overflow = plan_drain("old", (), i64::MAX, 1);
    assert(planned matches Ok(plan) && plan.pool_id@ == "old"@ && plan.guard is Active && plan.eligible_after_ms == 120_900 && overflow is Err); // checks promotion_drain_deadline with check_promotion_cooldown in promotion_writes::promotion_write_order_keeps_the_lane_first_and_drain_last
}

pub fn check_promotion_writes() {
    use WarmPoolStatus::*;
    let drain = PromotionDrain { pool_id: "old", guard: Active, eligible_after_ms: 120_900 };
    let writes = plan_writes(Some(Preparing), Some(drain));
    assert(writes@[0] matches Some(PromotionWrite::PublishLane)); // checks promotion_write_order with check_promotion_writes in promotion_writes::promotion_write_order_keeps_the_lane_first_and_drain_last
    assert(writes@[1] matches Some(PromotionWrite::Activate { from: Preparing, to: Active }));
    assert(writes@[2] matches Some(PromotionWrite::Drain { pool, to: Draining, target_replicas: 0, revision_delta: 1 }) && pool == drain);
    let empty = plan_writes::<()>(None, None);
    assert(empty@[0] matches Some(PromotionWrite::PublishLane) && empty@[1] is None && empty@[2] is None);
}

pub fn check_prepared_pass_labels() {
    use PreparedPassCause::*;

    let startup = Startup.as_str();
    let tick = SafetyTick.as_str();
    let consumption = Consumption.as_str();
    let reflector = Reflector.as_str();
    let cutover = Cutover.as_str();
    let relay = Relay.as_str();
    assert(startup@ == "startup"@ && tick@ == "safety_tick"@ && consumption@ == "consumption"@ && reflector@ == "reflector"@ && cutover@ == "cutover"@ && relay@ == "relay"@); // checks prepared_pass_cause_tag with check_prepared_pass_labels in cause_tags_and_traits_keep_their_public_contract
}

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

pub fn check_operator_selection(lane: &LaneRelease)
    requires lane.release_seq == 3, lane.candidate.is_none(),
{
    let selected = plan_operator_selection(lane, "pool-b", "image-b", 0);
    let plan = selected.unwrap();
    assert(plan.release_seq == 4 && plan.pool_id@ == "pool-b"@ && plan.image@ == "image-b"@ && plan.replicas == 0 && plan.drain_candidate.is_none()); // checks operator_selection with check_operator_selection in operator_selection_publishes_the_new_pool_and_clears_a_distinct_candidate
}

pub fn check_previous_pool() {
    proof! {
        reveal_strlit("pool-a");
        reveal_strlit("pool-b");
    }
    let plan = plan_previous_pool(Some(("pool-a", 1000)), "pool-b");
    assert(plan matches PreviousPoolAction::Disable { replicas: 0 }); // checks previous_pool_action with check_previous_pool in operator_selection_publishes_the_new_pool_and_clears_a_distinct_candidate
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

pub fn check_pointer_digest_bytes(bytes: &[u8])
    requires bytes@.len() == 0,
{
    let accepted = digest_bytes(bytes);
    assert(!accepted); // checks digest_bytes_rule with check_pointer_digest_bytes in pointer_digest_requires_exact_lowercase_hex_form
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

pub fn check_admission_defaults() {
    let state = WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::OperatorCustom);
    assert(state.active_claims == 0 && state.status is Active && state.mode is OperatorCustom); // checks admission_defaults with check_admission_defaults in warm_pool::admission_constructor_and_durable_lease_defaults
}

pub fn check_resize_capacity() {
    let state = WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault);
    let allowed = decide_admission(state, WarmPoolAdmissionRequest::Resize { target_replicas: 1000 });
    assert(allowed is Admit); // checks pool_resize with check_resize_capacity in warm_pool::matrix::resize_respects_lane_minimum_bounds_and_cold_pool_zero_replica_rule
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

pub fn check_release_image_pin(image: &str)
    requires image.spec_bytes().len() == 14,
{
    let accepted = pinned_image(image);
    assert(!accepted); // checks pinned_image_rule with check_release_image_pin in released_runtime::bootstrap_requires_a_pinned_image
}

pub fn check_release_validation(record: &ReleasedLaneRecord)
    requires record.revision == 0,
{
    let invalid = record.validate();
    assert(invalid matches Err(ReleasedRuntimeRefusal::Invalid)); // checks validate_release with check_release_validation in released_runtime::bootstrap_requires_a_pinned_image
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

pub fn check_failpoint_tag() {
    let tag = WarmPoolPoint::LaneBeforePromote.as_str();
    assert(tag@ == "wp.lane.before_promote"@); // checks point_label with check_failpoint_tag in qualification_labels_and_pool_operation_budgets_are_stable
}

pub fn check_claim_lease_key(claim: &PoolClaimLease)
    requires claim.claim_key@.len() == 0,
{
    proof! { assert(claim.claim_key@ =~= Seq::<char>::empty()); }
    let refused = claim.validate();
    assert(refused matches Err(WarmPoolModelError::InvalidSha256(_))); // checks claim_lease_validation with check_claim_lease_key in warm_pool::pool_claim_lease_validates_identity_and_fence
}

pub fn check_lane_tag() {
    let label = WarmPoolLane::Machine.as_str();
    assert(label@ == "machine"@); // checks lane_tag with check_lane_tag in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_lane_flag() {
    let lane = WarmPoolLane::from_lane_machine(true);
    assert(lane is Machine); // checks lane_from_flag with check_lane_flag in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_machine_lane() {
    let machine = WarmPoolLane::Agent.is_machine();
    assert(!machine); // checks machine_lane with check_machine_lane in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_lane_shard() {
    let bucket = WarmPoolLane::Machine.shard_id();
    assert(bucket == 900); // checks lane_shard with check_lane_shard in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_mode_tag() {
    let label = WarmPoolMode::LaneDefault.as_str();
    assert(label@ == "lane_default"@); // checks mode_tag with check_mode_tag in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_status_tag() {
    let label = WarmPoolStatus::Preparing.as_str();
    assert(label@ == "preparing"@); // checks status_tag with check_status_tag in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_status_claims() {
    let allowed = WarmPoolStatus::Draining.accepts_claims();
    assert(!allowed); // checks status_accepts_claims with check_status_claims in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_terminal_status() {
    let terminal = WarmPoolStatus::Removing.is_terminal();
    assert(!terminal); // checks status_terminal with check_terminal_status in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_status_empty() {
    let requires_empty = WarmPoolStatus::Removing.requires_zero_active_claims();
    assert(requires_empty); // checks status_requires_empty with check_status_empty in warm_pool::enum_wire_representations_match_storage_contract
}

pub fn check_target_deadline(pool: &WarmPoolTarget)
    requires pool.status is Active, pool.mode is OnDemandCold, pool.active_claims == 0,
        pool.last_detached_at_ms == i64::MAX, pool.idle_ttl_ms.is_none(),
{
    let deadline = pool.cold_idle_deadline_ms();
    assert(deadline == Some(i64::MAX)); // checks cold_deadline with check_target_deadline in warm_pool::cold_idle_deadline_is_last_detach_plus_ttl_only_for_unclaimed_active_cold_pools
}

pub fn check_target_expiry(pool: &WarmPoolTarget)
    requires pool.status is Active, pool.mode is OnDemandCold, pool.active_claims == 0,
        pool.last_detached_at_ms == 5000, pool.idle_ttl_ms.is_none(),
{
    let expired = pool.is_cold_idle_expired(305000);
    assert(expired); // checks cold_expiry with check_target_expiry in warm_pool::cold_idle_deadline_is_last_detach_plus_ttl_only_for_unclaimed_active_cold_pools
}

pub fn check_target_removal(pool: &WarmPoolTarget)
    requires pool.status is Draining, pool.active_claims == 1,
{
    let ready = pool.is_ready_for_removal();
    assert(!ready); // checks ready_to_remove with check_target_removal in warm_pool::warm_pool_target_validates_invariants_and_roundtrips_json
}

pub fn check_target_cooldown(pool: &WarmPoolTarget)
    requires pool.retire_eligible_after_ms == Some(121000),
{
    let ready = pool.is_superseded_cooldown_elapsed(121000);
    assert(ready); // checks cooldown_elapsed with check_target_cooldown in warm_pool::warm_pool_target_validates_invariants_and_roundtrips_json
}

pub fn check_target_lane(pool: &WarmPoolTarget)
    requires !pool.lane_machine,
{
    let lane = pool.lane();
    assert(lane is Agent); // checks target_lane with check_target_lane in warm_pool::warm_pool_target_validates_invariants_and_roundtrips_json
}

pub fn check_promotion_custody() {
    let missing = select_promotion_lease(None, Some(1), "a");
    assert(missing matches Err(PromotionLeaseRefusal::Superseded)); // checks promotion_lease_action with check_promotion_custody in promotion_custody_checks_the_fence_before_selecting_the_owner
}

pub fn check_custody_takeover() {
    let lease = fresh_lease();
    let same = lease.take_over("member".to_owned(), 5000);
    assert(same is None); // checks lease_takeover with check_custody_takeover in warm_pool::admission_constructor_and_durable_lease_defaults
}

pub fn check_custody_reacquire() {
    let lease = fresh_lease();
    let early = lease.reacquire_expired(4999);
    assert(early is None); // checks lease_reacquire with check_custody_reacquire in warm_pool::admission_constructor_and_durable_lease_defaults
}

pub fn check_custody_promotion() {
    proof! { reveal_strlit("member"); }
    let lease = fresh_lease();
    let now = lease.advance_for_promotion("member".to_owned(), 20_000).unwrap();
    assert(lease_data(&now, 2, 25_000, 50_000)); // checks lease_promotion with check_custody_promotion in warm_pool::pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire
}

pub fn check_custody_clone(before: &Option<PoolOpLease>)
    requires before.is_some(),
{
    let copied = copy_lane_lease(before);
    assert(copied is Some); // checks optional_lease_copy with check_custody_clone in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
    assert(copied matches Some(lease) && lease_identity(&lease) == lease_identity(&(before->Some_0)) && lease_custody(&lease) == lease_custody(&(before->Some_0)));
}

pub fn check_custody_origin() {
    proof! { reveal_strlit("member"); }
    let lease = fresh_lease();
    let updated = lease.reacquire_expired(5000).unwrap();
    let original = updated.originating_fence();
    assert(original == 1); // checks source_fence with check_custody_origin in warm_pool::pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire
}

pub fn check_promotion_budget() {
    let millis = budget_ms(PoolOpKind::PromoteCandidate);
    assert(millis == 30000); // checks deadline_budget with check_promotion_budget in qualification_labels_and_pool_operation_budgets_are_stable
}

pub fn check_custody_owner(lease: &PoolOpLease, member: String)
    requires lease_identity(lease).2 == 1, member@ == lease_custody(lease).0,
{
    let ghost owner = member@;
    let updated = advance_custody(lease, member, 1000);
    assert(updated matches Some(next) && lease_identity(&next).2 == 2 && lease_custody(&next).0 == owner && lease_custody(&next).1 == 6000); // checks custody_change with check_custody_owner in warm_pool::pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire
}

pub fn check_effect_input(lease: &PoolOpLease, pool: String) {
    let ghost input = pool@;
    let output = effect_identity(lease, pool);
    assert(output.0@ == input && output.1@ == lease_identity(lease).0 && output.2 == lease_identity(lease).3.unwrap_or(lease_identity(lease).2)); // checks effect_input with check_effect_input in warm_pool::pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire
}

pub fn check_lease_deadline_overflow() {
    let expiration = lease_expiry(i64::MAX);
    assert(expiration is None); // checks lease_expiration with check_lease_deadline_overflow in warm_pool::admission_constructor_and_durable_lease_defaults
}

fn fresh_lease() -> (lease: PoolOpLease)
    ensures lease_data(&lease, 1, 5000, 900000), initial_lease(&lease),
{
    proof! {
        reveal_strlit("op");
        reveal_strlit("member");
    }
    PoolOpLease::successor(None, "op".to_owned(), PoolOpKind::PrepareCandidate, "member".to_owned(), 0).unwrap()
}

spec fn initial_lease(lease: &PoolOpLease) -> bool {
    lease_identity(lease).0 == "op"@ && lease_identity(lease).3.is_none() && lease_custody(lease).0 == "member"@
}

spec fn lease_data(lease: &PoolOpLease, fence: u64, expires: i64, deadline: i64) -> bool {
    lease_identity(lease).2 == fence && lease_custody(lease).1 == expires && lease_custody(lease).2 == deadline
}

pub fn check_candidate_expiry(candidate: &LaneCandidateRelease) {
    let expired = candidate.is_expired(candidate.deadline_at_ms);
    assert(expired); // checks candidate_expiry with check_candidate_expiry in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
}

pub fn check_candidate_construction() {
    let overflowed = LaneCandidateRelease::new("new".to_owned(), "runtime".to_owned(), 1, i64::MAX);
    assert(overflowed is Err); // checks candidate_construction with check_candidate_construction in warm_pool::candidate_validation_orders_refusals_and_accepts_a_zero_window
}

pub fn check_candidate_validation(candidate: &LaneCandidateRelease)
    requires candidate.pool_id@.len() == 0,
{
    let invalid = candidate.validate();
    assert(invalid == Err(WarmPoolModelError::EmptyField("candidate.pool_id"))); // checks candidate_validation with check_candidate_validation in warm_pool::candidate_validation_orders_refusals_and_accepts_a_zero_window
}

pub fn check_lane_bootstrap() {
    let lane = LaneRelease::bootstrap(WarmPoolLane::Machine);
    assert(lane.release_seq == 0); // checks lane_bootstrap with check_lane_bootstrap in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
    assert(lane.active_default_pool_id is None && lane.candidate is None);
}

pub fn check_lane_staging(lane: &LaneRelease)
    requires lane.shard_id >= 1024,
{
    let staged = lane.stage_candidate("new".to_owned(), "runtime".to_owned(), 0);
    assert(staged matches Err(WarmPoolModelError::ShardMismatch { actual, .. }) && actual == lane.shard_id); // checks stage_release with check_lane_staging in warm_pool::candidate_validation_orders_refusals_and_accepts_a_zero_window
}

pub fn check_lane_validation(lane: &LaneRelease)
    requires lane.shard_id >= 1024,
{
    let invalid = lane.validate();
    assert(invalid matches Err(WarmPoolModelError::ShardMismatch { actual, .. }) && actual == lane.shard_id); // checks lane_validation with check_lane_validation in warm_pool::candidate_validation_orders_refusals_and_accepts_a_zero_window
}

pub fn check_lane_promotion_validation(lane: &LaneRelease) {
    let past = lane.validate_candidate_promotion("new", lane.release_seq, 0);
    assert(past matches Err(CandidatePromotionError::StaleReleaseSeq)); // checks promotion_validation with check_lane_promotion_validation in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
}

pub fn check_lane_reference(lane: &LaneRelease)
    requires lane.active_default_pool_id.is_none(), lane.candidate.is_none(),
{
    let present = lane.is_pool_referenced("new");
    assert(!present); // checks pool_reference with check_lane_reference in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
}

pub fn check_lane_status() {
    let text = LaneReleaseStatus::Active.as_str();
    assert(text@ == "active"@); // checks lane_release_label with check_lane_status in warm_pool::lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline
}

pub fn check_selected_pool(target: &WarmPoolTarget) {
    let empty_cpu = matches_selected_pool(WarmPoolLane::Agent, "pool", Some("runtime"), target, "runtime", SelectedPoolShape {
        id: "pool", image: "runtime", cpu_millis: 0, memory_mib: 10,
    });
    assert(!empty_cpu); // checks selected_pool_matches with check_selected_pool in captured_selection_checks_identity_shape_and_resources
}

pub fn check_target_shard_validation(pool: &WarmPoolTarget)
    requires pool.shard_id == 1024, pool.pool_id@.len() > 0,
{
    let result = validate_with_shard(pool, 157);
    assert(result == Err(WarmPoolModelError::ShardMismatch { expected: 157, actual: 1024 })); // checks target_validation with check_target_shard_validation in warm_pool::warm_pool_target_validates_invariants_and_roundtrips_json
}

pub fn check_signed_sequence_limit() {
    let next = next_signed_u64(9223372036854775807u64);
    assert(next is None); // checks signed_successor with check_signed_sequence_limit in warm_pool::lane_release_sequence_exhaustion_preserves_the_selected_pool
}

pub fn check_empty_identifier(value: &str)
    requires value@.len() == 0,
{
    let result = require_non_empty(value, "pool_id");
    assert(result == Err(WarmPoolModelError::EmptyField("pool_id"))); // checks nonempty_value with check_empty_identifier in warm_pool::pool_claim_lease_validates_identity_and_fence
}

pub fn check_empty_digest_field(value: &str)
    requires value.spec_bytes().len() == 0,
{
    let result = require_sha256_hex(value, "claim_key");
    assert(result == Err(WarmPoolModelError::InvalidSha256("claim_key"))); // checks sha256_text with check_empty_digest_field in warm_pool::pool_claim_lease_validates_identity_and_fence
}

pub fn check_signed_field_limit() {
    let result = require_signed_u64(9223372036854775808u64, "release_seq");
    assert(result == Err(WarmPoolModelError::SignedRangeOverflow("release_seq"))); // checks signed_value with check_signed_field_limit in warm_pool::lane_release_sequence_exhaustion_preserves_the_selected_pool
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
