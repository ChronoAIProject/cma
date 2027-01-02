//! Decisions for an effect attempt under a fenced deadline.

mod context;
pub mod delete_agent_rules;
pub mod delete_settlement_rules;
mod driver;
pub mod driver_rules;
pub mod startup_rollback_rules;
pub use driver_rules::{RollbackObservation, TimeoutCustodyRefresh};
pub mod pause;
pub mod pause_rules;
pub mod create_credential_dispatch;
pub mod create_prepared;
pub mod create_prepared_rules;
pub mod prepared_create_store_rules;
pub mod provision_capture_prefix;
pub mod provision_sandbox;
pub mod provision_sandbox_rules;

pub mod provision_provider_handover;
pub mod retire_sandbox;
pub mod retire_sandbox_rules;
pub mod turn_rules;
pub mod turn_input_rules;
pub mod create_terminal_store_rules;
pub mod start_agent_rules;
pub mod remove_workspace;
pub mod remove_workspace_rules;
pub mod provision_store_rules;
pub mod stop_agent;
pub mod stop_agent_rules;
pub mod stop_local_rules;
pub mod stop_settlement_rules;
pub mod restart_agent;
pub mod restart_agent_rules;
pub mod restart_custody_rules;
pub mod image_update;
pub mod image_update_rules;
pub mod turn_claim_rules;
pub mod restart_dispatch_rules;
pub mod create_home_store_rules;
pub mod restart_rollback_rules;
pub mod restart_credit_rules;
pub mod revive;
pub mod revive_replay_rules;
pub mod revive_rules;
pub mod revive_caller_rules;
pub mod revive_request_rules;
pub mod revive_home_requests;
pub mod revive_execution_credentials;
pub mod revive_active_plan;
pub mod revive_paused_plan;

pub use context::{
    projected_provider_object, OperationContext, OperationResource, ProviderObjectVersion,
    QuiescenceTarget,
};
pub use driver::{
    constructed, native_retry_published, pause_cancellation_authorized,
    quiescence_evidence_matches, refreshed_timeout_custody, retry_wake_ms, rollback_fence_cause,
    rollback_finality_read, Confirmed, ExecError, FencedTimeoutGuard, Outcome, QuiescenceAuthority,
    QuiescenceEvidence, QuiescenceProof, RollbackCause, RollbackConfirmation, TimeoutError,
    TimeoutPersistence, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};

pub use remove_workspace::run_remove_workspace;

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_timeout_spec.rs");

/// Milliseconds reserved inside StartAgent's hard deadline for inline rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const START_AGENT_ROLLBACK_HEADROOM_MS: i64 = 3_000;

// Rule — Only StartAgent reserves 3,000 ms for inline rollback, down to the signed timestamp floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_deadline_result(kind, hard_deadline_ms, result)))]
pub fn effect_deadline(kind: MajorOpKind, hard_deadline_ms: i64) -> i64 {
    if matches!(kind, MajorOpKind::StartAgent) {
        saturate_timestamp(
            i128::from(hard_deadline_ms) - i128::from(START_AGENT_ROLLBACK_HEADROOM_MS),
        )
    } else {
        hard_deadline_ms
    }
}

// Rule — Only the fencing rollback phase admits rollback evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_phase_result(phase, result)))]
pub fn rollback_phase(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::FencingRollback)
}

// Rule — A wall-clock budget is open up to and excluding its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wall_budget_open_result(now_ms, deadline_ms, result)))]
pub fn wall_budget_open(now_ms: i64, deadline_ms: i64) -> bool {
    now_ms < deadline_ms
}

// Rule — A positive wall-clock budget opens a timer for the remaining milliseconds, capped at the signed storage limit. At or after the deadline there is no timer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_b_budget_result(now_ms, deadline_ms, result)))]
pub fn phase_b_budget_ms(now_ms: i64, deadline_ms: i64) -> Option<u64> {
    if !wall_budget_open(now_ms, deadline_ms) {
        return None;
    }
    let remaining_ms = saturate_timestamp(i128::from(deadline_ms) - i128::from(now_ms));
    Some(remaining_ms as u64)
}

