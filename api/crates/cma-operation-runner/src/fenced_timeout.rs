//! Decisions for an effect attempt under a fenced deadline.

mod context;
pub mod create_prepared;
pub mod create_prepared_rules;
mod driver;
pub mod image_recovery;
pub mod pause;
pub mod pause_rules;
pub mod revive;
pub mod revive_rules;
pub mod startup_open;

pub use context::{
    projected_provider_object, OperationContext, OperationResource, ProviderObjectVersion,
    QuiescenceTarget,
};
pub use cma_operation::outcome::{startup_ready_action, AgentStartupPublication, StartupReadyAction};
pub use driver::{
    constructed, native_retry_published, outcome_refuses_custody, quiescence_evidence_matches,
    refreshed_timeout_custody,
    require_startup_open_material, require_startup_open_pin, retry_wake_ms, rollback_fence_cause,
    rollback_finality_read, startup_agent_slot, startup_attempt_completion, startup_confirm_rollback_cause,
    startup_deadline_guard, startup_fence_allows_effect, startup_lease_phase,
    startup_notice_action, startup_open_origin, startup_open_pin_fields, startup_owner_write_confirmation,
    startup_purge_action,
    startup_retry_admission,
    startup_retry_attempt, startup_retry_within_deadline,
    startup_read_completion, startup_ready_confirmation, startup_retained_rollback, startup_rollback_admission,
    startup_rollback_custody_refusal, startup_rollback_failure_evidence, startup_rollback_lease_in_scope,
    startup_write_completion,
    startup_write_witness,
    startup_purge_custody, startup_purge_reservation, startup_readback_confirmation,
    startup_receipt_to_attach, startup_receipt_to_record, startup_snapshot_action,
    startup_store_context_matches, startup_store_owner_matches,
    startup_worktree_rollback_evidence, startup_worktree_rollback_scope,
    Confirmed, ExecError, FencedTimeoutGuard, Outcome, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof, RollbackCause, RollbackConfirmation, StartupAgentSlot, StartupAttemptCompletion,
    StartupDeadlineGuard, StartupLeaseTiming,
    StartupNoticeAction, StartupReadCompletion, StartupReadyRefusal, StartupRetryAdmission,
    StartupRetryAttempt,
    StartupRollbackAdmission,
    StartupRollbackFailureEvidence,
    StartupOpenMaterialRefusal, StartupOpenOrigin, StartupOpenPinFields, StartupWriteCompletion,
    StartupOpenPinRefusal, StartupOwnerWrite,
    StartupPurgeAction, StartupPurgeCustody, StartupPurgeReservation, StartupSnapshotAction,
    StartupTransactionOutcome, TimeoutError, TimeoutPersistence, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};

use cma_runtime_wire::agent::RuntimeOptions;
use cma_runtime_wire::fenced::{FencedReceipt, ReplyEvidence, RequestIdentity};
use crate::receiver::{startup_open_reply_matches, StartupOpenResources};
use cma_runtime_wire::wire::v4::{
    open_completion_evidence, OpenAgentCompleteReplyEvidence, OpenAgentCompleteResponse,
    OpenAgentSignInNotice, PreparedAgentResources, ReadOpenAgentNoticePayload,
    ReadOpenAgentNoticeReceipt,
};
use cma_sandbox_domain::agent_startup_ready::AgentStartupReady;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::profiles::sandbox::ModelAccess;
use cma_types::AgentId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_timeout_spec.rs");

/// Milliseconds reserved inside StartAgent's hard deadline for inline rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const START_AGENT_ROLLBACK_HEADROOM_MS: i64 = 3_000;

/// Rule — Only a reply at the pinned Agent fence exposes that exact Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_reply_slot_result(target, &reply, result)))]
pub fn agent_reply_slot<'a, T>(
    target: &'a QuiescenceTarget,
    reply: ReplyEvidence<'_, T>,
) -> Option<&'a str> {
    let (observed, _) = reply.parts();
    match target {
        QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            ..
        } if observed == *authority_fence => Some(slot.as_str()),
        _ => None,
    }
}

/// The routes that can run the original Open request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupOpenRoute {
    TryDirect,
    Inspect,
    InspectWithNotice,
}

