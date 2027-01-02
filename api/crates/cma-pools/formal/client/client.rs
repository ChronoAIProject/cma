use cma_pools::{plan_prepared_completion, prepared_completion_retries, prepared_home_authority, prepared_runtime_authority, PreparedCompletionEvidence, PreparedHomeEffect, PreparedHomeEvidence, PreparedNativeClaim, PreparedRetryObservation, PreparedRuntimeHome};
use cma_pools::provision_route::{absent_pool_route, awaited_cold_pool, awaits_first_default, claim_refusal, cold_refusal, failed_adoption, failed_detach_cleans_up, pool_hit_label, AbsentPoolRoute, AdoptionFailure, ClaimRefusal, ColdRefusal, FailedAdoption, StagedDefault, StoreFailure};
use cma_pools::member_custody::{create_receipt_belongs, install_matches_plan, agent_adoption, asks_first_workspace, prepared_workspace_counts, reserved_workspace, AdoptingSandbox, AgentAdoption, AgentRequest, MemberWorkspace, WaitingWorkspace, claim_cleanup, machine_origin_proved, member_belongs, prepared_install_reusable, reserved_agent, same_member_runtime, same_optional_text, AskingSandbox, ClaimCleanup, FirstCredential, HomeStorage, MemberAgent, MemberHome, MemberOwner, MemberRuntime, PreparedMachine, RetainedMachine};
use cma_sandbox_domain::{lease::MajorOpKind, status::{SandboxStatus, WorkspaceStatus}, OpExecPhase};
use cma_pools::prepared_retirement::{cleanup_read_repeats, home_cleanup, retirement_gate, HomeCleanup, RetirementGate, RetiringHome};
use cma_pools::lane_default::{first_image, retarget_keeps_operator, retarget_request_valid};
use cma_pools::operator_write::{existing_pool_agrees, operator_replay, operator_request_complete, replaced_pool_agrees, resize_admitted, resize_selection, resize_start, selected_configuration_agrees, selected_size_valid, selection_step, OperatorReplay, OperatorRequest, ResizeSelection, ResizeStart, SelectionStep, ServingPool, StoredShape as OperatorStoredShape, StoredSize};
use cma_pools::predecessor_retirement::{claim_absence_proved, cleanup_fields_kept, cleanup_identities_missing, cleanup_waits, detached_member_agrees, predecessor_guard, predecessor_owner_refusal, predecessor_refusal, predecessor_step, retirement_step, CleanupReceipt, DetachedMember, DetachedRow, EndedClaim, PredecessorGuard, PredecessorRefusal, PredecessorStep, RetirementDebt, RetirementStep};
use cma_pools::spare_retirement::{RetiringSpare, StoredSpare, names_row, recount_spares, retirable_spare, retiring_spares, spare_may_go};
use cma_pools::target_operation::{cold_target_initial_idle_ttl, cold_target_request_complete, cold_target_reusable, finished_request, observation_write, operation_names_complete, ColdTargetRequest, FinishedRequest};
use cma_pools::warm_pool::{lease_fault, target_lease_step, LeaseFault, TargetLeaseStep};
use cma_pools::text_order::{text_after};
use cma_pools::writable_shape_scan::{cold_target, fits_request, leaving_target, outranks, selected_default, serves_lane, shape_choice, shape_scan_holds, shape_scan_step_rule, stored_generation, StoredShape, WritableShapeScan, WritableShapeStep};
use cma_pools::{WritablePoolShape, WritableShapeRow, finish_writable_pool, observe_occupied_pool_generation, plan_writable_shape_row, prefer_cold_pool};
use cma_pools::{pool_claim_bulk_applied, PoolClaimBulkEffect};
use cma_pools::{plan_pool_lease_cas, pool_lease_successor, PoolLeasePredecessor, PoolLeaseRevision};
use cma_pools::{pool_lease_write_step, PoolLeaseFenceReadback, PoolLeaseWriteStep};
use cma_pools::{admit_fast_pool_claim, FastPoolClaimInput};
use cma_pools::armed_wake::{wake_registration, WakeWait};
use cma_pools::qualification_read::qualified_target_id;
use cma_pools::{non_retired_pool_statuses, target_scan_should_yield};
use cma_pools::{plan_predecessor_claim_lease, plan_prepared_pool_claim_lease, pool_claim_lease_matches, PoolClaimLeaseIdentity, PoolClaimLeaseLookup, PredecessorClaimLeaseLookup};
use cma_pools::{mutation_permit_replicas, pending_mutation_permit, plan_mutation_permit_admission};
use cma_pools::{pool_op_kind_label, pool_op_lease_fences, pool_op_phase_label};
use cma_pools::{lane_activation_write_matched, plan_lane_activation_selection, plan_lane_bootstrap, LaneActivationSelection};
use cma_pools::{plan_lane_retarget_update, LaneRetargetObservation};
use cma_pools::{pool_lane_count, pool_lane_from_label, stored_pool_lane_is_active};
use cma_pools::{pool_target_durable_fence, pool_target_mode_from_label, pool_target_read_revision, pool_target_status_from_label, pool_target_write_revision};
use cma_pools::{pool_admin_receipt_expires_at, pool_admin_receipt_selection, AdminPoolWriteKind};
use cma_pools::{pool_signed_bson_field, pool_unsigned_bson_field};
use cma_pools::{select_managed_agent_release, select_released_snapshot, ReleasedRuntimeChoice};
use cma_pools::warm_pool::PermitAdmission;
use cma_pools::prepared_ready_health::{health_runner_installed, ready_health_step, ReadyHealthStep};
use cma_pools::prepared_plan_set::{
    prepared_lane_config, prepared_machine_config, prepared_release_matches, prepared_release_plan, prepared_selected_capacity,
    validate_prepared_lane_target, PreparedLaneReleaseChanged, PreparedLaneTargetError, PreparedPlans,
};
use cma_pools::admin_view::{admin_lane_matches, project as project_admin_view, serves_lane as serves_admin_lane, AdminWatch};
use cma_pools::mutation_permit_bridge::{permit_admission_args, permit_read_target, permit_settlement_args, MutationRequest};
use cma_pools::warm_pool::PoolMutationPermit;
use cma_pools::abort_cleanup::{abort_cleanup_action, AbortCleanupAction};
use cma_pools::claim_cleanup_policy::{authorize_claim_detach_pool, cleanup_pool_id_valid, pool_claim_detach_write, CleanupLeasePoolError, PoolClaimDetachKind};
use cma_pools::claim_cleanup_policy::{
    pool_claim_cleanup_step, pool_write_matched, PoolClaimCleanupStep, PoolClaimFinish,
};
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
use cma_pools::reconcile_pool_policy::{
    lane_references_pool, plan_candidate_withdrawal, plan_drain_claim_diagnostic, plan_pool_drain, plan_pool_serve,
    plan_pool_status_write, plan_withdrawn_candidate_drain, pool_reconcile_stage,
    pool_scale_down_holds_claims, CandidateWithdrawal, DrainClaimDiagnosticPlan, PoolDrainPlan,
    PoolReconcileStage, PoolServePlan, PoolStatusWrite, PoolStatusWritePlan,
};
use cma_pools::reconcile_pool_policy::PoolObservation;
use cma_pools::release_step::{
    active_candidate_deadline_ms, expired_lane_release_suppressed, lane_candidate_readiness,
    lane_default_needs_retarget, lane_generation_step, next_sleep_ms, LaneStep,
};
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
    can_finish_prepared_work, lease_custody, lease_identity, merge_cause, prepared_pass_merge,
    prepared_timestamp_millis, prepared_write_matched, PreparedPassCause, WarmSandboxState,
};
use cma_pools::{
    normalize_pool_claim_name, plan_claim_target_admission, plan_pool_claim_parent_receipt,
    pool_claim_adopted_evidence, pool_claim_adoption_matches, pool_claim_replay_matches, ClaimBootstrapLane, ClaimTargetAdmission, PoolClaimFenceReadback,
    PoolClaimIdentity, PoolClaimParentDecision, PoolClaimParentReceipt, PoolClaimParentWrite,
};
use cma_pools::{plan_pool_claim_custody, PoolClaimCustodyDecision};
use cma_types::OutboxStatus;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

use cma_pools::metrics_policy::{draining_age_ms, observed_ready_replicas};

use cma_pools::target_step::{target_retry_at_ms, target_revisit_wait_ms, PoolStep};

use cma_pools::cold_activation_policy::{
    cold_activation_complete, cold_target_is_active, usable_cold_observation, ColdProviderObservation,
};

use cma_pools::cold_generation::{cold_generation_step, ColdGenerationStep};

use cma_pools::desired_release::{desired_release_plan, inventory_capacity, DesiredReleasePlan};

use cma_pools::cold_provision::{cold_provision_owner, cold_target_needs_wake};

use cma_pools::transaction_retry::{pool_retry_allowed, pool_retry_delay, PoolRetryDelay, PoolRetryJitter};

use cma_pools::canary_grant::{
    canonical_canary_digest, canary_expiry_fence, canary_grant_matches, canary_issuance_input, canary_issuance_revision,
    canary_policy_write, canary_revision_successor, canary_revocation_matches, unique_canary_receipt,
    CanaryExpiryFence, CanaryGrantIdentity, CanaryGrantIssuance, CanaryGrantRecord, CanaryGrantState,
    CanaryPolicyWrite, CanaryRevocationIdentity, DuplicateCanaryReceipt,
};

use cma_pools::startup_policy::{initial_sync_outcome, lane_seed_outcome, InitialSync};
use cma_pools::ready_probe_policy::{should_retry_ready_probe, ReadyProbeErrorKind, ReadyProbeStage};

use cma_pools::runtime_activity_collection_policy::{
    contains_runtime_activity_collection, other_runtime_activity_collections_are_distinct,
    valid_runtime_activity_collection_inventory, ObservedCollectionIdentity,
};

use cma_pools::runtime_activity_lease_policy::{
    runtime_activity_lease_kind_allowed, valid_runtime_activity_lease, valid_runtime_activity_lease_bounds,
    ActivityLeaseSubject,
};

use cma_pools::runtime_activity_update_settlement::{
    runtime_activity_update_phase, runtime_activity_update_receipt_matches, runtime_activity_update_settled,
    RuntimeActivityUpdateLease,
    RuntimeActivityUpdateReceipt,
};

use cma_pools::canary_policy_fields::{canary_policy_authorizes, CanaryPolicyObservation};

