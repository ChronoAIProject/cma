//! Pure decisions for numbered Agent startup.

use super::{
    Confirmed, OperationContext, OperationResource, Outcome, PhaseBError, QuiescenceTarget,
    RollbackCause,
};
use crate::{
    ownership::OwnerIdentity,
    receiver::{ReceiverClaim, ReceiverQuiescence},
    routing::running_placement_holds,
};
use cma_runtime_wire::{
    agent::RuntimeOptions,
    fenced::{FencedReceipt, ReplyEvidence, RequestIdentity},
    wire::v4::{
        open_completion_evidence, OpenAgentCompleteReplyEvidence, OpenAgentCompleteResponse,
        OpenAgentSignInNotice, PreparedAgentResources, ReadOpenAgentNoticePayload,
        ReadOpenAgentNoticeReceipt,
    },
};
use cma_sandbox_domain::{
    agent_startup_ready::AgentStartupReady,
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    placement::WorkScope,
    profiles::sandbox::ModelAccess,
    status::{AgentStatus, WorkspaceStatus},
};
use cma_types::{AgentId, SandboxId};

pub use super::startup_rollback_rules::{
    startup_checkout_lease_allowed, startup_checkout_refusal_matches,
    startup_worktree_rollback_matches,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_rules_spec.rs");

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
    matches!(
        status,
        Some(WorkspaceStatus::Ready | WorkspaceStatus::Removing)
    )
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
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's byte-slice length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_conversation_id_result(value, result)))]
pub fn valid_open_conversation_id(value: &str) -> bool {
    let bytes = value.as_bytes().len();
    if bytes == 0 || bytes > 512 {
        return false;
    }
    let mut chars = value.chars();
    let trimmed = match chars.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace()
        }
    };
    trimmed
        && !value.chars().any(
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

/// The Open key, Agent slot, Worktree target and base checked before pinning.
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

/// The two durable identifiers in an Agent placement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AcquisitionPlacement<'a> {
    pub agent: &'a AgentId,
    pub sandbox: &'a SandboxId,
}

/// Rule — A requested scoped acquisition reuses only a captured placement for both the same Agent and the same Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_placement_result(requested, captured, result)))]
pub fn acquisition_placement_matches(
    requested: AcquisitionPlacement<'_>,
    captured: Option<AcquisitionPlacement<'_>>,
) -> bool {
    match captured {
        Some(captured) => {
            requested.agent.as_str() == captured.agent.as_str()
                && requested.sandbox.as_str() == captured.sandbox.as_str()
        }
        None => false,
    }
}

/// Rule — Acquired Agent custody must bind the discovered Agent and Sandbox to the scoped member and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures acquired_agent_custody_result(requested, captured, owner, scope, accepted)))]
pub fn acquired_agent_custody_matches(
    requested: AcquisitionPlacement<'_>,
    captured: Option<AcquisitionPlacement<'_>>,
    owner: OwnerIdentity<'_>,
    scope: &WorkScope<'_>,
) -> bool {
    acquisition_placement_matches(requested, captured)
        && owner.agent_id == requested.agent.as_str()
        && owner.instance_id == scope.member_instance_id
        && owner.protocol == scope.protocol
}

/// Rule — The current scope must assign the Agent's canonical shard to its owner under the same protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures running_agent_custody_result(scope, owner, recorded_shard, canonical_shard, accepted)))]
pub fn running_agent_custody_matches(
    scope: &WorkScope<'_>,
    owner: OwnerIdentity<'_>,
    recorded_shard: u16,
    canonical_shard: u16,
) -> bool {
    scope.protocol == owner.protocol
        && running_placement_holds(scope, owner.instance_id, recorded_shard, canonical_shard)
}

