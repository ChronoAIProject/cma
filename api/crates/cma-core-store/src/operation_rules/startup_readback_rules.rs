//! Select the remaining evidence required for replaying a Startup Ready receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReadbackStep<'a, Command> {
    ReadReceipt,
    ReadParents,
    ReadPublication,
    ReadWorktree,
    ReadFirstCommand,
    CheckRelease(&'a Command),
    ReadEvent,
    PrepareLogRead,
    ReadSegmentedLog,
    ReadLegacyFirst,
    ReadLegacySecond,
    Replayed,
    Superseded,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReceiptRead {
    Absent,
    ForeignClaim,
    ExactClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyLogRead {
    Legacy,
    Exact,
    Different,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReadFence {
    Current,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReconcileStep<'a, Row> {
    CheckFence,
    ReadRow,
    ReadReceipt(&'a Row),
    StaleFence,
    Superseded,
    Unresolved,
}

// Rule — Reconciliation reads the receipt only after the current fence and the exact Agent row are present.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_reconcile_rule(fence, row, step)))]
pub fn startup_ready_reconcile_step<Row>(
    fence: Option<ReadyReadFence>,
    row: Option<Option<&Row>>,
) -> ReadyReconcileStep<'_, Row> {
    match fence {
        None => ReadyReconcileStep::CheckFence,
        Some(ReadyReadFence::Stale) => ReadyReconcileStep::StaleFence,
        Some(ReadyReadFence::Superseded) => ReadyReconcileStep::Superseded,
        Some(ReadyReadFence::Current) => match row {
            None => ReadyReconcileStep::ReadRow,
            Some(None) => ReadyReconcileStep::Unresolved,
            Some(Some(row)) => ReadyReconcileStep::ReadReceipt(row),
        },
    }
}

/// Keep a missing receipt field distinct from a present value of the wrong type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyLogHead {
    Missing,
    Invalid,
    Recorded(i64),
}

// Rule — Legacy receipts name the claim head by omission. A new receipt must name both the exact claim head and a source head at least as high.
#[cfg_attr(verus_keep_ghost, verus_spec(head => ensures startup_ready_log_head_rule(claim, recorded_claim, source, head)))]
pub fn startup_ready_log_head(
    claim: u64,
    recorded_claim: ReadyLogHead,
    source: ReadyLogHead,
) -> Option<u64> {
    match (recorded_claim, source) {
        (ReadyLogHead::Missing, ReadyLogHead::Missing) => Some(claim),
        (ReadyLogHead::Recorded(recorded), ReadyLogHead::Recorded(source))
            if recorded >= 0 && recorded as u64 == claim && source >= recorded =>
        {
            Some(source as u64)
        }
        _ => None,
    }
}

/// Each optional observation is missing until its existing reader completes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReadback<'a, Command> {
    pub receipt: Option<ReadyReceiptRead>,
    pub parents: Option<bool>,
    pub publication: Option<bool>,
    pub worktree: Option<bool>,
    pub first_command: Option<bool>,
    pub expected_command: Option<&'a Command>,
    pub release: Option<bool>,
    pub event: Option<bool>,
    pub log_authority: Option<bool>,
    pub segmented_log: Option<ReadyLogRead>,
    pub legacy_first: Option<bool>,
    pub legacy_second: Option<bool>,
}

// Rule — A foreign claim supersedes. A missing receipt or any failed evidence leaves publication unresolved. Replay requires the exact parent and Worktree, held command and release, single event and both log entries, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_readback_rule(facts, step)))]
pub fn startup_ready_readback_step<'a, Command>(
    facts: &ReadyReadback<'a, Command>,
) -> ReadyReadbackStep<'a, Command> {
    match facts.receipt {
        None => return ReadyReadbackStep::ReadReceipt,
        Some(ReadyReceiptRead::Absent) => return ReadyReadbackStep::Unresolved,
        Some(ReadyReceiptRead::ForeignClaim) => return ReadyReadbackStep::Superseded,
        Some(ReadyReceiptRead::ExactClaim) => {}
    }
    match facts.parents {
        None => return ReadyReadbackStep::ReadParents,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.publication {
        None => return ReadyReadbackStep::ReadPublication,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.worktree {
        None => return ReadyReadbackStep::ReadWorktree,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.first_command {
        None => return ReadyReadbackStep::ReadFirstCommand,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    if let Some(command) = facts.expected_command {
        match facts.release {
            None => return ReadyReadbackStep::CheckRelease(command),
            Some(false) => return ReadyReadbackStep::Unresolved,
            Some(true) => {}
        }
    }
    match facts.event {
        None => return ReadyReadbackStep::ReadEvent,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.log_authority {
        None => return ReadyReadbackStep::PrepareLogRead,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.segmented_log {
        None => return ReadyReadbackStep::ReadSegmentedLog,
        Some(ReadyLogRead::Exact) => return ReadyReadbackStep::Replayed,
        Some(ReadyLogRead::Different) => return ReadyReadbackStep::Unresolved,
        Some(ReadyLogRead::Legacy) => {}
    }
    match facts.legacy_first {
        None => return ReadyReadbackStep::ReadLegacyFirst,
        Some(false) => return ReadyReadbackStep::Unresolved,
        Some(true) => {}
    }
    match facts.legacy_second {
        None => ReadyReadbackStep::ReadLegacySecond,
        Some(false) => ReadyReadbackStep::Unresolved,
        Some(true) => ReadyReadbackStep::Replayed,
    }
}

/// Stable Agent identity used by Ready receipt readback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyAgentIdentity<'a> {
    pub created_at: &'a str,
    pub creation_fingerprint: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// The original claim and receipt fields used to identify a published startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReceiptIdentity<'a> {
    pub operation: &'a str,
    pub origin: Option<i64>,
    pub member: &'a str,
    pub agent: ReadyAgentIdentity<'a>,
    pub request_digest: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
}

/// Raw fields and the results of exact comparisons at the existing BSON boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReceiptFields<'a> {
    pub operation: Option<&'a str>,
    pub origin: Option<i64>,
    pub member: Option<&'a str>,
    pub created_at: Option<&'a str>,
    pub agent: ReadyAgentIdentity<'a>,
    pub request_digest: Option<&'a str>,
    pub status: cma_sandbox_domain::status::AgentStatus,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub worktree_source: Option<bool>,
    pub receiver_epoch: Option<bool>,
    pub proof_matches: bool,
    pub first_command_matches: bool,
    pub first_command_hold_matches: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyReceiptIdentityStep {
    CompareWorktreeSource,
    CompareReceiverEpoch,
    ExactClaim,
    ForeignClaim,
}

// Rule — Compare operation and origin, then the exact Worktree source, member and receiver epoch before qualifying the Agent, proof and held command as this published Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_receipt_identity_rule(claim, stored, step)))]
pub fn startup_ready_receipt_identity_step(
    claim: &ReadyReceiptIdentity<'_>,
    stored: &ReadyReceiptFields<'_>,
) -> ReadyReceiptIdentityStep {
    use cma_sandbox_domain::status::AgentStatus;
    if stored.operation != Some(claim.operation) || stored.origin != claim.origin {
        return ReadyReceiptIdentityStep::ForeignClaim;
    }
    match stored.worktree_source {
        None => return ReadyReceiptIdentityStep::CompareWorktreeSource,
        Some(false) => return ReadyReceiptIdentityStep::ForeignClaim,
        Some(true) => {}
    }
    if stored.member != Some(claim.member) {
        return ReadyReceiptIdentityStep::ForeignClaim;
    }
    match stored.receiver_epoch {
        None => return ReadyReceiptIdentityStep::CompareReceiverEpoch,
        Some(false) => return ReadyReceiptIdentityStep::ForeignClaim,
        Some(true) => {}
    }
    if stored.created_at == Some(claim.agent.created_at)
        && stored.agent.created_at == claim.agent.created_at
        && stored.agent.creation_fingerprint == claim.agent.creation_fingerprint
        && stored.agent.owner == claim.agent.owner
        && stored.agent.sandbox == claim.agent.sandbox
        && stored.agent.workspace == claim.agent.workspace
        && stored.agent.worktree == claim.agent.worktree
        && stored.request_digest == Some(claim.request_digest)
        && stored.proof_matches
        && stored.first_command_matches
        && stored.first_command_hold_matches
        && matches!(
            stored.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        )
        && stored.conversation == Some(claim.conversation)
        && stored.generation == Some(claim.generation)
    {
        ReadyReceiptIdentityStep::ExactClaim
    } else {
        ReadyReceiptIdentityStep::ForeignClaim
    }
}

/// The ordered checks on the published Agent's attachment and cleared startup fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyPublicationFields {
    pub provenance: Option<bool>,
    pub attachment: Option<bool>,
    pub pending_provenance: bool,
    pub pending_payload: bool,
    pub pending_skills: bool,
    pub has_recorded_skills: bool,
    pub resolved_skills: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyPublicationRead {
    CompareProvenance,
    CompareAttachment,
    CompareSkills,
    Exact,
    Unresolved,
}

// Rule — A Ready readback requires its recorded provenance and attachment and no transient Open fields. Check resolved skills only when the receipt has that field.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_publication_read_rule(fields, step)))]
pub fn startup_ready_publication_read(fields: &ReadyPublicationFields) -> ReadyPublicationRead {
    match fields.provenance {
        None => return ReadyPublicationRead::CompareProvenance,
        Some(false) => return ReadyPublicationRead::Unresolved,
        Some(true) => {}
    }
    match fields.attachment {
        None => return ReadyPublicationRead::CompareAttachment,
        Some(false) => return ReadyPublicationRead::Unresolved,
        Some(true) => {}
    }
    if fields.pending_provenance || fields.pending_payload || fields.pending_skills {
        return ReadyPublicationRead::Unresolved;
    }
    if !fields.has_recorded_skills {
        return ReadyPublicationRead::Exact;
    }
    match fields.resolved_skills {
        None => ReadyPublicationRead::CompareSkills,
        Some(true) => ReadyPublicationRead::Exact,
        Some(false) => ReadyPublicationRead::Unresolved,
    }
}

/// Values from the Ready Worktree and its exact published Open receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyWorktreePath<'a> {
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyWorktreeRead {
    EncodeWorktree,
    Exact,
    Unresolved,
}

// Rule — A replay requires the same active parents and exact Ready Worktree coordinates before comparing its encoded postimage.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_worktree_read_rule(parents, status, worktree, expected, comparison, step)))]
pub fn startup_ready_worktree_read(
    parents: bool,
    status: cma_sandbox_domain::status::WorktreeStatus,
    worktree: ReadyWorktreePath<'_>,
    expected: ReadyWorktreePath<'_>,
    comparison: Option<bool>,
) -> ReadyWorktreeRead {
    if !parents
        || !matches!(status, cma_sandbox_domain::status::WorktreeStatus::Ready)
        || worktree.path != expected.path
        || worktree.branch != expected.branch
        || worktree.base_commit != expected.base_commit
    {
        return ReadyWorktreeRead::Unresolved;
    }
    match comparison {
        None => ReadyWorktreeRead::EncodeWorktree,
        Some(true) => ReadyWorktreeRead::Exact,
        Some(false) => ReadyWorktreeRead::Unresolved,
    }
}

/// The status-change action named by the recorded Sandbox event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyEventKind<'a> {
    pub agent: &'a str,
    pub from: cma_sandbox_domain::status::AgentStatus,
    pub to: cma_sandbox_domain::status::AgentStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyEvent<'a> {
    pub sandbox: &'a str,
    pub sequence: u64,
    pub change: Option<ReadyEventKind<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyEventRead {
    ReadStored(u64),
    Exact,
    Unresolved,
}

// Rule — Look up the event only if the receipt names this Sandbox and the Agent's exact Starting to Ready transition. Replay requires the same stored event at that position.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_event_read_rule(sandbox, agent, event, compared, step)))]
pub fn startup_ready_event_read(
    sandbox: &str,
    agent: &str,
    event: Option<ReadyEvent<'_>>,
    compared: Option<bool>,
) -> ReadyEventRead {
    use cma_sandbox_domain::status::AgentStatus;
    let Some(event) = event else {
        return ReadyEventRead::Unresolved;
    };
    let Some(change) = event.change else {
        return ReadyEventRead::Unresolved;
    };
    if event.sandbox != sandbox
        || change.agent != agent
        || !matches!(change.from, AgentStatus::Starting)
        || !matches!(change.to, AgentStatus::Ready)
    {
        return ReadyEventRead::Unresolved;
    }
    match compared {
        None => ReadyEventRead::ReadStored(event.sequence),
        Some(true) => ReadyEventRead::Exact,
        Some(false) => ReadyEventRead::Unresolved,
    }
}