verus! {

pub fn check_ready_probe_retry(stage: ReadyProbeStage, error: ReadyProbeErrorKind) {
    let waiting_runtime = should_retry_ready_probe(ReadyProbeStage::Runtime, ReadyProbeErrorKind::ClaimWaiting);
    let waiting_session = should_retry_ready_probe(ReadyProbeStage::Session, ReadyProbeErrorKind::ClaimWaiting);
    let unavailable = should_retry_ready_probe(ReadyProbeStage::Session, ReadyProbeErrorKind::Unavailable);
    let refused = should_retry_ready_probe(ReadyProbeStage::Runtime, ReadyProbeErrorKind::Refused);
    let general = should_retry_ready_probe(stage, error);
    assert(waiting_runtime && !waiting_session && unavailable && !refused && (general <==> (error is Unavailable || (error is ClaimWaiting && stage is Runtime)))); // checks ready_probe_retry_rule as ready-probe-retry with check_ready_probe_retry in ready_probe::ready_probe_retries_only_the_exact_stage_and_error
}

pub fn check_pool_retry_jitter() {
    let first = PoolRetryJitter::First.micros(1);
    let second = PoolRetryJitter::Second.micros(1);
    let wrapped = PoolRetryJitter::First.micros(u64::MAX);
    assert(first == 237 && second == 501 && wrapped == 279); // checks pool_retry_jitter_rule as pool-retry-jitter with check_pool_retry_jitter in transaction_retry::pool_transaction_retry_keeps_exact_delays_and_limits
}

pub fn check_pool_retry_delay(attempt: usize)
    requires attempt >= 3,
{
    let immediate = pool_retry_delay(0);
    let first = pool_retry_delay(1);
    let second = pool_retry_delay(2);
    let standard = pool_retry_delay(attempt);
    assert(immediate is Immediate && first == PoolRetryDelay::Jitter(PoolRetryJitter::First) && second == PoolRetryDelay::Jitter(PoolRetryJitter::Second) && (standard matches PoolRetryDelay::Standard(offset) && offset as int + 2 == attempt as int)); // checks pool_retry_delay_rule as pool-retry-delay with check_pool_retry_delay in transaction_retry::pool_transaction_retry_keeps_exact_delays_and_limits
}

pub fn check_pool_retry_allowed(attempt: usize, limit: usize) {
    let before_last = pool_retry_allowed(6, 8, true);
    let last = pool_retry_allowed(7, 8, true);
    let terminal = pool_retry_allowed(0, 8, false);
    let empty = pool_retry_allowed(0, 0, true);
    let allowed = pool_retry_allowed(attempt, limit, true);
    assert(before_last && !last && !terminal && !empty && (allowed <==> attempt as int + 1 < limit as int)); // checks pool_retry_allowed_rule as pool-retry-allowed with check_pool_retry_allowed in transaction_retry::pool_transaction_retry_keeps_exact_delays_and_limits
}

pub fn check_canonical_canary_digest(digest: &str)
    requires digest.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < 64 ==>
            (48 <= #[trigger] digest.spec_bytes()[i] <= 57 || 97 <= digest.spec_bytes()[i] <= 102),
{
    let canonical = canonical_canary_digest(digest);
    let absent = canonical_canary_digest("");
    proof! { reveal_strlit(""); }
    assert(canonical && !absent); // checks canonical_canary_digest_rule as canonical-canary-digest with check_canonical_canary_digest in canary_grant::canary_consent_keeps_its_exact_format
}

pub fn check_canary_grant_matches(grant: &CanaryGrantRecord<'_>)
    requires grant.state is Issued, grant.identity.policy_revision == 4,
        grant.consent_sha256.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < 64 ==>
            (48 <= #[trigger] grant.consent_sha256.spec_bytes()[i] <= 57
                || 97 <= grant.consent_sha256.spec_bytes()[i] <= 102),
{
    let accepted = canary_grant_matches(grant, &grant.identity);
    let stale = CanaryGrantIdentity { policy_revision: 3, ..grant.identity };
    let refused = canary_grant_matches(grant, &stale);
    let revoked = CanaryGrantRecord {
        identity: grant.identity,
        consent_sha256: grant.consent_sha256,
        state: &CanaryGrantState::Revoked,
    };
    let unavailable = canary_grant_matches(&revoked, &grant.identity);
    assert(accepted && !refused && !unavailable); // checks canary_grant_matches_rule as canary-grant-matches with check_canary_grant_matches in canary_grant::canary_consumption_requires_the_exact_issued_grant
}

pub fn check_canary_revision_successor(revision: i64) {
    let ordinary = canary_revision_successor(4);
    let full = canary_revision_successor(i64::MAX);
    let incremented = canary_revision_successor(revision);
    assert(ordinary == Some(5i64) && full is None && (revision < i64::MAX ==> (incremented matches Some(value) && value as int == revision as int + 1))); // checks canary_revision_successor_rule as canary-revision-successor with check_canary_revision_successor in canary_grant::canary_issuance_recovers_the_exact_original_revision
}

pub fn check_canary_issuance_revision(original: &CanaryGrantIssuance<'_>)
    requires original.expires_at_ms == 50,
{
    let issued = canary_issuance_revision(original, 8, &CanaryGrantState::Issued, original, 7);
    let revoked = canary_issuance_revision(original, 9, &CanaryGrantState::Revoked, original, 7);
    let expired = CanaryGrantIssuance { expires_at_ms: 51, ..*original };
    let changed = canary_issuance_revision(original, 8, &CanaryGrantState::Issued, &expired, 7);
    let underflow = canary_issuance_revision(original, i64::MIN, &CanaryGrantState::Revoked, original, 7);
    let unavailable = canary_issuance_revision(original, 8, &CanaryGrantState::Issued, original, i64::MAX);
    assert(issued == Some(8i64) && revoked == Some(8i64) && changed is None && underflow is None && unavailable is None); // checks canary_issuance_revision_rule as canary-issuance-revision with check_canary_issuance_revision in canary_grant::canary_issuance_recovers_the_exact_original_revision
}

pub fn check_canary_issuance_input(consent: &str, revision: i64)
    requires consent.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < 64 ==>
            (48 <= #[trigger] consent.spec_bytes()[i] <= 57
                || 97 <= consent.spec_bytes()[i] <= 102),
{
    let first = canary_issuance_input(0, consent);
    let negative = canary_issuance_input(-1, consent);
    let empty = canary_issuance_input(0, "");
    let general = canary_issuance_input(revision, consent);
    proof! { reveal_strlit(""); }
    assert(first && !negative && !empty && (general <==> revision >= 0)); // checks canary_issuance_input_rule as canary-issuance-input with check_canary_issuance_input in canary_grant::canary_issuance_requires_a_nonnegative_revision_and_canonical_consent
}

pub fn check_unique_canary_receipt(agent: Option<u8>, desktop: Option<u8>) {
    let empty = unique_canary_receipt::<u8>(None, None);
    let agent_only = unique_canary_receipt(Some(7u8), None);
    let desktop_only = unique_canary_receipt(None, Some(8u8));
    let duplicate = unique_canary_receipt(Some(7u8), Some(7u8));
    let general = unique_canary_receipt(agent, desktop);
    assert(empty == Ok(None) && agent_only == Ok(Some(7u8)) && desktop_only == Ok(Some(8u8)) && duplicate == Err(DuplicateCanaryReceipt) && (general.is_err() <==> (agent is Some && desktop is Some)) && (general matches Ok(Some(receipt)) ==> agent == Some(receipt) || desktop == Some(receipt))); // checks unique_canary_receipt_rule as unique-canary-receipt with check_unique_canary_receipt in canary_grant::canary_grant_selection_refuses_two_matching_lanes
}

pub fn check_canary_revocation_matches(grant: &str, release: &str, requested_revision: i64) {
    let stored = CanaryRevocationIdentity { grant_id: grant, release_key: release, revision: 7 };
    let stale = CanaryRevocationIdentity { grant_id: grant, release_key: release, revision: 6 };
    let requested = CanaryRevocationIdentity { grant_id: grant, release_key: release, revision: requested_revision };
    let accepted = canary_revocation_matches(&stored, &CanaryGrantState::Issued, &stored);
    let refused = canary_revocation_matches(&stored, &CanaryGrantState::Issued, &stale);
    let revoked = canary_revocation_matches(&stored, &CanaryGrantState::Revoked, &stored);
    let current = canary_revocation_matches(&stored, &CanaryGrantState::Issued, &requested);
    assert(accepted && !refused && !revoked && (current <==> requested_revision == 7)); // checks canary_revocation_matches_rule as canary-revocation-matches with check_canary_revocation_matches in canary_grant::canary_revocation_requires_the_exact_issued_grant
}

pub fn check_canary_expiry_fence(previous: Option<&CanaryGrantState>, next: &CanaryGrantState, consumed: &CanaryGrantState)
    requires consumed is Consumed,
{
    let issued = CanaryGrantState::Issued;
    let revoked = CanaryGrantState::Revoked;
    let initial = canary_expiry_fence(None, &issued);
    let replaced = canary_expiry_fence(Some(&issued), &issued);
    let reissued = canary_expiry_fence(Some(&revoked), &issued);
    let consumption = canary_expiry_fence(Some(&issued), consumed);
    let revocation = canary_expiry_fence(Some(&issued), &revoked);
    let general = canary_expiry_fence(previous, next);
    assert(initial is NewLive && replaced is NewLiveAndPreviousElapsed && reissued is NewLive && consumption is PreviousLive && revocation is Unconditional && (general is PreviousLive <==> next is Consumed) && (general is NewLiveAndPreviousElapsed <==> (next is Issued && (previous matches Some(state) && state is Issued)))); // checks canary_expiry_fence_rule as canary-expiry-fence with check_canary_expiry_fence in canary_grant::canary_expiry_fence_preserves_the_server_clock_requirements
}

pub fn check_canary_policy_write(digest: &str, expected: i64)
    requires digest.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < 64 ==>
            (48 <= #[trigger] digest.spec_bytes()[i] <= 57 || 97 <= digest.spec_bytes()[i] <= 102),
{
    let first = canary_policy_write(0, digest, digest);
    let advance = canary_policy_write(4, digest, digest);
    let negative = canary_policy_write(-1, digest, digest);
    let overflow = canary_policy_write(i64::MAX, digest, digest);
    let invalid_catalog = canary_policy_write(4, "", digest);
    let invalid_owner = canary_policy_write(4, digest, "");
    let general = canary_policy_write(expected, digest, digest);
    proof! { reveal_strlit(""); }
    assert(first is Initial && advance == CanaryPolicyWrite::Advance(5) && negative is Refused && overflow is Refused && invalid_catalog is Refused && invalid_owner is Refused && (general is Refused <==> (expected < 0 || expected == i64::MAX))); // checks canary_policy_write_rule as canary-policy-write with check_canary_policy_write in canary_grant::canary_policy_write_requires_both_digests_and_an_exact_successor
}

pub fn check_initial_sync_label() {
    let synced = InitialSync::Synced.label();
    let deferred = InitialSync::Deferred.label();
    assert(synced@ == "synced"@ && deferred@ == "deferred"@); // checks initial_sync_label_rule as initial-sync-label with check_initial_sync_label in startup::pool_startup_outcomes_keep_their_exact_labels_and_errors
}

pub fn check_initial_sync_outcome() {
    let yes = initial_sync_outcome(Some(true));
    let no = initial_sync_outcome(Some(false));
    let timed_out = initial_sync_outcome(None);
    assert(yes is Synced && no is Deferred && timed_out is Deferred); // checks initial_sync_outcome_rule as initial-sync-outcome with check_initial_sync_outcome in startup::pool_startup_outcomes_keep_their_exact_labels_and_errors
}

pub fn check_lane_seed_outcome(error: i64) {
    let ok = lane_seed_outcome(Some(Ok::<(),i64>(())));
    let failed = lane_seed_outcome(Some(Err(error)));
    let timed_out = lane_seed_outcome::<i64>(None);
    assert(ok is Complete && (failed matches cma_pools::startup_policy::LaneSeedOutcome::Unavailable(value) && value == error) && timed_out is TimedOut); // checks lane_seed_outcome_rule as lane-seed-outcome with check_lane_seed_outcome in startup::pool_startup_outcomes_keep_their_exact_labels_and_errors
}

pub fn check_pool_admin_receipt_expiry(now: i64) {
    let normal = pool_admin_receipt_expires_at(10);
    let earliest = pool_admin_receipt_expires_at(i64::MIN);
    let overflow = pool_admin_receipt_expires_at(i64::MAX - 1);
    let actual = pool_admin_receipt_expires_at(now);
    assert(normal == 86_400_010 && earliest == i64::MIN + 86_400_000 && overflow == i64::MAX && actual >= now); // checks pool_admin_receipt_expiry_rule as pool-admin-receipt-expiry with check_pool_admin_receipt_expiry in admin_receipt::pool_operator_receipts_expire_one_day_after_settlement
}

pub fn check_pool_admin_receipt_selection() {
    let create = AdminPoolWriteKind::Create {
        image: String::new(), lane: WarmPoolLane::Agent, target_replicas: 4,
        isolation_profile_sha256: String::new(),
    };
    let resize = AdminPoolWriteKind::Resize { target_replicas: 4 };
    let reconciled = pool_admin_receipt_selection(&AdminPoolWriteKind::Reconcile, 7u64, Some(4u64));
    let resized = pool_admin_receipt_selection(&resize, 7u64, Some(4u64));
    let chosen = pool_admin_receipt_selection(&create, 7u64, Some(4u64));
    let only = pool_admin_receipt_selection::<u64, u64>(&create, 7, None);
    assert(reconciled is None && resized is None && chosen == Some((7u64, Some(4u64))) && only == Some((7u64, None))); // checks pool_admin_receipt_selection_rule as pool-admin-receipt-selection with check_pool_admin_receipt_selection in admin_receipt::pool_operator_receipts_keep_only_the_actual_selection
}

pub fn check_pool_signed_bson_field(value: u64, field: &'static str) {
    let actual = pool_signed_bson_field(value, field);
    let maximum = pool_signed_bson_field(i64::MAX as u64, "last_op_fence");
    let refused = pool_signed_bson_field(i64::MAX as u64 + 1, "last_op_fence");
    assert((actual matches Err(error) ==> error.0@ == field@) && maximum == Ok(i64::MAX) && (refused matches Err(error) && error.0@ == "last_op_fence"@)); // checks pool_signed_bson_field_rule as pool-signed-bson-field with check_pool_signed_bson_field in lane_release_bson::pool_bson_fields_preserve_values_and_refusal_identity
}

pub fn check_pool_unsigned_bson_field(value: i64, field: &'static str) {
    let actual = pool_unsigned_bson_field(value, field);
    let zero = pool_unsigned_bson_field(0, "revision");
    let refused = pool_unsigned_bson_field(-1, "revision");
    assert((actual matches Err(error) ==> error.0@ == field@) && zero == Ok(0u64) && (refused matches Err(error) && error.0@ == "revision"@)); // checks pool_unsigned_bson_field_rule as pool-unsigned-bson-field with check_pool_unsigned_bson_field in lane_release_bson::pool_bson_fields_preserve_values_and_refusal_identity
}

pub fn check_released_snapshot(bootstrap_agent: &str, bootstrap_machine: &str) {
    let published = select_released_snapshot(Some(17u64), Some(bootstrap_agent), Some(bootstrap_machine));
    let fallback = select_released_snapshot::<u64>(None, Some(bootstrap_agent), Some(bootstrap_machine));
    let unconfigured = select_released_snapshot::<u64>(None, None, None);
    assert((published matches ReleasedRuntimeChoice::Published(number) && number == 17) && (fallback matches ReleasedRuntimeChoice::Bootstrap { agent, machine } && agent@ == bootstrap_agent@ && machine == Some(bootstrap_machine)) && (unconfigured matches ReleasedRuntimeChoice::Bootstrap { agent, machine } && agent@ == ""@ && machine is None)); // checks released_snapshot_rule as released-runtime-snapshot with check_released_snapshot in released_snapshot::published_runtime_keeps_the_complete_snapshot_and_bootstrap_uses_both_pins
}

pub fn check_managed_agent_release(bootstrap: &str, published: String) {
    let fallback = select_managed_agent_release(None, Some(bootstrap));
    let absent = select_managed_agent_release(None, None);
    let ghost published_bytes = published@;
    let authoritative = select_managed_agent_release(Some(published), Some(bootstrap));
    assert((fallback matches Some(text) && text@ == bootstrap@) && absent is None && (authoritative matches Some(text) && text@ == published_bytes)); // checks managed_agent_release_rule as managed-agent-release with check_managed_agent_release in released_snapshot::managed_agent_release_preserves_the_difference_between_empty_and_absent
}

pub fn check_pool_target_mode() {
    proof! {
        reveal_strlit("lane_default");
        reveal_strlit("operator_custom");
        reveal_strlit("on_demand_cold");
        reveal_strlit("cold");
    }
    let default = pool_target_mode_from_label("lane_default");
    let custom = pool_target_mode_from_label("operator_custom");
    let cold = pool_target_mode_from_label("on_demand_cold");
    let wrong = pool_target_mode_from_label("cold");
    assert(default == Some(WarmPoolMode::LaneDefault) && custom == Some(WarmPoolMode::OperatorCustom) && cold == Some(WarmPoolMode::OnDemandCold) && wrong is None); // checks stored_target_mode_rule as stored-pool-target-mode with check_pool_target_mode in target_bson::target_labels_keep_the_existing_spellings
}

pub fn check_pool_target_status() {
    proof! {
        reveal_strlit("preparing");
        reveal_strlit("active");
        reveal_strlit("draining");
        reveal_strlit("removing");
        reveal_strlit("retired");
        reveal_strlit("ready");
    }
    let preparing = pool_target_status_from_label("preparing");
    let active = pool_target_status_from_label("active");
    let draining = pool_target_status_from_label("draining");
    let removing = pool_target_status_from_label("removing");
    let retired = pool_target_status_from_label("retired");
    let wrong = pool_target_status_from_label("ready");
    assert(preparing == Some(WarmPoolStatus::Preparing) && active == Some(WarmPoolStatus::Active) && draining == Some(WarmPoolStatus::Draining) && removing == Some(WarmPoolStatus::Removing) && retired == Some(WarmPoolStatus::Retired) && wrong is None); // checks stored_target_status_rule as stored-pool-target-status with check_pool_target_status in target_bson::target_labels_keep_the_existing_spellings
}

pub fn check_pool_target_read_revision(stored: Option<u64>) {
    let absent = pool_target_read_revision(None);
    let zero = pool_target_read_revision(Some(0));
    let actual = pool_target_read_revision(stored);
    assert(absent == 1 && zero == 0 && (stored matches Some(revision) ==> actual == revision)); // checks stored_target_revision_rule as read-pool-target-revision with check_pool_target_read_revision in target_bson::target_revisions_preserve_historical_zero_and_signed_bounds
}

pub fn check_pool_target_write_revision() {
    let zero = pool_target_write_revision(0);
    let normal = pool_target_write_revision(8);
    let limit = pool_target_write_revision(i64::MAX as u64);
    let overflow = pool_target_write_revision(i64::MAX as u64 + 1);
    assert(zero == Some(1) && normal == Some(8) && limit == Some(i64::MAX) && overflow is None); // checks written_target_revision_rule as write-pool-target-revision with check_pool_target_write_revision in target_bson::target_revisions_preserve_historical_zero_and_signed_bounds
}

pub fn check_pool_target_durable_fence(stored: Option<u64>, held: Option<u64>) {
    let no_fence = pool_target_durable_fence(None, None);
    let old_lease = pool_target_durable_fence(Some(9), Some(7));
    let new_lease = pool_target_durable_fence(Some(7), Some(9));
    let no_row = pool_target_durable_fence(None, Some(8));
    let actual = pool_target_durable_fence(stored, held);
    assert(no_fence == 0 && old_lease == 9 && new_lease == 9 && no_row == 8 && (held matches Some(lease) ==> actual >= lease)); // checks target_durable_fence_rule as stored-pool-target-fence with check_pool_target_durable_fence in target_bson::target_fence_preserves_the_highest_authority
}

pub fn check_pool_lane_label(label: &str) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("machine");
        reveal_strlit("Agent");
    }
    let agent = pool_lane_from_label("agent");
    let machine = pool_lane_from_label("machine");
    let wrong = pool_lane_from_label("Agent");
    assert(agent == Some(WarmPoolLane::Agent) && machine == Some(WarmPoolLane::Machine) && wrong is None); // checks pool_lane_label_rule as stored-pool-lane-label with check_pool_lane_label in lane_release_bson::lane_labels_require_the_exact_stored_spellings
    let actual = pool_lane_from_label(label);
    assert(actual is Some ==> label@ == "agent"@ || label@ == "machine"@);
}

pub fn check_stored_pool_lane_active(label: &str) {
    proof! {
        reveal_strlit("active");
        reveal_strlit("retired");
    }
    let active = stored_pool_lane_is_active("active");
    let retired = stored_pool_lane_is_active("retired");
    let actual = stored_pool_lane_is_active(label);
    assert(active && !retired && (actual ==> label@ == "active"@)); // checks stored_pool_lane_is_active_rule as stored-pool-lane-active with check_stored_pool_lane_active in lane_release_bson::lane_labels_require_the_exact_stored_spellings
}

pub fn check_pool_lane_count(value: i64, cap: u32) {
    let maximum = pool_lane_count(65_535, 65_535);
    let excess = pool_lane_count(65_536, 65_535);
    let negative = pool_lane_count(-1, u32::MAX);
    let zero = pool_lane_count(0, 0);
    assert(maximum == Some(65_535) && excess is None && negative is None && zero == Some(0)); // checks pool_lane_count_rule as stored-pool-lane-count with check_pool_lane_count in lane_release_bson::lane_counts_must_fit_the_named_field
    let actual = pool_lane_count(value, cap);
    assert(actual matches Some(count) ==> count as int == value as int);
}

pub fn check_lane_activation_selection(selected: Option<bool>, operator: Option<u32>, size: u32) {
    let current_default = plan_lane_activation_selection(Some(true), None, 3);
    let disabled_custom = plan_lane_activation_selection(Some(false), Some(0), 0);
    let enabled_custom = plan_lane_activation_selection(Some(false), Some(0), 1);
    let no_operator = plan_lane_activation_selection(Some(false), None, 0);
    let unobserved = plan_lane_activation_selection(None, Some(0), 0);
    assert(current_default is Selected && disabled_custom is DisabledOutsideSelection && enabled_custom is Refused && no_operator is Refused && unobserved is Refused); // checks lane_activation_selection_rule as lane-activation-selection with check_lane_activation_selection in selected_lane::activation_uses_the_exact_selection_and_zero_operator_size
    let actual = plan_lane_activation_selection(selected, operator, size);
    assert(actual is Selected ==> selected == Some(true));
}

pub fn check_lane_activation_write(matched: u64) {
    let none = lane_activation_write_matched(0);
    let one = lane_activation_write_matched(1);
    let more_than_one = lane_activation_write_matched(2);
    let any = lane_activation_write_matched(matched);
    assert(!none && one && more_than_one && (any ==> matched != 0)); // checks lane_activation_write_rule as lane-activation-write with check_lane_activation_write in selected_lane::activation_accepts_only_a_nonzero_match
}

pub fn check_pool_op_lease_fences(current: u64, admitted: u64) {
    let same = pool_op_lease_fences(9, 9);
    let distinct = pool_op_lease_fences(9, 4);
    let neither_fits = pool_op_lease_fences(u64::MAX, u64::MAX);
    let origin_does_not_fit = pool_op_lease_fences(9, u64::MAX);
    assert(same == Ok((9, None)) && distinct == Ok((9, Some(4))) && (neither_fits matches Err(field) && field.0@ == "op_fence"@) && (origin_does_not_fit matches Err(field) && field.0@ == "admitted_fence"@)); // checks op_lease_fences_rule as stored-op-lease-fences with check_pool_op_lease_fences in op_lease::stored_fences_preserve_a_distinct_origin
    let actual = pool_op_lease_fences(current, admitted);
    assert(actual matches Ok((fence, _)) ==> fence as int == current as int);
}

pub fn check_pool_op_kind_label() {
    let prepare = pool_op_kind_label(PoolOpKind::PrepareCandidate);
    let promote = pool_op_kind_label(PoolOpKind::PromoteCandidate);
    let cold = pool_op_kind_label(PoolOpKind::EnsureColdPool);
    let resize = pool_op_kind_label(PoolOpKind::ResizePool);
    let drain = pool_op_kind_label(PoolOpKind::DrainPool);
    let retire = pool_op_kind_label(PoolOpKind::RetirePool);
    assert(prepare@ == "prepare_candidate"@ && promote@ == "promote_candidate"@ && cold@ == "ensure_cold_pool"@ && resize@ == "resize_pool"@ && drain@ == "drain_pool"@ && retire@ == "retire_pool"@); // checks op_lease_kind_label_rule as stored-op-lease-kind with check_pool_op_kind_label in op_lease::operation_lease_labels_match_the_stored_schema
}

pub fn check_pool_op_phase_label() {
    let executing = pool_op_phase_label(OpExecPhase::Executing);
    let rollback = pool_op_phase_label(OpExecPhase::FencingRollback);
    assert(executing@ == "executing"@ && rollback@ == "fencing_rollback"@); // checks op_lease_phase_label_rule as stored-op-lease-phase with check_pool_op_phase_label in op_lease::operation_lease_labels_match_the_stored_schema
}

pub fn check_mutation_permit_admission(pool: &str, operation: &str, owner: &str) {
    let normal = plan_mutation_permit_admission(pool, operation, owner, 7, 80, 20);
    let high = plan_mutation_permit_admission(pool, operation, owner, 7, i64::MAX, 20);
    let low = plan_mutation_permit_admission(pool, operation, owner, 7, i64::MIN, -20);
    let refused = plan_mutation_permit_admission(pool, operation, owner, u64::MAX, 80, 20);
    assert(refused is None && (normal matches Some(plan) && plan.pool_id@ == pool@ && plan.operation@ == operation@ && plan.owner@ == owner@ && plan.minimum_lease_until_ms == 100 && plan.fence == 7 && plan.admitting_statuses@[0]@ == "preparing"@ && plan.admitting_statuses@[1]@ == "active"@ && plan.admitting_statuses@[2]@ == "draining"@) && (high matches Some(plan) && plan.minimum_lease_until_ms == i64::MAX) && (low matches Some(plan) && plan.minimum_lease_until_ms == i64::MIN)); // checks mutation_permit_admission_rule as mutation-permit-admission with check_mutation_permit_admission in mutation_permit::mutation_permit_admission_keeps_exact_lease_fields
}

pub fn check_pending_mutation_permit(permit: PoolMutationPermit) {
    let ghost original = permit;
    let previous = pending_mutation_permit(Some(permit));
    let missing = pending_mutation_permit(None);
    assert((previous matches PermitAdmission::Pending(observed) && observed == original) && missing is Refused); // checks pending_mutation_permit_rule as pending-mutation-permit with check_pending_mutation_permit in mutation_permit::mutation_permit_readback_preserves_the_pending_permit
}

pub fn check_mutation_permit_replicas(stored: i64) {
    let zero = mutation_permit_replicas(0);
    let maximum = mutation_permit_replicas(4_294_967_295);
    let underflow = mutation_permit_replicas(-1);
    let overflow = mutation_permit_replicas(4_294_967_296);
    assert(zero == Some(0) && maximum == Some(u32::MAX) && underflow is None && overflow is None); // checks mutation_permit_replicas_rule as mutation-permit-replicas with check_mutation_permit_replicas in mutation_permit::mutation_permit_replicas_must_fit_the_original_count
    let actual = mutation_permit_replicas(stored);
    assert(actual matches Some(count) ==> count as int == stored as int);
}

pub fn check_pool_claim_lease_matches(expected: &PoolClaimLeaseLookup<'_>, observed: &PoolClaimLeaseLookup<'_>) {
    let matches = pool_claim_lease_matches(expected, observed);
    let identity = PoolClaimLeaseIdentity { claim_key: "key", pool_id: "p", sandbox_id: "s", owner_id: "owner", claim_name: "claim", op_id: "op" };
    let first = PoolClaimLeaseLookup { identity, fence: 1 };
    let changed = PoolClaimLeaseLookup { identity, fence: 2 };
    let same = pool_claim_lease_matches(&first, &first);
    let wrong_fence = pool_claim_lease_matches(&first, &changed);
    let ghost exact = observed.fence == expected.fence && observed.fence > 0
        && observed.identity.claim_key@ == expected.identity.claim_key@
        && observed.identity.pool_id@ == expected.identity.pool_id@
        && observed.identity.sandbox_id@ == expected.identity.sandbox_id@
        && observed.identity.owner_id@ == expected.identity.owner_id@
        && observed.identity.claim_name@ == expected.identity.claim_name@
        && observed.identity.op_id@ == expected.identity.op_id@;
    assert(same && !wrong_fence && (matches ==> exact)); // checks pool_claim_lease_matches_rule as pool-claim-lease-matches with check_pool_claim_lease_matches in prepared_and_predecessor_leases_require_exact_stored_identity
}

pub fn check_prepared_pool_claim_lease(claim_key: &str, pool: &str, sandbox: &str, claim: &str, operation: &str) {
    let admitted = plan_prepared_pool_claim_lease(claim_key, pool, sandbox, claim, operation, 7);
    let refused = plan_prepared_pool_claim_lease(claim_key, pool, sandbox, claim, operation, u64::MAX);
    assert(refused is None && (admitted matches Some(plan) && plan.fence == 7 && plan.identity.claim_key@ == claim_key@ && plan.identity.pool_id@ == pool@ && plan.identity.sandbox_id@ == sandbox@ && plan.identity.owner_id@ == "__cma_system_warm_pool__"@ && plan.identity.claim_name@ == claim@ && plan.identity.op_id@ == operation@)); // checks prepared_pool_claim_lease_rule as prepared-pool-claim-lease with check_prepared_pool_claim_lease in claim_lease::prepared_pool_claim_filter_preserves_exact_lease_fields
}

pub fn check_predecessor_pool_claim_lease(identity: PoolClaimLeaseIdentity<'_>) {
    let open = plan_predecessor_claim_lease(PredecessorGuard::Open, identity);
    let settled = plan_predecessor_claim_lease(PredecessorGuard::Settled, identity);
    let ended = plan_predecessor_claim_lease(PredecessorGuard::Ended, identity);
    assert((open matches PredecessorClaimLeaseLookup::Exact(plan) && plan.fence == 1 && plan.identity == identity) && (settled matches PredecessorClaimLeaseLookup::ClaimKey(key) && key == identity.claim_key) && ended is Skip); // checks predecessor_claim_lease_rule as predecessor-pool-claim-lease with check_predecessor_pool_claim_lease in claim_lease::predecessor_lookup_keeps_the_original_owner_and_fence
}

pub fn check_observed_ready_replicas(ready: u32) {
    let missing = observed_ready_replicas(None);
    let present = observed_ready_replicas(Some(ready));
    assert(missing == 0 && present == ready); // checks observed_ready_replicas_rule as pool-gauge-ready-replicas with check_observed_ready_replicas in metrics::tests::target_gauges_keep_their_values_and_labels
}

pub fn check_draining_age_ms(at: i64, now: i64) {
    let elapsed = draining_age_ms(WarmPoolStatus::Draining, Some(200), 1_450);
    let future = draining_age_ms(WarmPoolStatus::Draining, Some(200), 199);
    let absent = draining_age_ms(WarmPoolStatus::Draining, None, 1_450);
    let active = draining_age_ms(WarmPoolStatus::Active, Some(200), 1_450);
    let overflow = draining_age_ms(WarmPoolStatus::Draining, Some(i64::MIN), i64::MAX);
    assert(elapsed == 1_250 && future == 0 && absent == 0 && active == 0 && overflow == i64::MAX); // checks draining_age_ms_rule as pool-gauge-draining-age with check_draining_age_ms in metrics::tests::target_gauges_keep_their_values_and_labels
    let age = draining_age_ms(WarmPoolStatus::Draining, Some(at), now);
    assert(age >= 0);
    assert(now <= at ==> age == 0);
    assert(0 < now as int - at as int <= i64::MAX as int ==> age as int == now as int - at as int);
}

pub fn check_cold_activation_complete() {
    let usable = Some(ColdProviderObservation { observed: true, deleting: false });
    let deleting = Some(ColdProviderObservation { observed: true, deleting: true });
    let active = Some(WarmPoolStatus::Active);
    let success = cold_activation_complete(usable, active);
    let absent = cold_activation_complete(None, active);
    let refused = cold_activation_complete(deleting, active);
    let preparing = cold_activation_complete(usable, Some(WarmPoolStatus::Preparing));
    assert(success && !absent && !refused && !preparing); // checks cold_activation_complete_rule as cold-activation-complete with check_cold_activation_complete in cold_activation::cold_activation_requires_both_provider_and_active_status
}

pub fn check_usable_cold_observation() {
    let present = usable_cold_observation(Some(ColdProviderObservation { observed: true, deleting: false }));
    let pending = usable_cold_observation(Some(ColdProviderObservation { observed: false, deleting: false }));
    let deleting = usable_cold_observation(Some(ColdProviderObservation { observed: true, deleting: true }));
    let absent = usable_cold_observation(None);
    assert(present && !pending && !deleting && !absent); // checks usable_cold_observation_rule as usable-cold-observation with check_usable_cold_observation in cold_activation::cold_activation_reads_only_after_a_usable_observation
}

pub fn check_cold_generation_step(target: &WarmPoolTarget)
    requires target.mode is OnDemandCold, !target.lane_machine, target.status is Draining,
{
    let missing = cold_generation_step(None, WarmPoolLane::Agent, u64::MAX, 1_024);
    let same_lane = cold_generation_step(Some(target), WarmPoolLane::Agent, 0, 1);
    let other_lane = cold_generation_step(Some(target), WarmPoolLane::Machine, 7, 1_023);
    let last = cold_generation_step(Some(target), WarmPoolLane::Machine, 8, 1_024);
    let ceiling = cold_generation_step(Some(target), WarmPoolLane::Machine, u64::MAX, 1);
    assert(missing is UseCurrent && same_lane is UseCurrent && other_lane == ColdGenerationStep::Advance(8) && last is Exhausted && ceiling is Exhausted); // checks cold_generation_rule as cold-generation-step with check_cold_generation_step in cold_generation::cold_generation_keeps_exact_lane_and_attempt_bounds
}

pub fn check_desired_release_plan(agent_image: String, machine_image: String, second_agent: String, second_machine: String)
    requires agent_image@.len() > 0, machine_image@.len() > 0,
        second_agent@.len() > 0, second_machine@.len() > 0,
{
    let ghost agent_view = agent_image@;
    let ghost machine_view = second_machine@;
    let agent = desired_release_plan(WarmPoolLane::Agent, agent_image, Some(machine_image), &12u64, Some(&47u64));
    let machine = desired_release_plan(WarmPoolLane::Machine, second_agent, Some(second_machine), &12u64, Some(&47u64));
    let missing = desired_release_plan(WarmPoolLane::Machine, String::new(), Some(String::new()), &12u64, None);
    let empty = desired_release_plan(WarmPoolLane::Agent, String::new(), Some(String::new()), &12u64, Some(&47u64));
    assert((agent matches DesiredReleasePlan::Present { image, defaults } && image@ == agent_view && *defaults == 12) && (machine matches DesiredReleasePlan::Present { image, defaults } && image@ == machine_view && *defaults == 47) && missing is Unconfigured && empty is EmptyImage); // checks desired_release_rule as desired-release-plan with check_desired_release_plan in desired_release::desired_release_keeps_exact_images_and_capacity_precedence
}

pub fn check_inventory_capacity(selected: u64, default: u64) {
    let zero = inventory_capacity(Some(0u64), 7);
    let retained = inventory_capacity(Some(selected), default);
    let missing = inventory_capacity(None, default);
    assert(zero == 0 && retained == selected && missing == default); // checks inventory_capacity_rule as release-inventory-capacity with check_inventory_capacity in desired_release::desired_release_keeps_exact_images_and_capacity_precedence
}

pub fn check_cold_provision_owner(owner: String, fallback: &str) {
    let ghost owner_view = owner@;
    let routed = cold_provision_owner(Some(owner), fallback);
    let missing = cold_provision_owner(None, fallback);
    let empty = cold_provision_owner(Some(String::new()), fallback);
    assert(routed@ == owner_view && missing@ == fallback@ && empty@.len() == 0); // checks cold_provision_owner_rule as cold-provision-owner with check_cold_provision_owner in cold_provision::cold_provision_keeps_the_router_owner_and_exact_wake
}

pub fn check_cold_target_wake() {
    let active = cold_target_needs_wake(WarmPoolStatus::Active);
    let preparing = cold_target_needs_wake(WarmPoolStatus::Preparing);
    let retired = cold_target_needs_wake(WarmPoolStatus::Retired);
    assert(!active && preparing && retired); // checks cold_target_wake_rule as cold-target-wake with check_cold_target_wake in cold_provision::cold_provision_keeps_the_router_owner_and_exact_wake
}

pub fn check_cold_target_active() {
    let active = cold_target_is_active(Some(WarmPoolStatus::Active));
    let missing = cold_target_is_active(None);
    let preparing = cold_target_is_active(Some(WarmPoolStatus::Preparing));
    let draining = cold_target_is_active(Some(WarmPoolStatus::Draining));
    assert(active && !missing && !preparing && !draining); // checks cold_target_active_rule as cold-target-active with check_cold_target_active in cold_activation::cold_activation_reads_only_after_a_usable_observation
}

pub fn check_native_pool_read_statuses() {
    proof! {
        reveal_strlit("preparing");
        reveal_strlit("active");
        reveal_strlit("draining");
        reveal_strlit("removing");
        reveal_strlit("retired");
    }
    let states = non_retired_pool_statuses();
    assert(states@[0]@ == "preparing"@ && states@[1]@ == "active"@ && states@[2]@ == "draining"@ && states@[3]@ == "removing"@); // checks non_retired_pool_status_rule as non-retired-pool-status with check_native_pool_read_statuses in native_pool_reads_keep_status_and_yield_boundaries
    assert forall |i: int| 0 <= i < 4 implies states@[i]@ != "retired"@ by {};
}

pub fn check_native_pool_scan_yield(decoded: usize) {
    let after_four = target_scan_should_yield(4);
    let after_three = target_scan_should_yield(3);
    assert(after_four && !after_three); // checks target_scan_yield_rule as native-target-scan-yield with check_native_pool_scan_yield in native_pool_reads_keep_status_and_yield_boundaries
    let after_batch = target_scan_should_yield(decoded);
    assert(after_batch ==> decoded % 4 == 0);
}

pub fn check_health_runner_installed<E>(stored: Result<(), E>) {
    let fresh = health_runner_installed::<u64>(Ok(()));
    let duplicate = health_runner_installed(Err(42u64));
    assert(fresh && !duplicate); // checks health_runner_installed_rule with check_health_runner_installed in prepared_ready_health::prepared_health_uses_the_first_runner_and_exact_claim
    let actual = health_runner_installed(stored);
    assert(actual == stored.is_ok());
}

pub fn check_ready_health_step<T, E>(claim: Result<Option<T>, E>) {
    let held = ready_health_step::<u64, u64>(Ok(Some(7)));
    assert(held matches ReadyHealthStep::Run(value) && value == 7); // checks ready_health_step_rule with check_ready_health_step in prepared_ready_health::prepared_health_uses_the_first_runner_and_exact_claim
    let absent = ready_health_step::<u64, u64>(Ok(None));
    let failed = ready_health_step::<u64, u64>(Err(37));
    assert(absent is Skip && (failed matches ReadyHealthStep::ClaimFailed(error) && error == 37));
    let step = ready_health_step(claim);
    assert(match step {
        ReadyHealthStep::Run(actual) => claim == Ok(Some(actual)),
        ReadyHealthStep::Skip => claim == Ok(None),
        ReadyHealthStep::ClaimFailed(error) => claim == Err(error),
    });
}

pub fn check_prepared_completion_plan() {
    use WarmSandboxState::*;
    let evidence = PreparedCompletionEvidence { same_id: true, same_plan: true, same_creation_time: true, observation_in_order: true, check_in_order: true, valid_observation: true, valid_check_time: true };
    let enter = plan_prepared_completion(Ready, Retiring, 4, 4, evidence);
    let retained = plan_prepared_completion(Retiring, Retiring, 4, 4, evidence);
    let finished = plan_prepared_completion(Retiring, Retired, 4, 4, evidence);
    let wrong_revision = plan_prepared_completion(Ready, Retiring, 5, 4, evidence);
    let missing_plan = plan_prepared_completion(Ready, Retiring, 4, 4, PreparedCompletionEvidence { same_plan: false, ..evidence });
    assert((enter matches Some(plan) && plan.revision == 5 && plan.home matches Some(PreparedHomeEffect::Upsert)) && (retained matches Some(plan) && plan.home is None) && (finished matches Some(plan) && plan.home matches Some(PreparedHomeEffect::Settle)) && wrong_revision is None && missing_plan is None); // checks prepared_completion_plan_rule as prepared-completion-plan with check_prepared_completion_plan in prepared_completion_checks_custody_time_and_home_debt_action
}

pub fn check_prepared_completion_retry() {
    use PreparedRetryObservation::*;
    let retry_commit = prepared_completion_retries(CommitRetry, 4, 5);
    let retry_body = prepared_completion_retries(BodyError { transient: true }, 4, 5);
    let unknown = prepared_completion_retries(CommitUnknown, 4, 5);
    let failed = prepared_completion_retries(CommitFailed, 4, 5);
    let permanent = prepared_completion_retries(BodyError { transient: false }, 4, 5);
    let exhausted = prepared_completion_retries(CommitRetry, 5, 5);
    assert(retry_commit && retry_body && !unknown && !failed && !permanent && !exhausted); // checks prepared_retry_rule as prepared-completion-retry with check_prepared_completion_retry in prepared_completion_retries_only_confirmed_transient_results_below_the_limit
}

pub fn check_prepared_home_authority() {
    use WarmSandboxState::*;
    let exact = prepared_home_authority(Retiring, Some(PreparedHomeEvidence { released: false, request_matches: true }));
    let released = prepared_home_authority(Ready, Some(PreparedHomeEvidence { released: true, request_matches: true }));
    let foreign = prepared_home_authority(Ready, Some(PreparedHomeEvidence { released: false, request_matches: false }));
    let transferred = prepared_home_authority(Claimed, Some(PreparedHomeEvidence { released: false, request_matches: true }));
    let retired = prepared_home_authority(Retired, Some(PreparedHomeEvidence { released: false, request_matches: true }));
    let missing = prepared_home_authority(Ready, None);
    assert(exact && !released && !foreign && !transferred && !retired && !missing); // checks prepared_home_authority_rule as prepared-home-authority with check_prepared_home_authority in prepared_home_requires_exact_unreleased_request_and_owned_state
}

pub fn check_prepared_runtime_authority(state: WarmSandboxState, generation: u64, runtime: Option<&str>) {
    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    let ready = prepared_runtime_authority(WarmSandboxState::Ready, 1, Some(PreparedRuntimeHome {
        released: false, receipt_present: true, native_claim: Some(PreparedNativeClaim { cleaned: false, claim_present: true }),
    }), None, "a");
    let acquired = prepared_runtime_authority(WarmSandboxState::Claimed, 1, Some(PreparedRuntimeHome {
        released: false, receipt_present: true, native_claim: Some(PreparedNativeClaim { cleaned: false, claim_present: true }),
    }), Some("a"), "a");
    let cleaned = prepared_runtime_authority(WarmSandboxState::Retiring, 1, Some(PreparedRuntimeHome {
        released: false, receipt_present: true, native_claim: Some(PreparedNativeClaim { cleaned: true, claim_present: true }),
    }), Some("a"), "a");
    let other = prepared_runtime_authority(WarmSandboxState::Ready, 1, Some(PreparedRuntimeHome {
        released: false, receipt_present: true, native_claim: Some(PreparedNativeClaim { cleaned: false, claim_present: true }),
    }), Some("b"), "a");
    assert(ready && !acquired && !cleaned && !other); // checks prepared_runtime_authority_rule as prepared-runtime-authority with check_prepared_runtime_authority in prepared_runtime_requires_attached_live_native_claim_and_owned_state
    let result = prepared_runtime_authority(state, generation, Some(PreparedRuntimeHome {
        released: false, receipt_present: true, native_claim: Some(PreparedNativeClaim { cleaned: false, claim_present: true }),
    }), runtime, "a");
    assert(result ==> generation == 1 && !(state is Claimed || state is Retired));
}

pub fn check_prepared_work_match(count: u64) {
    let absent = prepared_write_matched(0);
    let exact = prepared_write_matched(1);
    let excessive = prepared_write_matched(2);
    assert(!absent && exact && !excessive); // checks prepared_write_matched_rule as prepared-work-match with check_prepared_work_match in prepared_work_requires_exactly_one_matching_reservation
    let matched = prepared_write_matched(count);
    assert(matched ==> count <= 1);
}

pub fn check_prepared_work_millis(seconds: u64) {
    let parsed = prepared_timestamp_millis(Some(1));
    let missing = prepared_timestamp_millis(None);
    let upper = prepared_timestamp_millis(Some(i64::MAX as u64 / 1000));
    let overflow = prepared_timestamp_millis(Some(i64::MAX as u64 / 1000 + 1));
    assert(parsed == Some(1000) && missing is None && upper == Some(9_223_372_036_854_775_000) && overflow is None); // checks prepared_timestamp_millis_rule as prepared-work-millis with check_prepared_work_millis in prepared_work_deadline_keeps_epoch_and_refuses_millisecond_overflow
    let result = prepared_timestamp_millis(Some(seconds));
    assert(result is Some ==> seconds as int * 1000 <= i64::MAX);
}

pub fn check_prepared_owns_runtime(state: WarmSandboxState) {
    let retiring = WarmSandboxState::Retiring.owns_runtime();
    let owned_sandbox = WarmSandboxState::Claimed.owns_runtime();
    assert(retiring && !owned_sandbox); // checks prepared_owns_runtime_rule as prepared-state-runtime with check_prepared_owns_runtime in prepared_state_keeps_its_tag_target_and_custody_rules
    let owns = state.owns_runtime();
    assert(owns ==> !(state is Claimed || state is Retired));
}

pub fn check_prepared_counts_toward_target(state: WarmSandboxState) {
    let ready = WarmSandboxState::Ready.counts_toward_target();
    let retiring = WarmSandboxState::Retiring.counts_toward_target();
    assert(ready && !retiring); // checks prepared_counts_toward_target_rule as prepared-state-target with check_prepared_counts_toward_target in prepared_state_keeps_its_tag_target_and_custody_rules
    let counts = state.counts_toward_target();
    assert(counts ==> !(state is Claimed || state is Retiring || state is Retired));
}

pub fn check_prepared_work_completion(state: WarmSandboxState) {
    let ready = can_finish_prepared_work(WarmSandboxState::Bootstrapping, WarmSandboxState::Ready);
    let claimed = can_finish_prepared_work(WarmSandboxState::Ready, WarmSandboxState::Claimed);
    let terminal = can_finish_prepared_work(WarmSandboxState::Retired, WarmSandboxState::Retired);
    assert(ready && !claimed && !terminal); // checks prepared_work_completion_rule as prepared-state-completion with check_prepared_work_completion in prepared_state_keeps_its_tag_target_and_custody_rules
    let retiring = can_finish_prepared_work(state, WarmSandboxState::Retiring);
    assert(retiring == !(state is Claimed || state is Retired));
}

pub fn check_fast_pool_claim(input: &FastPoolClaimInput<'_>) {
    let accepted = admit_fast_pool_claim(input);
    let tenant_refill = FastPoolClaimInput {
        resource_sandbox: Some("a"), sandbox_id: "a", owner_id: "a", op_id: "a",
        claim_key: "a", pool_id: "a", claim_name: "a",
        op_fence: 1, write_fence: 1, prepared_refill: true,
    };
    let refused = admit_fast_pool_claim(&tenant_refill);
    proof! { reveal_strlit("a"); reveal_strlit("__cma_system_warm_pool__"); }
    assert(refused is None && (accepted matches Some(fence) ==> fence as int == input.op_fence as int && input.write_fence <= i64::MAX as u64)); // checks fast_pool_claim_rule as fast-pool-claim with check_fast_pool_claim in fast_pool_claim_uses_the_original_resource_and_fence
}

pub fn check_pool_lease_successor(durable: u64, held: u64) {
    let stored_high = pool_lease_successor(3, Some(1));
    let held_high = pool_lease_successor(1, Some(3));
    let absent = pool_lease_successor(1, None);
    let overflow = pool_lease_successor(1, Some(u64::MAX));
    assert(stored_high == Some(4) && held_high == Some(4) && absent == Some(2) && overflow is None); // checks pool_lease_successor_rule as pool-lease-successor with check_pool_lease_successor in pool_lease_fence_exceeds_both_authorities_without_wrapping
    let planned = pool_lease_successor(durable, Some(held));
    assert((planned matches Some(next) && next > durable && next > held) || planned is None);
}

pub fn check_pool_lease_cas(durable: u64, held: u64, revision: u64) {
    let live = plan_pool_lease_cas(durable, Some(held), revision, false);
    let virgin = plan_pool_lease_cas(0, None, 41, true);
    let high = plan_pool_lease_cas(4, None, i64::MAX as u64, true);
    assert(virgin.revision matches PoolLeaseRevision::Set(next) && next == 42); // checks pool_lease_cas_rule as pool-lease-cas with check_pool_lease_cas in pool_lease_cas_keeps_fence_and_revision_observations
    assert((live.predecessor matches PoolLeasePredecessor::Held(found) && found == held)
        && live.revision is Keep && virgin.predecessor is Unfenced
        && (high.predecessor matches PoolLeasePredecessor::Durable(fence) && fence == 4)
        && high.revision is Overflow);
}

pub fn check_pool_claim_bulk_receipt(matched: i64, inserted: i64, deleted: i64) {
    let fresh = pool_claim_bulk_applied(PoolClaimBulkEffect::Admit { parent_write: false }, 1, 2, 0);
    let guarded = pool_claim_bulk_applied(PoolClaimBulkEffect::Admit { parent_write: true }, 2, 2, 0);
    let partial = pool_claim_bulk_applied(PoolClaimBulkEffect::Admit { parent_write: true }, 1, 2, 0);
    let adopted = pool_claim_bulk_applied(PoolClaimBulkEffect::Adopt, 3, 0, 1);
    let retained = pool_claim_bulk_applied(PoolClaimBulkEffect::Adopt, 3, 0, 0);
    assert(fresh && guarded && !partial && adopted && !retained); // checks pool_claim_bulk_receipt_rule as pool-claim-bulk-receipt with check_pool_claim_bulk_receipt in bulk_claim_requires_the_exact_count_for_each_write_set
    let result = pool_claim_bulk_applied(PoolClaimBulkEffect::Adopt, matched, inserted, deleted);
    assert(result ==> matched == 3);
}

pub fn check_pool_write_matched() {
    let missed = pool_write_matched(0);
    let applied = pool_write_matched(1);
    let excess = pool_write_matched(2);
    assert(!missed && applied && !excess); // checks pool_write_matched_rule as pool-write-matched with check_pool_write_matched in pool_write_requires_exactly_one_match
}

pub fn check_pool_lease_write_step() {
    let held = PoolLeasePredecessor::Held(7);
    let applied = pool_lease_write_step(1, held, None);
    let read = pool_lease_write_step(0, held, None);
    let excess = pool_lease_write_step(2, held, None);
    let current = pool_lease_write_step(0, held, Some(PoolLeaseFenceReadback::Current));
    let superseded = pool_lease_write_step(0, held, Some(PoolLeaseFenceReadback::Superseded));
    let stale = pool_lease_write_step(0, held, Some(PoolLeaseFenceReadback::StaleFence));
    let unheld = pool_lease_write_step(0, PoolLeasePredecessor::Durable(7), None);
    assert(applied is Applied && (read matches PoolLeaseWriteStep::ReadHeldFence(fence) && fence == 7) && (excess matches PoolLeaseWriteStep::ReadHeldFence(fence) && fence == 7) && current is Superseded && superseded is Superseded && stale is StaleFence && unheld is Superseded); // checks pool_lease_write_step_rule as pool-lease-write-step with check_pool_lease_write_step in pool_lease_write_reads_back_only_a_held_predecessor_after_a_miss
}

pub fn check_pool_claim_cleanup_step() {
    let settled = PoolClaimFinish::Applied(OutboxStatus::Settled);
    let deferred = pool_claim_cleanup_step(false, PoolClaimFinish::NotAttempted);
    let inconsistent = pool_claim_cleanup_step(false, settled);
    let permitted = pool_claim_cleanup_step(true, settled);
    let unattempted = pool_claim_cleanup_step(true, PoolClaimFinish::NotAttempted);
    let pending = pool_claim_cleanup_step(true, PoolClaimFinish::Applied(OutboxStatus::Pending));
    let guarded = pool_claim_cleanup_step(true, PoolClaimFinish::Applied(OutboxStatus::GuardPending));
    let failed = pool_claim_cleanup_step(true, PoolClaimFinish::Applied(OutboxStatus::DeadLetter));
    let superseded = pool_claim_cleanup_step(true, PoolClaimFinish::Superseded);
    assert(deferred is Defer && inconsistent is Defer && unattempted is Finish && permitted is DeleteLease && pending is Stop && guarded is Stop && failed is Stop && superseded is Stop); // checks pool_claim_cleanup_step_rule as pool-claim-cleanup-step with check_pool_claim_cleanup_step in pool_claim_cleanup_needs_finality_and_applied_settlement
}

pub fn check_pool_claim_detach_write() {
    use PoolClaimDetachKind::*;
    let adoption = pool_claim_detach_write(Adoption, "", -1);
    let refused = pool_claim_detach_write(Cleanup, "", 4);
    let cleanup = pool_claim_detach_write(Cleanup, "w", 4);
    proof! {
        reveal_strlit(""); reveal_strlit("w");
        assert("w"@.len() == 1 && "w"@[0] == 'w');
        assert(!"w"@[0].is_whitespace());
        assert(forall |i: int| 0 <= i < "w"@.len()
            ==> 32 <= (#[trigger] "w"@[i]) as int <= 126);
    }
    assert(adoption matches Some(write) && write.updated_at_ms == Some(-1i64)); // checks pool_claim_detach_write_rule as pool-claim-detach-write with check_pool_claim_detach_write in pool_claim_detach_write_preserves_adoption_and_cleanup_frames
    assert(adoption matches Some(write) && write.pool_id@ == ""@ && write.detached_at_ms == -1
        && write.min_active_claims == 1 && write.active_claims_delta == -1);
    assert(refused is None);
    assert(cleanup matches Some(write) && write.pool_id@ == "w"@ && write.detached_at_ms == 4
        && write.updated_at_ms is None);
}

pub fn check_pool_claim_custody(status: Option<OutboxStatus>, lease: bool) {
    let fresh = plan_pool_claim_custody(None, false, None);
    let replay = plan_pool_claim_custody(None, true, None);
    let missing = plan_pool_claim_custody(Some(OutboxStatus::GuardPending), false, None);
    let read = plan_pool_claim_custody(Some(OutboxStatus::Settled), false, None);
    let adopted = plan_pool_claim_custody(Some(OutboxStatus::Settled), false, Some(true));
    let closed = plan_pool_claim_custody(Some(OutboxStatus::Settled), true, Some(true));
    assert(fresh is Admit && replay is Replay && missing is Mismatch && read is ReadAdoption && adopted is Replay && closed is Closed); // checks pool_claim_custody_rule as pool-claim-custody with check_pool_claim_custody in pool_claim_custody_reads_only_a_detached_settled_guard
    let planned = plan_pool_claim_custody(status, lease, None);
    assert(planned is Admit ==> !lease && status is None);
    assert(planned is ReadAdoption ==> !lease && (status matches Some(stored) && stored is Settled));
}

pub fn check_claim_detach_pool(expected: &str, stored: &str) {
    let result = authorize_claim_detach_pool(PoolClaimDetachKind::Adoption, expected, stored);
    let same = authorize_claim_detach_pool(PoolClaimDetachKind::Adoption, "a", "a");
    let wrong = authorize_claim_detach_pool(PoolClaimDetachKind::Adoption, "a", "b");
    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    assert(same is Ok && (wrong matches Err(CleanupLeasePoolError::DifferentPool)) && ((result is Ok) <==> expected@ == stored@)); // checks claim_detach_pool_rule as claim-detach-pool with check_claim_detach_pool in claim_detach_pool_requires_the_settled_pool
}

pub fn check_cleanup_pool_id(value: &str) {
    proof! { reveal_strlit(""); reveal_strlit("pool"); reveal_strlit("a\u{7f}"); }
    proof! {
        assert("pool"@ =~= seq!['p', 'o', 'o', 'l']);
        assert(!'p'.is_whitespace());
        assert forall |i: int| 0 <= i < "pool"@.len() implies
            31 < ((#[trigger] "pool"@[i]) as u32) < 127 by {
            assert(i == 0 || i == 1 || i == 2 || i == 3);
        }
        assert(exists |i: int| 0 <= i < "pool"@.len() && !(#[trigger] "pool"@[i]).is_whitespace());
    }
    let empty = cleanup_pool_id_valid("");
    let good = cleanup_pool_id_valid("pool");
    proof! {
        assert("a\u{7f}"@ =~= seq!['a', '\u{7f}']);
        assert(!'a'.is_whitespace());
        assert("a\u{7f}"@[1] as u32 == 127);
        assert(exists |i: int| 0 <= i < "a\u{7f}"@.len() && !(#[trigger] "a\u{7f}"@[i]).is_whitespace());
    }
    let control = cleanup_pool_id_valid("a\u{7f}");
    assert(!empty && good && !control); // checks cleanup_pool_id_rule as cleanup-pool-id with check_cleanup_pool_id in cleanup_pool_lease_identity_rejects_malformed_strings
    let accepted = cleanup_pool_id_valid(value);
    assert(accepted ==> value@.len() > 0);
}

pub fn check_pool_step_label() {
    let busy = PoolStep::Busy.label();
    let lost = PoolStep::Lost.label();
    assert(busy@ == "busy"@ && lost@ == "lost"@); // checks pool_step_label_rule as pool-step-label with check_pool_step_label in target_step::target_outcomes_keep_labels_and_exact_retry_times
}

pub fn check_pool_step_retry(at: i64) {
    let cooldown = PoolStep::WaitingUntil(at).retry_at_ms();
    let idle = PoolStep::IdleUntil(at).retry_at_ms();
    let busy = PoolStep::Busy.retry_at_ms();
    assert(cooldown == Some(at) && idle == Some(at) && busy is None); // checks pool_step_retry_rule as pool-step-retry with check_pool_step_retry in target_step::target_outcomes_keep_labels_and_exact_retry_times
}

pub fn check_target_retry(at: i64) {
    let busy = target_retry_at_ms(&Ok::<_, u8>(PoolStep::Busy), Some(at));
    let idle = target_retry_at_ms(&Ok::<_, u8>(PoolStep::IdleUntil(at)), Some(0));
    let failed = target_retry_at_ms(&Err(2u8), Some(at));
    let empty = target_retry_at_ms(&Ok::<_, u8>(PoolStep::Busy), None);
    assert(busy == Some(at) && idle == Some(at) && failed is None && empty is None); // checks target_retry_rule as pool-scheduler-retry with check_target_retry in target_step::target_outcomes_keep_labels_and_exact_retry_times
}

pub fn check_target_revisit_wait() {
    let normal = target_revisit_wait_ms(8, 19);
    let overdue = target_revisit_wait_ms(19, 8);
    let clipped = target_revisit_wait_ms(i64::MIN, i64::MAX);
    assert(normal == 11 && overdue == 0 && clipped == i64::MAX as u64); // checks target_revisit_wait_rule as pool-scheduler-wait with check_target_revisit_wait in target_step::target_revisit_wait_keeps_the_original_millisecond_bounds
}

pub fn check_lane_generation(
    target: &WarmPoolTarget, lane: &LaneRelease, image: &str, other: &str, generation: u64,
)
    requires
        target.mode is LaneDefault, !target.lane_machine, target.status is Draining,
        lane.lane is Agent, target.release_seq > lane.release_seq, image@ != other@,
{
    let empty = lane_generation_step(None, lane, image, 1_023);
    let retiring = lane_generation_step(Some((target, image)), lane, image, 1_023);
    let wrong_image = lane_generation_step(Some((target, other)), lane, image, 1_022);
    let exhausted = lane_generation_step(Some((target, other)), lane, image, 1_023);
    assert(empty is UseCurrent && retiring is WaitingForRetirement && wrong_image is TryNext && exhausted is Exhausted); // checks lane_generation_rule as lane-generation-step with check_lane_generation in lane_candidate_generation_keeps_abort_and_collision_order
    let collision = lane_generation_step(Some((target, other)), lane, image, generation);
    assert(generation < 1_023 ==> collision is TryNext);
    assert(generation >= 1_023 ==> collision is Exhausted);
}

pub fn check_lane_candidate_readiness(observation: PoolObservation, goal: u32)
    requires observation.observed, !observation.deleting,
{
    let absent = lane_candidate_readiness(None, 0);
    let exact = lane_candidate_readiness(Some(observation), observation.ready_replicas);
    let observed = lane_candidate_readiness(Some(observation), goal);
    assert(absent == (0, false) && exact == (observation.ready_replicas, true) && observed.0 == observation.ready_replicas && (observed.1 <==> observation.ready_replicas >= goal)); // checks lane_candidate_readiness_rule as lane-candidate-readiness with check_lane_candidate_readiness in lane_candidate_readiness_keeps_exact_observed_count
}

pub fn check_expired_lane_release(image: &str, other: &str, sequence: u64)
    requires image@ != other@,
{
    let absent = expired_lane_release_suppressed(None, 7, image);
    let same = expired_lane_release_suppressed(Some((7, image)), 7, image);
    let changed_image = expired_lane_release_suppressed(Some((7, image)), 7, other);
    let changed_seq = expired_lane_release_suppressed(Some((7, image)), 8, image);
    let observed = expired_lane_release_suppressed(Some((7, image)), sequence, image);
    assert(!absent && same && !changed_image && !changed_seq && (observed <==> sequence == 7)); // checks expired_lane_release_rule as expired-lane-release with check_expired_lane_release in lane_retention_respects_exact_release_and_active_size
}

pub fn check_lane_default_retarget(active: &WarmPoolTarget, preparing: &WarmPoolTarget, replicas: u32)
    requires active.status is Active, active.target_replicas == 2,
        preparing.status is Preparing, preparing.target_replicas == 2,
{
    let same = lane_default_needs_retarget(active, 2);
    let zero = lane_default_needs_retarget(active, 0);
    let held = lane_default_needs_retarget(preparing, 0);
    let requested = lane_default_needs_retarget(active, replicas);
    assert(!same && zero && !held && (requested <==> replicas != 2)); // checks lane_default_retarget_rule as lane-default-needs-retarget with check_lane_default_retarget in lane_retention_respects_exact_release_and_active_size
}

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

pub fn check_prepared_selected_capacity(image: &str, requested: &str, capacity: u32) {
    let absent = prepared_selected_capacity::<u32>(None, requested);
    let exact = prepared_selected_capacity(Some(("agent", 8u32)), "agent");
    let changed = prepared_selected_capacity(Some(("agent", 8u32)), "machine");
    let selected = prepared_selected_capacity(Some((image, capacity)), requested);
    proof! { reveal_strlit("agent"); reveal_strlit("machine"); }
    assert(absent == Ok(None) && exact == Ok(Some(8u32)) && changed == Err(PreparedLaneReleaseChanged) && (selected == Ok(Some(capacity)) <==> image@ == requested@)); // checks prepared_selected_capacity_rule as prepared-selected-capacity with check_prepared_selected_capacity in prepared_lane_plan_checks_keep_release_and_target_refusal_order
}

pub fn check_prepared_lane_target(target: i32, replicas: Option<u32>, plan: bool) {
    let zero = validate_prepared_lane_target(0, None, false);
    let absent = validate_prepared_lane_target(1, None, false);
    let disabled = validate_prepared_lane_target(1, Some(0), true);
    let missing = validate_prepared_lane_target(1, Some(1), false);
    let enabled = validate_prepared_lane_target(1, Some(1), true);
    let general = validate_prepared_lane_target(target, replicas, plan);
    assert(zero == Ok(()) && absent == Err(PreparedLaneTargetError::Disabled) && disabled == Err(PreparedLaneTargetError::Disabled) && missing == Err(PreparedLaneTargetError::MissingPlan) && enabled == Ok(()) && (general == Ok(()) <==> (target <= 0 || (plan && (replicas matches Some(count) && count > 0))))); // checks prepared_lane_target_rule as prepared-lane-target with check_prepared_lane_target in prepared_lane_plan_checks_keep_release_and_target_refusal_order
}

pub fn check_prepared_release_matches(agent: &str, machine: Option<&str>, requested: &str) {
    let exact = prepared_release_matches(WarmPoolLane::Agent, "agent", None, "agent");
    let missing = prepared_release_matches(WarmPoolLane::Machine, "agent", None, "agent");
    let empty = prepared_release_matches(WarmPoolLane::Machine, "agent", Some(""), "");
    let agent_result = prepared_release_matches(WarmPoolLane::Agent, agent, machine, requested);
    let machine_result = prepared_release_matches(WarmPoolLane::Machine, agent, machine, requested);
    proof! { reveal_strlit("agent"); reveal_strlit(""); }
    assert(exact == Ok(ReleasedLane::Agent) && missing == Err(PreparedLaneReleaseChanged) && empty == Ok(ReleasedLane::Machine) && (agent_result == Ok(ReleasedLane::Agent) <==> agent@ == requested@) && (machine_result == Ok(ReleasedLane::Machine) <==> (machine matches Some(image) && image@ == requested@))); // checks prepared_release_match_rule as prepared-release-match with check_prepared_release_matches in prepared_release_matching_uses_only_the_captured_lane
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

pub fn check_pool_scale_down_hold(claims: u64, observed: Option<u32>, desired: u32) {
    let hold = pool_scale_down_holds_claims(1, Some(1), 0);
    let positive_target = pool_scale_down_holds_claims(1, Some(1), 1);
    assert(hold && !positive_target); // checks pool_scale_down_hold_rule as pool-scale-down-hold with check_pool_scale_down_hold in pool_drain_prioritizes_live_replicas_then_custody_and_cooldown
    let current = pool_scale_down_holds_claims(claims, observed, desired);
    assert(current ==> claims > 0);
}

/// Only the middle one of three lanes names the pool.
pub fn check_pool_drain_middle_lane(lanes: &[LaneRelease], pool_id: &str, now: i64)
    requires lanes@.len() == 3, !lane_references_pool(&lanes@[0], pool_id), lane_references_pool(&lanes@[1], pool_id), !lane_references_pool(&lanes@[2], pool_id),
{
    let plan = plan_pool_drain(WarmPoolStatus::Draining, 0, None, pool_id, lanes, None, now);
    assert(plan is WaitingForClaims); // checks pool_drain_plan_rule as pool-drain-first-lane-only with check_pool_drain_middle_lane in a_reference_in_any_lane_holds_a_draining_pool definition of reconcile_pool_policy::plan_pool_drain
}

/// Only the first one of three lanes names the pool.
pub fn check_pool_drain_first_lane(lanes: &[LaneRelease], pool_id: &str, now: i64)
    requires lanes@.len() == 3, lane_references_pool(&lanes@[0], pool_id), !lane_references_pool(&lanes@[1], pool_id), !lane_references_pool(&lanes@[2], pool_id),
{
    let plan = plan_pool_drain(WarmPoolStatus::Draining, 0, None, pool_id, lanes, None, now);
    assert(plan is WaitingForClaims); // checks pool_drain_plan_rule as pool-drain-last-lane-only with check_pool_drain_first_lane in a_reference_in_any_lane_holds_a_draining_pool definition of reconcile_pool_policy::plan_pool_drain
}

pub fn check_pool_drain_plan(lanes: &[LaneRelease]) {
    use PoolDrainPlan::*;
    use WarmPoolStatus::*;
    let no_lanes: &[LaneRelease] = &[];
    let drain = plan_pool_drain(Draining, 0, Some(1), "p", lanes, Some(11), 10);
    let held = plan_pool_drain(Draining, 1, Some(1), "p", lanes, Some(11), 10);
    let cooldown = plan_pool_drain(Draining, 0, Some(0), "p", no_lanes, Some(11), 10);
    let elapsed = plan_pool_drain(Draining, 0, Some(0), "p", no_lanes, Some(11), 11);
    let wrong_status = plan_pool_drain(Active, 0, None, "p", no_lanes, None, 11);
    assert(cooldown == WaitingUntil(11)); // checks pool_drain_plan_rule as pool-drain-plan with check_pool_drain_plan in pool_drain_prioritizes_live_replicas_then_custody_and_cooldown
    assert(drain is StopSpareCreation && elapsed is CheckRemoval);
    assert(held is WaitingForClaims && wrong_status is WaitingForClaims);
}

pub fn check_pool_status_write_plan(current: &WarmPoolTarget)
    requires current.status is Removing, current.active_claims == 0,
{
    let stale = plan_pool_status_write(current, 3, 4, WarmPoolStatus::Removing, WarmPoolStatus::Retired, Some(7), 9);
    let retired = plan_pool_status_write(current, 4, 4, WarmPoolStatus::Removing, WarmPoolStatus::Retired, Some(7), 9);
    let wrong_phase = plan_pool_status_write(current, 4, 4, WarmPoolStatus::Preparing, WarmPoolStatus::Retired, Some(7), 9);
    assert(retired == Ok(Some(PoolStatusWritePlan { require_no_claims: true, clear_replicas: true, require_no_permit: true, write: PoolStatusWrite::Retire { held_fence: 7, durable_fence: 9 } }))); // checks pool_status_write_plan_rule as pool-status-write-plan with check_pool_status_write_plan in pool_status_write_requires_exact_predecessor_and_frames_the_mutation
    assert(stale == Ok(None) && wrong_phase == Ok(None));
}

pub fn check_candidate_withdrawal(lane: &LaneRelease)
    requires lane.release_seq == 4, lane.candidate is Some,
        lane.candidate->Some_0.pool_id@ == "pool"@,
        lane.candidate->Some_0.deadline_at_ms == 10,
{
    proof! { reveal_strlit("pool"); reveal_strlit(""); reveal_strlit("other"); }
    let invalid = plan_candidate_withdrawal(None, None, None, "", true, 10);
    let at_deadline = plan_candidate_withdrawal(Some(lane), Some(4), Some(7), "pool", true, 10);
    let too_soon = plan_candidate_withdrawal(Some(lane), Some(4), Some(7), "pool", true, 9);
    let transitioned = plan_candidate_withdrawal(Some(lane), Some(5), None, "pool", false, 10);
    let wrong_id = plan_candidate_withdrawal(Some(lane), Some(4), None, "other", false, 10);
    let supersede = plan_candidate_withdrawal(Some(lane), Some(4), None, "pool", false, 9);
    assert(at_deadline == CandidateWithdrawal::Fenced(7) && too_soon is Refuse); // checks candidate_withdrawal_rule as candidate-withdrawal with check_candidate_withdrawal in candidate_withdrawal_requires_exact_lane_authority
    assert(invalid is InvalidId && transitioned is Refuse && wrong_id is Refuse);
    assert(supersede == CandidateWithdrawal::AtReleaseSequence(4));
}

pub fn check_withdrawn_candidate_drain(status: WarmPoolStatus, held: Option<u64>, durable: u64) {
    let higher_held = plan_withdrawn_candidate_drain(WarmPoolStatus::Active, Some(7), 6);
    let higher_durable = plan_withdrawn_candidate_drain(WarmPoolStatus::Active, Some(7), 8);
    assert(higher_held == Some((WarmPoolStatus::Active, 7)) && higher_durable == Some((WarmPoolStatus::Active, 8))); // checks withdrawn_candidate_drain_rule as withdrawn-candidate-drain with check_withdrawn_candidate_drain in withdrawn_candidate_drain_preserves_its_greatest_fence
    let observed = plan_withdrawn_candidate_drain(status, held, durable);
    assert(observed matches Some((prior, fence)) ==> prior == status && fence >= durable);
}

pub fn check_pool_serve_plan(idle: &WarmPoolTarget, claimed: &WarmPoolTarget)
    requires idle.status is Active, idle.mode is OnDemandCold, idle.op_lease is None,
        idle.last_detached_at_ms == 5, idle.idle_ttl_ms == Some(5), idle.active_claims == 0,
        idle.target_replicas == 0, claimed.active_claims == 1, claimed.target_replicas == 0,
{
    let later = plan_pool_serve(idle, true, false, Some(0), 9);
    let expiry_over_convergence = plan_pool_serve(idle, false, true, None, 10);
    let blocked = plan_pool_serve(claimed, true, false, Some(1), 9);
    let already_zero = plan_pool_serve(claimed, true, true, Some(0), 9);
    assert(blocked is WaitingForClaims && already_zero is Resize); // checks pool_serve_plan_rule as pool-serve-plan with check_pool_serve_plan in pool_serving_prioritizes_expiry_and_inflight_claims
    assert(later == PoolServePlan::IdleUntil(10));
    assert(expiry_over_convergence == PoolServePlan::ExpiredIdle(10));
}

pub fn check_pool_reconcile_stage(mode: WarmPoolMode, status: WarmPoolStatus) {
    let legacy = pool_reconcile_stage(WarmPoolMode::OperatorCustom, WarmPoolStatus::Active);
    let normal = pool_reconcile_stage(WarmPoolMode::LaneDefault, WarmPoolStatus::Active);
    let retired = pool_reconcile_stage(WarmPoolMode::OperatorCustom, WarmPoolStatus::Retired);
    assert(legacy == PoolReconcileStage::DrainLegacy && normal == PoolReconcileStage::Serve && retired == PoolReconcileStage::Steady); // checks pool_reconcile_stage_rule as pool-reconcile-stage with check_pool_reconcile_stage in pool_reconcile_stage_preserves_legacy_drain_and_terminal_dispatch
    let selected = pool_reconcile_stage(mode, status);
    assert(selected is DrainLegacy ==> mode is OperatorCustom && (status is Preparing || status is Active));
}

pub fn check_drain_claim_diagnostic(status: WarmPoolStatus, claims: u64, first: Option<i64>, durable: Option<i64>, now: i64) {
    let equal = plan_drain_claim_diagnostic(WarmPoolStatus::Draining, 1, Some(30), Some(10), 120_010);
    let above = plan_drain_claim_diagnostic(WarmPoolStatus::Draining, 1, Some(30), Some(10), 120_011);
    let drained = plan_drain_claim_diagnostic(WarmPoolStatus::Draining, 0, Some(10), None, 120_011);
    let gate = plan_drain_claim_diagnostic(status, claims, first, durable, now);
    assert(equal is Skip && above is ReadOnce && drained is Skip && (gate is ReadOnce ==> status is Draining && claims > 0)); // checks drain_claim_diagnostic_rule as drain-claim-diagnostic with check_drain_claim_diagnostic in pool_drain_diagnostic_uses_earliest_wait_and_strict_cooldown
}

pub fn check_claim_target_admission(
    pool: &str, mode: WarmPoolMode, status: WarmPoolStatus, replicas: u32,
    refill: bool, fallback: bool, lane: ClaimBootstrapLane<'_>,
) {
    use ClaimBootstrapLane::*;
    use ClaimTargetAdmission::*;
    use WarmPoolMode::*;
    use WarmPoolStatus::*;

    let current = plan_claim_target_admission(pool, mode, status, replicas, refill, fallback, lane);
    let unread = plan_claim_target_admission("same", LaneDefault, Preparing, 1, false, false, Unread);
    let foreign = plan_claim_target_admission("same", LaneDefault, Preparing, 1, false, true,
        Observed { active_default: None, candidate: Some("other") });
    let sole = plan_claim_target_admission("same", LaneDefault, Preparing, 1, false, true,
        Observed { active_default: None, candidate: Some("same") });
    proof! { reveal_strlit("same"); reveal_strlit("other"); }
    assert(foreign is Refuse); // checks claim_target_admission_rule as claim-target-admission with check_claim_target_admission in sequential_claim_requires_a_writable_target_and_exact_bootstrap_lane
    assert(unread is ReadBootstrapLane && sole is PromoteBootstrap);
    assert(current is IncrementActive ==> status is Active);
    assert(current is PromoteBootstrap ==> mode is LaneDefault && status is Preparing && replicas > 0 && fallback);
    assert(current is PromoteBootstrap ==> (lane matches Observed { active_default, candidate }
        && active_default is None && (candidate matches Some(id) ==> id@ == pool@)));
    assert(mode is OnDemandCold && refill ==> current is Refuse);
}

pub fn check_normalized_pool_claim_name(raw: &str) {
    let empty = normalize_pool_claim_name("");
    let prefixed = normalize_pool_claim_name("cma-claim-");
    proof! { reveal_strlit(""); reveal_strlit("cma-claim-"); }
    assert(empty@ == "cma-claim-"@); // checks normalized_pool_claim_name_rule as normalized-pool-claim-name with check_normalized_pool_claim_name in pool_claim_replay_preserves_the_exact_provider_name
    assert(prefixed@ == "cma-claim-"@);
    let result = normalize_pool_claim_name(raw);
    assert(result@ == raw@ || result@ == "cma-claim-"@ + raw@);
}

pub fn check_pool_claim_replay_identity(stored: PoolClaimIdentity<'_>, requested: PoolClaimIdentity<'_>) {
    let ghost same_origin = stored.pool_id@ == requested.pool_id@ && stored.sandbox_id@ == requested.sandbox_id@
        && stored.owner_id@ == requested.owner_id@ && stored.op_id@ == requested.op_id@
        && stored.origin_fence == requested.origin_fence;
    let accepted = pool_claim_replay_matches(stored, requested);
    let valid = pool_claim_replay_matches(
        PoolClaimIdentity { pool_id: "p", sandbox_id: "a", claim_name: "", owner_id: "o", op_id: "op", origin_fence: 1 },
        PoolClaimIdentity { pool_id: "p", sandbox_id: "a", claim_name: "cma-claim-", owner_id: "o", op_id: "op", origin_fence: 1 },
    );
    let foreign = pool_claim_replay_matches(
        PoolClaimIdentity { pool_id: "p", sandbox_id: "a", claim_name: "", owner_id: "o", op_id: "op", origin_fence: 1 },
        PoolClaimIdentity { pool_id: "p", sandbox_id: "b", claim_name: "cma-claim-", owner_id: "o", op_id: "op", origin_fence: 1 },
    );
    let later = pool_claim_replay_matches(
        PoolClaimIdentity { pool_id: "p", sandbox_id: "a", claim_name: "", owner_id: "o", op_id: "op", origin_fence: 1 },
        PoolClaimIdentity { pool_id: "p", sandbox_id: "a", claim_name: "cma-claim-", owner_id: "o", op_id: "op", origin_fence: 2 },
    );
    proof! { reveal_strlit(""); reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("cma-claim-"); }
    assert(valid && !foreign && !later && (accepted ==> same_origin)); // checks pool_claim_replay_identity_rule as pool-claim-replay-identity with check_pool_claim_replay_identity in pool_claim_replay_preserves_the_exact_provider_name
}

pub fn check_pool_claim_adoption_identity(claim: &str, authority: Option<&str>, stored_claim: &str, stored_pool: &str) {
    let accepted = pool_claim_adoption_matches(claim, authority, stored_claim, stored_pool);
    let kept = pool_claim_adoption_matches("claim", Some("pool"), "claim", "pool");
    let no_authority = pool_claim_adoption_matches("claim", None, "claim", "pool");
    let foreign = pool_claim_adoption_matches("claim", Some("pool"), "other", "pool");
    let wrong_pool = pool_claim_adoption_matches("claim", Some("foreign"), "claim", "pool");
    proof! { reveal_strlit("claim"); reveal_strlit("other"); reveal_strlit("pool"); reveal_strlit("foreign"); }
    let ghost exact = claim@ == stored_claim@ && (authority matches Some(pool) ==> pool@ == stored_pool@);
    assert(kept && no_authority && !foreign && !wrong_pool && (accepted <==> exact)); // checks pool_claim_adoption_identity_rule as pool-claim-adoption-identity with check_pool_claim_adoption_identity in pool_claim_adoption_binds_claim_and_optional_pool
}

pub fn check_pool_claim_adopted_evidence(key: &str, stored: Option<&str>, status: Option<&str>, evidence: Option<&str>) {
    let accepted = pool_claim_adopted_evidence(key, stored, status, evidence);
    let native = pool_claim_adopted_evidence("debt", Some("debt"), Some("settled"), Some("pool_claim_adopted"));
    let missing = pool_claim_adopted_evidence("debt", Some("debt"), Some("settled"), None);
    let ghost exact = (stored matches Some(id) && id@ == key@)
        && (status matches Some(label) && label@ == "settled"@)
        && (evidence matches Some(id) && id@ == "pool_claim_adopted"@);
    assert(native && !missing && (accepted ==> exact)); // checks pool_claim_adopted_evidence_rule as pool-claim-adopted-evidence with check_pool_claim_adopted_evidence in claim_adoption_evidence_requires_the_original_settled_debt
}

pub fn check_pool_claim_parent_receipt() {
    use PoolClaimParentDecision::*;
    use PoolClaimParentReceipt::*;
    use PoolClaimParentWrite::*;
    let guard = plan_pool_claim_parent_receipt(Guard, Superseded, None);
    let adopt = plan_pool_claim_parent_receipt(Adopt, Superseded, None);
    let accepted = plan_pool_claim_parent_receipt(Guard, Applied, None);
    let stale = plan_pool_claim_parent_receipt(Guard, Superseded, Some(PoolClaimFenceReadback::StaleFence));
    let current = plan_pool_claim_parent_receipt(Guard, Superseded, Some(PoolClaimFenceReadback::Current));
    assert(adopt is RefuseSuperseded); // checks pool_claim_parent_receipt_rule as pool-claim-parent-receipt with check_pool_claim_parent_receipt in parent_claim_receipt_only_reads_back_a_superseded_guard
    assert(guard is ReadFence && accepted is Accept && stale is RefuseStaleFence && current is RefuseSuperseded);
}

pub fn check_occupied_pool_generation(generation: u64) {
    let previous = observe_occupied_pool_generation(Some(9), 3);
    let first = observe_occupied_pool_generation(None, generation);
    assert(previous == 9 && first == generation); // checks occupied_pool_generation_rule as occupied-pool-generation with check_occupied_pool_generation in occupied_pool_generation_keeps_every_prior_observation
}

pub fn check_prefer_cold_pool(id: &str) {
    let active = prefer_cold_pool((true, 0, id), Some((false, u64::MAX, id)));
    let newer = prefer_cold_pool((false, 2, id), Some((false, 1, id)));
    let equal = prefer_cold_pool((true, 1, id), Some((true, 1, id)));
    assert(active && newer && !equal); // checks prefer_cold_pool_rule as prefer-cold-pool with check_prefer_cold_pool in cold_pool_order_uses_active_state_generation_and_pool_identity
}

pub fn check_finish_writable_pool(pool_id: String) {
    proof_decl! { let ghost expected = pool_id@; }
    let live = finish_writable_pool(Some((false, 2, pool_id)), true, Some(8));
    let veto = finish_writable_pool(None, true, Some(8));
    let next = finish_writable_pool(None, false, Some(8));
    let saturated = finish_writable_pool(None, false, Some(u64::MAX));
    let missing = finish_writable_pool(None, false, None);
    assert((live matches WritablePoolShape::Live { pool_id, active } && !active && pool_id@ == expected) && veto is Transitioning && (next matches WritablePoolShape::Absent { next_generation } && next_generation == 9) && (saturated matches WritablePoolShape::Absent { next_generation } && next_generation == u64::MAX) && (missing matches WritablePoolShape::Absent { next_generation } && next_generation == 0)); // checks finish_writable_pool_rule as finish-writable-pool with check_finish_writable_pool in writable_pool_resolution_keeps_cold_before_transition_and_saturates_generation
}

pub fn check_writable_shape_row(lane: WarmPoolLane, row_lane: WarmPoolLane, status: WarmPoolStatus) {
    use WarmPoolLane::*;
    use WarmPoolMode::*;
    use WarmPoolStatus::*;
    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    let selected = plan_writable_shape_row(Agent, Agent, LaneDefault, Active, 1, "a", Some("a"));
    let disabled = plan_writable_shape_row(Agent, Agent, LaneDefault, Active, 0, "a", Some("a"));
    let unselected = plan_writable_shape_row(Agent, Agent, LaneDefault, Active, 1, "a", Some("b"));
    let draining = plan_writable_shape_row(Agent, Agent, OnDemandCold, Draining, 0, "a", None);
    let retired = plan_writable_shape_row(Agent, Agent, OnDemandCold, Retired, 0, "a", None);
    let foreign = plan_writable_shape_row(Agent, Machine, OnDemandCold, Active, 1, "a", None);
    assert(selected matches WritableShapeRow::SelectedDefault { active: true } && disabled is Ignore && unselected is Ignore && draining is Transitioning && retired is Ignore && foreign is Ignore); // checks writable_shape_row_rule as writable-shape-row with check_writable_shape_row in writable_shape_selection_and_cold_drain_veto_are_exact
    let planned = plan_writable_shape_row(lane, row_lane, OnDemandCold, status, 0, "a", None);
    assert(planned is Transitioning ==> status is Draining || status is Removing);
}

/// The state after every target of `rows`, in their order, from any earlier state. It follows the rule, whatever the rule says.
spec fn reaches(first: WritableShapeScan<'_>, rows: Seq<StoredShape<'_>>, last: WritableShapeScan<'_>) -> bool
    decreases rows.len(),
{
    if rows.len() == 0 {
        last == first
    } else {
        exists |mid: WritableShapeScan<'_>| reaches(first, rows.drop_last(), mid)
            && #[trigger] shape_scan_step_rule(mid, rows.last(), WritableShapeStep::Read(last))
    }
}

/// One step carries the answer over the targets before it to the answer with its own target.
spec fn carries(lane: WarmPoolLane, selected: Option<&str>) -> bool {
    forall |before: WritableShapeScan<'_>, row: StoredShape<'_>, next: WritableShapeScan<'_>, seen: Seq<StoredShape<'_>>|
        #[trigger] shape_scan_holds(before, lane, selected, seen) && #[trigger] shape_scan_step_rule(before, row, WritableShapeStep::Read(next))
            ==> shape_scan_holds(next, lane, selected, seen.push(row))
}

proof fn every_target_counts(first: WritableShapeScan<'_>, rows: Seq<StoredShape<'_>>, last: WritableShapeScan<'_>, lane: WarmPoolLane, selected: Option<&str>, seen: Seq<StoredShape<'_>>)
    requires reaches(first, rows, last),
    ensures carries(lane, selected) && shape_scan_holds(first, lane, selected, seen) ==> shape_scan_holds(last, lane, selected, seen + rows),
    decreases rows.len(),
{
    if rows.len() == 0 {
        assert(seen + rows =~= seen);
    } else {
        let mid = choose |mid: WritableShapeScan<'_>| reaches(first, rows.drop_last(), mid)
            && #[trigger] shape_scan_step_rule(mid, rows.last(), WritableShapeStep::Read(last));
        every_target_counts(first, rows.drop_last(), mid, lane, selected, seen);
        assert((seen + rows.drop_last()).push(rows.last()) =~= seen + rows);
    }
}

/// Every target in its order, as the cursor hands them over, until the first selected default.
fn read_shapes<'a>(first: WritableShapeScan<'a>, rows: &[StoredShape<'_>]) -> (read: Result<WritableShapeScan<'a>, (usize, WritablePoolShape)>)
    ensures match read {
        Ok(last) => reaches(first, rows@, last),
        Err((at, answer)) => at < rows@.len() && exists |before: WritableShapeScan<'_>| reaches(first, rows@.take(at as int), before)
            && #[trigger] shape_scan_step_rule(before, rows@[at as int], WritableShapeStep::Found(answer)),
    },
{
    let ghost start = first;
    let mut scan = first;
    let mut at = 0;
    while at < rows.len()
        invariant at <= rows@.len(), start == first, reaches(start, rows@.take(at as int), scan),
        decreases rows@.len() - at,
    {
        let ghost before = scan;
        let row = rows[at];
        match scan.read(row) {
            WritableShapeStep::Found(answer) => {
                assert(shape_scan_step_rule(before, rows@[at as int], WritableShapeStep::Found(answer)));
                assert(at < rows@.len());
                assert(reaches(first, rows@.take(at as int), before));
                assert(exists |before: WritableShapeScan<'_>| reaches(first, rows@.take(at as int), before)
                    && #[trigger] shape_scan_step_rule(before, rows@[at as int], WritableShapeStep::Found(answer)));
                return Err((at, answer));
            }
            WritableShapeStep::Read(next) => {
                proof {
                    let grown = rows@.take(at + 1);
                    assert(grown.drop_last() =~= rows@.take(at as int) && grown.last() == rows@[at as int]);
                    assert(shape_scan_step_rule(before, grown.last(), WritableShapeStep::Read(next)));
                }
                scan = next;
            }
        }
        at += 1;
    }
    proof { assert(rows@.take(at as int) =~= rows@); }
    Ok(scan)
}

pub fn check_shape_scan_start(lane: WarmPoolLane, selected: Option<&str>) {
    let scan = WritableShapeScan::start(lane, selected);
    let answer = scan.finish();
    assert(answer matches WritablePoolShape::Absent { next_generation } && next_generation == 0); // checks shape_scan_start_rule as shape-scan-start with check_shape_scan_start in writable_shape_scan::no_stored_target_gives_the_first_generation
}

/// Any number of targets after any earlier ones: each one counts, wherever it stands.
pub fn check_shape_scan_every_target(scan: WritableShapeScan<'_>, rows: &[StoredShape<'_>], lane: WarmPoolLane, selected: Option<&str>, Ghost(seen): Ghost<Seq<StoredShape<'_>>>)
    requires shape_scan_holds(scan, lane, selected, seen),
{
    let ghost first = scan;
    let read = read_shapes(scan, rows);
    proof {
        if read is Ok {
            every_target_counts(first, rows@, read->Ok_0, lane, selected, seen);
        } else {
            let (at, answer) = (read->Err_0.0, read->Err_0.1);
            let before = choose |before: WritableShapeScan<'_>| reaches(first, rows@.take(at as int), before)
                && #[trigger] shape_scan_step_rule(before, rows@[at as int], WritableShapeStep::Found(answer));
            every_target_counts(first, rows@.take(at as int), before, lane, selected, seen);
        }
    }
    assert(match read { Ok(last) => shape_scan_holds(last, lane, selected, seen + rows@), Err((at, _)) => selected_default(lane, selected, rows@[at as int]) }); // checks shape_scan_step_rule as shape-scan-last-only with check_shape_scan_every_target in writable_shape_scan::the_best_cold_target_wins_in_every_order
}

pub fn check_shape_scan_default(scan: WritableShapeScan<'_>, row: StoredShape<'_>, lane: WarmPoolLane, selected: Option<&str>, Ghost(seen): Ghost<Seq<StoredShape<'_>>>)
    requires shape_scan_holds(scan, lane, selected, seen), selected_default(lane, selected, row),
{
    let step = scan.read(row);
    assert(step matches WritableShapeStep::Found(WritablePoolShape::Live { pool_id, active }) && pool_id@ == row.pool_id@ && active == row.status is Active); // checks shape_scan_step_rule as shape-scan-default with check_shape_scan_default in writable_shape_scan::the_selected_default_ends_the_reading definition of writable_shape_scan::WritableShapeScan::read
}

pub fn check_shape_scan_finish<'a>(lane: WarmPoolLane, selected: Option<&str>, up: WritableShapeScan<'a>, down: WritableShapeScan<'a>, mixed: WritableShapeScan<'a>, leaves: WritableShapeScan<'a>, foreign: WritableShapeScan<'a>, unfit: WritableShapeScan<'a>, any: WritableShapeScan<'a>, low: StoredShape<'_>, high: StoredShape<'_>, leaving: StoredShape<'_>, other_lane: StoredShape<'_>, other_policy: StoredShape<'_>, Ghost(rows): Ghost<Seq<StoredShape<'_>>>)
    requires
        cold_target(lane, low), cold_target(lane, high), outranks(high, low), leaving_target(lane, leaving),
        fits_request(other_lane), !(other_lane.lane is Agent <==> lane is Agent), stored_generation(other_lane) == 7,
        other_policy.configuration matches Some(fit) && fit.same_shape && !fit.same_policy, other_policy.binding matches Some(fit) && fit.same_shape && fit.same_policy,
        shape_scan_holds(up, lane, selected, seq![low, high]), shape_scan_holds(down, lane, selected, seq![high, low]),
        shape_scan_holds(mixed, lane, selected, seq![leaving, low]), shape_scan_holds(leaves, lane, selected, seq![low, leaving].subrange(1, 2)),
        shape_scan_holds(foreign, lane, selected, seq![other_lane]), shape_scan_holds(unfit, lane, selected, seq![other_policy]),
        shape_scan_holds(any, lane, selected, rows),
{
    let (up, down, mixed, leaves, foreign, unfit, any) = (up.finish(), down.finish(), mixed.finish(), leaves.finish(), foreign.finish(), unfit.finish(), any.finish());
    proof {
        let (rising, falling, both, last, one, none) = (seq![low, high], seq![high, low], seq![leaving, low], seq![low, leaving].subrange(1, 2), seq![other_lane], seq![other_policy]);
        assert(rising[0] == low && rising[1] == high && falling[0] == high && falling[1] == low && both[0] == leaving && both[1] == low);
        assert(last[0] == leaving && one[0] == other_lane && none[0] == other_policy && !fits_request(other_policy));
    }
    assert((up matches WritablePoolShape::Live { pool_id, active } && pool_id@ == high.pool_id@ && active == high.status is Active) && (down matches WritablePoolShape::Live { pool_id, active } && pool_id@ == high.pool_id@ && active == high.status is Active) && (mixed matches WritablePoolShape::Live { pool_id, active: _ } && pool_id@ == low.pool_id@) && leaves is Transitioning && (foreign matches WritablePoolShape::Absent { next_generation } && next_generation == 8) && (unfit matches WritablePoolShape::Absent { next_generation } && next_generation == 0) && shape_choice(lane, selected, rows, any)); // checks shape_scan_finish_rule as shape-scan-finish with check_shape_scan_finish in writable_shape_scan::the_best_cold_target_wins_in_every_order
}

pub fn check_text_after(text: &str, other: &str) {
    let same = text_after(text, text);
    let after = text_after(text, other);
    assert(!same); // checks text_after_rule as text-after with check_text_after in text_order_is_the_byte_order_of_str
    assert(cma_pools::text_order::text_before(other.spec_bytes(), text.spec_bytes()) ==> after);
}

pub fn check_retirable_spare(stored: &StoredSpare<'_>, at: &str) {
    let spare = StoredSpare { id: Some("spare"), state: Some("ready"), owned: false, payload_state: Some("ready"),
        revision: Some(3), payload_revision: Some(3), lease_until: Some(at), lease_is_time: true };
    let valid = retirable_spare(&spare, at);
    let owned = retirable_spare(&StoredSpare { owned: true, ..spare }, at);
    let moved = retirable_spare(&StoredSpare { payload_revision: Some(4), ..spare }, at);
    let unread = retirable_spare(&StoredSpare { lease_is_time: false, ..spare }, at);
    assert(valid == Some(3i64) && owned is None && moved is None && unread is None); // checks retirable_spare_rule as retirable-spare with check_retirable_spare in only_an_unowned_ready_spare_with_an_ended_lease_may_go
    let any = retirable_spare(stored, at);
    assert(any is Some ==> !stored.owned && stored.lease_is_time && any == stored.payload_revision);
}

pub fn check_retiring_spares(at: &str) {
    let spare = StoredSpare { id: Some("spare"), state: Some("ready"), owned: false, payload_state: Some("ready"),
        revision: Some(3), payload_revision: Some(3), lease_until: Some(at), lease_is_time: true };
    let rows = [spare, StoredSpare { id: Some("early"), ..spare }, StoredSpare { owned: true, ..spare }, StoredSpare { id: Some("late"), ..spare }];
    let chosen = retiring_spares(&rows, 1, at);
    assert(spare_may_go(&rows@[1], at) && spare_may_go(&rows@[3], at) && !spare_may_go(&rows@[2], at));
    assert(names_row(chosen@, 3)); // checks retiring_spares_rule as retiring-spares-first-only with check_retiring_spares in every_spare_above_the_kept_rows_that_may_go_is_named_once_from_the_last
    assert(names_row(chosen@, 1)); // checks retiring_spares_rule as retiring-spares-last-only with check_retiring_spares in every_spare_above_the_kept_rows_that_may_go_is_named_once_from_the_last definition of spare_retirement::retiring_spares
    proof {
        if chosen@.len() > 2 { assert(chosen@[0].position > chosen@[1].position && chosen@[1].position > chosen@[2].position); }
    }
    assert(chosen@ =~= seq![RetiringSpare { id: "late", position: 3, revision: 3 }, RetiringSpare { id: "early", position: 1, revision: 3 }]);
    let none = retiring_spares(&rows, 4, at);
    proof { if none@.len() > 0 { assert(none@[0].position >= 4); } }
    assert(none@.len() == 0);
}

pub fn check_recount_spares() {
    let first = recount_spares(0, Some("surplus_cas_lost"));
    let seventh = recount_spares(6, Some("surplus_cas_lost"));
    let spent = recount_spares(7, Some("surplus_cas_lost"));
    assert(first && seventh && !spent); // checks recount_spares_rule as recount-spares with check_recount_spares in a_lost_write_is_counted_again_until_the_last_attempt
}

pub fn check_recount_reason(other: &str)
    requires other@ != "surplus_cas_lost"@,
{
    let lost = recount_spares(0, Some("surplus_cas_lost"));
    let moved = recount_spares(0, Some(other));
    let without = recount_spares(0, None);
    assert(lost && !moved && !without); // checks recount_spares_rule as recount-spares-reason with check_recount_reason in only_the_conflict_of_a_lost_write_is_counted_again definition of spare_retirement::recount_spares
}

pub fn check_awaited_cold_pool(cold: u8) {
    let waiting = awaited_cold_pool(false, Some(cold));
    let active = awaited_cold_pool(true, Some(cold));
    let without = awaited_cold_pool::<u8>(false, None);
    assert(waiting == Some(cold) && active is None && without is None); // checks awaited_cold_pool_rule as awaited-cold-pool with check_awaited_cold_pool in a_create_waits_only_for_the_pool_that_can_still_come
}

pub fn check_awaits_first_default(pool: &str) {
    let new = awaits_first_default(None);
    let empty = awaits_first_default(Some(None));
    let named = awaits_first_default(Some(Some(pool)));
    assert(new && empty && !named); // checks awaits_first_default_rule as awaits-first-default with check_awaits_first_default in a_create_waits_only_for_the_pool_that_can_still_come
}

pub fn check_absent_pool_route(cold: u8, generation: u64) {
    let same = StagedDefault { same_shape: true, same_pod_policy: true };
    let default = absent_pool_route(Some(same), Some(cold), generation);
    let policy = absent_pool_route(Some(StagedDefault { same_pod_policy: false, ..same }), Some(cold), generation);
    let shape = absent_pool_route::<u8>(Some(StagedDefault { same_shape: false, ..same }), None, 1);
    let fresh = absent_pool_route::<u8>(None, None, 0);
    assert(default is AwaitDefault && policy == AbsentPoolRoute::CreateCold(cold) && shape is AwaitReplacement && fresh is UseCached); // checks absent_pool_rule as absent-pool with check_absent_pool_route in a_create_waits_only_for_the_pool_that_can_still_come
}

pub fn check_claim_refusal(status: WarmPoolStatus, reason: &'static str) {
    let again = claim_refusal(StoreFailure::NotWritable(status), 1, 3);
    let last = claim_refusal(StoreFailure::NotWritable(status), 2, 3);
    let lost = claim_refusal(StoreFailure::CustodyLost, 0, 3);
    let invalid = claim_refusal(StoreFailure::Invalid(reason), 0, 3);
    let other = claim_refusal(StoreFailure::Other, 0, 3);
    assert(again is Reroute && last == ClaimRefusal::NotWritable(status) && lost is CustodyLost && invalid == ClaimRefusal::Permanent(reason) && other is Retry); // checks claim_refusal_rule as claim-refusal with check_claim_refusal in a_refused_claim_moves_on_only_to_another_pool
}

pub fn check_failed_adoption(detail: &str) {
    proof { reveal_strlit("spent"); reveal_strlit("refused"); reveal_strlit("busy"); }
    let foreign = failed_adoption(AdoptionFailure::IdentityConflict(detail), "spent", "refused");
    let exhausted = failed_adoption(AdoptionFailure::Rejected("spent"), "spent", "refused");
    let refused = failed_adoption(AdoptionFailure::Rejected("refused"), "spent", "refused");
    let rejected = failed_adoption(AdoptionFailure::Rejected("busy"), "spent", "refused");
    let other = failed_adoption(AdoptionFailure::Other, "spent", "refused");
    assert(foreign == FailedAdoption::CleanUp(detail) && exhausted == FailedAdoption::CleanUp("spent") && refused == FailedAdoption::CleanUp("refused") && rejected is KeepClaim && other is KeepClaim); // checks failed_adoption_rule as failed-adoption with check_failed_adoption in a_failed_adoption_is_cleaned_up_only_when_it_can_never_finish
}

pub fn check_failed_detach(status: WarmPoolStatus, reason: &'static str) {
    let lost = failed_detach_cleans_up(StoreFailure::CustodyLost);
    let uncertain = failed_detach_cleans_up(StoreFailure::Other);
    let status = failed_detach_cleans_up(StoreFailure::NotWritable(status));
    let invalid = failed_detach_cleans_up(StoreFailure::Invalid(reason));
    assert(lost && !uncertain && !status && !invalid); // checks failed_detach_rule as failed-detach with check_failed_detach in a_refused_claim_moves_on_only_to_another_pool
}

pub fn check_cold_refusal(status: WarmPoolStatus, reason: &'static str) {
    let next = cold_refusal(StoreFailure::NotWritable(status));
    let invalid = cold_refusal(StoreFailure::Invalid(reason));
    let lost = cold_refusal(StoreFailure::CustodyLost);
    let other = cold_refusal(StoreFailure::Other);
    assert(next is NextGeneration && invalid == ColdRefusal::Permanent(reason) && lost is Retry && other is Retry); // checks cold_refusal_rule as cold-refusal with check_cold_refusal in a_refused_claim_moves_on_only_to_another_pool
}

pub fn check_pool_hit_label() {
    let created = pool_hit_label(2, WarmPoolMode::OnDemandCold, true);
    let warm = pool_hit_label(2, WarmPoolMode::OnDemandCold, false);
    let cold = pool_hit_label(0, WarmPoolMode::OnDemandCold, false);
    let empty = pool_hit_label(0, WarmPoolMode::LaneDefault, true);
    let custom = pool_hit_label(0, WarmPoolMode::OperatorCustom, true);
    assert(created@ == "cold_pool_created"@ && warm@ == "warm_hit"@ && cold@ == "cold_pool_hit"@ && empty@ == "warm_empty_cold_create"@ && custom@ == "warm_empty_cold_create"@); // checks pool_hit_label_rule as pool-hit-label with check_pool_hit_label in a_chosen_pool_is_counted_under_one_name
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

pub fn check_same_optional_text(text: &str, other: &str)
    requires text@ != other@,
{
    let same = same_optional_text(Some(text), Some(text));
    let absent = same_optional_text(None, None);
    let changed = same_optional_text(Some(text), Some(other));
    let lost = same_optional_text(Some(text), None);
    let new = same_optional_text(None, Some(text));
    assert(same && absent && !changed && !lost && !new); // checks same_optional_text_rule as same-optional-text with check_same_optional_text in a_member_belongs_only_to_the_create_that_took_it
}

pub fn check_same_member_runtime(text: &str, other: &str)
    requires text@ != other@,
{
    let runtime = MemberRuntime { id: text, generation: Some(1), version: text, boot: None };
    let same = same_member_runtime(Some(runtime), Some(runtime));
    let absent = same_member_runtime(None, None);
    let unstarted = same_member_runtime(Some(runtime), None);
    let renamed = same_member_runtime(Some(runtime), Some(MemberRuntime { id: other, ..runtime }));
    let later = same_member_runtime(Some(runtime), Some(MemberRuntime { generation: Some(2), ..runtime }));
    let unnumbered = same_member_runtime(Some(runtime), Some(MemberRuntime { generation: None, ..runtime }));
    let updated = same_member_runtime(Some(runtime), Some(MemberRuntime { version: other, ..runtime }));
    let restarted = same_member_runtime(Some(runtime), Some(MemberRuntime { boot: Some(text), ..runtime }));
    assert(same && !absent && !unstarted && !renamed && !later && !unnumbered && !updated && !restarted); // checks same_member_runtime_rule as same-member-runtime with check_same_member_runtime in a_member_belongs_only_to_the_create_that_took_it
}

pub fn check_member_belongs(text: &str, other: &str)
    requires text@ != other@,
{
    let runtime = Some(MemberRuntime { id: text, generation: Some(1), version: text, boot: Some(text) });
    let owned = MemberOwner { operation: text, owner: text };
    let sandbox = AskingSandbox { operation: Some(text), owner: text, runtime };
    let own = member_belongs(&owned, runtime, &sandbox, true, true);
    let manual = member_belongs(&owned, runtime, &AskingSandbox { operation: None, ..sandbox }, true, true);
    let later = member_belongs(&owned, runtime, &AskingSandbox { operation: Some(other), ..sandbox }, true, true);
    let foreign = member_belongs(&owned, runtime, &AskingSandbox { owner: other, ..sandbox }, true, true);
    let profile = member_belongs(&owned, runtime, &sandbox, false, true);
    let unstarted = member_belongs(&owned, runtime, &AskingSandbox { runtime: None, ..sandbox }, true, true);
    let home = member_belongs(&owned, runtime, &sandbox, true, false);
    assert(own && !manual && !later && !foreign && !profile && !unstarted && !home); // checks member_belongs_rule as member-belongs with check_member_belongs in a_member_belongs_only_to_the_create_that_took_it
}

pub fn check_machine_origin(text: &str, other: &str)
    requires text@ != other@,
{
    let storage = HomeStorage { reference: text, generation: text };
    let home = MemberHome { volume: text, storage: Some(storage), claim: Some(text) };
    let member = PreparedMachine { id: text, state: WarmSandboxState::Claimed, machine: true, owner: Some(MemberOwner { operation: text, owner: text }), home: Some(home) };
    let sandbox = RetainedMachine { id: text, operation: text, owner: text, home: Some(home) };
    let proved = machine_origin_proved(&member, &sandbox, true, true);
    let renamed = machine_origin_proved(&member, &RetainedMachine { id: other, ..sandbox }, true, true);
    let waiting = machine_origin_proved(&PreparedMachine { state: WarmSandboxState::Ready, ..member }, &sandbox, true, true);
    let plain = machine_origin_proved(&PreparedMachine { machine: false, ..member }, &sandbox, true, true);
    let unowned = machine_origin_proved(&PreparedMachine { owner: None, ..member }, &sandbox, true, true);
    let foreign = machine_origin_proved(&member, &RetainedMachine { owner: other, ..sandbox }, true, true);
    let later = machine_origin_proved(&member, &RetainedMachine { operation: other, ..sandbox }, true, true);
    let profile = machine_origin_proved(&member, &sandbox, false, true);
    let request = machine_origin_proved(&member, &sandbox, true, false);
    let homeless = machine_origin_proved(&PreparedMachine { home: None, ..member }, &RetainedMachine { home: None, ..sandbox }, true, true);
    let volume = machine_origin_proved(&member, &RetainedMachine { home: Some(MemberHome { volume: other, ..home }), ..sandbox }, true, true);
    let unstored = machine_origin_proved(&PreparedMachine { home: Some(MemberHome { storage: None, ..home }), ..member }, &RetainedMachine { home: Some(MemberHome { storage: None, ..home }), ..sandbox }, true, true);
    let reference = machine_origin_proved(&member, &RetainedMachine { home: Some(MemberHome { storage: Some(HomeStorage { reference: other, ..storage }), ..home }), ..sandbox }, true, true);
    let generation = machine_origin_proved(&member, &RetainedMachine { home: Some(MemberHome { storage: Some(HomeStorage { generation: other, ..storage }), ..home }), ..sandbox }, true, true);
    let unclaimed = machine_origin_proved(&PreparedMachine { home: Some(MemberHome { claim: None, ..home }), ..member }, &RetainedMachine { home: Some(MemberHome { claim: None, ..home }), ..sandbox }, true, true);
    let claim = machine_origin_proved(&member, &RetainedMachine { home: Some(MemberHome { claim: Some(other), ..home }), ..sandbox }, true, true);
    assert(proved && !renamed && !waiting && !plain && !unowned && !foreign && !later && !profile && !request && !homeless && !volume && !unstored && !reference && !generation && !unclaimed && !claim); // checks machine_origin_rule as machine-origin with check_machine_origin in a_prepared_machine_keeps_one_provenance
}

pub fn check_claim_cleanup() {
    let prepared = claim_cleanup(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback);
    let cold = claim_cleanup(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
    let other = claim_cleanup(MajorOpKind::RetireSandbox, OpExecPhase::FencingRollback);
    let running = claim_cleanup(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    let cold_running = claim_cleanup(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    assert(prepared is Prepared && cold is Detached && other is Foreign && running is Running && cold_running is Running); // checks claim_cleanup_rule as claim-cleanup with check_claim_cleanup in only_a_create_that_rolls_back_cleans_up_its_claim
}

pub fn check_reserved_agent(text: &str, other: &str)
    requires text@ != other@,
{
    let member = MemberAgent { sandbox: text, owner: text, workspace: text, worktree: text };
    let own = reserved_agent(&member, &member, true);
    let sandbox = reserved_agent(&MemberAgent { sandbox: other, ..member }, &member, true);
    let owner = reserved_agent(&MemberAgent { owner: other, ..member }, &member, true);
    let workspace = reserved_agent(&MemberAgent { workspace: other, ..member }, &member, true);
    let worktree = reserved_agent(&MemberAgent { worktree: other, ..member }, &member, true);
    let profile = reserved_agent(&member, &member, false);
    assert(own && !sandbox && !owner && !workspace && !worktree && !profile); // checks reserved_agent_rule as reserved-agent with check_reserved_agent in a_rollback_reads_only_the_reserved_agent
}

pub fn check_prepared_install() {
    let first = FirstCredential { managed: true, key_generation: 0, delivered: false, current: false, pending: false, revoke_debt: false, service_grants: false, service_scope: false };
    let running = Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing));
    let fresh = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &first, true);
    let active = prepared_install_reusable(SandboxStatus::Active, running, true, &first, true);
    let free = prepared_install_reusable(SandboxStatus::Provisioning, None, true, &first, true);
    let cold = prepared_install_reusable(SandboxStatus::Provisioning, Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing)), true, &first, true);
    let fenced = prepared_install_reusable(SandboxStatus::Provisioning, Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback)), true, &first, true);
    let manual = prepared_install_reusable(SandboxStatus::Provisioning, running, false, &first, true);
    let own_key = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { managed: false, ..first }, true);
    let keyed = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { key_generation: 1, ..first }, true);
    let delivered = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { delivered: true, ..first }, true);
    let current = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { current: true, ..first }, true);
    let pending = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { pending: true, ..first }, true);
    let owed = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { revoke_debt: true, ..first }, true);
    let granted = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { service_grants: true, ..first }, true);
    let scoped = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &FirstCredential { service_scope: true, ..first }, true);
    let unclaimed = prepared_install_reusable(SandboxStatus::Provisioning, running, true, &first, false);
    assert(fresh && !active && !free && !cold && !fenced && !manual && !own_key && !keyed && !delivered && !current && !pending && !owed && !granted && !scoped && !unclaimed); // checks prepared_install_rule as prepared-install with check_prepared_install in a_prepared_install_counts_only_before_the_first_key
}

/// `create` is the ID of the Create of the Sandbox `text`. `foreign` has the same length and is not that ID.
pub fn check_prepared_workspace(text: &str, other: &str, create: &str, foreign: &str)
    requires
        text@ != other@,
        create.spec_bytes() == cma_sandbox_domain::workspace_bootstrap::create_prefix() + text.spec_bytes(),
        foreign.spec_bytes().len() == create.spec_bytes().len(),
        foreign.spec_bytes() != create.spec_bytes(),
{
    let names = MemberWorkspace { id: text, owner: text, sandbox: text, name: text, path: text };
    let waiting = WaitingWorkspace { profile_index: Some(0), same_profile: true, empty_source: true, same_execution: true, status: WorkspaceStatus::Preparing, leased: true, commit: None };
    let sandbox = AdoptingSandbox { id: text, status: SandboxStatus::Active, operation: Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, create)), credential_delivered: true, capture: false };
    let counts = prepared_workspace_counts(true, &names, &names, &waiting, text, &sandbox);
    let resolved = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { commit: Some(text), ..waiting }, text, &sandbox);
    let unowned = prepared_workspace_counts(false, &names, &names, &waiting, text, &sandbox);
    let id = prepared_workspace_counts(true, &MemberWorkspace { id: other, ..names }, &names, &waiting, text, &sandbox);
    let owner = prepared_workspace_counts(true, &MemberWorkspace { owner: other, ..names }, &names, &waiting, text, &sandbox);
    let parent = prepared_workspace_counts(true, &MemberWorkspace { sandbox: other, ..names }, &names, &waiting, text, &sandbox);
    let name = prepared_workspace_counts(true, &MemberWorkspace { name: other, ..names }, &names, &waiting, text, &sandbox);
    let path = prepared_workspace_counts(true, &MemberWorkspace { path: other, ..names }, &names, &waiting, text, &sandbox);
    let second = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { profile_index: Some(1), ..waiting }, text, &sandbox);
    let manual = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { profile_index: None, ..waiting }, text, &sandbox);
    let profile = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { same_profile: false, ..waiting }, text, &sandbox);
    let source = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { empty_source: false, ..waiting }, text, &sandbox);
    let execution = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { same_execution: false, ..waiting }, text, &sandbox);
    let ready = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { status: WorkspaceStatus::Ready, ..waiting }, text, &sandbox);
    let free = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { leased: false, ..waiting }, text, &sandbox);
    let commit = prepared_workspace_counts(true, &names, &names, &WaitingWorkspace { commit: Some(other), ..waiting }, text, &sandbox);
    let paused = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { status: SandboxStatus::Paused, ..sandbox });
    let idle = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { operation: None, ..sandbox });
    let cold = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { operation: Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, create)), ..sandbox });
    let fenced = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { operation: Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback, create)), ..sandbox });
    let borrowed = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { operation: Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, foreign)), ..sandbox });
    let unsigned = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { credential_delivered: false, ..sandbox });
    let capture = prepared_workspace_counts(true, &names, &names, &waiting, text, &AdoptingSandbox { capture: true, ..sandbox });
    assert(counts && resolved && !unowned && !id && !owner && !parent && !name && !path && !manual && !profile && !source && !execution && !ready && !free && !commit && !paused && !idle && !cold && !fenced && !unsigned && !capture); // checks prepared_workspace_rule as prepared-workspace with check_prepared_workspace in a_prepared_workspace_counts_only_for_its_own_create
    assert(!borrowed); // checks prepared_workspace_rule as prepared-workspace-create with check_prepared_workspace in a_prepared_workspace_counts_only_for_its_own_create definition of member_custody::prepared_workspace_counts
    assert(!second); // checks prepared_workspace_rule as prepared-workspace-index with check_prepared_workspace in a_prepared_workspace_counts_only_for_its_own_create definition of member_custody::prepared_workspace_counts
}