/// An effect failure with the caller's relative delay and absolute wake time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PhaseBError<Delay, Wake> {
    RetryAfter(Delay),
    RetryNativeHomeAt {
        ready_at: Wake,
        class: Option<&'static str>,
    },
    Fatal,
    CreateCredentialExpiry,
    RetainedRuntimeUnverified,
    CustodyLost,
}

/// The next action after a timed effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PhaseBAction<T, Delay, Wake> {
    Publish(T),
    RetryAfter(Delay),
    RetryNativeHomeAt {
        ready_at: Wake,
        class: Option<&'static str>,
    },
    Deadline,
    EffectRefused,
    CreateCredentialExpiry,
    RetainedRuntimeUnverified,
    Superseded,
}

// Rule — Custody loss supersedes any timed result. Other results can publish or act on the observed failure only inside the budget, otherwise begin deadline rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_b_result(observed, wall_now_ms, wall_deadline_ms, local_remaining_ns, result)))]
pub fn phase_b_action<T, Delay, Wake>(
    observed: Option<Result<T, PhaseBError<Delay, Wake>>>,
    wall_now_ms: i64,
    wall_deadline_ms: i64,
    local_remaining_ns: Option<u128>,
) -> PhaseBAction<T, Delay, Wake> {
    let within_budget = wall_budget_open(wall_now_ms, wall_deadline_ms)
        && matches!(local_remaining_ns, Some(remaining) if remaining > 0);
    match observed {
        Some(Err(PhaseBError::CustodyLost)) => PhaseBAction::Superseded,
        Some(Ok(output)) if within_budget => PhaseBAction::Publish(output),
        Some(Err(error)) if within_budget => match error {
            PhaseBError::RetryAfter(delay) => PhaseBAction::RetryAfter(delay),
            PhaseBError::RetryNativeHomeAt { ready_at, class } => {
                PhaseBAction::RetryNativeHomeAt { ready_at, class }
            }
            PhaseBError::Fatal => PhaseBAction::EffectRefused,
            PhaseBError::CreateCredentialExpiry => PhaseBAction::CreateCredentialExpiry,
            PhaseBError::RetainedRuntimeUnverified => PhaseBAction::RetainedRuntimeUnverified,
            PhaseBError::CustodyLost => PhaseBAction::Superseded,
        },
        _ => PhaseBAction::Deadline,
    }
}

// Rule — Translate a relative or already elapsed wake into wall time, saturate each clock adjustment independently, and never schedule beyond the effect deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_timestamp_result(now_ms, wait_ms, elapsed_ms, deadline_ms, result)))]
pub fn retry_timestamp(now_ms: i64, wait_ms: i64, elapsed_ms: i64, deadline_ms: i64) -> i64 {
    let future = saturate_timestamp(i128::from(now_ms) + i128::from(wait_ms));
    let ready_at_ms = saturate_timestamp(i128::from(future) - i128::from(elapsed_ms));
    if ready_at_ms < deadline_ms {
        ready_at_ms
    } else {
        deadline_ms
    }
}

// Rule — Keep a wall timestamp when it fits and otherwise select the nearest signed storage bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures saturated_timestamp_result(value, result)))]
pub(crate) fn saturate_timestamp(value: i128) -> i64 {
    if value < i128::from(i64::MIN) {
        i64::MIN
    } else if value > i128::from(i64::MAX) {
        i64::MAX
    } else {
        value as i64
    }
}

/// Resource requiring the rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackResource {
    Sandbox,
    Workspace,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackCauseKind {
    Deadline,
    EffectRefused,
    CreateCredentialExpiry,
}

// Rule — Credential expiry applies only to ProvisionSandbox or ClaimPreparedSandbox on a Sandbox. Ordinary causes apply to every resource and operation kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_scope_result(cause, resource, operation, result)))]
pub fn rollback_cause_applies(
    cause: RollbackCauseKind,
    resource: RollbackResource,
    operation: MajorOpKind,
) -> bool {
    !matches!(cause, RollbackCauseKind::CreateCredentialExpiry)
        || (matches!(resource, RollbackResource::Sandbox)
            && matches!(
                operation,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ))
}