/// Rule — A driver refuses custody only for a stale fence or superseded scope.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures outcome_custody_refusal(outcome, refused)))]
pub fn outcome_refuses_custody(outcome: Outcome) -> bool {
    match outcome {
        Outcome::StaleFence | Outcome::Superseded => true,
        Outcome::Published
        | Outcome::RolledBack
        | Outcome::RetryScheduled
        | Outcome::AwaitingQuiescence => false,
    }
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
    let QuiescenceTarget::AgentSlot {
        slot,
        authority_fence,
        ..
    } = target
    else {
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
// formal: core — Wire borrows the schema conversation text and exact reply fields for startup_open_ready. | fenced_timeout::start_agent_rules::startup_open_ready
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

/// Rule — A retained checkout refusal exposes its detail immediately after the exact Open refusal prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_detail_result(rejected, result)))]
pub fn startup_checkout_detail_offset(rejected: &[u8]) -> Option<usize> {
    let prefix: &[u8] = b"agent_worktree_checkout_retained: ";
    if rejected.len() < prefix.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len() <= rejected.len(),
            prefix@ == b"agent_worktree_checkout_retained: "@,
            forall |i: int| 0 <= i < index ==> #[trigger] rejected@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if rejected[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(rejected@[index as int] != prefix@[index as int]);
            }
            return None;
        }
        index += 1;
    }
    Some(prefix.len())
}

/// An Open failure and any original evidence carried by the failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum StartupOpenFailure<Delay, Wake, Skill, Worktree, Write> {
    Effect(PhaseBError<Delay, Wake>),
    StartupHold,
    Worktree(Worktree),
    Skill(Skill),
    Write(Write),
    StaleFence,
    Superseded,
}

/// The payload to replay or the skill material available for a new payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenPayload<Payload, Skills> {
    Replay(Payload),
    Build(Option<Skills>),
}

/// Rule — Replay the exact pinned Open payload if present. Otherwise build from the retained skill material or resolve it when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_payload_result(pinned_payload, retained_skills, result)))]
pub fn startup_open_payload<Payload, Skills>(
    pinned_payload: Option<Payload>,
    retained_skills: Option<Skills>,
) -> StartupOpenPayload<Payload, Skills> {
    match pinned_payload {
        Some(payload) => StartupOpenPayload::Replay(payload),
        None => StartupOpenPayload::Build(retained_skills),
    }
}

/// Use the direct reply or start inspection with the selected notice policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenContinuation<Reply> {
    UseDirect(Reply),
    Inspect { poll_notice: bool },
}

/// Rule — Keep the exact direct reply if present. Otherwise inspect, polling for sign-in only on the notice route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_continuation_result(route, direct_reply, result)))]
pub fn startup_open_continuation<Reply>(
    route: StartupOpenRoute,
    direct_reply: Option<Reply>,
) -> StartupOpenContinuation<Reply> {
    match direct_reply {
        Some(reply) => StartupOpenContinuation::UseDirect(reply),
        None => StartupOpenContinuation::Inspect {
            poll_notice: matches!(route, StartupOpenRoute::InspectWithNotice),
        },
    }
}

/// Keep the first Open reply until the hydration route has settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenHydration<Reply> {
    Retry(Reply),
    Return(Reply),
}

/// Rule — Retry direct Open only after successful hydration. Preserve the original Open reply on either route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_after_hydration_result(first_reply, hydrated, result)))]
pub fn startup_open_after_hydration<Reply, Error>(
    first_reply: Reply,
    hydrated: Result<(), Error>,
) -> StartupOpenHydration<Reply> {
    match hydrated {
        Ok(()) => StartupOpenHydration::Retry(first_reply),
        Err(_) => StartupOpenHydration::Return(first_reply),
    }
}

/// The result and any observation to apply before returning it to the driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write> {
    Return(Result<Ready, PhaseBError<Delay, Wake>>),
    RecordHold,
    RecordWorktree(Worktree, PhaseBError<Delay, Wake>),
    RecordSkill(Skill, PhaseBError<Delay, Wake>),
    Stop(Result<Outcome, Write>, PhaseBError<Delay, Wake>),
}