pub fn check_first_workspace(text: &str, other: &str)
    requires text@ != other@,
{
    let first = asks_first_workspace(Some(0), text, text);
    let second = asks_first_workspace(Some(1), text, text);
    let manual = asks_first_workspace(None, text, text);
    let foreign = asks_first_workspace(Some(0), other, text);
    assert(first && !manual && !foreign); // checks first_workspace_rule as first-workspace with check_first_workspace in only_the_reserved_workspace_and_agent_are_adopted
    assert(!second); // checks first_workspace_rule as first-workspace-index with check_first_workspace in only_the_reserved_workspace_and_agent_are_adopted definition of member_custody::asks_first_workspace
}

pub fn check_reserved_workspace(text: &str, other: &str)
    requires text@ != other@,
{
    let own = reserved_workspace(true, text, text);
    let profile = reserved_workspace(false, text, text);
    let foreign = reserved_workspace(true, other, text);
    assert(own && !profile && !foreign); // checks reserved_workspace_rule as reserved-workspace with check_reserved_workspace in only_the_reserved_workspace_and_agent_are_adopted
}

pub fn check_agent_adoption(text: &str, other: &str)
    requires text@ != other@,
{
    let owned = MemberOwner { operation: text, owner: text };
    let request = AgentRequest { operation: Some(text), owner: text, bound: false, same_content: true, same_workspace_profile: true, workspace: text };
    let commits = (Some(text), Some(text));
    let adopt = agent_adoption(&owned, text, &request, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let empty = agent_adoption(&owned, text, &request, SandboxStatus::Active, WorkspaceStatus::Ready, (None, None));
    let manual = agent_adoption(&owned, text, &AgentRequest { operation: None, ..request }, SandboxStatus::Paused, WorkspaceStatus::Ready, commits);
    let later = agent_adoption(&owned, text, &AgentRequest { operation: Some(other), ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let owner = agent_adoption(&owned, text, &AgentRequest { owner: other, ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let bound = agent_adoption(&owned, text, &AgentRequest { bound: true, ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let content = agent_adoption(&owned, text, &AgentRequest { same_content: false, ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let profile = agent_adoption(&owned, text, &AgentRequest { same_workspace_profile: false, ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let second = agent_adoption(&owned, text, &AgentRequest { workspace: other, ..request }, SandboxStatus::Active, WorkspaceStatus::Ready, commits);
    let paused = agent_adoption(&owned, text, &request, SandboxStatus::Paused, WorkspaceStatus::Preparing, commits);
    let preparing = agent_adoption(&owned, text, &request, SandboxStatus::Active, WorkspaceStatus::Preparing, commits);
    let moved = agent_adoption(&owned, text, &request, SandboxStatus::Active, WorkspaceStatus::Ready, (Some(text), Some(other)));
    let unresolved = agent_adoption(&owned, text, &request, SandboxStatus::Active, WorkspaceStatus::Ready, (Some(text), None));
    assert(adopt is Adopt && empty is Adopt && manual is NotReserved && later is NotReserved && owner is NotReserved && bound is NotReserved && content is NotReserved && profile is NotReserved && second is NotReserved && paused is SandboxNotReady && preparing is WorkspaceNotReady && moved is WorkspaceNotReady && unresolved is WorkspaceNotReady); // checks agent_adoption_rule as agent-adoption with check_agent_adoption in only_the_reserved_workspace_and_agent_are_adopted
}

pub fn check_install_plan() {
    let planned = install_matches_plan(true, true);
    let execution = install_matches_plan(false, true);
    let reaches = install_matches_plan(true, false);
    assert(planned && !execution && !reaches); // checks install_plan_rule as install-plan with check_install_plan in a_create_uses_only_its_own_receipt_and_plan
}

pub fn check_create_receipt(text: &str, other: &str)
    requires text@ != other@,
{
    let warm = create_receipt_belongs(true, MajorOpKind::ClaimPreparedSandbox, (7, 7), (text, text));
    let cold = create_receipt_belongs(false, MajorOpKind::ProvisionSandbox, (7, 7), (text, text));
    let warm_as_cold = create_receipt_belongs(false, MajorOpKind::ClaimPreparedSandbox, (7, 7), (text, text));
    let cold_as_warm = create_receipt_belongs(true, MajorOpKind::ProvisionSandbox, (7, 7), (text, text));
    let revive = create_receipt_belongs(true, MajorOpKind::ReviveSandbox, (7, 7), (text, text));
    let later = create_receipt_belongs(true, MajorOpKind::ClaimPreparedSandbox, (7, 8), (text, text));
    let foreign = create_receipt_belongs(true, MajorOpKind::ClaimPreparedSandbox, (7, 7), (text, other));
    assert(warm && cold && !warm_as_cold && !cold_as_warm && !revive && !later && !foreign); // checks create_receipt_rule as create-receipt with check_create_receipt in a_create_uses_only_its_own_receipt_and_plan
}

pub fn check_detached_member(text: &str, other: &str)
    requires text@ != other@,
{
    let stored = DetachedMember { claim: text, claim_uid: text, sandbox: Some(text), sandbox_uid: text, volume: text, volume_uid: text, pool: text, image: text };
    let row = DetachedRow { claim: text, image: Some(text), generation: 1, same_receipt: true, same_request: true };
    let agrees = detached_member_agrees(&stored, &stored, &row);
    let claim = detached_member_agrees(&stored, &DetachedMember { claim: other, ..stored }, &row);
    let claim_uid = detached_member_agrees(&stored, &DetachedMember { claim_uid: other, ..stored }, &row);
    let sandbox = detached_member_agrees(&stored, &DetachedMember { sandbox: Some(other), ..stored }, &row);
    let no_sandbox = detached_member_agrees(&stored, &DetachedMember { sandbox: None, ..stored }, &row);
    let sandbox_uid = detached_member_agrees(&stored, &DetachedMember { sandbox_uid: other, ..stored }, &row);
    let volume = detached_member_agrees(&stored, &DetachedMember { volume: other, ..stored }, &row);
    let volume_uid = detached_member_agrees(&stored, &DetachedMember { volume_uid: other, ..stored }, &row);
    let pool = detached_member_agrees(&stored, &DetachedMember { pool: other, ..stored }, &row);
    let image = detached_member_agrees(&stored, &DetachedMember { image: other, ..stored }, &row);
    let first = detached_member_agrees(&stored, &stored, &DetachedRow { claim: other, ..row });
    let row_image = detached_member_agrees(&stored, &stored, &DetachedRow { image: Some(other), ..row });
    let no_image = detached_member_agrees(&stored, &stored, &DetachedRow { image: None, ..row });
    let later = detached_member_agrees(&stored, &stored, &DetachedRow { generation: 2, ..row });
    let receipt = detached_member_agrees(&stored, &stored, &DetachedRow { same_receipt: false, ..row });
    let request = detached_member_agrees(&stored, &stored, &DetachedRow { same_request: false, ..row });
    assert(agrees && !claim && !claim_uid && !sandbox && !no_sandbox && !sandbox_uid && !volume && !volume_uid && !pool && !image && !first && !row_image && !no_image && !later && !receipt && !request); // checks detached_member_rule as detached-member with check_detached_member in an_old_member_goes_only_with_its_own_provider_objects
}

pub fn check_cleanup_fields() {
    let kept = cleanup_fields_kept(&[true, true, true]);
    let empty = cleanup_fields_kept(&[]);
    let changed = cleanup_fields_kept(&[false, false, false]);
    proof {
        let all_changed = seq![false, false, false];
        assert(!all_changed[0] && !all_changed[1] && !all_changed[2]);
    }
    assert(kept && empty && !changed); // checks cleanup_fields_rule as cleanup-fields with check_cleanup_fields in a_cleanup_keeps_every_stored_identity definition of predecessor_retirement::cleanup_fields_kept
}

/// Only the middle one of three fields has changed.
pub fn check_cleanup_middle_field() {
    let middle = cleanup_fields_kept(&[true, false, true]);
    proof {
        let fields = seq![true, false, true];
        assert(!fields[1]);
    }
    assert(!middle); // checks cleanup_fields_rule as cleanup-fields-first-only with check_cleanup_middle_field in a_cleanup_keeps_every_stored_identity
}

/// Only the first one of three fields has changed.
pub fn check_cleanup_first_field() {
    let first = cleanup_fields_kept(&[false, true, true]);
    proof {
        let fields = seq![false, true, true];
        assert(!fields[0]);
    }
    assert(!first); // checks cleanup_fields_rule as cleanup-fields-last-only with check_cleanup_first_field in a_cleanup_keeps_every_stored_identity definition of predecessor_retirement::cleanup_fields_kept
}

pub fn check_cleanup_identities() {
    let complete = cleanup_identities_missing(9, 9);
    let fewer = cleanup_identities_missing(5, 9);
    let more = cleanup_identities_missing(9, 5);
    assert(!complete && fewer && more); // checks cleanup_identities_rule as cleanup-identities with check_cleanup_identities in a_cleanup_keeps_every_stored_identity
}

pub fn check_cleanup_waits() {
    let pending = cleanup_waits(OutboxStatus::Pending);
    let guard = cleanup_waits(OutboxStatus::GuardPending);
    let settled = cleanup_waits(OutboxStatus::Settled);
    let dead = cleanup_waits(OutboxStatus::DeadLetter);
    assert(pending && !guard && !settled && !dead); // checks cleanup_waits_rule as cleanup-waits with check_cleanup_waits in a_cleanup_keeps_every_stored_identity
}

pub fn check_claim_absence(absent: &str, uid: &str, with_uid: &str, other: &str, member: &str)
    requires uid@.len() > 0, with_uid@ == absent@ + ":uid:"@ + uid@, other@ != absent@, other@ != with_uid@, other@ != member@, with_uid@ != absent@,
{
    let claim = EndedClaim { absent, uid: Some(uid), member: Some(member) };
    let receipt = CleanupReceipt { evidence: Some(absent), member: Some(member) };
    let by_name = claim_absence_proved(&receipt, &claim);
    let by_uid = claim_absence_proved(&CleanupReceipt { evidence: Some(with_uid), ..receipt }, &claim);
    let foreign = claim_absence_proved(&CleanupReceipt { evidence: Some(other), ..receipt }, &claim);
    let missing = claim_absence_proved(&CleanupReceipt { evidence: None, ..receipt }, &claim);
    let unknown_uid = claim_absence_proved(&CleanupReceipt { evidence: Some(with_uid), ..receipt }, &EndedClaim { uid: None, ..claim });
    let other_member = claim_absence_proved(&CleanupReceipt { member: Some(other), ..receipt }, &claim);
    let no_member = claim_absence_proved(&CleanupReceipt { member: None, ..receipt }, &claim);
    let never_named = claim_absence_proved(&CleanupReceipt { member: None, ..receipt }, &EndedClaim { member: None, ..claim });
    assert(by_name && by_uid && !foreign && !missing && !unknown_uid && !other_member && !no_member && never_named); // checks claim_absence_rule as claim-absence with check_claim_absence in only_the_receipt_of_this_claim_proves_its_absence
}

pub fn check_predecessor_guard() {
    let waiting = predecessor_guard(Some("guard_pending"));
    let pending = predecessor_guard(Some("pending"));
    let settled = predecessor_guard(Some("settled"));
    let dead = predecessor_guard(Some("dead_letter"));
    let missing = predecessor_guard(None);
    proof {
        reveal_strlit("guard_pending"); reveal_strlit("pending"); reveal_strlit("settled"); reveal_strlit("dead_letter");
        assert("settled"@.len() == 7 && "pending"@.len() == 7 && "guard_pending"@.len() == 13 && "dead_letter"@.len() == 11);
        assert("settled"@[0] == 's' && "pending"@[0] == 'p');
    }
    assert(waiting is Open && pending is Open && settled is Settled && dead is Ended && missing is Ended); // checks predecessor_guard_rule as predecessor-guard with check_predecessor_guard in an_old_row_goes_only_after_its_claim_has_ended
}

pub fn check_predecessor_step(lease: bool, absent: bool, adopted: bool) {
    let ends = predecessor_step(PredecessorGuard::Open, true, absent, adopted);
    let unleased = predecessor_step(PredecessorGuard::Open, false, absent, adopted);
    let held = predecessor_step(PredecessorGuard::Settled, true, absent, adopted);
    let goes = predecessor_step(PredecessorGuard::Settled, false, true, adopted);
    let adopts = predecessor_step(PredecessorGuard::Settled, false, false, true);
    let unproved = predecessor_step(PredecessorGuard::Settled, false, false, false);
    let ended = predecessor_step(PredecessorGuard::Ended, lease, absent, adopted);
    assert(ends is EndClaim && unleased == PredecessorStep::Refuse(PredecessorRefusal::LeaseMissing) && held == PredecessorStep::Refuse(PredecessorRefusal::LeaseRemains) && goes is Delete && adopts is CheckRetirement && unproved == PredecessorStep::Refuse(PredecessorRefusal::AdoptionUnproved) && ended == PredecessorStep::Refuse(PredecessorRefusal::GuardEnded)); // checks predecessor_step_rule as predecessor-step with check_predecessor_step in an_old_row_goes_only_after_its_claim_has_ended
}

pub fn check_retirement_step(absent: bool, same_member: bool) {
    let starts = retirement_step(None);
    let waits = retirement_step(Some(RetirementDebt { status: Some("pending"), same_member: true, absent }));
    let foreign = retirement_step(Some(RetirementDebt { status: Some("pending"), same_member: false, absent }));
    let goes = retirement_step(Some(RetirementDebt { status: Some("settled"), same_member, absent: true }));
    let unproved = retirement_step(Some(RetirementDebt { status: Some("settled"), same_member, absent: false }));
    let dead = retirement_step(Some(RetirementDebt { status: Some("dead_letter"), same_member, absent }));
    let unnamed = retirement_step(Some(RetirementDebt { status: None, same_member, absent }));
    proof {
        reveal_strlit("pending"); reveal_strlit("settled"); reveal_strlit("dead_letter");
        assert("settled"@.len() == 7 && "pending"@.len() == 7 && "dead_letter"@.len() == 11);
        assert("settled"@[0] == 's' && "pending"@[0] == 'p');
    }
    assert(starts is Start && waits is Wait && foreign is Refuse && goes is Delete && unproved is Refuse && dead is Refuse && unnamed is Refuse); // checks retirement_step_rule as retirement-step with check_retirement_step in an_adopted_old_row_waits_for_its_second_cleanup
}

pub fn check_predecessor_owner() {
    let owned = predecessor_owner_refusal(true);
    let free = predecessor_owner_refusal(false);
    assert(owned == Some(PredecessorRefusal::Owned) && free is None); // checks predecessor_owner_rule as predecessor-owner with check_predecessor_owner in an_old_row_with_a_stored_sandbox_is_refused_before_anything_else
}

pub fn check_predecessor_refusal() {
    let owned = predecessor_refusal(PredecessorRefusal::Owned);
    let missing = predecessor_refusal(PredecessorRefusal::LeaseMissing);
    let remains = predecessor_refusal(PredecessorRefusal::LeaseRemains);
    let adoption = predecessor_refusal(PredecessorRefusal::AdoptionUnproved);
    let ended = predecessor_refusal(PredecessorRefusal::GuardEnded);
    assert(owned@ == "predecessor_prepared_is_owned"@ && missing@ == "predecessor_prepared_lease_unproven"@ && remains@ == "predecessor_prepared_lease_remains"@ && adoption@ == "predecessor_prepared_adoption_unproven"@ && ended@ == "predecessor_prepared_guard_terminal"@); // checks predecessor_refusal_rule as predecessor-refusal with check_predecessor_refusal in every_refusal_of_an_old_row_has_its_own_text
}
pub fn check_operator_request(name: &str, empty: &str)
    requires name@.len() > 0, empty@.len() == 0,
{
    let full = OperatorRequest { subject: name, route: name, key: Some(name), pool: name, operation: name, owner: name };
    let keyed = operator_request_complete(&full);
    let unkeyed = operator_request_complete(&OperatorRequest { key: None, ..full });
    let no_key = operator_request_complete(&OperatorRequest { key: Some(empty), ..full });
    let no_subject = operator_request_complete(&OperatorRequest { subject: empty, ..full });
    let no_route = operator_request_complete(&OperatorRequest { route: empty, ..full });
    let no_pool = operator_request_complete(&OperatorRequest { pool: empty, ..full });
    let no_operation = operator_request_complete(&OperatorRequest { operation: empty, ..full });
    let no_owner = operator_request_complete(&OperatorRequest { owner: empty, ..full });
    assert(keyed && unkeyed && !no_key && !no_subject && !no_route && !no_pool && !no_operation && !no_owner); // checks operator_request_rule as operator-request with check_operator_request in operator_write::an_operator_request_names_everything_it_needs
}
pub fn check_operator_replay(stored: &str, other: &str, settled: bool)
    requires stored@ != other@,
{
    let foreign = operator_replay(stored, other, settled);
    let ended = operator_replay(stored, stored, true);
    let running = operator_replay(stored, stored, false);
    assert(foreign is OtherRequest && ended is Settled && running is Accepted); // checks operator_replay_rule as operator-replay with check_operator_replay in operator_write::a_stored_key_answers_only_its_own_request
}
pub fn check_resize_admitted(small: u32, large: u32)
    requires 0 < small <= 1000 < large,
{
    let active = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault), small);
    let preparing = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Preparing, WarmPoolMode::OperatorCustom), small);
    let excessive = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault), large);
    let cold = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::OnDemandCold), small);
    let cold_zero = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::OnDemandCold), 0);
    let draining = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Draining, WarmPoolMode::LaneDefault), 0);
    let removing = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Removing, WarmPoolMode::LaneDefault), 0);
    let retired = resize_admitted(WarmPoolAdmissionState::new(WarmPoolStatus::Retired, WarmPoolMode::LaneDefault), 0);
    let minimum = resize_admitted(WarmPoolAdmissionState { violates_lane_minimum_replicas: true, ..WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault) }, small);
    assert(active && preparing && !excessive && !cold && cold_zero && !draining && !removing && !retired && !minimum); // checks resize_admitted_rule as resize-admitted with check_resize_admitted in operator_write::only_a_serving_target_takes_a_new_size
}
pub fn check_resize_start(revision: u64, other: u64, small: u32, large: u32)
    requires revision != other, 0 < small <= 1000 < large,
{
    let stored = StoredSize { status: WarmPoolStatus::Active, mode: WarmPoolMode::LaneDefault, revision, replicas: small };
    let asks = resize_start(stored, Some(revision), Some(0));
    let unnamed = resize_start(stored, None, Some(small));
    let again = resize_start(stored, None, None);
    let stale = resize_start(stored, Some(other), Some(0));
    let stale_first = resize_start(StoredSize { status: WarmPoolStatus::Retired, ..stored }, Some(other), None);
    let excessive = resize_start(stored, Some(revision), Some(large));
    let draining = resize_start(StoredSize { status: WarmPoolStatus::Draining, ..stored }, None, None);
    assert(asks == ResizeStart::AskLane { replicas: 0 } && unnamed == ResizeStart::AskLane { replicas: small } && again == ResizeStart::Write { replicas: small } && stale is OtherRevision && stale_first is OtherRevision && excessive is NotWritable && draining is NotWritable); // checks resize_start_rule as resize-start with check_resize_start in operator_write::a_new_size_checks_the_revision_then_the_state
}
pub fn check_resize_selection(pool: &str, other: &str, replicas: u32, before: u32)
    requires pool@ != other@, replicas > 0, before != replicas,
{
    let same = resize_selection(Some(pool), pool, WarmPoolMode::LaneDefault, Some(replicas), replicas);
    let changed = resize_selection(Some(pool), pool, WarmPoolMode::LaneDefault, Some(before), replicas);
    let first = resize_selection(Some(pool), pool, WarmPoolMode::LaneDefault, None, replicas);
    let custom_grows = resize_selection(Some(other), pool, WarmPoolMode::OperatorCustom, Some(before), replicas);
    let custom_ends = resize_selection(Some(other), pool, WarmPoolMode::OperatorCustom, Some(before), 0);
    let unselected = resize_selection(None, pool, WarmPoolMode::OperatorCustom, None, 0);
    let old_default = resize_selection(Some(other), pool, WarmPoolMode::LaneDefault, Some(before), 0);
    let cold = resize_selection(None, pool, WarmPoolMode::OnDemandCold, None, 0);
    assert(same is Keep && changed is Publish && first is Publish && custom_grows is NotWritable && custom_ends is Keep && unselected is Keep && old_default is NotWritable && cold is NotWritable); // checks resize_selection_rule as resize-selection with check_resize_selection in operator_write::only_the_selected_target_grows
}
pub fn check_selected_size(image: &str, empty: &str)
    requires image@.len() > 0, empty@.len() == 0,
{
    let one = selected_size_valid(image, 1);
    let most = selected_size_valid(image, 1000);
    let none = selected_size_valid(image, 0);
    let excessive = selected_size_valid(image, 1001);
    let unnamed = selected_size_valid(empty, 1);
    assert(one && most && !none && !excessive && !unnamed); // checks selected_size_rule as selected-size with check_selected_size in operator_write::a_selected_pool_has_an_image_and_a_spare
}
pub fn check_selection_step(target: &WarmPoolTarget, custom: &WarmPoolTarget, draining: &WarmPoolTarget, image: &str, other: &str)
    requires image@ != other@, !target.lane_machine, target.mode is LaneDefault, target.status is Active,
        !custom.lane_machine, !(custom.mode is LaneDefault), !draining.lane_machine, !(draining.status is Active || draining.status is Preparing),
{
    let serving = Some(ServingPool { target, image });
    let same = selection_step(WarmPoolLane::Agent, Some(image), serving, image);
    let replaced = selection_step(WarmPoolLane::Agent, Some(image), serving, other);
    let contradicts = selection_step(WarmPoolLane::Agent, Some(other), serving, other);
    let no_image = selection_step(WarmPoolLane::Agent, None, serving, image);
    let other_lane = selection_step(WarmPoolLane::Machine, Some(image), serving, other);
    let other_mode = selection_step(WarmPoolLane::Agent, Some(image), Some(ServingPool { target: custom, image }), image);
    let ending = selection_step(WarmPoolLane::Agent, Some(image), Some(ServingPool { target: draining, image }), image);
    let empty = selection_step(WarmPoolLane::Agent, None, None, image);
    let unserved = selection_step(WarmPoolLane::Agent, Some(image), None, image);
    let unserved_other = selection_step(WarmPoolLane::Agent, Some(other), None, image);
    assert((same is Select <==> target.target_replicas > 0) && (same is FindCustomPool <==> target.target_replicas == 0) && replaced is OtherImage && contradicts is Ambiguous && no_image is Ambiguous && other_lane is Ambiguous && other_mode is Ambiguous && ending is Ambiguous && empty is FindCustomPool && unserved is FindCustomPool && unserved_other is OtherImage); // checks selection_step_rule as selection-step with check_selection_step in operator_write::a_selection_checks_the_lane_before_the_image
}
pub fn check_selected_configuration(pool: &str, image: &str, other: &str, cpu: u32, memory: u32)
    requires pool@ != other@, image@ != other@, cpu > 0, memory > 0,
{
    let agrees = selected_configuration_agrees(&SelectedPoolShape { id: pool, image, cpu_millis: cpu, memory_mib: memory }, pool, image);
    let other_pool = selected_configuration_agrees(&SelectedPoolShape { id: other, image, cpu_millis: cpu, memory_mib: memory }, pool, image);
    let other_image = selected_configuration_agrees(&SelectedPoolShape { id: pool, image: other, cpu_millis: cpu, memory_mib: memory }, pool, image);
    let no_cpu = selected_configuration_agrees(&SelectedPoolShape { id: pool, image, cpu_millis: 0, memory_mib: memory }, pool, image);
    let no_memory = selected_configuration_agrees(&SelectedPoolShape { id: pool, image, cpu_millis: cpu, memory_mib: 0 }, pool, image);
    assert(agrees && !other_pool && !other_image && !no_cpu && !no_memory); // checks selected_configuration_rule as selected-configuration with check_selected_configuration in operator_write::the_configuration_is_the_requested_one
}
pub fn check_existing_pool(target: &WarmPoolTarget, same: bool)
    requires target.lane_machine,
{
    let configured = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Configuration { same: true });
    let other_lane = existing_pool_agrees(WarmPoolLane::Agent, target, OperatorStoredShape::Configuration { same: true });
    let changed = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Configuration { same: false });
    let bound = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Binding { same_digest: true, same_spec: true, same_policy: true });
    let digest = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Binding { same_digest: false, same_spec: true, same_policy: same });
    let spec_changed = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Binding { same_digest: true, same_spec: false, same_policy: same });
    let policy = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Binding { same_digest: true, same_spec: same, same_policy: false });
    let missing = existing_pool_agrees(WarmPoolLane::Machine, target, OperatorStoredShape::Missing);
    assert(configured == (target.status is Preparing || target.status is Active) && bound == configured && !other_lane && !changed && !digest && !spec_changed && !policy && !missing); // checks existing_pool_rule as existing-pool with check_existing_pool in operator_write::a_stored_target_is_selected_again_only_with_its_own_shape
}
pub fn check_replaced_pool(pool: &str, image: &str, other: &str)
    requires pool@ != other@, image@ != other@,
{
    let agrees = replaced_pool_agrees(pool, image, pool, image);
    let other_pool = replaced_pool_agrees(other, image, pool, image);
    let other_image = replaced_pool_agrees(pool, other, pool, image);
    assert(agrees && !other_pool && !other_image); // checks replaced_pool_rule as replaced-pool with check_replaced_pool in operator_write::the_replaced_pool_keeps_its_own_name
}
pub fn check_cold_target_request(name: &str, empty: &str)
    requires name@.len() > 0, empty@.len() == 0,
{
    let full = ColdTargetRequest { pool: name, image: " a", operation: name, owner: name, idle_ttl_ms: None };
    let complete = cold_target_request_complete(&full);
    let at_once = cold_target_request_complete(&ColdTargetRequest { idle_ttl_ms: Some(0), ..full });
    let negative = cold_target_request_complete(&ColdTargetRequest { idle_ttl_ms: Some(-1), ..full });
    let no_pool = cold_target_request_complete(&ColdTargetRequest { pool: empty, ..full });
    let no_image = cold_target_request_complete(&ColdTargetRequest { image: empty, ..full });
    let no_operation = cold_target_request_complete(&ColdTargetRequest { operation: empty, ..full });
    let no_owner = cold_target_request_complete(&ColdTargetRequest { owner: empty, ..full });
    let blank_image = cold_target_request_complete(&ColdTargetRequest { image: "\u{2003}", ..full });
    proof {
        reveal_strlit(" a");
        reveal_strlit("\u{2003}");
        assert(!" a"@[1].is_whitespace());
    }
    assert(complete && at_once && !negative && !no_pool && !no_image && !no_operation && !no_owner && !blank_image); // checks cold_target_request_rule as cold-target-request with check_cold_target_request in target_operation::an_on_demand_target_names_everything_it_needs
}
pub fn check_cold_target_initial_idle_ttl(ttl: i64) {
    let fallback = cold_target_initial_idle_ttl(None);
    let at_once = cold_target_initial_idle_ttl(Some(0));
    let requested = cold_target_initial_idle_ttl(Some(ttl));
    assert(fallback == 300_000 && at_once == 0 && requested == ttl); // checks cold_target_initial_idle_ttl_rule as cold-target-initial-idle-ttl with check_cold_target_initial_idle_ttl in cold_target_ensure_keeps_its_original_row_and_lease
}

