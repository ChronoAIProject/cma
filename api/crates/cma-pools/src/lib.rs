//! Domain rules for warm pools and released runtime lanes.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod abort_cleanup;
pub mod admin_view;
pub mod armed_wake;
pub mod canary_grant;
pub mod canary_key;
pub mod canary_policy_fields;
mod claim_bulk;
pub mod claim_cleanup_policy;
pub mod cold_activation;
pub mod cold_activation_policy;
pub mod cold_generation;
pub mod cold_provision;
pub mod desired_release;
mod claim_custody_policy;
pub use warm_pool::lease::custody;
pub mod lane_default;
mod lease_fence;
mod native_read_policy;
pub use native_read_policy::{non_retired_pool_statuses, target_scan_should_yield};
pub mod legacy_drain;
pub mod metrics;
pub mod metrics_policy;
pub mod member_custody;
pub mod mutation_permit_bridge;
pub mod operator_write;
mod pools_store;
pub mod predecessor_retirement;
pub mod prepare_reconcile;
pub mod prepared_completion;
mod prepared_pass;
pub mod prepared_plan_set;
pub mod prepared_ready_health;
mod prepared_target_identity;
pub use prepared_target_identity::{
    prepared_target_document_id, qualify_prepared_target_readback, PreparedTargetCount,
    PreparedTargetReadback,
};
pub mod prepared_retirement;
mod native_prepared;
pub mod ready_probe_policy;
mod prepared_runtime_authority;
mod prepared_state;
mod prepared_work;
pub mod promotion_writes;
pub use warm_pool::lease::provider_authority;
mod proof_annotations;
pub mod provision_route;
pub mod qualification_read;
pub mod reconcile_pool_policy;
pub mod release_step;
pub mod released_runtime;
mod released_snapshot;
mod runtime_image;
pub mod runtime_activity_collection_policy;
pub mod runtime_activity_lease_policy;
pub mod runtime_activity_update_settlement;
pub mod runtime_pointer;
pub mod runtime_pointer_source;
pub mod selection;
pub mod spare_retirement;
pub mod startup;
pub mod startup_policy;
pub mod target_operation;
pub mod target_step;
pub mod transaction_retry;
pub mod text_order;
pub mod warm_pool;
mod writable_shape;
pub mod writable_shape_scan;