/// Rule — Only managed execution can try direct Open. Owner credentials inspect and poll for sign-in.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_route_result(access, phase, result)))]
pub fn startup_open_route(access: ModelAccess, phase: OpExecPhase) -> StartupOpenRoute {
    match (access, phase) {
        (ModelAccess::ChronoaiManaged, OpExecPhase::Executing) => StartupOpenRoute::TryDirect,
        (ModelAccess::ChronoaiManaged, OpExecPhase::FencingRollback) => StartupOpenRoute::Inspect,
        (ModelAccess::OwnCredentials, _) => StartupOpenRoute::InspectWithNotice,
    }
}

/// Rule — Expect Open resources only from a startup claim with a resolved base. Preserve its exact runtime slot, paths, branch and commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_expected_open_resources_result(&observed, &result)))]
pub fn startup_expected_open_resources(
    observed: Option<(RuntimeOptions, String, Option<String>)>,
) -> Option<PreparedAgentResources> {
    let Some((options, branch, Some(base_commit))) = observed else {
        return None;
    };
    Some(PreparedAgentResources {
        agent_id: options.slot,
        worktree_path: options.working_directory,
        branch,
        base_commit,
        home: options.home_directory,
    })
}

/// Rule — Build the Ready receipt only from the exact fenced Open acknowledgement and the original request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_ready_result(target, expected_key, expected, &reply, request_digest, generation, &result)))]
pub fn startup_open_ready(
    target: &QuiescenceTarget,
    expected_key: &str,
    expected: &PreparedAgentResources,
    reply: OpenAgentCompleteReplyEvidence<'_>,
    request_digest: &str,
    generation: u64,
) -> Option<AgentStartupReady> {
    let QuiescenceTarget::AgentSlot { slot, authority_fence, .. } = target else {
        return None;
    };
    if reply.authority_fence != *authority_fence {
        return None;
    }
    let receipt = reply.receipt;
    let resources = receipt.resources;
    if !startup_open_reply_matches(
        expected_key,
        slot.as_str(),
        &StartupOpenResources {
            agent_slot: expected.agent_id.as_str(),
            worktree_path: expected.worktree_path.as_str(),
            branch: expected.branch.as_str(),
            base_commit: expected.base_commit.as_str(),
            home: expected.home.as_str(),
        },
        receipt.rt_op_id,
        &StartupOpenResources {
            agent_slot: resources.agent_id.as_str(),
            worktree_path: resources.worktree_path.as_str(),
            branch: resources.branch.as_str(),
            base_commit: resources.base_commit.as_str(),
            home: resources.home.as_str(),
        },
        receipt.conversation_id,
    ) {
        return None;
    }
    Some(AgentStartupReady {
        agent_id: AgentId(slot.as_str().to_string()),
        effect_key: receipt.rt_op_id.to_string(),
        open_request_sha256: request_digest.to_string(),
        authority_fence: reply.authority_fence,
        runtime_generation: generation,
        conversation_id: receipt.conversation_id.to_string(),
        worktree_path: resources.worktree_path.as_str().to_string(),
        worktree_branch: resources.branch.as_str().to_string(),
        worktree_base_commit: resources.base_commit.as_str().to_string(),
    })
}

/// Verify the original wire response before it can be recorded as Ready.
// formal: core — Wire borrows the schema conversation text and exact reply fields for startup_open_ready. | fenced_timeout::startup_open_ready
pub fn startup_open_ready_from_response(
    target: &QuiescenceTarget,
    expected_key: &str,
    expected: &PreparedAgentResources,
    reply: &OpenAgentCompleteResponse,
    request_digest: &str,
    generation: u64,
) -> Option<AgentStartupReady> {
    startup_open_ready(
        target,
        expected_key,
        expected,
        open_completion_evidence(reply),
        request_digest,
        generation,
    )
}

/// Rule — A reply acknowledges the dispatched request only at its exact authority fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_acknowledges_request_fence_result(&request, &reply, result)))]
pub fn reply_acknowledges_request_fence<Req, Rep>(
    request: RequestIdentity<'_, Req>,
    reply: ReplyEvidence<'_, Rep>,
) -> bool {
    let (expected, _) = request.parts();
    let (observed, _) = reply.parts();
    observed == expected
}