/// Rule — Pass on the original Open receipt or timed error. Skill and Worktree failures record their evidence before fatal rollback. A hold schedules its own retry. Custody and write refusals stop with their exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_open_action_result(observed, action)))]
pub fn startup_open_action<Ready, Delay, Wake, Skill, Worktree, Write>(
    observed: Result<Ready, StartupOpenFailure<Delay, Wake, Skill, Worktree, Write>>,
) -> StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write> {
    match observed {
        Ok(ready) => StartupOpenAction::Return(Ok(ready)),
        Err(StartupOpenFailure::Effect(error)) => StartupOpenAction::Return(Err(error)),
        Err(StartupOpenFailure::StartupHold) => StartupOpenAction::RecordHold,
        Err(StartupOpenFailure::Worktree(evidence)) => {
            StartupOpenAction::RecordWorktree(evidence, PhaseBError::Fatal)
        }
        Err(StartupOpenFailure::Skill(evidence)) => {
            StartupOpenAction::RecordSkill(evidence, PhaseBError::Fatal)
        }
        Err(StartupOpenFailure::Write(error)) => {
            StartupOpenAction::Stop(Err(error), PhaseBError::CustodyLost)
        }
        Err(StartupOpenFailure::StaleFence) => {
            StartupOpenAction::Stop(Ok(Outcome::StaleFence), PhaseBError::CustodyLost)
        }
        Err(StartupOpenFailure::Superseded) => {
            StartupOpenAction::Stop(Ok(Outcome::Superseded), PhaseBError::CustodyLost)
        }
    }
}

/// Result of the guarded Ready writer. Both stores report the same dispositions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStartupPublication {
    Committed,
    Replayed,
    KnownAborted,
    Unresolved,
    StaleFence,
    Superseded,
}

/// Receiver effects and caller outcome selected by a Ready publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupReadyAction {
    ActivateAndNotify,
    ActivateReplay,
    StaleFence,
    Superseded,
    KnownAborted,
    Unresolved,
}

// Rule — First commit activates the receiver and notifies. Replay only activates it. The four refusals preserve their exact outcome without activating or notifying.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_ready_action_result(written, action)))]
pub fn startup_ready_action(written: AgentStartupPublication) -> StartupReadyAction {
    match written {
        AgentStartupPublication::Committed => StartupReadyAction::ActivateAndNotify,
        AgentStartupPublication::Replayed => StartupReadyAction::ActivateReplay,
        AgentStartupPublication::StaleFence => StartupReadyAction::StaleFence,
        AgentStartupPublication::Superseded => StartupReadyAction::Superseded,
        AgentStartupPublication::KnownAborted => StartupReadyAction::KnownAborted,
        AgentStartupPublication::Unresolved => StartupReadyAction::Unresolved,
    }
}

/// The write selected after a retryable StartAgent attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRetryAction {
    HoldAt(i64),
    ScheduleAt(i64),
    PastDeadline,
}

// Rule — A recorded hold keeps its exact wake time. Otherwise the ordinary wake may equal the hard deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_retry_action_result(hold, ready_at, deadline, action)))]
pub fn startup_retry_action(hold: Option<i64>, ready_at: i64, deadline: i64) -> StartupRetryAction {
    if let Some(wake_at) = hold {
        return StartupRetryAction::HoldAt(wake_at);
    }
    if ready_at <= deadline {
        StartupRetryAction::ScheduleAt(ready_at)
    } else {
        StartupRetryAction::PastDeadline
    }
}

/// Which clock window may admit a fresh rollback marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupRollbackClock {
    ExecutionExpired,
    Executing,
}

/// The admission of a new rollback marker after no retained cause was found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRollbackAction {
    Superseded,
    Conflict,
    Write {
        cause: RollbackCause,
        clock: StartupRollbackClock,
    },
}