/// Identity of a rollback action under one exact owner and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAuthority<'a> {
    pub action_key: &'a str,
    pub runtime_generation: u64,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
}

// Rule — A rollback acknowledgement requires the admitted rollback phase and its exact action, runtime generation, owner and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_authority_result(phase, expected, observed, result)))]
pub fn rollback_authority_matches(
    phase: OpExecPhase,
    expected: Option<RollbackAuthority<'_>>,
    observed: RollbackAuthority<'_>,
) -> bool {
    if !rollback_phase(phase) {
        return false;
    }
    let Some(expected) = expected else {
        return false;
    };
    observed.action_key == expected.action_key
        && observed.runtime_generation == expected.runtime_generation
        && observed.owner_member == expected.owner_member
        && observed.owner_epoch == expected.owner_epoch
}

/// The allocation and any provider objects named in a rollback target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAllocation<'a> {
    pub allocation_id: &'a str,
    pub claim: Option<(&'a str, &'a str)>,
    pub controller: Option<(&'a str, &'a str)>,
}

/// The runtime incarnation and its exact Agent slot or durable home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackReceiver<'a> {
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub scope_id: &'a str,
}

/// Observed rollback finality for an already matched authority and target kind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackFinality<'a> {
    Allocation {
        expected: RollbackAllocation<'a>,
        observed: RollbackAllocation<'a>,
        late_requests_fenced: bool,
        inventory_complete: bool,
        surviving_pods: usize,
    },
    AgentSlot {
        expected: RollbackReceiver<'a>,
        observed: RollbackReceiver<'a>,
        old_fence: u64,
        new_fence: u64,
        surviving_processes: usize,
    },
    RetainedRuntime {
        expected: RollbackReceiver<'a>,
        observed: RollbackReceiver<'a>,
        resource: RollbackResource,
        operation: MajorOpKind,
        suspend_dispatch_closed: bool,
        original_runtime_ready: bool,
    },
}

// Rule — The optional provider objects must both be absent or name the same nonempty UID and resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_object_result(expected, observed, result)))]
fn provider_objects_match(expected: Option<(&str, &str)>, observed: Option<(&str, &str)>) -> bool {
    match (expected, observed) {
        (Some((uid, version)), Some((actual_uid, actual_version))) => {
            !uid.is_empty() && !version.is_empty() && uid == actual_uid && version == actual_version
        }
        (None, None) => true,
        _ => false,
    }
}

// Rule — A target identity must match at all three positions, with every identifier present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_target_result(expected, observed, result)))]
fn rollback_target_matches(expected: RollbackReceiver<'_>, observed: RollbackReceiver<'_>) -> bool {
    !observed.runtime_id.is_empty()
        && !observed.boot_id.is_empty()
        && !observed.scope_id.is_empty()
        && expected.runtime_id == observed.runtime_id
        && expected.boot_id == observed.boot_id
        && expected.scope_id == observed.scope_id
}

// Rule — Rollback can settle only on complete allocation cleanup, a fenced and empty Agent slot, or the ready original Sandbox runtime after closure of suspend dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_finality_result(facts, result)))]
pub fn rollback_target_is_quiescent(facts: RollbackFinality<'_>) -> bool {
    match facts {
        RollbackFinality::Allocation {
            expected,
            observed,
            late_requests_fenced,
            inventory_complete,
            surviving_pods,
        } => {
            late_requests_fenced
                && inventory_complete
                && surviving_pods == 0
                && !expected.allocation_id.is_empty()
                && expected.allocation_id == observed.allocation_id
                && provider_objects_match(expected.claim, observed.claim)
                && provider_objects_match(expected.controller, observed.controller)
        }
        RollbackFinality::AgentSlot {
            expected,
            observed,
            old_fence,
            new_fence,
            surviving_processes,
        } => {
            surviving_processes == 0
                && rollback_target_matches(expected, observed)
                && new_fence > old_fence
        }
        RollbackFinality::RetainedRuntime {
            expected,
            observed,
            resource,
            operation,
            suspend_dispatch_closed,
            original_runtime_ready,
        } => {
            suspend_dispatch_closed
                && original_runtime_ready
                && matches!(resource, RollbackResource::Sandbox)
                && matches!(operation, MajorOpKind::PauseSandbox)
                && rollback_target_matches(expected, observed)
        }
    }
}