pub fn check_cold_target_reuse() {
    let preparing = cold_target_reusable(WarmPoolStatus::Preparing);
    let active = cold_target_reusable(WarmPoolStatus::Active);
    let draining = cold_target_reusable(WarmPoolStatus::Draining);
    let removing = cold_target_reusable(WarmPoolStatus::Removing);
    let retired = cold_target_reusable(WarmPoolStatus::Retired);
    assert(preparing && active && !draining && !removing && !retired); // checks cold_target_reuse_rule as cold-target-reuse with check_cold_target_reuse in target_operation::only_a_serving_on_demand_target_is_used_again
}
pub fn check_operation_names(name: &str, empty: &str)
    requires name@.len() > 0, empty@.len() == 0,
{
    let complete = operation_names_complete(name, name, name);
    let no_pool = operation_names_complete(empty, name, name);
    let no_operation = operation_names_complete(name, empty, name);
    let no_owner = operation_names_complete(name, name, empty);
    assert(complete && !no_pool && !no_operation && !no_owner); // checks operation_names_rule as operation-names with check_operation_names in target_operation::a_lease_request_names_pool_operation_and_member
}
pub fn check_target_lease_step(lease: &PoolOpLease, operation: &str, next: &str, owner: &str, stranger: &str, kind: PoolOpKind, live: i64, late: i64)
    requires lease_identity(lease).0 == operation@, next@ != operation@, lease_custody(lease).0 == owner@, stranger@ != owner@, live < lease_custody(lease).1, late == lease_custody(lease).1,
{
    let status = WarmPoolStatus::Active;
    let held = target_lease_step(status, Some(lease), operation.to_owned(), kind, stranger.to_owned(), live);
    let held_next = target_lease_step(status, Some(lease), next.to_owned(), kind, stranger.to_owned(), live);
    let extended = lease.renew(live);
    let own = target_lease_step(status, Some(lease), operation.to_owned(), kind, owner.to_owned(), live);
    let retired = target_lease_step(WarmPoolStatus::Retired, Some(lease), operation.to_owned(), kind, owner.to_owned(), live);
    let taken = lease.take_over(stranger.to_owned(), late);
    let takes = target_lease_step(status, Some(lease), operation.to_owned(), kind, stranger.to_owned(), late);
    let again = lease.reacquire_expired(late);
    let returns = target_lease_step(status, Some(lease), operation.to_owned(), kind, owner.to_owned(), late);
    let followed = PoolOpLease::successor(Some(lease), next.to_owned(), kind, stranger.to_owned(), late);
    let follows = target_lease_step(status, Some(lease), next.to_owned(), kind, stranger.to_owned(), late);
    let started = PoolOpLease::successor(None, next.to_owned(), kind, stranger.to_owned(), late);
    let starts = target_lease_step(status, None, next.to_owned(), kind, stranger.to_owned(), late);
    assert(held is Held && held_next is Held && retired is Ended && (own is Renew <==> extended is Some) && (own is Keep <==> extended is None) && (takes is Install <==> taken is Some) && (takes == TargetLeaseStep::Impossible(LeaseFault::TakeOver) <==> taken is None) && (returns is Install <==> again is Some) && (returns == TargetLeaseStep::Impossible(LeaseFault::Reacquire) <==> again is None) && (follows is Install <==> followed is Some) && (follows == TargetLeaseStep::Impossible(LeaseFault::Successor) <==> followed is None) && (starts is Install <==> started is Some) && (starts == TargetLeaseStep::Impossible(LeaseFault::Successor) <==> started is None)); // checks target_lease_step_rule as target-lease-step with check_target_lease_step in target_operation::a_live_lease_belongs_to_its_owner_alone
}
pub fn check_lease_fault() {
    let successor = lease_fault(LeaseFault::Successor);
    let reacquire = lease_fault(LeaseFault::Reacquire);
    let takeover = lease_fault(LeaseFault::TakeOver);
    assert(successor@ == "pool_op_successor"@ && reacquire@ == "pool_op_reacquire"@ && takeover@ == "pool_op_takeover"@); // checks lease_fault_rule as lease-fault with check_lease_fault in target_operation::a_retired_target_or_an_exhausted_lease_gives_no_work
}
pub fn check_observation_write(last: bool, status: WarmPoolStatus)
    requires !(status is Draining),
{
    let ends = observation_write(false, true, status);
    let draining = observation_write(false, true, WarmPoolStatus::Draining);
    let unasked = observation_write(false, false, status);
    let failed = observation_write(true, last, status);
    assert(ends.ends_lease && ends.advances_revision && draining.ends_lease && !draining.advances_revision && !unasked.ends_lease && !unasked.advances_revision && !failed.ends_lease && !failed.advances_revision); // checks observation_write_rule as observation-write with check_observation_write in target_operation::only_a_successful_last_observation_ends_the_lease
}
pub fn check_finished_request(operation: &str, other: &str, ends: bool, named: bool)
    requires operation@ != other@,
{
    let lost = finished_request(false, named, ends, Some(operation), Some(operation));
    let by_name = finished_request(true, true, ends, Some(operation), Some(other));
    let own = finished_request(true, false, true, Some(operation), Some(operation));
    let running = finished_request(true, false, false, Some(operation), Some(operation));
    let foreign = finished_request(true, false, true, Some(operation), Some(other));
    let unstored = finished_request(true, false, true, Some(operation), None);
    let no_lease = finished_request(true, false, true, None, Some(operation));
    let neither = finished_request(true, false, true, None, None);
    assert(lost is None && by_name is Named && own is Stored && running is None && foreign is None && unstored is None && no_lease is None && neither is None); // checks finished_request_rule as finished-request with check_finished_request in target_operation::an_observation_finishes_only_the_request_of_its_operation
}
pub fn check_retirement_gate() {
    let retired = retirement_gate(WarmSandboxState::Retired);
    let retiring = retirement_gate(WarmSandboxState::Retiring);
    let preparing = retirement_gate(WarmSandboxState::Preparing);
    let bootstrapping = retirement_gate(WarmSandboxState::Bootstrapping);
    let ready = retirement_gate(WarmSandboxState::Ready);
    let claimed = retirement_gate(WarmSandboxState::Claimed);
    assert(retired is Ended && retiring is Start && preparing is NotRetiring && bootstrapping is NotRetiring && ready is NotRetiring && claimed is NotRetiring); // checks retirement_gate_rule as retirement-gate with check_retirement_gate in only_a_retiring_reservation_is_cleaned_up
}
pub fn check_home_cleanup(planned: bool, cleaned: bool) {
    let none = home_cleanup(None);
    let unknown = home_cleanup(Some(RetiringHome { owned: false, planned, cleaned }));
    let first = home_cleanup(Some(RetiringHome { owned: true, planned: false, cleaned }));
    let waiting = home_cleanup(Some(RetiringHome { owned: true, planned: true, cleaned: false }));
    let confirmed = home_cleanup(Some(RetiringHome { owned: true, planned: true, cleaned: true }));
    assert(none is Nothing && unknown is OwnerUnknown && first == HomeCleanup::CleanUp { reads_again: false } && waiting == HomeCleanup::CleanUp { reads_again: true } && confirmed == HomeCleanup::CleanUp { reads_again: false }); // checks home_cleanup_rule as home-cleanup with check_home_cleanup in a_home_without_its_claim_is_never_removed
}
pub fn check_cleanup_read(expired: bool) {
    let waits = cleanup_read_repeats(true, false);
    let late = cleanup_read_repeats(true, true);
    let failed = cleanup_read_repeats(false, expired);
    assert(waits && !late && !failed); // checks cleanup_read_rule as cleanup-read with check_cleanup_read in only_an_unavailable_provider_is_read_again
}
pub fn check_lane_bootstrap_plan() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("machine");
        reveal_strlit(" ");
        assert(!"agent"@[0].is_whitespace());
        assert(!"machine"@[0].is_whitespace());
        assert(" "@[0].is_whitespace());
    }
    let full = plan_lane_bootstrap(Some("agent"), Some("machine"));
    let blank = plan_lane_bootstrap(Some(" "), Some("machine"));
    let absent = plan_lane_bootstrap(None, None);
    assert(full@[0] == (WarmPoolLane::Agent, Some("agent")) && full@[1] == (WarmPoolLane::Machine, Some("machine")) && blank@[0].1 is None && blank@[1].1 == Some("machine") && absent@[0].1 is None && absent@[1].1 is None); // checks lane_bootstrap_plan_rule as lane-bootstrap-plan with check_lane_bootstrap_plan in lane_release_bson::native_lane_bootstrap_keeps_the_original_pins_and_order
}