// Rule — A new StartAgent marker either records Deadline with the expired-window predicate or EffectRefused with the execution-window predicate. Missing cause returns Superseded and creation credential expiry conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_rollback_action_result(requested, action)))]
pub fn startup_rollback_action(requested: Option<RollbackCause>) -> StartupRollbackAction {
    match requested {
        None => StartupRollbackAction::Superseded,
        Some(RollbackCause::CreateCredentialExpiry) => StartupRollbackAction::Conflict,
        Some(cause @ RollbackCause::Deadline) => StartupRollbackAction::Write {
            cause,
            clock: StartupRollbackClock::ExecutionExpired,
        },
        Some(cause @ RollbackCause::EffectRefused) => StartupRollbackAction::Write {
            cause,
            clock: StartupRollbackClock::Executing,
        },
    }
}

/// Optional evidence saved with an effect refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRollbackEvidence<Worktree, Skill> {
    Worktree(Worktree),
    Skill(Skill),
    None,
}

// Rule — Effect refusal retains the original Worktree evidence first, or the original skill evidence when the Worktree did not refuse. A deadline carries neither.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures startup_rollback_evidence_result(cause, worktree, skill, selected)))]
pub fn startup_rollback_evidence<Worktree, Skill>(
    cause: RollbackCause,
    worktree: Option<Worktree>,
    skill: Option<Skill>,
) -> StartupRollbackEvidence<Worktree, Skill> {
    if !matches!(cause, RollbackCause::EffectRefused) {
        return StartupRollbackEvidence::None;
    }
    match (worktree, skill) {
        (Some(evidence), _) => StartupRollbackEvidence::Worktree(evidence),
        (None, Some(evidence)) => StartupRollbackEvidence::Skill(evidence),
        (None, None) => StartupRollbackEvidence::None,
    }
}

/// The store outcome and exact evidence for an unanswered commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupWrite<T, Witness> {
    Commit { value: T, witness: Witness },
    Abort(Confirmed<T>),
}

// Rule — Only an applied write attempts commit and carries a new witness. Replay confirms its original value without attempting another commit. Both custody refusals abort with their exact variant.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures startup_write_result(observed, value, witness, plan)))]
pub fn startup_write<T, Witness>(
    observed: Confirmed<()>,
    value: T,
    witness: Witness,
) -> StartupWrite<T, Witness> {
    match observed {
        Confirmed::Applied(()) => StartupWrite::Commit { value, witness },
        Confirmed::Replayed(()) => StartupWrite::Abort(Confirmed::Replayed(value)),
        Confirmed::StaleFence => StartupWrite::Abort(Confirmed::StaleFence),
        Confirmed::Superseded => StartupWrite::Abort(Confirmed::Superseded),
    }
}

/// Observation returned by a bounded startup transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupTransaction<T, Error> {
    Settled(T),
    Unknown(T, Error),
    Exhausted(Error),
    Deadline,
}

/// An answered transaction, or the exact recovery step after a lost reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupWriteSettlement<Value, Witness, Error> {
    Settled(Confirmed<Value>),
    Readback(Witness),
    DriverError(Error),
    Deadline,
}

// Rule — Only an unknown commit with its own exact witness can request readback. A settled write preserves its confirmation, and a deadline remains distinct from a driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_write_settlement_result(attempt, result)))]
pub fn startup_write_settlement<Value, Witness, Error>(
    attempt: StartupTransaction<(Confirmed<Value>, Option<Witness>), Error>,
) -> StartupWriteSettlement<Value, Witness, Error> {
    match attempt {
        StartupTransaction::Settled((confirmation, _)) => {
            StartupWriteSettlement::Settled(confirmation)
        }
        StartupTransaction::Unknown((_, Some(witness)), _) => {
            StartupWriteSettlement::Readback(witness)
        }
        StartupTransaction::Unknown((_, None), error) | StartupTransaction::Exhausted(error) => {
            StartupWriteSettlement::DriverError(error)
        }
        StartupTransaction::Deadline => StartupWriteSettlement::Deadline,
    }
}

/// The result of reading the rollback proof after the Purge attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupPurgeCompletion<Proof> {
    Awaiting,
    Confirmed(Proof),
    Stop(Outcome),
}

