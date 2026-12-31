//! Decisions for receiver confirmation, recovery, containment, and drain.

pub mod confirmation;
pub mod image_update_takeover;
pub mod operation_takeover;
pub mod renewing_send;
pub mod targets;

pub use cma_sandbox_domain::runtime_binding::same_runtime_binding;

use crate::{
    fenced_timeout::{OperationResource, QuiescenceTarget},
    ownership::{AcquisitionPlacement, OwnerIdentity, acquisition_placement_matches},
};
use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
use cma_runtime_wire::owner_protocol::{valid_sandbox_owner_token, SandboxOwnerToken};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    ownership::OwnershipError,
    placement::WorkScope,
    runtime_binding::RuntimeBinding,
    status::{AgentStatus, SandboxStatus, WorkspaceStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_spec.rs");

/// Rule — Select the persisted transitional status for a Sandbox operation.
/// Child operations have no Sandbox worker status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_worker_status_result(kind, result)))]
pub fn sandbox_worker_status(kind: MajorOpKind) -> Option<SandboxStatus> {
    Some(match kind {
        MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox => {
            SandboxStatus::Provisioning
        }
        MajorOpKind::PauseSandbox => SandboxStatus::Pausing,
        MajorOpKind::ReviveSandbox => SandboxStatus::Reviving,
        MajorOpKind::UpdateSandboxImage => SandboxStatus::Rotating,
        MajorOpKind::RetireSandbox => SandboxStatus::Retiring,
        _ => return None,
    })
}

/// Rule — An Agent worker accepts exactly the transitional status of its admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_worker_status_result(kind, status, result)))]
pub fn agent_worker_status_matches(kind: MajorOpKind, status: AgentStatus) -> bool {
    match kind {
        MajorOpKind::StartAgent => matches!(status, AgentStatus::Starting),
        MajorOpKind::StopAgent => matches!(status, AgentStatus::Stopping),
        MajorOpKind::RestartAgent => matches!(status, AgentStatus::Restarting),
        MajorOpKind::DeleteAgent => matches!(status, AgentStatus::Deleting),
        _ => false,
    }
}

/// The admitted Agent worker path and its parent read requirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentWorkerRoute {
    Startup,
    Stop,
    Control,
}

/// Rule — An admitted Start goes to startup, Stop reads the Workspace, and Restart or Delete use control directly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_worker_route_result(kind, status, result)))]
pub fn agent_worker_route(kind: MajorOpKind, status: AgentStatus) -> Option<AgentWorkerRoute> {
    if !agent_worker_status_matches(kind, status) {
        return None;
    }
    Some(match kind {
        MajorOpKind::StartAgent => AgentWorkerRoute::Startup,
        MajorOpKind::StopAgent => AgentWorkerRoute::Stop,
        _ => AgentWorkerRoute::Control,
    })
}

/// Rule — Stop can continue only with a Ready or Removing Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_stop_workspace_result(status, result)))]
pub fn agent_stop_workspace(status: Option<WorkspaceStatus>) -> bool {
    matches!(status, Some(WorkspaceStatus::Ready | WorkspaceStatus::Removing))
}

/// Rule — A successful read supersedes the Workspace wait only if the Agent is absent or newer. Keep the original read error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_wait_retry_result(observed, retained_revision, result)))]
pub fn workspace_wait_retry_is_superseded<Error>(
    observed: Result<Option<u64>, Error>,
    retained_revision: u64,
) -> Result<bool, Error> {
    match observed {
        Ok(None) => Ok(true),
        Ok(Some(revision)) => Ok(revision > retained_revision),
        Err(error) => Err(error),
    }
}

/// Rule — Install a skill only on the requested Ready Agent and Sandbox, with a pending origin, no numbered lease, and a nonzero work fence held by the scoped member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_claim_lineage_result(
    requested, observed, status, numbered_lease, origin, work_lease, member, result,
)))]
pub fn skill_claim_lineage_matches<NumberedLease, Origin>(
    requested: AcquisitionPlacement<'_>,
    observed: AcquisitionPlacement<'_>,
    status: AgentStatus,
    numbered_lease: Option<&NumberedLease>,
    origin: Option<&Origin>,
    work_lease: Option<(&str, u64)>,
    member: &str,
) -> bool {
    acquisition_placement_matches(requested, Some(observed))
        && matches!(status, AgentStatus::Ready)
        && numbered_lease.is_none()
        && origin.is_some()
        && matches!(work_lease, Some((holder, fence)) if holder == member && fence != 0)
}

/// Rule — Open advances the recorded conversation generation once, treats absence as zero and refuses overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_conversation_generation_result(recorded, result)))]
pub fn startup_conversation_generation(recorded: Option<u64>) -> Option<u64> {
    match recorded {
        Some(generation) => generation.checked_add(1),
        None => Some(1),
    }
}

/// Rule — An Open conversation ID uses 1 to 512 UTF-8 bytes, has no edge whitespace, and contains no Unicode control character.
#[allow(clippy::needless_as_bytes, reason = "Use Verus's byte-slice length specification")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_conversation_id_result(value, result)))]
pub fn valid_open_conversation_id(value: &str) -> bool {
    let bytes = value.as_bytes().len();
    if bytes == 0 || bytes > 512 {
        return false;
    }
    let mut chars = value.chars();
    let trimmed = match chars.next() {
        None => true,
        Some(first) => !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace(),
    };
    trimmed && !value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result ==
            ((scalar as u32) < 32 || 127 <= (scalar as u32) < 160)))]
        |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
    )
}

/// Rule — Stage a startup receiver only for the Ready Agent at the claim's recorded receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_receiver_owner_result(owner, agent, claim_epoch, result)))]
pub fn startup_receiver_owner_matches(
    owner: OwnerIdentity<'_>,
    agent: &str,
    claim_epoch: Option<u64>,
) -> bool {
    owner.agent_id == agent && matches!(claim_epoch, Some(epoch) if epoch == owner.epoch)
}

/// Rule — A reconnect acknowledges startup only with the exact conversation ID verified at Open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_reconnect_conversation_result(expected, received, result)))]
pub fn startup_reconnect_conversation_matches(expected: &str, received: Option<&str>) -> bool {
    matches!(received, Some(actual) if actual == expected)
}

/// The request coordinates checked before recording the StartAgent Open intent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupOpenIdentity<'a> {
    pub key: &'a str,
    pub agent_slot: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub base_commit: &'a str,
}

/// Rule — Only the exact effect key, Agent slot, Workspace, Worktree and base commit can be pinned for Open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_request_result(&expected, &submitted, result)))]
pub fn startup_open_request_matches(
    expected: StartupOpenIdentity<'_>,
    submitted: StartupOpenIdentity<'_>,
) -> bool {
    expected.key == submitted.key
        && expected.agent_slot == submitted.agent_slot
        && expected.workspace == submitted.workspace
        && expected.worktree == submitted.worktree
        && expected.base_commit == submitted.base_commit
}

/// The prepared Agent resources carried by an Open reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupOpenResources<'a> {
    pub agent_slot: &'a str,
    pub worktree_path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub home: &'a str,
}

/// Rule — Open accepts the exact effect key, bound slot and prepared resources, with a valid conversation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_reply_result(expected_key, bound_slot, expected, reply_key, observed, conversation_id, result)))]
pub fn startup_open_reply_matches(
    expected_key: &str,
    bound_slot: &str,
    expected: &StartupOpenResources<'_>,
    reply_key: &str,
    observed: &StartupOpenResources<'_>,
    conversation_id: &str,
) -> bool {
    expected_key == reply_key
        && bound_slot == observed.agent_slot
        && expected.agent_slot == observed.agent_slot
        && expected.worktree_path == observed.worktree_path
        && expected.branch == observed.branch
        && expected.base_commit == observed.base_commit
        && expected.home == observed.home
        && valid_open_conversation_id(conversation_id)
}

/// Rule — Confirm an inspection handoff only in execution at a fence strictly newer than admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_inspection_confirmation_result(lease, result)))]
pub fn startup_inspection_needs_confirmation(lease: LeaseObservation<'_>) -> bool {
    matches!(lease.phase, OpExecPhase::Executing) && startup_lease_is_successor(&lease)
}

/// Observations and confirmation to apply after inspecting the claimed runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct StartupInspectionCompletion {
    pub record_startup: bool,
    pub confirm_handoff: bool,
}

/// Rule — Record every executing inspection result. Confirm only a successful executing inspection at a fence newer than admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_inspection_completion_result(lease, reply, result)))]
pub fn startup_inspection_completion<Runtime, Error>(
    lease: LeaseObservation<'_>,
    reply: &Result<Runtime, Error>,
) -> StartupInspectionCompletion {
    let record_startup = matches!(lease.phase, OpExecPhase::Executing);
    let confirm_handoff = reply.is_ok() && startup_inspection_needs_confirmation(lease);
    StartupInspectionCompletion {
        record_startup,
        confirm_handoff,
    }
}

/// Rule — A startup lease is a successor exactly when its current fence exceeds the original.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_lease_successor_result(lease, result)))]
pub fn startup_lease_is_successor(lease: &LeaseObservation<'_>) -> bool {
    lease.fence > lease.origin
}