pub use claim_bulk::{pool_claim_bulk_applied, PoolClaimBulkEffect};
pub use claim_custody_policy::{
    admit_fast_pool_claim, normalize_pool_claim_name, plan_claim_target_admission,
    plan_pool_claim_custody, plan_pool_claim_parent_receipt, pool_claim_adopted_evidence,
    pool_claim_adoption_matches,
    pool_claim_replay_matches, ClaimBootstrapLane, ClaimTargetAdmission, FastPoolClaimInput,
    PoolClaimCustodyDecision, PoolClaimFenceReadback, PoolClaimIdentity, PoolClaimParentDecision,
    PoolClaimParentReceipt, PoolClaimParentWrite, POOL_CLAIM_ADOPTED_EVIDENCE,
};
pub use lease_fence::{
    plan_pool_lease_cas, pool_lease_successor, pool_lease_write_step, PoolLeaseCasPlan,
    PoolLeaseFenceReadback, PoolLeasePredecessor, PoolLeaseRevision, PoolLeaseWriteStep,
};
pub use native_prepared::ready::{retry_prepared_ready_probe, ReadyProbeFuture, ReadyProbeReport};
pub use pools_store::claim_lease::{
    decode_pool_claim_lease, encode_pool_claim_lease, ClaimLeaseCodecError,
};
pub use pools_store::claim_lease_policy::{
    plan_predecessor_claim_lease, plan_prepared_pool_claim_lease, pool_claim_lease_matches,
    PoolClaimLeaseIdentity,
    PoolClaimLeaseLookup, PredecessorClaimLeaseLookup,
};
pub use pools_store::mutation_permit_policy::{
    mutation_permit_replicas, pending_mutation_permit, plan_mutation_permit_admission,
    MutationPermitAdmission,
};
pub use pools_store::admin_inventory::{PoolAdminInventory, PoolAdminInventoryError};
pub use pools_store::admin_receipt::{
    encode_accepted_pool_admin_receipt, encode_settled_pool_admin_receipt, insert_pool_admin_receipt,
    pool_admin_receipt_id, settle_pool_admin_receipt, PoolAdminReceiptError, PoolAdminReceiptInput,
    PoolAdminSelectedReceipt,
};
pub use pools_store::admin_receipt_policy::{
    pool_admin_receipt_expires_at, pool_admin_receipt_selection, AdminPoolWriteKind,
};
pub use pools_store::candidate_drain::{
    drain_withdrawn_native_candidate, withdraw_native_lane_candidate, FencedCandidateWithdrawal,
    PoolCandidateDrainError, PoolCandidateWithdrawal, PoolLaneWithdrawalError,
};
pub use pools_store::cold_target::{
    ensure_native_cold_target, EnsureColdTargetInput, PoolColdTargetError, ValidatedColdTargetInput,
};
pub use pools_store::lane_bootstrap::{bootstrap_native_lane_releases, PoolLaneBootstrapError};
pub use pools_store::lane_bootstrap_policy::plan_lane_bootstrap;
pub use pools_store::lane_release_bson::{
    decode_pool_lane_release, encode_pool_lane_candidate, encode_pool_lane_release, LaneReleaseDoc,
    PoolLaneReleaseError,
};
pub use pools_store::lane_release_bson_policy::{
    pool_lane_count, pool_lane_from_label, stored_pool_lane_is_active,
};
pub use pools_store::lease_ops::{
    clear_pool_lease_and_advance_fence, install_monotonic_pool_lease, renew_pool_lease_in_place,
    PoolLeaseCasOutcome, PoolLeaseFilter, PoolLeaseReadFence, PoolLeaseReadback, PoolLeaseTarget,
    PoolLeaseUpdate,
};
pub use pools_store::lane_retarget::{retarget_native_lane_default, PoolLaneRetargetError};
pub use pools_store::lane_retarget_policy::{plan_lane_retarget_update, LaneRetargetObservation, LaneRetargetUpdate};
pub use pools_store::mutation_permits::{PoolMutationPermitError, MUTATION_PERMIT_FIELD};
pub use pools_store::native_reads::PoolReadError;
pub use pools_store::op_lease_bson::{
    decode_pool_op_lease, encode_pool_op_lease, encode_pool_preempt_lease_template,
};
pub use pools_store::op_lease_policy::{
    pool_op_kind_label, pool_op_lease_fences, pool_op_phase_label, PoolOpLeaseFieldError,
};
pub use pools_store::operator_lane::{publish_operator_lane, read_operator_lane, PoolOperatorLaneError};
pub use pools_store::pool_bson_fields_policy::{pool_signed_bson_field, pool_unsigned_bson_field};
pub use pools_store::selected_lane::{selected_lane_filter, SelectedLaneKey};
pub use pools_store::selected_lane_policy::{
    lane_activation_write_matched, plan_lane_activation_selection, LaneActivationSelection,
};
pub use pools_store::target_bson::{
    decode_optional_pool_bson_document, decode_pool_target, encode_pool_bson_document,
    encode_pool_target, AdminOpSettlementKey, AdminSettledOutcome, PendingAdminSettlement,
    PoolTargetCodecError, WarmPoolTargetDoc,
};
pub use pools_store::target_bson_policy::{
    pool_target_durable_fence, pool_target_mode_from_label, pool_target_read_revision,
    pool_target_status_from_label, pool_target_write_revision,
};
pub use pools_store::writable_shape_queries::{NativeWritableShapeTargets, PoolWritableShapeError};
pub use pools_store::sandbox_maintenance::runtime_activity::{
    fence_runtime_activity, runtime_activity_projection, RuntimeActivityFenceError,
};
pub use pools_store::{
    configure_canary_policy, fence_canary_policy,
    read_canary_grant_slot, replace_canary_grant_slot, CanaryGrantSlot, CanaryLane,
    CanaryPolicyAuthority, CanaryPolicyKind, CanaryPolicyStoreError, CanarySlotReadError,
    CanarySlotWriteError, PoolClaimDetachError, PoolsStore, PreparedTargetSnapshot,
    prepared_slot_target_capacity,
};
pub use prepared_pass::{merge_cause, PreparedPassCause};
pub use prepared_runtime_authority::{
    prepared_home_authority, prepared_runtime_authority, PreparedHomeEvidence, PreparedNativeClaim,
    PreparedRuntimeHome,
};
pub use prepared_state::{can_finish_prepared_work, WarmSandboxState};
pub use prepared_work::{
    plan_prepared_completion, prepared_completion_retries, prepared_timestamp_millis,
    prepared_write_matched, PreparedCompletionEvidence, PreparedHomeEffect,
    PreparedRetryObservation, PreparedWorkCompletion,
};
pub use released_snapshot::{
    select_managed_agent_release, select_released_snapshot, ReleasedRuntimeChoice,
};
pub use writable_shape::{
    finish_writable_pool, observe_occupied_pool_generation, plan_writable_shape_row,
    prefer_cold_pool, WritablePoolShape, WritableShapeRow,
};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