// Rule — Only a confirmed Purge or checkout refusal supplies finality. A missing reply stays pending, and a custody refusal records its distinct stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_purge_completion_result(observed, result)))]
pub fn startup_purge_completion<Proof>(
    observed: Option<Confirmed<Proof>>,
) -> StartupPurgeCompletion<Proof> {
    match observed {
        None => StartupPurgeCompletion::Awaiting,
        Some(Confirmed::Applied(proof) | Confirmed::Replayed(proof)) => {
            StartupPurgeCompletion::Confirmed(proof)
        }
        Some(Confirmed::StaleFence) => StartupPurgeCompletion::Stop(Outcome::StaleFence),
        Some(Confirmed::Superseded) => StartupPurgeCompletion::Stop(Outcome::Superseded),
    }
}

/// Classify the current scoped watch's absolute end against the sampled clock.
// Rule — An effect can run only in current scope, before a stop is recorded, with a live watch strictly before expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures startup_effect_scope_result(scope_current, stopped, watch, allowed)))]
pub fn startup_effect_scope<Stop>(
    scope_current: bool,
    stopped: Option<&Stop>,
    watch: Option<(i64, i64)>,
) -> bool {
    scope_current && stopped.is_none() && matches!(watch, Some((now, until)) if now < until)
}

// Rule — The discovered Agent must name the exact slot, Sandbox, member and owner epoch with a nonempty owner and Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_claim_candidate_result(context, agent, sandbox, member, owner_epoch, owner, worktree, matches)))]
pub fn startup_claim_candidate(
    context: &OperationContext,
    agent: &str,
    sandbox: &SandboxId,
    member: &str,
    owner_epoch: u64,
    owner: &str,
    worktree: &str,
) -> bool {
    matches!(&context.resource, OperationResource::Agent(id) if id.as_str() == agent)
        && context.sandbox_id.as_str() == sandbox.as_str()
        && context.lease.observe().owner == member
        && context.owner_epoch == owner_epoch
        && !owner.is_empty()
        && !worktree.is_empty()
        && matches!(&context.quiescence_target, QuiescenceTarget::AgentSlot { slot, .. } if slot.as_str() == agent)
}

// Rule — Once rollback has a watch, only that watch can authorize a startup effect.
#[cfg_attr(verus_keep_ghost, verus_spec(watch => ensures startup_effect_watch_result(executing, rollback, watch)))]
pub fn startup_effect_watch<'a, Watch>(
    executing: &'a Watch,
    rollback: Option<&'a Watch>,
) -> &'a Watch {
    rollback.unwrap_or(executing)
}

/// Claim fields that must agree with a Ready receipt before a guarded write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupReadyClaim<'a> {
    pub agent_id: &'a str,
    pub open_key: &'a str,
    pub write_fence: u64,
    pub prior_generation: Option<u64>,
    pub worktree_path: &'a str,
    pub worktree_branch: &'a str,
    pub workspace_commit: Option<&'a str>,
}

/// The MongoDB writer also binds its claimed lease phase and any pinned Worktree base.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupReadyStore<'a> {
    Memory,
    Mongo {
        kind: MajorOpKind,
        phase: OpExecPhase,
        worktree_base: &'a str,
    },
}