pub fn check_lane_retarget_update() {
    let open = plan_lane_retarget_update("pool-a", 7, -4, LaneRetargetObservation::Selected { active_pool_id: Some("pool-a"), operator: None });
    let zero = plan_lane_retarget_update("pool-b", 0, 8, LaneRetargetObservation::Selected { active_pool_id: Some("pool-b"), operator: Some(0) });
    let wrong_size = plan_lane_retarget_update("pool-a", 4, 1, LaneRetargetObservation::Selected { active_pool_id: Some("pool-a"), operator: Some(3) });
    let absent = plan_lane_retarget_update("pool-a", 3, 1, LaneRetargetObservation::Missing);
    let wrong_pool = plan_lane_retarget_update("pool-a", 7, -4, LaneRetargetObservation::Selected { active_pool_id: Some("pool-b"), operator: None });
    let no_default = plan_lane_retarget_update("pool-a", 7, -4, LaneRetargetObservation::Selected { active_pool_id: None, operator: None });
    assert((open matches Some(write) && write.pool_id == "pool-a" && write.replicas == 7 && write.now_ms == -4) && wrong_pool.is_none() && no_default.is_none()); // checks lane_retarget_update_rule as lane-retarget-update with check_lane_retarget_update in lane_release_bson::lane_retarget_keeps_the_exact_pool_size_and_time
    assert(zero matches Some(write) && write.pool_id == "pool-b" && write.replicas == 0 && write.now_ms == 8);
    assert(wrong_size is None && absent is None);
}