/// Rule — A successful direct Open from a successor lease requires inspection handoff confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_direct_confirmation_result(lease, reply, result)))]
pub fn startup_direct_confirmation<Receipt, Error>(
    lease: &LeaseObservation<'_>,
    reply: &Result<Receipt, Error>,
) -> bool {
    startup_lease_is_successor(lease) && reply.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DisplacedClaimAction {
    Ignore,
    Wake,
    ReleaseThenWake(SandboxStatus),
}

/// Rule — After the candidate's pinned placement has changed, preserve its
/// lease when the current assignment still includes its shard and lease member.
/// Otherwise release a Sandbox operation's lease before waking discovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures displaced_claim_action_result(scope, lease_member, shard, kind, result)))]
pub fn displaced_claim_action(
    scope: Option<&WorkScope<'_>>,
    lease_member: &str,
    shard: u16,
    kind: MajorOpKind,
) -> DisplacedClaimAction {
    if let Some(scope) = scope {
        if scope.member_instance_id == lease_member
            && scope.accepts_placement(scope.placement_revision, shard, shard)
        {
            return DisplacedClaimAction::Wake;
        }
    }
    match sandbox_worker_status(kind) {
        Some(status) => DisplacedClaimAction::ReleaseThenWake(status),
        None => DisplacedClaimAction::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderReplayRead {
    ColdRollback,
    PreparedRollback,
    ColdAllocation,
    Pause,
    Revive,
    ImageUpdate { rollback: bool },
    NoReplay,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdRollbackRead {
    AllocationJournal,
    DetachedClaim,
    RetainedClaimGuard,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdRollbackEvidence<E> {
    Confirmed,
    Absent,
    Read(ColdRollbackRead),
    Failed(E),
}

/// Rule — Stop at the first recorded rollback evidence or store error.
/// Continue from the allocation journal to the detached Claim and then the retained guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_rollback_result(source, observed, result)))]
pub fn cold_rollback_step<E>(
    source: ColdRollbackRead,
    observed: Result<bool, E>,
) -> ColdRollbackEvidence<E> {
    match observed {
        Ok(true) => ColdRollbackEvidence::Confirmed,
        Err(error) => ColdRollbackEvidence::Failed(error),
        Ok(false) => match source {
            ColdRollbackRead::AllocationJournal => {
                ColdRollbackEvidence::Read(ColdRollbackRead::DetachedClaim)
            }
            ColdRollbackRead::DetachedClaim => {
                ColdRollbackEvidence::Read(ColdRollbackRead::RetainedClaimGuard)
            }
            ColdRollbackRead::RetainedClaimGuard => ColdRollbackEvidence::Absent,
        },
    }
}

/// Rule — Select the durable provider read for the operation. Execution uses a
/// cold allocation or image target, while rollback checks its retained provider evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_replay_read_result(kind, phase, result)))]
pub fn provider_replay_read(kind: MajorOpKind, phase: OpExecPhase) -> ProviderReplayRead {
    let rollback = matches!(phase, OpExecPhase::FencingRollback);
    match kind {
        MajorOpKind::ProvisionSandbox if rollback => ProviderReplayRead::ColdRollback,
        MajorOpKind::ClaimPreparedSandbox if rollback => ProviderReplayRead::PreparedRollback,
        MajorOpKind::ProvisionSandbox => ProviderReplayRead::ColdAllocation,
        MajorOpKind::PauseSandbox => ProviderReplayRead::Pause,
        MajorOpKind::ReviveSandbox => ProviderReplayRead::Revive,
        MajorOpKind::UpdateSandboxImage => ProviderReplayRead::ImageUpdate { rollback },
        _ => ProviderReplayRead::NoReplay,
    }
}

/// Rule — Advance a sampled server time by elapsed whole milliseconds.
/// Bound the elapsed interval to the signed clock range before adding it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_server_time_result(sampled_ms, elapsed_ms, result)))]
pub fn advance_receiver_server_time(sampled_ms: i64, elapsed_ms: u128) -> i64 {
    let elapsed = if elapsed_ms > i64::MAX as u128 {
        i64::MAX
    } else {
        elapsed_ms as i64
    };
    let advanced = sampled_ms as i128 + elapsed as i128;
    if advanced > i64::MAX as i128 {
        i64::MAX
    } else {
        advanced as i64
    }
}

/// Rule — A fresh Revive or image update uses the current server clock.
/// Existing provider replay and other operations require no startup window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_startup_clock_result(kind, replayed, result)))]
pub fn provider_startup_window_required(kind: MajorOpKind, replayed: bool) -> bool {
    !replayed
        && matches!(
            kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        )
}

/// Rule — Use the lease and executing deadline to bound provider startup.
/// Keep the remaining signed millisecond interval, including zero at expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_startup_duration_result(phase, lease_until_ms, deadline_at_ms, now_ms, result)))]
pub fn provider_startup_window_ms(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    now_ms: i64,
) -> u64 {
    let until_ms = match phase {
        OpExecPhase::Executing if deadline_at_ms < lease_until_ms => deadline_at_ms,
        OpExecPhase::Executing => lease_until_ms,
        OpExecPhase::FencingRollback => lease_until_ms,
    };
    let remaining = until_ms as i128 - now_ms as i128;
    if remaining <= 0 {
        0
    } else if remaining >= i64::MAX as i128 {
        i64::MAX as u64
    } else {
        remaining as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderEntry<T, P> {
    CheckStopped(T, P),
    CheckUnpublished(T),
    Refuse,
    ReadReplayPlacement,
    ChallengeReceiver,
}

/// Rule — An observed stopped source takes precedence over any other entry.
/// Otherwise a fresh unpublished target needs its window, replay reads current
/// placement, and ordinary runtime effects require receiver confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_entry_result(stopped, unpublished, provider_until, replayed, result)))]
pub fn provider_entry<T, P>(
    stopped: Option<(T, P)>,
    unpublished: bool,
    provider_until: Option<T>,
    replayed: bool,
) -> ProviderEntry<T, P> {
    if let Some((until, proof)) = stopped {
        ProviderEntry::CheckStopped(until, proof)
    } else if unpublished {
        match provider_until {
            Some(until) => ProviderEntry::CheckUnpublished(until),
            None => ProviderEntry::Refuse,
        }
    } else if replayed {
        ProviderEntry::ReadReplayPlacement
    } else {
        ProviderEntry::ChallengeReceiver
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderPermit<P> {
    Applied(Option<P>),
    Replayed(Option<P>),
    StaleFence,
    Superseded,
}

/// Rule — Retain the selected effect and exact launch permit only after a confirmed apply or replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_permit_replay_result(effect, observed, result)))]
pub fn provider_permit_replay<E, P>(effect: E, observed: ProviderPermit<P>) -> Option<(E, P)> {
    match observed {
        ProviderPermit::Applied(Some(permit)) | ProviderPermit::Replayed(Some(permit)) => {
            Some((effect, permit))
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackAnchor<P> {
    Missing,
    AwaitingPermit,
    Observed(Option<P>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageRollbackRead<P> {
    ReadAnchorPermit,
    ReplayAnchor(P),
    ReadTargetPermit,
}

/// Rule — Read an existing anchor's launch permit before considering the target.
/// A confirmed anchor permit takes precedence and is replayed unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_rollback_read_result(anchor, result)))]
pub fn image_rollback_read<P>(anchor: RollbackAnchor<P>) -> ImageRollbackRead<P> {
    match anchor {
        RollbackAnchor::AwaitingPermit => ImageRollbackRead::ReadAnchorPermit,
        RollbackAnchor::Observed(Some(permit)) => ImageRollbackRead::ReplayAnchor(permit),
        RollbackAnchor::Missing | RollbackAnchor::Observed(None) => {
            ImageRollbackRead::ReadTargetPermit
        }
    }
}

/// Rule — Decode a replacement dispatch only during execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_dispatch_read_result(phase, result)))]
pub fn revive_dispatch_read(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviveReceiverRead<D> {
    VerifyDispatch(D),
    IdleReopen,
    NoReceiver,
}

/// Rule — A decoded dispatch takes precedence and requires binding verification.
/// Only an allocation with no dispatch may try idle reopen.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_receiver_read_result(dispatch, target, result)))]
pub fn revive_receiver_read<D>(
    dispatch: Option<D>,
    target: &QuiescenceTarget,
) -> ReviveReceiverRead<D> {
    match dispatch {
        Some(dispatch) => ReviveReceiverRead::VerifyDispatch(dispatch),
        None if matches!(target, QuiescenceTarget::Allocation { .. }) => ReviveReceiverRead::IdleReopen,
        None => ReviveReceiverRead::NoReceiver,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleReopenRead<T> {
    pub target: T,
    pub verify_binding_first: bool,
}

/// Rule — Recheck the admitted operation for every eligible target.
/// A missing or changed prior boot requires a bound receiver read first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_idle_reopen_read_result(target, previous_boot, observed_boot, result)))]
pub fn idle_reopen_read<T>(
    target: Option<T>,
    previous_boot: Option<&str>,
    observed_boot: &str,
) -> Option<IdleReopenRead<T>> {
    let target = target?;
    let verify_binding_first = match previous_boot {
        Some(boot) => boot != observed_boot,
        None => true,
    };
    Some(IdleReopenRead {
        target,
        verify_binding_first,
    })
}

/// Rule — Preserve the complete claim frame and epoch while allowing only a lease extension.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_operation_renewal_result(observed, expected, result)))]
pub fn receiver_operation_renews(observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>) -> bool {
    receiver_claim_context_matches(observed, expected)
        && observed.epoch == expected.epoch
        && observed.lease.renews(expected.lease)
}

/// Rule — Only the exact live Revive lease and its accepted receipt may reopen the retained receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_reopen_receipt_result(status, stored, requested, receipt_parent, parent, owners, operation_id, result)))]
pub fn idle_reopen_receipt_matches(
    status: SandboxStatus,
    stored: Option<&ActiveOpLease>,
    requested: &ActiveOpLease,
    receipt_parent: &str,
    parent: &str,
    owners: (&str, &str),
    operation_id: &str,
) -> bool {
    let lease = requested.observe();
    matches!(status, SandboxStatus::Reviving)
        && matches!(lease.kind, MajorOpKind::ReviveSandbox)
        && receipt_parent == parent
        && owners.0 == owners.1
        && operation_id == lease.id
        && match stored {
            Some(current) => current.renews(requested) && requested.renews(current),
            None => false,
        }
}

/// Rule — The retained receiver must use the admitted runtime, home and observed boot at the attempt's exact generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_reopen_binding_result(expected, actual, target_generation, admitted_generation, context_generation, result)))]
pub fn idle_reopen_binding_matches(
    expected: ReceiverIdentity<'_>,
    actual: ReceiverIdentity<'_>,
    target_generation: u64,
    admitted_generation: Option<u64>,
    context_generation: u64,
) -> bool {
    expected.runtime == actual.runtime
        && expected.home == actual.home
        && expected.boot == actual.boot
        && target_generation == context_generation
        && admitted_generation == Some(context_generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverReadbackPlan<D> {
    Missing,
    Refuse(D),
    Grant(D),
}

/// Rule — Grant only while the local deadline is live and the observed grant outlives the receiver lease. Retain the observed deadline for diagnostics.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_readback_result(observed, local_remaining, result)))]
pub fn receiver_readback_plan<D>(
    observed: Option<(D, u128)>,
    local_remaining: Option<u128>,
) -> ReceiverReadbackPlan<D> {
    match observed {
        None => ReceiverReadbackPlan::Missing,
        Some((deadline, remaining)) if remaining > 0 && local_remaining != Some(0) => {
            ReceiverReadbackPlan::Grant(deadline)
        }
        Some((deadline, _)) => ReceiverReadbackPlan::Refuse(deadline),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageUpdateReceiverPlan<D> {
    Original { before_anchor: bool },
    Replacement { dispatch: D, require_anchor: bool },
}

/// Rule — Read the receiver for the current image update leg. A rollback uses the original only before an anchor exists and verifies the anchor for a replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_receiver_plan_result(phase, dispatch, result)))]
pub fn image_update_receiver_plan<D>(
    phase: OpExecPhase,
    dispatch: Option<D>,
) -> ImageUpdateReceiverPlan<D> {
    let rollback = matches!(phase, OpExecPhase::FencingRollback);
    match dispatch {
        None => ImageUpdateReceiverPlan::Original {
            before_anchor: rollback,
        },
        Some(dispatch) => ImageUpdateReceiverPlan::Replacement {
            dispatch,
            require_anchor: rollback,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageUpdateLaunchRead {
    Applied,
    Replayed { permit_present: bool },
    StaleFence,
    Superseded,
}

/// Rule — Only a confirmed replay with an empty launch permit can lend the original receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures original_receiver_launch_result(observed, result)))]
pub fn original_receiver_launch_is_absent(observed: ImageUpdateLaunchRead) -> bool {
    matches!(
        observed,
        ImageUpdateLaunchRead::Replayed {
            permit_present: false
        }
    )
}

/// Rule — A rollback replacement must name the exact generation recorded in the anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures anchored_receiver_generation_result(generation, anchor, result)))]
pub fn anchored_receiver_generation_matches(generation: u64, anchor: u64) -> bool {
    generation == anchor
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverResource<'a> {
    Sandbox,
    Workspace(&'a str),
    Agent(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverQuiescence<'a> {
    Allocation {
        id: &'a str,
        claim: Option<(&'a str, &'a str)>,
        controller: Option<(&'a str, &'a str)>,
    },
    AgentSlot {
        runtime: &'a str,
        boot: &'a str,
        slot: &'a str,
        fence: u64,
    },
    RetainedRuntime(ReceiverIdentity<'a>),
}

/// Rule — Only an Active Sandbox can supply an active receiver binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_receiver_parent_result(status, result)))]
pub fn active_receiver_parent(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Active)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceReceiverRoute {
    ActiveEpoch,
    ExecutingCreate,
    Refuse,
}

/// Rule — A Workspace borrows an independent receiver only on an Active Sandbox and an executing Create receiver only on a Provisioning Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receiver_route_result(status, result)))]
pub fn workspace_receiver_route(status: SandboxStatus) -> WorkspaceReceiverRoute {
    match status {
        SandboxStatus::Active => WorkspaceReceiverRoute::ActiveEpoch,
        SandboxStatus::Provisioning => WorkspaceReceiverRoute::ExecutingCreate,
        _ => WorkspaceReceiverRoute::Refuse,
    }
}

/// Rule — The cold receiver handle must equal the native prefix, retained name, separator, and retained UID in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_native_handle_result(runtime, name, uid, result)))]
pub fn cold_native_handle_matches(runtime: &[u8], name: &[u8], uid: &[u8]) -> bool {
    let prefix = b"agent-sandbox:";
    if runtime.len() <= prefix.len() {
        return false;
    }
    let content_len = runtime.len() - prefix.len() - 1;
    if name.len() > content_len || uid.len() != content_len - name.len() {
        return false;
    }
    let separator = prefix.len() + name.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= runtime.len(),
            prefix@ == (b"agent-sandbox:")@,
            runtime.len() as int == prefix.len() as int + name.len() as int + 1 + uid.len() as int,
            separator as int == prefix.len() as int + name.len() as int,
            cold_native_handle_prefix(runtime@, name@, uid@, index as int),
        decreases runtime.len() - index
    ))]
    while index < runtime.len() {
        let expected = if index < prefix.len() {
            prefix[index]
        } else if index < separator {
            name[index - prefix.len()]
        } else if index == separator {
            b':'
        } else {
            uid[index - separator - 1]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix_bytes = (b"agent-sandbox:")@;
            let with_name = prefix_bytes + name@;
            let with_separator = with_name + seq![58u8];
            let position = index as int;
            assert(with_name.len() == separator);
            assert(with_separator.len() == separator + 1);
            assert(expected == (with_separator + uid@)[position]) by {
                if position < prefix_bytes.len() {
                    assert(expected == prefix_bytes[position]);
                    assert(with_name[position] == prefix_bytes[position]);
                    assert(with_separator[position] == with_name[position]);
                    assert((with_separator + uid@)[position] == with_separator[position]);
                } else if position < separator {
                    assert(expected == name@[position - prefix_bytes.len()]);
                    assert(with_name[position] == name@[position - prefix_bytes.len()]);
                    assert(with_separator[position] == with_name[position]);
                    assert((with_separator + uid@)[position] == with_separator[position]);
                } else if position == separator {
                    assert(expected == 58u8);
                    assert(with_separator[position] == 58u8);
                    assert((with_separator + uid@)[position] == with_separator[position]);
                } else {
                    assert(expected == uid@[position - with_separator.len()]);
                    assert((with_separator + uid@)[position] == uid@[position - with_separator.len()]);
                }
            }
            assert(expected == cold_native_handle_bytes(name@, uid@)[position]);
        }
        if runtime[index] != expected {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(runtime@[index as int] != cold_native_handle_bytes(name@, uid@)[index as int]);
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(cold_native_handle_prefix(runtime@, name@, uid@, index as int + 1)) by {
                assert forall |position: int| 0 <= position < index as int + 1 implies
                    #[trigger] runtime@[position] == cold_native_handle_bytes(name@, uid@)[position] by {
                    if position < index {
                        assert(runtime@[position] == cold_native_handle_bytes(name@, uid@)[position]);
                    }
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(runtime@ =~= cold_native_handle_bytes(name@, uid@));
    }
    true
}

/// Rule — Read the takeover placement only for a Sandbox operation's nonzero epoch and its exact scope member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures takeover_operation_scope_result(resource, epoch, member, scope_member, result)))]
pub fn takeover_operation_scope(
    resource: &OperationResource,
    epoch: u64,
    member: &str,
    scope_member: &str,
) -> bool {
    matches!(resource, OperationResource::Sandbox) && epoch != 0 && member == scope_member
}

/// Rule — An active image-update replacement needs the exact original binding and a nonempty recorded boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_image_update_source_result(observed, original, result)))]
pub fn active_image_update_source_matches(
    observed: &RuntimeBinding,
    original: &RuntimeBinding,
) -> bool {
    same_runtime_binding(observed, original)
        && match &observed.boot_id {
            Some(boot) => !boot.is_empty(),
            None => false,
        }
}

/// Rule — An undispatched read needs an unbound allocation. When the Store supplies a kind, only ProvisionSandbox qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures undispatched_create_scope_result(store_kind, target, result)))]
pub fn undispatched_create_scope(
    store_kind: Option<MajorOpKind>,
    target: &QuiescenceTarget,
) -> bool {
    matches!(store_kind, None | Some(MajorOpKind::ProvisionSandbox))
        && matches!(
            target,
            QuiescenceTarget::Allocation {
                claim: None,
                controller: None,
                ..
            }
        )
}

/// Rule — An active grant readback must have the pinned owner epoch and write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_grant_numbers_result(observed, pinned, result)))]
pub fn active_grant_numbers_match(observed: (u64, u64), pinned: (u64, u64)) -> bool {
    observed.0 == pinned.0 && observed.1 == pinned.1
}

/// Rule — Return the exact retained runtime identity only for a Sandbox target with a nonempty runtime handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_sandbox_receiver_result(resource, target, result)))]
pub fn retained_sandbox_receiver<'a>(
    resource: ReceiverResource<'a>,
    target: ReceiverQuiescence<'a>,
) -> Option<ReceiverIdentity<'a>> {
    match (resource, target) {
        (ReceiverResource::Sandbox, ReceiverQuiescence::RetainedRuntime(identity))
            if !identity.runtime.is_empty() =>
        {
            Some(identity)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverClaimIdentity<'a> {
    pub uid: &'a str,
    pub name: &'a str,
    pub sandbox_name: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeClaimRequestIds<'a> {
    pub pool_name: &'a str,
    pub pool_uid: &'a str,
    pub template_name: &'a str,
    pub template_uid: &'a str,
    pub configuration: &'a str,
    pub volume: &'a str,
    pub sandbox: &'a str,
    pub scope: Option<&'a str>,
}

/// Rule — The receipt must retain each stored pool, template and Home allocation identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_request_ids_result(stored, receipt, result)))]
pub fn native_claim_request_ids_match(
    stored: NativeClaimRequestIds<'_>,
    receipt: NativeClaimRequestIds<'_>,
) -> bool {
    stored.pool_name == receipt.pool_name
        && stored.pool_uid == receipt.pool_uid
        && stored.template_name == receipt.template_name
        && stored.template_uid == receipt.template_uid
        && stored.configuration == receipt.configuration
        && stored.volume == receipt.volume
        && stored.sandbox == receipt.sandbox
        && match (stored.scope, receipt.scope) {
            (Some(stored), Some(receipt)) => stored == receipt,
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum NativeClaimHomeMode {
    Snapshot,
    NativeEmpty,
    NativeFull,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeClaimHomePolicy<'a> {
    pub mode: NativeClaimHomeMode,
    pub storage_class: &'a str,
    pub capacity_gib: u32,
    pub template: &'a str,
    pub generation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeClaimPolicies<'a> {
    pub cold_canary: bool,
    pub pool_generation: u64,
    pub image: &'a str,
    pub image_labels: &'a [(&'a str, &'a str)],
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub pool_home: NativeClaimHomePolicy<'a>,
    pub allocation_home: NativeClaimHomePolicy<'a>,
    pub runtime_class: Option<&'a str>,
    pub service_account: &'a str,
    pub image_pull_secrets: &'a [&'a str],
    pub fs_group_on_root_mismatch: bool,
}

/// Rule — Preserve the original Home mode, storage class, capacity, template and generation in the receiver claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_home_projection_result(policy, result)))]
pub fn native_claim_home_policy(policy: &HomeVolumePolicy) -> NativeClaimHomePolicy<'_> {
    NativeClaimHomePolicy {
        mode: match policy.mode {
            HomeVolumeMode::LegacySnapshot => NativeClaimHomeMode::Snapshot,
            HomeVolumeMode::NativeVctEmptyV1 => NativeClaimHomeMode::NativeEmpty,
            HomeVolumeMode::NativeVctFullHomeV2 => NativeClaimHomeMode::NativeFull,
        },
        storage_class: policy.storage_class.as_str(),
        capacity_gib: policy.capacity_gib,
        template: policy.template_name.as_str(),
        generation: policy.template_generation.as_str(),
    }
}

/// Rule — The exact stored Home policy persists with its request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_home_policy_result(stored, receipt, result)))]
pub fn native_claim_home_policy_matches(
    stored: NativeClaimHomePolicy<'_>,
    receipt: NativeClaimHomePolicy<'_>,
) -> bool {
    stored.storage_class == receipt.storage_class
        && stored.capacity_gib == receipt.capacity_gib
        && stored.template == receipt.template
        && stored.generation == receipt.generation
        && matches!(
            (stored.mode, receipt.mode),
            (NativeClaimHomeMode::Snapshot, NativeClaimHomeMode::Snapshot)
                | (
                    NativeClaimHomeMode::NativeEmpty,
                    NativeClaimHomeMode::NativeEmpty
                )
                | (
                    NativeClaimHomeMode::NativeFull,
                    NativeClaimHomeMode::NativeFull
                )
        )
}

/// Rule — The recorded image label names, values and order all persist.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_label_result(stored, receipt, result)))]
pub fn native_claim_labels_match(stored: &[(&str, &str)], receipt: &[(&str, &str)]) -> bool {
    if stored.len() != receipt.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stored.len(), stored.len() == receipt.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] stored[i]).0@ == (#[trigger] receipt[i]).0@
                && stored[i].1@ == receipt[i].1@,
        decreases stored.len() - index,
    ))]
    while index < stored.len() {
        let (key, value) = stored[index];
        let (other_key, other_value) = receipt[index];
        if key != other_key || value != other_value {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — The exact ordered pull secret names persist with the Pod policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_secrets_result(stored, receipt, result)))]
pub fn native_claim_secrets_match(stored: &[&str], receipt: &[&str]) -> bool {
    if stored.len() != receipt.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stored.len(), stored.len() == receipt.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] stored[i])@ == (#[trigger] receipt[i])@,
        decreases stored.len() - index,
    ))]
    while index < stored.len() {
        if stored[index] != receipt[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — Pin every plain field of both observed provider request policies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_policies_result(stored, receipt, result)))]
pub fn native_claim_policies_match(
    stored: NativeClaimPolicies<'_>,
    receipt: NativeClaimPolicies<'_>,
) -> bool {
    stored.cold_canary == receipt.cold_canary
        && stored.pool_generation == receipt.pool_generation
        && stored.image == receipt.image
        && native_claim_labels_match(stored.image_labels, receipt.image_labels)
        && stored.cpu_millis == receipt.cpu_millis
        && stored.memory_mib == receipt.memory_mib
        && native_claim_home_policy_matches(stored.pool_home, receipt.pool_home)
        && native_claim_home_policy_matches(stored.allocation_home, receipt.allocation_home)
        && stored.service_account == receipt.service_account
        && native_claim_secrets_match(stored.image_pull_secrets, receipt.image_pull_secrets)
        && stored.fs_group_on_root_mismatch == receipt.fs_group_on_root_mismatch
        && match (stored.runtime_class, receipt.runtime_class) {
            (Some(stored), Some(receipt)) => stored == receipt,
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverNativeClaim<'a> {
    pub stored: ReceiverClaimIdentity<'a>,
    pub receipt: ReceiverClaimIdentity<'a>,
    pub expected_uid: &'a str,
    pub stored_version: &'a str,
    pub expected_version: &'a str,
    pub stored_request: NativeClaimRequestIds<'a>,
    pub receipt_request: NativeClaimRequestIds<'a>,
    pub stored_policies: NativeClaimPolicies<'a>,
    pub receipt_policies: NativeClaimPolicies<'a>,
    pub network_policy_match: bool,
    pub stored_generation: u64,
    pub receipt_generation: u64,
    pub expected_generation: u64,
    pub operation: MajorOpKind,
}

/// Rule — Pin the stored Claim to the operation and its native receipt. A prepared receiver also pins the Claim request generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_native_claim_result(observed, result)))]
pub fn receiver_native_claim_matches(observed: ReceiverNativeClaim<'_>) -> bool {
    observed.stored.uid == observed.expected_uid
        && observed.stored_version == observed.expected_version
        && observed.stored.uid == observed.receipt.uid
        && observed.stored.name == observed.receipt.name
        && native_claim_request_ids_match(observed.stored_request, observed.receipt_request)
        && native_claim_policies_match(observed.stored_policies, observed.receipt_policies)
        && observed.network_policy_match
        && observed.stored_generation == observed.receipt_generation
        && match (observed.stored.sandbox_name, observed.receipt.sandbox_name) {
            (Some(stored), Some(receipt)) => stored == receipt,
            (None, None) => true,
            _ => false,
        }
        && (!matches!(observed.operation, MajorOpKind::ClaimPreparedSandbox)
            || observed.stored_generation == observed.expected_generation)
}

/// Rule — The cold receiver belongs only to the Provisioning parent and its exact Create lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_receiver_parent_result(status, stored, requested, parent, expected_parent, result)))]
pub fn cold_receiver_parent_matches(
    status: SandboxStatus,
    stored: Option<&ActiveOpLease>,
    requested: &ActiveOpLease,
    parent: &str,
    expected_parent: &str,
) -> bool {
    matches!(requested.observe().kind, MajorOpKind::ProvisionSandbox)
        && matches!(status, SandboxStatus::Provisioning)
        && parent == expected_parent
        && match stored {
            Some(lease) => lease.renews(requested) && requested.renews(lease),
            None => false,
        }
}

/// Rule — An allocated home must belong to its Sandbox and canonical allocation, with no controller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_receiver_home_result(resource, parent, expected_parent, allocation, expected_allocation, controller_present, result)))]
pub fn allocated_receiver_home_matches(
    resource: &OperationResource,
    parent: &str,
    expected_parent: &str,
    allocation: &str,
    expected_allocation: &str,
    controller_present: bool,
) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && parent == expected_parent
        && allocation == expected_allocation
        && !controller_present
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocatedHomeRoute<Claim, Authority> {
    Plain,
    Native(Claim, Authority),
    Refuse,
}

/// Rule — A native Home requires both the pinned claim and receipt authority. A plain Home must have neither and no retained pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_home_route_result(claim, authority, pool_present, result)))]
pub fn allocated_home_route<Claim, Authority>(
    claim: Option<Claim>,
    authority: Option<Authority>,
    pool_present: bool,
) -> AllocatedHomeRoute<Claim, Authority> {
    match (claim, authority) {
        (Some(claim), Some(authority)) => AllocatedHomeRoute::Native(claim, authority),
        (None, None) if !pool_present => AllocatedHomeRoute::Plain,
        _ => AllocatedHomeRoute::Refuse,
    }
}

/// Rule — A startup runtime target borrows the recorded nonempty boot id and retains its positive generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_runtime_target_result(generation, boot, result)))]
pub fn startup_runtime_target<'a>(
    generation: Option<u64>,
    boot: Option<&'a str>,
) -> Option<(u64, &'a str)> {
    let generation = generation?;
    let boot = boot?;
    if generation == 0 || boot.is_empty() {
        return None;
    }
    Some((generation, boot))
}

/// Rule — A bound receiver must have a nonzero generation, a boot id and a runtime handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_runtime_binding_result(generation, boot, runtime, result)))]
pub fn receiver_runtime_binding<'a>(
    generation: Option<u64>,
    boot: Option<&'a str>,
    runtime: &str,
) -> Option<(u64, &'a str)> {
    let target = startup_runtime_target(generation, boot)?;
    if runtime.is_empty() {
        return None;
    }
    Some(target)
}

/// Rule — Only an executing cold or prepared Create lease can lend a Provisioning Sandbox receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provisioning_create_result(kind, phase, result)))]
pub fn provisioning_create(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(
        kind,
        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
    ) && matches!(phase, OpExecPhase::Executing)
}

/// Rule — A provisioning readback must retain the parent, operation, kind, fence, phase and holder of its pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provisioning_readback_result(parent, pinned, observed_parent, observed, result)))]
pub fn provisioning_readback(
    parent: &str,
    pinned: &ActiveOpLease,
    observed_parent: &str,
    observed: &ActiveOpLease,
) -> bool {
    let expected = pinned.observe();
    let actual = observed.observe();
    observed_parent == parent
        && actual.id == expected.id
        && actual.kind as u8 == expected.kind as u8
        && actual.fence == expected.fence
        && actual.phase as u8 == expected.phase as u8
        && actual.owner == expected.owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverGrantObservation<'a> {
    pub sandbox: &'a str,
    pub member: &'a str,
    pub epoch: u64,
    pub fence: u64,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverTargetIdentity<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub member: &'a str,
    pub epoch: u64,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverIdentityEvidence<'a> {
    Target(ReceiverTargetIdentity<'a>),
    Grant { target: ReceiverTargetIdentity<'a>, write_fence: u64 },
}

/// Rule — A target comparison requires every receiver coordinate. A grant comparison also requires the exact write fence. The evidence kinds cannot substitute for each other.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_identity_evidence_result(pinned, readback, result)))]
pub fn receiver_identity_evidence_matches(
    pinned: ReceiverIdentityEvidence<'_>,
    readback: ReceiverIdentityEvidence<'_>,
) -> bool {
    let (expected, actual) = match (pinned, readback) {
        (ReceiverIdentityEvidence::Target(expected), ReceiverIdentityEvidence::Target(actual)) => {
            (expected, actual)
        }
        (ReceiverIdentityEvidence::Grant { target: expected, write_fence: fence },
         ReceiverIdentityEvidence::Grant { target: actual, write_fence: observed_fence })
            if fence == observed_fence => (expected, actual),
        _ => return false,
    };
    expected.handle == actual.handle
        && expected.sandbox == actual.sandbox
        && expected.member == actual.member
        && expected.epoch == actual.epoch
        && expected.generation == actual.generation
        && expected.boot == actual.boot
        && expected.home == actual.home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverGrantCustody<'a> {
    Operation {
        member: &'a str,
        epoch: u64,
        fence: u64,
    },
    Active {
        observed_epoch: u64,
    },
}

/// Rule — Require well-formed custody for the exact Sandbox and scope member. Operation custody pins the lease member, epoch and fence. Active custody has an epoch floor and a nonzero fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_grant_matches_result(sandbox, scope_member, custody, grant, result)))]
pub fn receiver_grant_matches(
    sandbox: &str,
    scope_member: &str,
    custody: ReceiverGrantCustody<'_>,
    grant: ReceiverGrantObservation<'_>,
) -> bool {
    if grant.member != scope_member
        || grant.sandbox != sandbox
        || grant.epoch == 0
        || grant.generation == 0
        || grant.boot.is_empty()
        || grant.home.is_empty()
    {
        return false;
    }
    match custody {
        ReceiverGrantCustody::Operation {
            member,
            epoch,
            fence,
        } => grant.fence == fence && grant.member == member && grant.epoch == epoch,
        ReceiverGrantCustody::Active { observed_epoch } => {
            grant.fence > 0 && grant.epoch >= observed_epoch
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationGrantRoute {
    CheckReviveReplacement,
    CheckRetainedReceiver,
    CheckImageGeneration,
    Admit,
    Refuse,
}

/// Rule — A retained Revive checks replacement identity only at the admitted generation.
/// Other retained targets check the receiver, image allocations check their leg, and ordinary allocations need exact generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_grant_route_result(kind, target, admitted, observed, result)))]
pub fn operation_grant_route(
    kind: MajorOpKind,
    target: &QuiescenceTarget,
    admitted: u64,
    observed: u64,
) -> OperationGrantRoute {
    match target {
        QuiescenceTarget::RetainedRuntime { .. } => match kind {
            MajorOpKind::ReviveSandbox if observed == admitted => {
                OperationGrantRoute::CheckReviveReplacement
            }
            MajorOpKind::ReviveSandbox => OperationGrantRoute::Refuse,
            _ => OperationGrantRoute::CheckRetainedReceiver,
        },
        QuiescenceTarget::Allocation { .. } => match kind {
            MajorOpKind::UpdateSandboxImage => OperationGrantRoute::CheckImageGeneration,
            _ if observed == admitted => OperationGrantRoute::Admit,
            _ => OperationGrantRoute::Refuse,
        },
        QuiescenceTarget::AgentSlot { .. } => OperationGrantRoute::Refuse,
    }
}

/// Rule — The lease bounds both phases. The operation budget also bounds execution. Equality with server time has expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_operation_expiry_result(phase, lease_until_ms, deadline_at_ms, server_now_ms, result)))]
pub fn receiver_operation_expiry(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    server_now_ms: i64,
) -> Option<i64> {
    let expiry = if matches!(phase, OpExecPhase::Executing) && deadline_at_ms < lease_until_ms {
        deadline_at_ms
    } else {
        lease_until_ms
    };
    if server_now_ms < expiry {
        Some(expiry)
    } else {
        None
    }
}

/// Rule — Translate a nonnegative Mongo grant interval within the persisted signed millisecond range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_remaining_ms_result(expires_at_ms, server_now_ms, result)))]
pub fn receiver_remaining_ms(expires_at_ms: i64, server_now_ms: i64) -> Option<u64> {
    let remaining = expires_at_ms.checked_sub(server_now_ms)?;
    if remaining < 0 {
        return None;
    }
    Some(remaining as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakeoverRead {
    Revive,
    Retained,
    ColdCreate,
    AllocatedCreate,
    ImageUpdate,
    NoReceiver,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdReceiverRead<T> {
    Observed(Option<T>),
    ReadAllocation,
}

/// Rule — Read the allocated parent only when the cold parent is absent. A present cold parent retains its exact qualification result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_receiver_read_result(cold, result)))]
pub fn cold_receiver_read<T>(cold: Option<Option<T>>) -> ColdReceiverRead<T> {
    match cold {
        Some(qualified) => ColdReceiverRead::Observed(qualified),
        None => ColdReceiverRead::ReadAllocation,
    }
}

/// Rule — Revive always uses its own read. Other operations use their retained runtime or a compatible allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures takeover_read_result(operation, target, result)))]
pub fn takeover_read(operation: MajorOpKind, target: &QuiescenceTarget) -> TakeoverRead {
    if matches!(operation, MajorOpKind::ReviveSandbox) {
        return TakeoverRead::Revive;
    }

    match (target, operation) {
        (QuiescenceTarget::RetainedRuntime { .. }, _) => TakeoverRead::Retained,
        (
            QuiescenceTarget::Allocation {
                claim: None,
                controller: None,
                ..
            },
            MajorOpKind::ProvisionSandbox,
        ) => TakeoverRead::ColdCreate,
        (
            QuiescenceTarget::Allocation { .. },
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
        ) => TakeoverRead::AllocatedCreate,
        (QuiescenceTarget::Allocation { .. }, MajorOpKind::UpdateSandboxImage) => {
            TakeoverRead::ImageUpdate
        }
        _ => TakeoverRead::NoReceiver,
    }
}

/// Rule — A wire owner echo must preserve the protocol, member, epoch and every Sandbox runtime coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_owner_echo_result(requested, echoed, result)))]
pub fn receiver_owner_echo_matches(
    requested: SandboxOwnerToken<'_>,
    echoed: SandboxOwnerToken<'_>,
) -> bool {
    requested.protocol == echoed.protocol
        && requested.member == echoed.member
        && requested.epoch == echoed.epoch
        && requested.sandbox == echoed.sandbox
        && requested.generation == echoed.generation
        && requested.boot == echoed.boot
        && requested.home == echoed.home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverChallenge<'a> {
    pub requested_owner: SandboxOwnerToken<'a>,
    pub echoed_owner: SandboxOwnerToken<'a>,
    pub nonce: &'a str,
    pub advertised_lease_ms: u64,
    pub required_lease_ms: u64,
    /// Initial confirmation samples its new local window here. Renewal is
    /// bounded separately by the previous acknowledgement.
    pub local_remaining_ns: Option<u128>,
    pub grant_headroom_ns: u128,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengeAdmission {
    InvalidChallenge,
    GrantTooShort,
    Admit,
}

/// Rule — Refuse a mismatched owner, empty nonce, wrong lease period or expired sampled local window before checking strict grant headroom.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_challenge_result(observed, result)))]
pub fn receiver_challenge_admission(observed: ReceiverChallenge<'_>) -> ChallengeAdmission {
    if !receiver_owner_echo_matches(observed.requested_owner, observed.echoed_owner)
        || observed.nonce.is_empty()
        || observed.advertised_lease_ms != observed.required_lease_ms
        || observed.local_remaining_ns == Some(0)
    {
        ChallengeAdmission::InvalidChallenge
    } else if !receiver_window_live(observed.grant_headroom_ns) {
        ChallengeAdmission::GrantTooShort
    } else {
        ChallengeAdmission::Admit
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverIdentity<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CachedReceiver<'a> {
    pub member: &'a str,
    pub epoch: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub identity: ReceiverIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INITIAL_RECEIVER_HEADROOM_NS: u128 = 250_000_000;

/// Rule — Read a cached receiver's deadline only for the exact cached identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_receiver_result(scope_epoch, committed_parent, candidate_parent, requested, cached, result)))]
pub fn cached_receiver_matches(
    scope_epoch: u64,
    committed_parent: &str,
    candidate_parent: &str,
    requested: CachedReceiver<'_>,
    cached: CachedReceiver<'_>,
) -> bool {
    requested.epoch == scope_epoch
        && committed_parent == candidate_parent
        && requested.member == cached.member
        && requested.epoch == cached.epoch
        && requested.sandbox == cached.sandbox
        && requested.generation == cached.generation
        && requested.identity.runtime == cached.identity.runtime
        && requested.identity.boot == cached.identity.boot
        && requested.identity.home == cached.identity.home
}

/// Rule — Taking the cache slot requires strictly more than 250 ms remaining.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_receiver_headroom_result(remaining, result)))]
pub fn cached_receiver_has_headroom(remaining: u128) -> bool {
    remaining > INITIAL_RECEIVER_HEADROOM_NS
}

/// Rule — A nanosecond span sampled from the deadline is live only when positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_window_live_result(remaining, result)))]
pub fn receiver_window_live(remaining: u128) -> bool {
    remaining > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedReceiver<'a> {
    pub generation: u64,
    pub identity: ReceiverIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkerReceiverAuthority<'a> {
    pub token: SandboxOwnerToken<'a>,
    pub handle: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerReceiverToken<'a> {
    observed: WorkerReceiverAuthority<'a>,
}

/// Rule — Only the valid token for the requested owner permits a deadline read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_receiver_token_result(member, epoch, sandbox, observed, result)))]
pub fn worker_receiver_token<'a>(
    member: &str,
    epoch: u64,
    sandbox: &str,
    observed: WorkerReceiverAuthority<'a>,
) -> Option<WorkerReceiverToken<'a>> {
    if epoch == 0
        || !valid_sandbox_owner_token(observed.token)
        || observed.handle.is_empty()
        || observed.token.epoch != epoch
        || observed.token.member != member
        || observed.token.sandbox != sandbox
    {
        return None;
    }
    Some(WorkerReceiverToken { observed })
}

/// Rule — The checked receiver token must have a live sampled lease.
/// Pause additionally pins the exact retained runtime, Home, boot and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_receiver_authority_result(operation, retained, token, remaining, result)))]
pub fn worker_receiver_authorizes(
    operation: MajorOpKind,
    retained: Option<RetainedReceiver<'_>>,
    token: WorkerReceiverToken<'_>,
    remaining: u128,
) -> bool {
    if !receiver_window_live(remaining) {
        return false;
    }
    let observed = token.observed;
    if !matches!(operation, MajorOpKind::PauseSandbox) {
        return true;
    }
    match retained {
        Some(expected) => {
            observed.token.generation == expected.generation
                && observed.handle == expected.identity.runtime
                && observed.token.boot == expected.identity.boot
                && observed.token.home == expected.identity.home
        }
        None => false,
    }
}

/// Rule — A live unbound Create proof only admits cold provisioning with no Claim or controller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_unbound_create_result(operation, target, remaining, result)))]
pub fn worker_unbound_create_authorizes(
    operation: MajorOpKind,
    target: &QuiescenceTarget,
    remaining: u128,
) -> bool {
    remaining > 0
        && matches!(
            (operation, target),
            (
                MajorOpKind::ProvisionSandbox,
                QuiescenceTarget::Allocation {
                    claim: None,
                    controller: None,
                    ..
                },
            )
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverAcknowledgement<'a> {
    pub protocol: u32,
    pub member: &'a str,
    pub epoch: u64,
    pub sandbox: &'a str,
    pub receiver: RetainedReceiver<'a>,
}

/// Rule — A renewed acknowledgement must match the pinned handle and owner under live placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_receiver_identity_result(placed, pinned, renewed, result)))]
pub fn renewed_receiver_matches(
    placed: bool,
    pinned: ReceiverAcknowledgement<'_>,
    renewed: ReceiverAcknowledgement<'_>,
) -> bool {
    placed
        && pinned.protocol == renewed.protocol
        && pinned.member == renewed.member
        && pinned.epoch == renewed.epoch
        && pinned.sandbox == renewed.sandbox
        && pinned.receiver.generation == renewed.receiver.generation
        && pinned.receiver.identity.runtime == renewed.receiver.identity.runtime
        && pinned.receiver.identity.boot == renewed.receiver.identity.boot
        && pinned.receiver.identity.home == renewed.receiver.identity.home
}

/// Rule — Both the previous and renewed deadlines must still be live.
/// Return the exact renewed deadline, including an unchanged deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_receiver_deadline_result(previous_remaining, renewed_remaining, deadline, result)))]
pub fn renewed_receiver_deadline<D>(
    previous_remaining: u128,
    renewed_remaining: u128,
    deadline: D,
) -> Option<D> {
    if receiver_window_live(previous_remaining) && receiver_window_live(renewed_remaining) {
        Some(deadline)
    } else {
        None
    }
}

/// Rule — Only the exact Sandbox and member can use the observed receiver scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_scope_identity_result(parent, member, observed_parent, observed_member, result)))]
pub fn receiver_scope_identity_matches(
    parent: &str,
    member: &str,
    observed_parent: &str,
    observed_member: &str,
) -> bool {
    parent == observed_parent && member == observed_member
}

/// Rule — A receiver at a different owner epoch must have its exact binding read again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_epoch_binding_result(scope_epoch, observed_epoch, result)))]
pub fn receiver_epoch_requires_binding(scope_epoch: u64, observed_epoch: u64) -> bool {
    scope_epoch != observed_epoch
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverSendObservation<'a> {
    Handle { pinned: &'a str, requested: &'a str },
    Placement { assigned: bool },
    Lease { remaining: u128 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverSendAction {
    Refuse,
    ReadPlacement,
    ReadLease,
    Dispatch,
}

/// Rule — A receiver send checks the exact handle, current placement and then
/// the live lease. Dispatch is permitted only after the last observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_send_action_result(observed, result)))]
pub fn receiver_send_action(observed: ReceiverSendObservation<'_>) -> ReceiverSendAction {
    match observed {
        ReceiverSendObservation::Handle { pinned, requested } if pinned == requested => {
            ReceiverSendAction::ReadPlacement
        }
        ReceiverSendObservation::Placement { assigned: true } => ReceiverSendAction::ReadLease,
        ReceiverSendObservation::Lease { remaining } if receiver_window_live(remaining) => {
            ReceiverSendAction::Dispatch
        }
        _ => ReceiverSendAction::Refuse,
    }
}

/// The retained context fields used before reading current receiver custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverClaim<'a> {
    pub sandbox: &'a str,
    pub resource: ReceiverResource<'a>,
    pub target: ReceiverQuiescence<'a>,
    pub lease: &'a ActiveOpLease,
    pub epoch: u64,
    pub generation: u64,
    pub attempt: u32,
}

/// The runtime, Workspace and original fence from one Agent mutation request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupProvenance<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub workspace: Option<&'a str>,
    pub origin: u64,
}

/// Rule — Only an Agent-slot claim can use matching Sandbox, generation, boot, Workspace and nonempty home provenance with its original fence within request authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_provenance_result(claim, workspace, home, observed, authority, result)))]
pub fn startup_provenance_matches(
    claim: ReceiverClaim<'_>,
    workspace: &str,
    home: &str,
    observed: StartupProvenance<'_>,
    authority: u64,
) -> bool {
    let ReceiverQuiescence::AgentSlot { boot, .. } = claim.target else {
        return false;
    };
    observed.sandbox == claim.sandbox
        && observed.generation == claim.generation
        && observed.boot == boot
        && matches!(observed.workspace, Some(id) if id == workspace)
        && !home.is_empty()
        && observed.home == home
        && observed.origin > 0
        && observed.origin <= authority
        && observed.origin == claim.lease.observe().origin
}

/// Rule — A reserved Purge must have a fence strictly newer than the pinned Agent fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_purge_fence_result(pinned, reserved, result)))]
pub fn startup_purge_fence_is_newer(pinned: u64, reserved: u64) -> bool {
    reserved > pinned
}

/// Rule — A retained checkout report can use the original request pin only for the exact Open key and a nonempty detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_retained_checkout_result(key, observed, pin, result)))]
pub fn startup_retained_checkout_pin<T>(key: &str, observed: (&str, &str), pin: Option<T>) -> Option<T> {
    if observed.0 == key && !observed.1.is_empty() {
        pin
    } else {
        None
    }
}

/// Rule — An Agent claim must bind the discovered Agent, Sandbox, member and owner epoch, with a named owner and Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_candidate_claim_result(claimed, agent, sandbox, member, owner_epoch, owner, worktree, result)))]
pub fn agent_candidate_claim_matches(
    claimed: ReceiverClaim<'_>,
    agent: &str,
    sandbox: &str,
    member: &str,
    owner_epoch: u64,
    owner: &str,
    worktree: &str,
) -> bool {
    matches!(claimed.resource, ReceiverResource::Agent(id) if id == agent)
        && matches!(claimed.target, ReceiverQuiescence::AgentSlot { slot, .. } if slot == agent)
        && receiver_scope_identity_matches(
            claimed.sandbox,
            claimed.lease.observe().owner,
            sandbox,
            member,
        )
        && claimed.epoch == owner_epoch
        && !owner.is_empty()
        && !worktree.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverClaimPurpose {
    ProviderPlacement,
    ConfirmReceiver,
}

/// Rule — Compare the optional provider object UID and resource version together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_object_frame_result(left, right, result)))]
pub fn provider_object_frame_matches(
    left: Option<(&str, &str)>,
    right: Option<(&str, &str)>,
) -> bool {
    match (left, right) {
        (Some((left_uid, left_version)), Some((right_uid, right_version))) => {
            left_uid == right_uid && left_version == right_version
        }
        (None, None) => true,
        _ => false,
    }
}

/// Rule — Pin the resource and its complete quiescence target independently of epoch and numbered lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_claim_context_result(left, right, result)))]
pub fn receiver_claim_context_matches(left: ReceiverClaim<'_>, right: ReceiverClaim<'_>) -> bool {
    left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.attempt == right.attempt
        && match (left.resource, right.resource) {
            (ReceiverResource::Sandbox, ReceiverResource::Sandbox) => true,
            (ReceiverResource::Workspace(left), ReceiverResource::Workspace(right))
            | (ReceiverResource::Agent(left), ReceiverResource::Agent(right)) => left == right,
            _ => false,
        }
        && match (left.target, right.target) {
            (
                ReceiverQuiescence::Allocation {
                    id: left,
                    claim: left_claim,
                    controller: left_controller,
                },
                ReceiverQuiescence::Allocation {
                    id: right,
                    claim: right_claim,
                    controller: right_controller,
                },
            ) => {
                left == right
                    && provider_object_frame_matches(left_claim, right_claim)
                    && provider_object_frame_matches(left_controller, right_controller)
            }
            (
                ReceiverQuiescence::AgentSlot {
                    runtime: left,
                    boot: left_boot,
                    slot: left_slot,
                    fence: left_fence,
                },
                ReceiverQuiescence::AgentSlot {
                    runtime: right,
                    boot: right_boot,
                    slot: right_slot,
                    fence: right_fence,
                },
            ) => {
                left == right
                    && left_boot == right_boot
                    && left_slot == right_slot
                    && left_fence == right_fence
            }
            (
                ReceiverQuiescence::RetainedRuntime(left),
                ReceiverQuiescence::RetainedRuntime(right),
            ) => {
                left.runtime == right.runtime && left.boot == right.boot && left.home == right.home
            }
            _ => false,
        }
}

/// Rule — Keep the exact claim except its lease expiry. Only confirmation can
/// consider a newer owner epoch, which still requires fresh durable readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_claim_scope_result(pinned, requested, purpose, result)))]
pub fn worker_claim_matches(
    pinned: ReceiverClaim<'_>,
    requested: ReceiverClaim<'_>,
    purpose: ReceiverClaimPurpose,
) -> bool {
    receiver_claim_context_matches(pinned, requested)
        && match purpose {
            ReceiverClaimPurpose::ProviderPlacement => pinned.epoch == requested.epoch,
            ReceiverClaimPurpose::ConfirmReceiver => pinned.epoch <= requested.epoch,
        }
        && (pinned.lease.renews(requested.lease) || requested.lease.renews(pinned.lease))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverRollbackPlan {
    Continue,
    ReadClock,
    FenceDeadline,
    CheckPredecessorIssuance,
}

/// Rule — Read time only for executing custody. A spent deadline takes
/// precedence over checking a prepared Create's predecessor issuance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_receiver_rollback_result(lease, now_ms, result)))]
pub fn receiver_rollback_plan(lease: &ActiveOpLease, now_ms: Option<i64>) -> ReceiverRollbackPlan {
    let lease = lease.observe();
    if !matches!(lease.phase, OpExecPhase::Executing) {
        return ReceiverRollbackPlan::Continue;
    }
    let Some(now_ms) = now_ms else {
        return ReceiverRollbackPlan::ReadClock;
    };
    if lease.deadline_ms <= now_ms {
        return ReceiverRollbackPlan::FenceDeadline;
    }
    if matches!(lease.kind, MajorOpKind::ClaimPreparedSandbox) && lease.fence > lease.origin {
        ReceiverRollbackPlan::CheckPredecessorIssuance
    } else {
        ReceiverRollbackPlan::Continue
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverGrantWindow {
    pub phase: OpExecPhase,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub server_now_ms: i64,
    pub placement_remaining_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverGrantStep {
    Prepare { refresh_below_ms: i64 },
    BeforeChallenge,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverGrantRefresh {
    RenewOperation,
    RefreshPlacement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverGrantPlan {
    Refuse,
    CheckAgain {
        refreshes: [Option<ReceiverGrantRefresh>; 2],
    },
    Challenge,
}

/// Rule — The executing deadline must leave a strict receiver window before refresh.
/// Refresh each short renewable grant in order, then require every applicable
/// committed window to exceed the receiver lease before challenging.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_receiver_grant_result(window, lease_floor_ms, step, result)))]
pub fn receiver_grant_plan(
    window: ReceiverGrantWindow,
    lease_floor_ms: i64,
    step: ReceiverGrantStep,
) -> ReceiverGrantPlan {
    let operation_ms = window.lease_until_ms as i128 - window.server_now_ms as i128;
    let hard_ms = match window.phase {
        OpExecPhase::Executing => window.deadline_at_ms as i128 - window.server_now_ms as i128,
        OpExecPhase::FencingRollback => i64::MAX as i128,
    };
    let hard_window_spent = lease_floor_ms == i64::MAX || hard_ms <= lease_floor_ms as i128;
    match step {
        ReceiverGrantStep::Prepare { refresh_below_ms } => {
            if hard_window_spent {
                return ReceiverGrantPlan::Refuse;
            }
            let operation =
                if refresh_below_ms > i64::MIN && operation_ms < refresh_below_ms as i128 {
                    Some(ReceiverGrantRefresh::RenewOperation)
                } else {
                    None
                };
            let placement = if window.placement_remaining_ms < refresh_below_ms {
                Some(ReceiverGrantRefresh::RefreshPlacement)
            } else {
                None
            };
            ReceiverGrantPlan::CheckAgain {
                refreshes: [operation, placement],
            }
        }
        ReceiverGrantStep::BeforeChallenge => {
            if operation_ms <= lease_floor_ms as i128
                || hard_window_spent
                || window.placement_remaining_ms <= lease_floor_ms
            {
                ReceiverGrantPlan::Refuse
            } else {
                ReceiverGrantPlan::Challenge
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerReclaim {
    Expired,
    Unclaimed,
    AfterTermination,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerLeaseAcquisition {
    Yield,
    ReleaseDisplaced,
    Reclaim { epoch: u64, source: WorkerReclaim },
    Renew,
    Keep,
    EpochExhausted,
}

/// Rule — Select the custody action at the sampled store time and placement.
/// Reacquisition by the same member keeps its epoch. A new member advances it
/// once, and a live assigned predecessor needs durable termination evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_lease_acquisition_result(lease, epoch, member, now_ms, placed, renew_below_ms, result)))]
pub fn worker_lease_acquisition(
    lease: &ActiveOpLease,
    epoch: u64,
    member: &str,
    now_ms: i64,
    placed: bool,
    renew_below_ms: i64,
) -> WorkerLeaseAcquisition {
    let lease = lease.observe();
    let same_member = lease.owner == member;
    let expired = lease.until_ms <= now_ms;
    if !placed {
        return if same_member && !expired {
            WorkerLeaseAcquisition::ReleaseDisplaced
        } else {
            WorkerLeaseAcquisition::Yield
        };
    }
    if !expired && same_member {
        let remaining_ms = lease.until_ms as i128 - now_ms as i128;
        return if remaining_ms < renew_below_ms as i128 {
            WorkerLeaseAcquisition::Renew
        } else {
            WorkerLeaseAcquisition::Keep
        };
    }
    let epoch = if same_member {
        epoch
    } else if let Some(next) = epoch.checked_add(1) {
        next
    } else {
        return WorkerLeaseAcquisition::EpochExhausted;
    };
    let source = if expired {
        WorkerReclaim::Expired
    } else if lease.owner == "unclaimed" {
        WorkerReclaim::Unclaimed
    } else {
        WorkerReclaim::AfterTermination
    };
    WorkerLeaseAcquisition::Reclaim { epoch, source }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverRenewal<T, E> {
    Validate(T),
    Refresh,
    Missing,
    Unavailable(E),
}

/// Rule — Validate a returned receiver or preserve its store error. Try a refresh only on the first missing result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_renewal_result(observed, retried, result)))]
pub fn receiver_renewal_plan<T, E>(
    observed: Result<Option<T>, E>,
    retried: bool,
) -> ReceiverRenewal<T, E> {
    match observed {
        Ok(Some(receiver)) => ReceiverRenewal::Validate(receiver),
        Ok(None) if !retried => ReceiverRenewal::Refresh,
        Ok(None) => ReceiverRenewal::Missing,
        Err(error) => ReceiverRenewal::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverPlacementRenewal<T> {
    Missing,
    Keep(T),
    Refresh,
}

/// Rule — A missing placement cannot renew. A short placement asks for a
/// refresh. A placement meeting the minimum carries its exact deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_placement_renewal_result(placement, min_remaining_ns, result)))]
pub fn receiver_placement_renewal<T>(
    placement: Option<(T, u128)>,
    min_remaining_ns: u128,
) -> ReceiverPlacementRenewal<T> {
    match placement {
        Some((_, remaining_ns)) if remaining_ns < min_remaining_ns => {
            ReceiverPlacementRenewal::Refresh
        }
        Some((until, _)) => ReceiverPlacementRenewal::Keep(until),
        None => ReceiverPlacementRenewal::Missing,
    }
}

/// Rule — A retry needs a later numbered lease expiry or a later placement deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_renewal_progress_result(previous, refreshed, placement_extension, result)))]
pub fn receiver_renewal_progress(previous: i64, refreshed: i64, placement_extension: u128) -> bool {
    refreshed > previous || placement_extension > 0
}

/// Rule — A live revive may use an allocation or the original runtime and home with a different boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_replacement_result(kind, phase, generation, source, replacement, result)))]
pub fn matches_revive_replacement(
    kind: MajorOpKind,
    phase: OpExecPhase,
    generation: u64,
    source: &QuiescenceTarget,
    replacement: ReceiverIdentity<'_>,
) -> bool {
    if !matches!(kind, MajorOpKind::ReviveSandbox)
        || !matches!(phase, OpExecPhase::Executing)
        || generation == 0
        || replacement.runtime.is_empty()
        || replacement.boot.is_empty()
        || replacement.home.is_empty()
    {
        return false;
    }
    match source {
        QuiescenceTarget::Allocation { .. } => true,
        QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } => {
            runtime_id.as_str() == replacement.runtime
                && boot_id.as_str() != replacement.boot
                && home_identity.as_str() == replacement.home
        }
        QuiescenceTarget::AgentSlot { .. } => false,
    }
}

/// Rule — A rotating image update keeps its home only for the admitted generation and an older numbered binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_home_result(kind, status, context_generation, target_generation, original_generation, result)))]
pub fn image_update_home_eligible(
    kind: MajorOpKind,
    status: SandboxStatus,
    context_generation: u64,
    target_generation: u64,
    original_generation: Option<u64>,
) -> bool {
    let Some(original) = original_generation else {
        return false;
    };
    matches!(kind, MajorOpKind::UpdateSandboxImage)
        && matches!(status, SandboxStatus::Rotating)
        && context_generation == target_generation
        && original > 0
        && original < target_generation
}

/// Rule — Execution uses the admitted generation. Rollback needs its representable successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_generation_result(phase, target_generation, result)))]
pub fn image_update_replacement_generation(
    phase: OpExecPhase,
    target_generation: u64,
) -> Option<u64> {
    match phase {
        OpExecPhase::Executing => Some(target_generation),
        OpExecPhase::FencingRollback => target_generation.checked_add(1),
    }
}

/// Rule — An image update replacement may read the Home identity only for the exact runtime and Sandbox IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_replacement_ids_result(expected, observed, result)))]
pub fn image_update_replacement_ids_match(
    expected: (&str, &str),
    observed: (&str, &str),
) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

/// Rule — An image update replacement must keep the observed Home, differ from the prior boot, and use the selected generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_replacement_receipt_result(home, prior_boot, boot, generation, result)))]
pub fn image_update_replacement_receipt_matches(
    home: (&str, &str),
    prior_boot: Option<&str>,
    boot: &str,
    generation: (u64, u64),
) -> bool {
    let previous_boot = match prior_boot {
        Some(previous) => previous == boot,
        None => false,
    };
    home.0 == home.1 && !previous_boot && generation.0 == generation.1
}

/// Rule — An image update grant names a nonzero original generation or the exact generation of its current leg.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_grant_generation_result(phase, target, observed, result)))]
pub fn image_update_grant_generation_matches(
    phase: OpExecPhase,
    target: u64,
    observed: u64,
) -> bool {
    observed != 0
        && (observed < target
            || image_update_replacement_generation(phase, target) == Some(observed))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HandoffFailure {
    ReceiverUnavailable(String),
    Ownership(OwnershipError),
}

/// Rule — Keep receiver unavailability for retry. A release error is retryable only when enabled and unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_retry_result(failure, contain_release_failures, result)))]
pub fn require_retryable(
    failure: HandoffFailure,
    contain_release_failures: bool,
) -> Result<OwnershipError, OwnershipError> {
    match failure {
        HandoffFailure::ReceiverUnavailable(detail) => Ok(OwnershipError::Unavailable(detail)),
        HandoffFailure::Ownership(error @ OwnershipError::Unavailable(_))
            if contain_release_failures =>
        {
            Ok(error)
        }
        HandoffFailure::Ownership(error) => Err(error),
    }
}

/// The receiver retry cursor advances by this amount per nonempty pass.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETRIES_PER_PASS: usize = 4;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReceiverRetryBatch {
    pub start: usize,
    pub count: usize,
}

/// Rule — Visit up to four distinct pending receivers from the rotating cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_retry_batch_result(cursor, pending, result)))]
pub fn receiver_retry_batch(cursor: usize, pending: usize) -> Option<ReceiverRetryBatch> {
    if pending == 0 {
        return None;
    }
    let count = if pending < RETRIES_PER_PASS {
        pending
    } else {
        RETRIES_PER_PASS
    };
    Some(ReceiverRetryBatch {
        start: cursor % pending,
        count,
    })
}

/// Rule — Retry while custody may still be held, finish when it was forgotten, and propagate every definitive read error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_custody_retry_result(observed, result)))]
pub fn receiver_custody_retry(
    observed: Result<bool, OwnershipError>,
) -> Result<bool, OwnershipError> {
    match observed {
        Ok(forgotten) => Ok(!forgotten),
        Err(OwnershipError::Unavailable(_)) => Ok(true),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementTimerAction {
    Preserve,
    Clear,
    Measure,
}

/// Rule — A stale authority preserves the timer. Current authority clears a negative observation or measures a positive one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_timer_action_result(current, observed, result)))]
pub fn retirement_timer_action(current: bool, observed: bool) -> RetirementTimerAction {
    if !current {
        RetirementTimerAction::Preserve
    } else if observed {
        RetirementTimerAction::Measure
    } else {
        RetirementTimerAction::Clear
    }
}

/// Rule — A continuously observed retirement intent becomes eligible after 60 full seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_grace_result(elapsed_seconds, result)))]
pub fn retirement_grace_elapsed(elapsed_seconds: u64) -> bool {
    elapsed_seconds >= 60
}

/// Rule — Cooperative handoff can release only the operation lease naming the displaced owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures displaced_lease_owner_result(lease_owner, displaced_owner, result)))]
pub fn displaced_lease_owned_by(lease_owner: &str, displaced_owner: &str) -> bool {
    lease_owner == displaced_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentReceiver {
    pub current: bool,
    pub work_blocked: bool,
}

/// Rule — A missing Agent waits for sustained absence. A present Agent needs current authority and no work blocker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooperative_retirement_result(missing_elapsed, present, result)))]
pub fn cooperative_retirement_eligible(
    missing_elapsed: bool,
    present: Option<PresentReceiver>,
) -> bool {
    match present {
        Some(receiver) => receiver.current && !receiver.work_blocked,
        None => missing_elapsed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DrainRevocation {
    Confirmed,
    Retry,
    Refused(OwnershipError),
}

/// Rule — A settled receiver may release custody. Unavailability permits one more attempt, and every other refusal retains its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_revocation_result(first, result)))]
pub fn drain_revocation(first: Result<(), OwnershipError>) -> DrainRevocation {
    match first {
        Ok(()) => DrainRevocation::Confirmed,
        Err(OwnershipError::Unavailable(_)) => DrainRevocation::Retry,
        Err(error) => DrainRevocation::Refused(error),
    }
}

/// Rule — Attribute a failed drain handoff to release only after all receiver revocations settle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_failure_phase_result(receivers_settled, result)))]
pub fn drain_failure_phase(receivers_settled: bool) -> &'static str {
    if receivers_settled {
        "durable_release"
    } else {
        "receiver_revocation"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainCause {
    PreStop,
    Shutdown,
    OwnershipFailure,
    HttpFailure,
    StartupStalled,
}

impl DrainCause {
    /// Rule — Each drain cause keeps its existing telemetry label.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_label_result(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::PreStop => "prestop",
            Self::Shutdown => "shutdown",
            Self::OwnershipFailure => "ownership_failure",
            Self::HttpFailure => "http_failure",
            Self::StartupStalled => "startup_stalled",
        }
    }
}

/// Rule — Publish the proposed completion only while no earlier outcome is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_publish_result(retained, proposed, result)))]
pub fn drain_outcome_to_publish<T>(retained: &Option<T>, proposed: T) -> Option<T> {
    if retained.is_some() {
        return None;
    }
    Some(proposed)
}