// Rule — A Ready receipt keeps the claimed Agent, Open key and write fence, advances the conversation generation once, and names its exact published Worktree. MongoDB also checks the executing StartAgent lease and any pinned base.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures startup_ready_receipt_result(claim, store, receipt, ready)))]
pub fn startup_ready_receipt_matches(
    claim: &StartupReadyClaim<'_>,
    store: StartupReadyStore<'_>,
    receipt: &AgentStartupReady,
) -> bool {
    let store_matches = match store {
        StartupReadyStore::Memory => true,
        StartupReadyStore::Mongo {
            kind,
            phase,
            worktree_base,
        } => {
            matches!(kind, MajorOpKind::StartAgent)
                && matches!(phase, OpExecPhase::Executing)
                && (worktree_base.is_empty()
                    || worktree_base == receipt.worktree_base_commit.as_str())
        }
    };
    store_matches
        && receipt.agent_id.as_str() == claim.agent_id
        && receipt.effect_key.as_str() == claim.open_key
        && receipt.authority_fence == claim.write_fence
        && cma_runtime_wire::runtime_ledger_maintenance::valid_sha256(&receipt.open_request_sha256)
        && startup_conversation_generation(claim.prior_generation)
            == Some(receipt.runtime_generation)
        && valid_open_conversation_id(&receipt.conversation_id)
        && receipt.worktree_path.as_str() == claim.worktree_path
        && receipt.worktree_branch.as_str() == claim.worktree_branch
        && matches!(claim.workspace_commit, Some(commit) if commit == receipt.worktree_base_commit.as_str())
}

/// Authority and effects observed so far while publishing the verified Ready receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupReadyEffects<'a, Receiver, Started> {
    pub before_staging: bool,
    pub staged: Option<Option<&'a Receiver>>,
    pub after_staging: Option<bool>,
    pub publication: Option<(AgentStartupPublication, &'a Started)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupReadyEffect<'a, Receiver, Started> {
    StageReceiver,
    CheckCustody,
    PublishReady,
    Commit(Option<&'a Receiver>, &'a Started),
    Finish(StartupReadyAction, Option<&'a Receiver>),
}

// Rule — An Agent stages its optional receiver under custody, checks custody again, then publishes Ready. Only the committed or replayed result can activate the staged receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_effect_result(facts, step)))]
pub fn startup_ready_effect<'a, Receiver, Started>(
    facts: &StartupReadyEffects<'a, Receiver, Started>,
) -> StartupReadyEffect<'a, Receiver, Started> {
    if !facts.before_staging {
        return StartupReadyEffect::Finish(StartupReadyAction::Superseded, None);
    }
    let Some(staged) = facts.staged else {
        return StartupReadyEffect::StageReceiver;
    };
    match facts.after_staging {
        None => return StartupReadyEffect::CheckCustody,
        Some(false) => return StartupReadyEffect::Finish(StartupReadyAction::Superseded, None),
        Some(true) => {}
    }
    let Some((written, started)) = facts.publication else {
        return StartupReadyEffect::PublishReady;
    };
    let action = startup_ready_action(written);
    match action {
        StartupReadyAction::ActivateAndNotify => StartupReadyEffect::Commit(staged, started),
        StartupReadyAction::ActivateReplay => StartupReadyEffect::Finish(action, staged),
        _ => StartupReadyEffect::Finish(action, None),
    }
}

/// A stored cause observed under the rollback fence and the scope sampled after decoding it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredStartupRollback {
    pub cause: RollbackCause,
    pub scope_current: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRollbackMarker {
    Existing(RollbackCause),
    Fresh {
        cause: RollbackCause,
        clock: StartupRollbackClock,
    },
    Superseded,
    Conflict,
}

// Rule — A decoded stored rollback cause has priority over any fresh request, and it can be returned only while the scope still holds.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures startup_rollback_marker_result(stored, requested, marker)))]
pub fn startup_rollback_marker(
    stored: Option<StoredStartupRollback>,
    requested: Option<RollbackCause>,
) -> StartupRollbackMarker {
    if let Some(stored) = stored {
        return if stored.scope_current {
            StartupRollbackMarker::Existing(stored.cause)
        } else {
            StartupRollbackMarker::Superseded
        };
    }
    match startup_rollback_action(requested) {
        StartupRollbackAction::Write { cause, clock } => {
            StartupRollbackMarker::Fresh { cause, clock }
        }
        StartupRollbackAction::Conflict => StartupRollbackMarker::Conflict,
        StartupRollbackAction::Superseded => StartupRollbackMarker::Superseded,
    }
}