pub fn check_first_image(image: &str, blank: &str)
    requires
        exists |i: int| 0 <= i < image@.len() && !(#[trigger] image@[i]).is_whitespace(),
        forall |i: int| 0 <= i < blank@.len() ==> (#[trigger] blank@[i]).is_whitespace(),
{
    let named = first_image(Some(image));
    let white = first_image(Some(blank));
    let none = first_image(None);
    let padded = first_image(Some(" a"));
    let unicode_space = first_image(Some("\u{2003}"));
    proof {
        reveal_strlit(" a");
        reveal_strlit("\u{2003}");
        assert(!" a"@[1].is_whitespace());
    }
    assert(named == Some(image) && white is None && none is None && padded == Some(" a") && unicode_space is None); // checks first_image_rule as first-image with check_first_image in lane_default::a_new_lane_starts_only_with_a_named_image
}
pub fn check_retarget_request(pool: &str, empty: &str)
    requires pool@.len() > 0, empty@.len() == 0,
{
    let most = retarget_request_valid(pool, 1000);
    let none = retarget_request_valid(pool, 0);
    let above = retarget_request_valid(pool, 1001);
    let unnamed = retarget_request_valid(empty, 1);
    assert(most && none && !above && !unnamed); // checks retarget_request_rule as retarget-request with check_retarget_request in lane_default::a_new_size_needs_a_pool_and_stays_within_the_limit
}
pub fn check_retarget_keeps_operator(chosen: u32, other: u32)
    requires chosen != other,
{
    let free = retarget_keeps_operator(None, other);
    let same = retarget_keeps_operator(Some(chosen), chosen);
    let changed = retarget_keeps_operator(Some(chosen), other);
    assert(free && same && !changed); // checks retarget_keeps_operator_rule as retarget-keeps-operator with check_retarget_keeps_operator in lane_default::the_size_of_an_operator_stays
}

pub fn check_runtime_activity_collection_contains(expected: &[&str], name: &str) {
    let listed = contains_runtime_activity_collection(&["sandboxes", "agents"], "agents");
    let absent = contains_runtime_activity_collection(&["sandboxes", "agents"], "sessions");
    proof! { reveal_strlit("sandboxes"); reveal_strlit("agents"); reveal_strlit("sessions"); }
    assert(listed && !absent); // checks runtime_activity_collection_contains_rule as runtime-activity-collection-contains with check_runtime_activity_collection_contains in runtime_activity_identity::runtime_activity_collection_inventory_matches_the_entire_set
    if expected.len() > 0 {
        let first = contains_runtime_activity_collection(expected, expected[0]);
        assert(first);
    }
    let empty = contains_runtime_activity_collection(&[], name);
    assert(!empty);
}

pub fn check_runtime_activity_collection_distinct() {
    let sandbox = ObservedCollectionIdentity { name: "sandboxes", kind: "collection", read_only: false, uuid: 10 };
    let agent = ObservedCollectionIdentity { name: "agents", kind: "collection", read_only: false, uuid: 11 };
    let duplicate_uuid = ObservedCollectionIdentity { name: "sessions", kind: "collection", read_only: false, uuid: 10 };
    let duplicate_name = ObservedCollectionIdentity { name: "sandboxes", kind: "collection", read_only: false, uuid: 12 };
    let distinct = other_runtime_activity_collections_are_distinct(&[sandbox, agent], 1);
    let reused_uuid = other_runtime_activity_collections_are_distinct(&[sandbox, agent, duplicate_uuid], 2);
    let reused_name = other_runtime_activity_collections_are_distinct(&[sandbox, agent, duplicate_name], 2);
    let first = other_runtime_activity_collections_are_distinct(&[sandbox], 0);
    let invalid_index = other_runtime_activity_collections_are_distinct(&[sandbox], 1);
    proof! { reveal_strlit("sandboxes"); reveal_strlit("agents"); reveal_strlit("sessions"); }
    assert(distinct && first && !invalid_index && !reused_uuid && !reused_name); // checks runtime_activity_collection_distinct_rule as runtime-activity-collection-distinct with check_runtime_activity_collection_distinct in runtime_activity_identity::runtime_activity_collection_inventory_matches_the_entire_set
}

pub fn check_runtime_activity_collection_inventory(expected: &[&str]) {
    let sandbox = ObservedCollectionIdentity { name: "sandboxes", kind: "collection", read_only: false, uuid: 10 };
    let read_only = ObservedCollectionIdentity { name: "sandboxes", kind: "collection", read_only: true, uuid: 10 };
    let view = ObservedCollectionIdentity { name: "sandboxes", kind: "view", read_only: false, uuid: 10 };
    let wrong_name = ObservedCollectionIdentity { name: "sessions", kind: "collection", read_only: false, uuid: 10 };
    let exact = valid_runtime_activity_collection_inventory(&["sandboxes"], &[sandbox]);
    let wrong_kind = valid_runtime_activity_collection_inventory(&["sandboxes"], &[view]);
    let wrong_access = valid_runtime_activity_collection_inventory(&["sandboxes"], &[read_only]);
    let unrequested = valid_runtime_activity_collection_inventory(&["sandboxes"], &[wrong_name]);
    proof! { reveal_strlit("sandboxes"); reveal_strlit("sessions"); reveal_strlit("view"); reveal_strlit("collection"); }
    assert(exact && !wrong_kind && !wrong_access && !unrequested); // checks runtime_activity_collection_inventory_rule as runtime-activity-collection-inventory with check_runtime_activity_collection_inventory in runtime_activity_identity::runtime_activity_collection_inventory_matches_the_entire_set
    let empty = valid_runtime_activity_collection_inventory(expected, &[]);
    assert(empty == (expected.len() == 0));
}

pub fn check_runtime_activity_lease_kind(subject: ActivityLeaseSubject) {
    let sandbox_pause = runtime_activity_lease_kind_allowed(ActivityLeaseSubject::Sandbox, MajorOpKind::PauseSandbox);
    let agent_pause = runtime_activity_lease_kind_allowed(ActivityLeaseSubject::Agent, MajorOpKind::PauseSandbox);
    let workspace_pause = runtime_activity_lease_kind_allowed(ActivityLeaseSubject::Workspace, MajorOpKind::PauseSandbox);
    let workspace_create = runtime_activity_lease_kind_allowed(ActivityLeaseSubject::Workspace, MajorOpKind::CreateWorkspace);
    let unexpected_agent_create = runtime_activity_lease_kind_allowed(ActivityLeaseSubject::Agent, MajorOpKind::CreateWorkspace);
    assert(sandbox_pause && agent_pause && !workspace_pause && workspace_create && !unexpected_agent_create); // checks runtime_activity_lease_kind_rule as runtime-activity-lease-kind with check_runtime_activity_lease_kind in runtime_activity_lease::runtime_activity_lease_matches_the_record_subject_and_bounds
    let retire = runtime_activity_lease_kind_allowed(subject, MajorOpKind::RetireSandbox);
    assert(retire == (subject is Sandbox));
}

pub fn check_runtime_activity_lease_bounds(current: u64, origin: u64) {
    let first = valid_runtime_activity_lease_bounds(1, 1, 0, 0);
    let no_origin = valid_runtime_activity_lease_bounds(1, 0, 0, 0);
    let newer_origin = valid_runtime_activity_lease_bounds(1, 2, 0, 0);
    let negative_expiry = valid_runtime_activity_lease_bounds(1, 1, -1, 0);
    let negative_deadline = valid_runtime_activity_lease_bounds(1, 1, 0, -1);
    assert(first && !no_origin && !newer_origin && !negative_expiry && !negative_deadline); // checks runtime_activity_lease_bounds_rule as runtime-activity-lease-bounds with check_runtime_activity_lease_bounds in runtime_activity_lease::runtime_activity_lease_matches_the_record_subject_and_bounds
    let valid = valid_runtime_activity_lease_bounds(current, origin, 0, 0);
    if valid {
        assert(current > 0 && origin > 0 && origin <= current);
    }
}

pub fn check_runtime_activity_lease_admission() {
    let exact = valid_runtime_activity_lease(ActivityLeaseSubject::Sandbox, MajorOpKind::ReviveSandbox, 2, 1, 0, 0);
    let wrong_subject = valid_runtime_activity_lease(ActivityLeaseSubject::Workspace, MajorOpKind::ReviveSandbox, 2, 1, 0, 0);
    let stale_current = valid_runtime_activity_lease(ActivityLeaseSubject::Sandbox, MajorOpKind::ReviveSandbox, 2, 3, 0, 0);
    assert(exact && !wrong_subject && !stale_current); // checks runtime_activity_lease_admission_rule as runtime-activity-lease-admission with check_runtime_activity_lease_admission in runtime_activity_lease::runtime_activity_lease_matches_the_record_subject_and_bounds
}

pub fn check_runtime_activity_update_phase(status: SandboxStatus) {
    let active = runtime_activity_update_phase(SandboxStatus::Active, Some(false));
    let rollback = runtime_activity_update_phase(SandboxStatus::Paused, Some(true));
    let paused = runtime_activity_update_phase(SandboxStatus::Paused, Some(false));
    let missing = runtime_activity_update_phase(SandboxStatus::Active, None);
    assert(active == Some(OpExecPhase::Executing) && rollback == Some(OpExecPhase::FencingRollback) && paused.is_none() && missing.is_none()); // checks runtime_activity_update_phase_rule as runtime-activity-update-phase with check_runtime_activity_update_phase in runtime_activity_update_settlement::runtime_activity_image_settlement_uses_its_original_evidence
    let phase = runtime_activity_update_phase(status, Some(false));
    assert(phase.is_some() == (status is Active));
}

pub fn check_runtime_activity_update_receipt() {
    let lease = RuntimeActivityUpdateLease {
        phase: OpExecPhase::Executing, operation_id: "update", fence: 3, originating_fence: 2,
    };
    let exact = RuntimeActivityUpdateReceipt {
        committed_phase: Some(OpExecPhase::Executing), terminal_fence: Some(3),
        target_operation_id: Some("update"), target_originating_fence: Some(2),
        result_originating_fence: Some(2), target_image: Some("chosen"), result_image: Some("chosen"),
    };
    let different_image = RuntimeActivityUpdateReceipt { result_image: Some("other"), ..exact };
    let missing_images = RuntimeActivityUpdateReceipt { target_image: None, result_image: None, ..exact };
    let completed = runtime_activity_update_receipt_matches(OpExecPhase::Executing, &lease, &exact);
    let changed = runtime_activity_update_receipt_matches(OpExecPhase::Executing, &lease, &different_image);
    let missing = runtime_activity_update_receipt_matches(OpExecPhase::Executing, &lease, &missing_images);
    proof! { reveal_strlit("update"); reveal_strlit("chosen"); reveal_strlit("other"); }
    assert(completed && !changed && !missing); // checks runtime_activity_update_receipt_rule as runtime-activity-update-receipt with check_runtime_activity_update_receipt in runtime_activity_update_settlement::runtime_activity_image_settlement_uses_its_original_evidence
}

pub fn check_runtime_activity_update_settlement() {
    let lease = RuntimeActivityUpdateLease {
        phase: OpExecPhase::Executing, operation_id: "update", fence: 3, originating_fence: 2,
    };
    let receipt = RuntimeActivityUpdateReceipt {
        committed_phase: Some(OpExecPhase::Executing), terminal_fence: Some(3),
        target_operation_id: Some("update"), target_originating_fence: Some(2),
        result_originating_fence: Some(2), target_image: Some("chosen"), result_image: Some("chosen"),
    };
    let active = runtime_activity_update_settled(SandboxStatus::Active, Some(false), &lease, &receipt);
    let rollback = runtime_activity_update_settled(SandboxStatus::Active, Some(true), &lease, &receipt);
    let paused = runtime_activity_update_settled(SandboxStatus::Paused, Some(false), &lease, &receipt);
    proof! { reveal_strlit("update"); reveal_strlit("chosen"); }
    assert(active && !rollback && !paused); // checks runtime_activity_update_settlement_rule as runtime-activity-update-settlement with check_runtime_activity_update_settlement in runtime_activity_update_settlement::runtime_activity_image_settlement_uses_its_original_evidence
}


pub fn check_canary_lane_name(lane: cma_pools::canary_policy_fields::CanaryLane) {
    let agent = cma_pools::canary_policy_fields::CanaryLane::Agent.name();
    let desktop = cma_pools::canary_policy_fields::CanaryLane::DebianDesktop.name();
    assert(agent@ == "agent"@ && desktop@ == "debian_desktop"@); // checks canary_lane_name_rule as canary-policy-lane-name with check_canary_lane_name in canary_policy_fields::canary_lane_and_policy_names_are_exact
    let actual = lane.name();
    assert(actual@ == "agent"@ ==> lane is Agent);
}

pub fn check_canary_policy_id(kind: cma_pools::canary_policy_fields::CanaryPolicyKind) {
    let fresh = cma_pools::canary_policy_fields::CanaryPolicyKind::Fresh.id();
    let retained = cma_pools::canary_policy_fields::CanaryPolicyKind::Retained.id();
    assert(fresh@ == "runtime_canary_policy_v1"@ && retained@ == "retained_runtime_canary_policy_v1"@); // checks canary_policy_id_rule as canary-policy-kind-id with check_canary_policy_id in canary_policy_fields::canary_lane_and_policy_names_are_exact
    let actual = kind.id();
    assert(actual@ == "retained_runtime_canary_policy_v1"@ ==> kind is Retained);
}

pub fn check_canary_policy_authority(expected: &cma_pools::canary_policy_fields::CanaryPolicyAuthority<'_>, stored: &CanaryPolicyObservation<'_>) {
    let request = cma_pools::canary_policy_fields::CanaryPolicyAuthority {
        kind: cma_pools::canary_policy_fields::CanaryPolicyKind::Fresh,
        schema_version: 3,
        revision: 7,
        catalog_sha256: "catalog",
        owner_scope_sha256: "owner",
    };
    let matching = CanaryPolicyObservation {
        id: Some("runtime_canary_policy_v1"),
        schema_version: Some(3),
        revision: Some(7),
        open: Some(true),
        catalog_sha256: Some("catalog"),
        owner_scope_sha256: Some("owner"),
    };
    let accepted = canary_policy_authorizes(&request, &matching);
    let closed = canary_policy_authorizes(&request, &CanaryPolicyObservation { open: Some(false), ..matching });
    let stale = canary_policy_authorizes(&request, &CanaryPolicyObservation { revision: Some(8), ..matching });
    let wrong_kind = canary_policy_authorizes(&request, &CanaryPolicyObservation { id: Some("retained_runtime_canary_policy_v1"), ..matching });
    assert(accepted && !closed && !stale && !wrong_kind); // checks canary_policy_authority_rule as canary-policy-authority with check_canary_policy_authority in canary_policy_fields::canary_policy_authority_requires_each_observed_value
    let allowed = canary_policy_authorizes(expected, stored);
    assert(allowed ==> stored.revision == Some(expected.revision) && stored.open == Some(true));
}


pub fn check_prepared_target_readback(id: &str, schema: i64, observed: &cma_pools::PreparedTargetReadback<'_>) {
    use cma_pools::{qualify_prepared_target_readback, PreparedTargetCount, PreparedTargetReadback};
    let capacity = qualify_prepared_target_readback(id, schema, PreparedTargetCount::Capacity, observed);
    let complete = PreparedTargetReadback {
        id: Some("target"), kind: Some("target"), target: Some(3), schema: Some(2), same_bson_plan: true,
    };
    let admitted = qualify_prepared_target_readback("target", 2, PreparedTargetCount::Capacity, &complete);
    let current = qualify_prepared_target_readback("target", 2, PreparedTargetCount::Exact(3), &complete);
    let wrong_count = qualify_prepared_target_readback("target", 2, PreparedTargetCount::Exact(4), &complete);
    let wrong_plan = PreparedTargetReadback {
        id: Some("target"), kind: Some("target"), target: Some(3), schema: Some(2), same_bson_plan: false,
    };
    let refused = qualify_prepared_target_readback("target", 2, PreparedTargetCount::Capacity, &wrong_plan);
    let ghost exact = capacity matches Some(n) ==> 0 < n <= i32::MAX as i64
        && observed.target == Some(n) && observed.schema == Some(schema) && observed.same_bson_plan
        && (observed.id matches Some(key) && key@ == id@)
        && (observed.kind matches Some(kind) && kind@ == "target"@);
    assert(admitted == Some(3) && current == Some(3) && (wrong_count is None) && (refused is None) && exact); // checks prepared_target_readback_rule as prepared-target-readback with check_prepared_target_readback in prepared_target_readback_requires_its_exact_snapshot
}

pub fn check_prepared_target_document_id(lane: WarmPoolLane) {
    let agent = cma_pools::prepared_target_document_id(WarmPoolLane::Agent);
    let machine = cma_pools::prepared_target_document_id(WarmPoolLane::Machine);
    assert(agent@ == "target"@ && machine@ == "machine-target"@); // checks prepared_target_document_id_rule as prepared-target-document-id with check_prepared_target_document_id in canary_policy_fields::prepared_target_ids_are_distinct
    let actual = cma_pools::prepared_target_document_id(lane);
    assert(actual@ == "target"@ ==> lane is Agent);
}

}