pub mod sandbox_dispatch_rules;

pub mod create_workspace_rules;
pub mod create_workspace_prepared;
pub mod create_workspace_runtime;
pub mod create_workspace_publication;
pub mod create_workspace_guarded_publication;
pub mod create_workspace_setup;
pub mod create_workspace_readiness;

pub mod prepared_store_postimage_rules;

pub mod image_provider_rules;

pub mod create_workspace_claim_transaction;
pub mod create_workspace_provenance;
pub mod create_workspace_parent_read;
pub mod create_workspace_memory_custody;
pub mod receiver_authority_rules;
pub mod receiver_composition_rules;
pub mod sandbox_terminal_rules;
pub mod provision_runtime_binding;
pub mod provision_runtime_binding_rules;

pub mod cold_home_marker_rules;

pub mod cold_progress_commit_rules;

pub mod create_home_save_rules;

pub mod create_publication_completion_rules;

pub mod create_publication_parent_rules;

pub mod create_publication_precommit_rules;

pub mod create_rollback_companion_rules;

pub mod create_rollback_completion_rules;

pub mod prepared_child_publication_rules;

pub mod agent_cleanup_retry_rules;


pub mod provision_publication_preparation;

pub mod workspace_removal_terminal;
pub mod create_workspace_terminal_frame;
pub mod create_workspace_write_frame;

pub mod provision_coverage_quote_rules;
pub mod provision_funding_identity_rules;
pub mod provision_live_funding_rules;
pub mod provision_missing_funding_rules;

pub mod provision_pending_recovery_rules;

pub mod provision_cold_entry_rules;

pub mod provision_pre_post_rules;

pub mod create_workspace_memory_target;
pub mod create_workspace_process;
pub mod create_workspace_prepared_admission;
pub mod create_workspace_target_continuation;
pub mod create_workspace_claim_creation;
pub mod create_workspace_claim_entry;
pub mod create_workspace_memory_terminal;
pub mod create_workspace_memory_creation;

pub mod restart_store_rules;

pub mod control_helper_rules;

pub mod restart_predecessor_rules;

pub mod provision_reserved_home_release;

pub mod turn_binding_authority;

pub mod restart_receiver_rules;

pub mod turn_delivery_rules;
pub mod turn_delivery_recovery;
pub mod turn_delivery_publication;

pub mod provision_provider_failure;

pub mod cold_home_marker_observation;

pub mod provision_bootstrap_inputs;

pub mod turn_record_rules;
pub mod turn_authority_rules;
pub mod turn_worker_rules;

pub mod pause_store_rules;

pub mod pause_effect_receipts;

pub mod turn_dispatch_rules;

pub mod create_workspace_memory_lifecycle;

pub mod create_workspace_memory_finish;
pub mod agent_validation_rules;

pub mod remove_workspace_identity;
pub mod remove_workspace_offline;


pub mod turn_timeout_validation_rules;
pub mod start_agent_memory;
pub mod start_agent_registry;

pub mod start_agent_publication;
pub mod start_agent_enrollment;
pub mod agent_validation_rules;

pub mod remove_workspace_identity;

pub mod remove_workspace_offline;

pub mod turn_timeout_validation_rules;

pub mod turn_approval_validation_rules;

pub mod turn_approval_time_rules;

pub mod remove_workspace_store;

pub mod remove_workspace_child_work;

pub mod start_agent_registry;

pub mod start_agent_publication;

pub mod start_agent_enrollment;

pub mod create_workspace_memory_finish;

pub mod create_workspace_memory_lifecycle;

pub mod start_agent_memory;