/// Rule — Only the live scope for the exact Agent, operation, fence and receiver epoch may enter the Store fence check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_store_context_result(scope_current, resource, observed, epoch, agent, claim, claim_epoch, result)))]
pub fn startup_store_context_matches(
    scope_current: bool,
    resource: &str,
    observed: &LeaseObservation<'_>,
    epoch: u64,
    agent: &str,
    claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>,
) -> bool {
    scope_current
        && resource == agent
        && observed.fence == claim.fence
        && observed.id == claim.id
        && claim_epoch == Some(epoch)
}

/// Rule — A live receiver token for the claimed Agent, member and epoch may enter the guarded owner write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_store_owner_result(current, owner, agent, claim, claim_epoch, result)))]
pub fn startup_store_owner_matches(
    current: bool,
    owner: OwnerIdentity<'_>,
    agent: &str,
    claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>,
) -> bool {
    current
        && startup_receiver_owner_matches(owner, agent, claim_epoch)
        && owner.instance_id == claim.owner
}

/// Ownership write and subsequent currentness sampled by the original receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupOwnerWrite<E> {
    Written { authority_current: bool },
    Conflict,
    Failed(E),
}

/// Rule — Only a successful ownership write with current authority applies. Conflict supersedes and every other error survives unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_owner_write_confirmation_result(observed, result)))]
pub fn startup_owner_write_confirmation<E>(
    observed: StartupOwnerWrite<E>,
) -> Result<Confirmed<()>, E> {
    match observed {
        StartupOwnerWrite::Written {
            authority_current: true,
        } => Ok(Confirmed::Applied(())),
        StartupOwnerWrite::Written {
            authority_current: false,
        }
        | StartupOwnerWrite::Conflict => Ok(Confirmed::Superseded),
        StartupOwnerWrite::Failed(error) => Err(error),
    }
}

/// The optional candidate restriction when the memory Store is claiming a due Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupCandidate<'a> {
    pub sandbox: &'a str,
    pub retry_revision: Option<u64>,
}

/// The stored Agent and journal fields that determine memory startup eligibility.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupDue<'a, Stop> {
    pub sandbox: &'a str,
    pub revision: u64,
    pub status: AgentStatus,
    pub stop: Option<&'a Stop>,
    pub ready_at: &'a str,
    pub lease_until_ms: Option<i64>,
}

// Rule — A memory startup may claim only the selected Agent in its original Sandbox and retry revision, while Starting without a stop, at or after both ready time and lease expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures memory_startup_due_result(candidate, row, now, now_ms, due)))]
pub fn memory_startup_due<Stop>(
    candidate: Option<&MemoryStartupCandidate<'_>>,
    row: MemoryStartupDue<'_, Stop>,
    now: &str,
    now_ms: i64,
) -> bool {
    if let Some(candidate) = candidate {
        if candidate.sandbox != row.sandbox
            || matches!(candidate.retry_revision, Some(expected) if expected != row.revision)
        {
            return false;
        }
    }
    matches!(row.status, AgentStatus::Starting)
        && row.stop.is_none()
        && !crate::writer::numbered_expiry_first(row.ready_at.as_bytes(), now.as_bytes())
        && matches!(row.lease_until_ms, Some(until) if until <= now_ms)
}

