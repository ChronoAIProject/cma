//! Whether the receipt of a started Agent proves the publication of this claim.
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The names in a stored receipt. A missing field or one of another type is none.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReceipt<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub member: Option<&'a str>,
    pub created_at: Option<&'a str>,
    pub request: Option<&'a str>,
}

/// The names that a receipt of this claim must have.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyClaim<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub member: &'a str,
    pub created_at: &'a str,
    pub request: &'a str,
}

// Rule — A receipt belongs to a claim with the same operation, fence, member, creation and request. A fence that BSON cannot hold belongs to a receipt without one.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures ready_receipt_rule(*stored, *claimed, named)))]
pub fn receipt_named(stored: &ReadyReceipt<'_>, claimed: &ReadyClaim<'_>) -> bool {
    let fence = match stored.fence {
        Some(fence) => fence >= 0 && fence as u64 == claimed.fence,
        None => claimed.fence > i64::MAX as u64,
    };
    match (
        stored.operation,
        stored.member,
        stored.created_at,
        stored.request,
    ) {
        (Some(operation), Some(member), Some(created_at), Some(request)) => {
            fence
                && operation == claimed.operation
                && member == claimed.member
                && created_at == claimed.created_at
                && request == claimed.request
        }
        _ => false,
    }
}

/// Whether each value that the receipt repeats is the one of the claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RepeatedClaim {
    pub worktree: bool,
    pub receiver: bool,
    pub proof: bool,
    pub first_command: bool,
    pub first_command_hold: bool,
}

// Rule — A receipt repeats the claimed Worktree and receiver, the proof, and the first command with its hold.
#[cfg_attr(verus_keep_ghost, verus_spec(repeated => ensures ready_repeated_rule(stored, repeated)))]
pub fn claim_repeated(stored: RepeatedClaim) -> bool {
    stored.worktree
        && stored.receiver
        && stored.proof
        && stored.first_command
        && stored.first_command_hold
}

// Rule — A receipt is replayed only while the Agent is ready, working or waiting, and in the opened conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures ready_serving_rule(status, opened, serves)))]
pub fn still_serving(status: AgentStatus, opened: bool) -> bool {
    matches!(
        status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && opened
}

// Rule — A receipt answers a claim only when it names the claim, shows the same Agent and that Agent still serves the opened conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(answers => ensures ready_answer_rule(stored, claimed, same_agent, status, opened, answers)))]
pub fn receipt_answers(
    stored: &ReadyReceipt<'_>,
    claimed: &ReadyClaim<'_>,
    same_agent: bool,
    status: AgentStatus,
    opened: bool,
) -> bool {
    receipt_named(stored, claimed) && same_agent && still_serving(status, opened)
}

/// What the row still holds of the request to open. A field that holds null is still there.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenRequest {
    pub provenance: bool,
    pub payload: bool,
    pub skills: bool,
}

// Rule — The publication has recorded where the conversation was opened, attached it, and removed the provenance, the payload and the skills of the request.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures ready_settled_rule(provenance, attached, left, settled)))]
pub fn open_settled(provenance: bool, attached: bool, left: OpenRequest) -> bool {
    provenance && attached && !left.provenance && !left.payload && !left.skills
}

// Rule — Skills that a receipt names are still those of the Agent. An older receipt names none.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures ready_skills_rule(named, kept)))]
pub fn skills_kept(named: Option<bool>) -> bool {
    match named {
        Some(same) => same,
        None => true,
    }
}

// Rule — A publication stands only when it is settled and its receipt still names the skills of the Agent. A receipt that cannot be compared matters only for a settled publication.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures ready_publication_rule(provenance, attached, left, named, kept)))]
pub fn publication_kept<E>(
    provenance: bool,
    attached: bool,
    left: OpenRequest,
    named: Option<Result<bool, E>>,
) -> Result<bool, E> {
    if !open_settled(provenance, attached, left) {
        return Ok(false);
    }
    match named {
        Some(Ok(same)) => Ok(skills_kept(Some(same))),
        Some(Err(error)) => Err(error),
        None => Ok(skills_kept(None)),
    }
}

// Rule — The Worktree is ready below the claimed parents, as it was proved and as the receipt stores it.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures ready_worktree_rule(parents, status, proved, stored, kept)))]
pub fn worktree_kept(parents: bool, status: WorktreeStatus, proved: bool, stored: bool) -> bool {
    parents && matches!(status, WorktreeStatus::Ready) && proved && stored
}

// Rule — The stored first command and its hold are both those of the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures ready_command_rule(command, hold, kept)))]
pub fn command_kept(command: bool, hold: bool) -> bool {
    command && hold
}

// Rule — A receipt names the status change of this Sandbox and no other event.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures ready_event_rule(sandbox, expected, kind, named)))]
pub fn event_named(sandbox: &str, expected: &str, kind: bool) -> bool {
    sandbox == expected && kind
}

/// The stored position of a log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredHead {
    Absent,
    Number(i64),
    Other,
}

// Rule — The entries follow the position that the receipt read, which is never before the claimed one. A receipt without both positions followed the claim itself.
#[cfg_attr(verus_keep_ghost, verus_spec(head => ensures ready_head_rule(claimed, at_claim, at_ready, head)))]
pub fn source_head(claimed: u64, at_claim: StoredHead, at_ready: StoredHead) -> Option<u64> {
    match (at_claim, at_ready) {
        (StoredHead::Absent, StoredHead::Absent) => Some(claimed),
        (StoredHead::Number(at_claim), StoredHead::Number(at_ready)) => {
            if at_claim >= 0 && at_claim as u64 == claimed && at_ready >= at_claim {
                Some(at_ready as u64)
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — The receipt holds the entries of this start, and the Agent's log has reached the last one.
#[cfg_attr(verus_keep_ghost, verus_spec(reached => ensures ready_entries_rule(same, last, reached_to, reached)))]
pub fn entries_reached(same: bool, last: u64, reached_to: u64) -> bool {
    same && reached_to >= last
}