/// Rule — A sign-in notice reply must name the exact authority fence and Open effect of the dispatched notice request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_notice_reply_result(&request, &reply, result)))]
pub fn startup_notice_reply_matches(
    request: RequestIdentity<'_, ReadOpenAgentNoticePayload>,
    reply: ReplyEvidence<'_, ReadOpenAgentNoticeReceipt>,
) -> bool {
    let (expected_fence, expected) = request.parts();
    let (received_fence, received) = reply.parts();
    received_fence == expected_fence && received.rt_op_id == expected.rt_op_id
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupNoticeRead {
    InvalidReply,
    Pending,
    Publish(OpenAgentSignInNotice),
}

/// Rule — Reject a foreign sign-in notice reply, wait on matching absence, and publish the exact matching notice.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_notice_read_result(&request, &reply, &result)))]
pub fn startup_notice_read<S>(
    request: RequestIdentity<'_, ReadOpenAgentNoticePayload>,
    reply: FencedReceipt<ReadOpenAgentNoticeReceipt, S>,
) -> StartupNoticeRead {
    if !startup_notice_reply_matches(request, reply.reply_evidence()) {
        return StartupNoticeRead::InvalidReply;
    }
    match reply.receipt.notice {
        Some(notice) => StartupNoticeRead::Publish(notice),
        None => StartupNoticeRead::Pending,
    }
}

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

/// Read the custody record that corresponds to the phase at worker entry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupCustodyRead {
    Recovery,
    ConfirmedRollback,
}

/// Custody reads and watch handling for one startup attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupCustodyPlan {
    pub read: StartupCustodyRead,
    pub reject_missing_lineage: bool,
    pub refresh_watch_on_rollback: bool,
}

/// Rule — A startup in execution reads recovery custody and can reject missing lineage. Only a new rollback installs a fresh watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_custody_plan_result(phase, result)))]
pub fn startup_custody_plan(phase: OpExecPhase) -> StartupCustodyPlan {
    match phase {
        OpExecPhase::Executing => StartupCustodyPlan {
            read: StartupCustodyRead::Recovery,
            reject_missing_lineage: true,
            refresh_watch_on_rollback: true,
        },
        OpExecPhase::FencingRollback => StartupCustodyPlan {
            read: StartupCustodyRead::ConfirmedRollback,
            reject_missing_lineage: false,
            refresh_watch_on_rollback: false,
        },
    }
}

/// What startup may do with the completed custody read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupCustodyDisposition<L> {
    Track(L),
    CheckMissingLineage,
    StaleFence,
}

/// Rule — Track the exact observed lease. Missing custody may start a lineage check only in execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_custody_disposition_result(phase, observed, result)))]
pub fn startup_custody_disposition<L>(
    phase: OpExecPhase,
    observed: Option<L>,
) -> StartupCustodyDisposition<L> {
    match observed {
        Some(lease) => StartupCustodyDisposition::Track(lease),
        None if startup_custody_plan(phase).reject_missing_lineage => {
            StartupCustodyDisposition::CheckMissingLineage
        }
        None => StartupCustodyDisposition::StaleFence,
    }
}

/// Rule — A confirmed lineage rejection publishes the startup outcome. Otherwise the fence is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_lineage_rejection_outcome_result(rejected, result)))]
pub fn startup_lineage_rejection_outcome(rejected: bool) -> Outcome {
    if rejected { Outcome::Published } else { Outcome::StaleFence }
}

/// Rule — Only successful tracking of a present rollback lease supplies its exact watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_rollback_watch_result(observed, result)))]
pub fn startup_rollback_watch<W, E>(observed: Option<Result<W, E>>) -> Result<W, Outcome> {
    match observed {
        Some(Ok(watch)) => Ok(watch),
        Some(Err(_)) | None => Err(Outcome::StaleFence),
    }
}

/// Rule — Use the installed rollback watch when present and otherwise keep the executing watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_active_watch_result(executing, rollback, result)))]
pub fn startup_active_watch<W>(executing: W, rollback: Option<W>) -> W {
    match rollback {
        Some(installed) => installed,
        None => executing,
    }
}

/// Rule — A live startup watch authorizes an effect only while no stopped result is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_watch_allows_effect_result(stopped, live, result)))]
pub fn startup_watch_allows_effect<S>(stopped: Option<S>, live: bool) -> bool {
    stopped.is_none() && live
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

/// Rule — Advance a wall timestamp by an unsigned millisecond span capped at the largest signed span, saturating the resulting timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wall_time_advance_result(now_ms, span_ms, result)))]
pub fn advance_wall_time_ms(now_ms: i64, span_ms: u128) -> i64 {
    let span = if span_ms > i64::MAX as u128 {
        i64::MAX
    } else {
        span_ms as i64
    };
    saturate_timestamp(i128::from(now_ms) + i128::from(span))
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