/// The lease operation allowed by the memory journal and its receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStartupLease<'a> {
    Refuse,
    Assign {
        previous: &'a ActiveOpLease,
        retained_deadline: Option<i64>,
    },
    Reacquire(&'a ActiveOpLease),
    TakeOver(&'a ActiveOpLease),
}

// Rule — A memory claim refuses a missing lease or a newer receiver, otherwise assigns the unclaimed lease, reacquires its own expired lease, or takes over the foreign lease. Initial assignment keeps the original deadline only for an already pinned Worktree base.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures memory_startup_lease_result(stored, recorded_epoch, requested_epoch, member, unclaimed, worktree_base, action)))]
pub fn memory_startup_lease<'a>(
    stored: Option<&'a ActiveOpLease>,
    recorded_epoch: Option<u64>,
    requested_epoch: Option<u64>,
    member: &str,
    unclaimed: &str,
    worktree_base: &str,
) -> MemoryStartupLease<'a> {
    if let Some(recorded_epoch) = recorded_epoch {
        if !matches!(requested_epoch, Some(requested) if recorded_epoch <= requested) {
            return MemoryStartupLease::Refuse;
        }
    }
    let Some(lease) = stored else {
        return MemoryStartupLease::Refuse;
    };
    let observed = lease.observe();
    if observed.owner == unclaimed {
        let retained_deadline = if worktree_base.is_empty() {
            None
        } else {
            Some(observed.deadline_ms)
        };
        MemoryStartupLease::Assign {
            previous: lease,
            retained_deadline,
        }
    } else if observed.owner == member {
        MemoryStartupLease::Reacquire(lease)
    } else {
        MemoryStartupLease::TakeOver(lease)
    }
}

/// The Worktree write, if its resolved checkout must be materialized by the claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStartupCheckout<'a> {
    Retained,
    Materialize { base: &'a str, revision: u64 },
    Exhausted,
}

// Rule — Leave a pinned Worktree untouched. Materializing an unpinned checkout uses the exact resolved Workspace commit and advances the Worktree revision before any journal write.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures memory_startup_checkout_result(worktree_base, revision, resolved_commit, action)))]
pub fn memory_startup_checkout<'a>(
    worktree_base: &str,
    revision: u64,
    resolved_commit: &'a str,
) -> MemoryStartupCheckout<'a> {
    if !worktree_base.is_empty() {
        return MemoryStartupCheckout::Retained;
    }
    match revision.checked_add(1) {
        Some(revision) => MemoryStartupCheckout::Materialize {
            base: resolved_commit,
            revision,
        },
        None => MemoryStartupCheckout::Exhausted,
    }
}

/// The lease disposition before constructing or reusing the Open request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupOpenLease {
    Dormant,
    InvalidOrigin,
    Executing(u64),
}

// Rule — A nonexecuting startup has no Open material. An executing startup carries its original nonzero fence, which cannot exceed the current writer fence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_open_lease_result(lease, action)))]
pub fn startup_open_lease(lease: &LeaseObservation<'_>) -> StartupOpenLease {
    if !matches!(lease.phase, OpExecPhase::Executing) {
        StartupOpenLease::Dormant
    } else if lease.origin == 0 || lease.origin > lease.fence {
        StartupOpenLease::InvalidOrigin
    } else {
        StartupOpenLease::Executing(lease.origin)
    }
}

/// Current Agent coordinates used to confirm a published Ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupPublishedAgent<'a> {
    pub status: AgentStatus,
    pub created_at: &'a str,
    pub owner: &'a str,
    pub worktree: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

/// Identity from the original claim and verified Ready receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupPublishedIdentity<'a> {
    pub created_at: &'a str,
    pub owner: &'a str,
    pub worktree: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
}

// Rule — A Ready replay must find the original published Agent, still in a published state, with the exact conversation and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures startup_published_identity_result(observed, expected, exact)))]
pub fn startup_published_identity_matches(
    observed: Option<StartupPublishedAgent<'_>>,
    expected: StartupPublishedIdentity<'_>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    matches!(
        observed.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && observed.created_at == expected.created_at
        && observed.owner == expected.owner
        && observed.worktree == expected.worktree
        && matches!(observed.conversation, Some(actual) if actual == expected.conversation)
        && observed.generation == Some(expected.generation)
}

// Rule — A memory Ready witness selects a log entry only at its positive one-based sequence within the actual log.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures memory_ready_log_index_result(sequence, len, index)))]
pub fn memory_ready_log_index(sequence: u64, len: usize) -> Option<usize> {
    if sequence == 0 || sequence as u128 > len as u128 {
        None
    } else {
        Some((sequence - 1) as usize)
    }
}
