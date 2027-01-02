//! Decisions at the stored Agent Delete claim and its local settlement.

use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    delete_claim_path, DeleteClaimPath,
};
use cma_sandbox_domain::{
    profiles::WorkspaceProfileRef,
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
    workspace_bootstrap::workspace_profile_slot_matches,
};

use crate::rules::effect_journal_is_empty;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_settlement_rules_spec.rs");

/// The proven placement and the current task's actual owner token.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DeleteClaimOwner<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub protocol: u32,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimGate<'a> {
    Scan {
        limit: u16,
        buckets: usize,
        protocol: u32,
    },
    Candidate {
        in_scope: bool,
        protocol: u32,
    },
    Owner {
        observed: Option<DeleteClaimOwner<'a>>,
        agent: &'a str,
        member: &'a str,
        protocol: u32,
    },
    Written(u64),
}

// Rule — Scan only a bounded applicable scope. Claim only its exact Agent, member, protocol and positive owner epoch. A claim is staged only after one matched write.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures agent_delete_claim_gate_rule(check, expected_protocol, accepted)))]
pub fn delete_claim_gate(check: DeleteClaimGate<'_>, expected_protocol: u32) -> bool {
    match check {
        DeleteClaimGate::Scan {
            limit,
            buckets,
            protocol,
        } => limit != 0 && buckets != 0 && protocol == expected_protocol,
        DeleteClaimGate::Candidate { in_scope, protocol } => {
            in_scope && protocol == expected_protocol
        }
        DeleteClaimGate::Owner {
            observed,
            agent,
            member,
            protocol,
        } => {
            matches!(observed, Some(owner)
                if owner.agent == agent && owner.member == member
                && owner.protocol == protocol && owner.epoch > 0)
        }
        DeleteClaimGate::Written(matched) => matched == 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimPark<T> {
    Hold,
    Proceed,
    Retry(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimParkWrite<T> {
    Hold,
    KeepProof,
    ClearProof,
    WriteRetry(T),
}

// Rule — A held inspection never writes a claim. Preserve proof only for unchanged custody. A retry publishes its exact replacement marker.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures agent_delete_claim_park_rule(observed, previous_fence, fence, write)))]
pub fn delete_claim_park<T>(
    observed: DeleteClaimPark<T>,
    previous_fence: u64,
    fence: u64,
) -> DeleteClaimParkWrite<T> {
    match observed {
        DeleteClaimPark::Hold => DeleteClaimParkWrite::Hold,
        DeleteClaimPark::Proceed if previous_fence == fence => DeleteClaimParkWrite::KeepProof,
        DeleteClaimPark::Proceed => DeleteClaimParkWrite::ClearProof,
        DeleteClaimPark::Retry(marker) => DeleteClaimParkWrite::WriteRetry(marker),
    }
}

/// The retained origins, profile slot and effect journal from the claim snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteUndispatched<'a> {
    pub agent_origin: Option<&'a str>,
    pub sandbox_origin: Option<&'a str>,
    pub sandbox_status: SandboxStatus,
    pub workspace_slot: Option<u16>,
    pub workspace_profile: &'a str,
    pub workspace_profile_revision: u32,
    pub parent_profiles: &'a [WorkspaceProfileRef],
    pub worktree_status: WorktreeStatus,
    pub no_runtime_effects: bool,
    pub markers: &'a [bool],
    pub arrays: &'a [Option<usize>],
}

// Rule — An undispatched Delete needs the matched lifecycle reservation, an eligible parent and Worktree, the exact profile slot, and no Agent or journal effect.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures agent_delete_undispatched_rule(snapshot, eligible)))]
pub fn delete_undispatched(snapshot: DeleteUndispatched<'_>) -> bool {
    matches!((snapshot.agent_origin, snapshot.sandbox_origin),
        (Some(agent), Some(parent)) if agent == parent)
        && matches!(
            snapshot.sandbox_status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && snapshot.workspace_slot.is_some()
        && workspace_profile_slot_matches(
            snapshot.parent_profiles,
            snapshot.workspace_slot,
            snapshot.workspace_profile,
            snapshot.workspace_profile_revision,
        )
        && matches!(
            snapshot.worktree_status,
            WorktreeStatus::Creating | WorktreeStatus::Failed
        )
        && snapshot.no_runtime_effects
        && effect_journal_is_empty(snapshot.markers, snapshot.arrays)
}

/// The finality to settle locally and its exact retained receipt tag.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteLocalFinality {
    pub path: DeleteClaimPath,
    pub receipt_kind: &'static str,
}

// Rule — Only a Deleting Agent can settle locally. Paused without a runtime takes precedence over an undispatched journal, and all other claims remain for the receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(local => ensures agent_delete_local_finality_rule(status, parent, has_runtime, undispatched, local)))]
pub fn delete_local_finality(
    status: AgentStatus,
    parent: SandboxStatus,
    has_runtime: bool,
    undispatched: bool,
) -> Option<DeleteLocalFinality> {
    if !matches!(status, AgentStatus::Deleting) {
        return None;
    }
    let path = delete_claim_path(parent, has_runtime, undispatched);
    let receipt_kind = match path {
        DeleteClaimPath::Offline => "offline",
        DeleteClaimPath::Undispatched => "undispatched",
        DeleteClaimPath::Receiver => return None,
    };
    Some(DeleteLocalFinality { path, receipt_kind })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteLocalWrite {
    Applied,
    Superseded,
    StaleFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteLocalPublication<T, E> {
    Commit(T),
    Abort,
    AbortError(E),
}

// Rule — Only an applied local write with its exact history can commit. Abort all other successful results and carry the original error on a failed write.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_delete_local_write_rule(write, action)))]
pub fn delete_local_publication<T, E>(
    write: Result<(DeleteLocalWrite, Option<T>), E>,
) -> DeleteLocalPublication<T, E> {
    match write {
        Ok((DeleteLocalWrite::Applied, Some(history))) => DeleteLocalPublication::Commit(history),
        Ok(_) => DeleteLocalPublication::Abort,
        Err(error) => DeleteLocalPublication::AbortError(error),
    }
}

/// A result of opening, staging or completing a claim attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimAttempt<T, E> {
    Open(Result<T, E>),
    Begin(Result<T, E>),
    Stage(Result<Option<T>, E>),
    Finish(Option<T>),
}

/// The error categories supplied by the transaction boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimError<E> {
    Transient,
    Terminal(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimRetry<T, E> {
    Retry,
    AbortRetry,
    AbortEmpty,
    AbortError(E),
    Fail(E),
    Use(T),
}

// Rule — Preserve the exact retry and abort order for the claim attempt.
// Transient admission or begin errors retry. Transient stage errors abort and retry;
// an absent staged result aborts and finishes empty. Terminal errors preserve their error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_delete_claim_attempt_rule(attempt, action)))]
pub fn delete_claim_attempt<T, E>(
    attempt: DeleteClaimAttempt<T, DeleteClaimError<E>>,
) -> DeleteClaimRetry<T, E> {
    match attempt {
        DeleteClaimAttempt::Open(Err(DeleteClaimError::Transient))
        | DeleteClaimAttempt::Begin(Err(DeleteClaimError::Transient))
        | DeleteClaimAttempt::Finish(None) => DeleteClaimRetry::Retry,
        DeleteClaimAttempt::Open(Err(DeleteClaimError::Terminal(error)))
        | DeleteClaimAttempt::Begin(Err(DeleteClaimError::Terminal(error))) => {
            DeleteClaimRetry::Fail(error)
        }
        DeleteClaimAttempt::Stage(Ok(None)) => DeleteClaimRetry::AbortEmpty,
        DeleteClaimAttempt::Stage(Err(DeleteClaimError::Transient)) => DeleteClaimRetry::AbortRetry,
        DeleteClaimAttempt::Stage(Err(DeleteClaimError::Terminal(error))) => {
            DeleteClaimRetry::AbortError(error)
        }
        DeleteClaimAttempt::Open(Ok(value))
        | DeleteClaimAttempt::Begin(Ok(value))
        | DeleteClaimAttempt::Stage(Ok(Some(value)))
        | DeleteClaimAttempt::Finish(Some(value)) => DeleteClaimRetry::Use(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimCommit<T, C, E> {
    Committed {
        settled_locally: bool,
    },
    Retry,
    Unknown {
        local: Option<T>,
        time: Option<C>,
        error: E,
    },
    Readback {
        exact: bool,
        error: E,
    },
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteClaimCommitAction<T, C, E> {
    NoClaim,
    ReturnClaim,
    Readback { local: T, time: C, error: E },
    Unavailable(E),
}

// Rule — A committed receiver claim is returned once. A local or retry result returns no claim. An unknown commit can only read back the exact local history at its operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_delete_local_commit_rule(commit, action)))]
pub fn delete_claim_commit<T, C, E>(
    commit: DeleteClaimCommit<T, C, E>,
) -> DeleteClaimCommitAction<T, C, E> {
    match commit {
        DeleteClaimCommit::Committed {
            settled_locally: false,
        } => DeleteClaimCommitAction::ReturnClaim,
        DeleteClaimCommit::Committed {
            settled_locally: true,
        }
        | DeleteClaimCommit::Retry
        | DeleteClaimCommit::Readback { exact: true, .. } => DeleteClaimCommitAction::NoClaim,
        DeleteClaimCommit::Unknown {
            local: Some(local),
            time: Some(time),
            error,
        } => DeleteClaimCommitAction::Readback { local, time, error },
        DeleteClaimCommit::Unknown { error, .. }
        | DeleteClaimCommit::Readback {
            exact: false,
            error,
        }
        | DeleteClaimCommit::Failed(error) => DeleteClaimCommitAction::Unavailable(error),
    }
}

/// The independent owner and Worktree fields from the stored Ready receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeletePausedReady<'a> {
    pub agent: Option<&'a str>,
    pub worktree_path: Option<&'a str>,
    pub key: Option<&'a str>,
}

/// The independently recorded fields from the pinned Open request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeletePausedOpen<'a> {
    pub agent: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub worktree: Option<&'a str>,
    pub key: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeletePausedTarget<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub worktree_path: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeletePausedEvidence<'a> {
    Fence(Option<i64>),
    Materialization {
        ready: DeletePausedReady<'a>,
        pinned: DeletePausedOpen<'a>,
        target: DeletePausedTarget<'a>,
    },
    Journal {
        no_runtime_effects: bool,
        markers: &'a [bool],
        arrays: &'a [Option<usize>],
        workspace_control: bool,
    },
    ManualException(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeletePausedAction<'a> {
    ReadMaterialization(u64),
    ReadJournal,
    CheckManualException,
    UseKey(&'a str),
    WithoutKey,
    Conflict,
}

// Rule — A Paused deletion first needs the positive observed Sandbox fence. Use the matching Ready key before the matching pinned Open key. Without either, require an empty no-open journal or the existing Workspace manual exception.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_delete_paused_evidence_rule(observed, action)))]
pub fn delete_paused_evidence(observed: DeletePausedEvidence<'_>) -> DeletePausedAction<'_> {
    match observed {
        DeletePausedEvidence::Fence(Some(fence)) if fence > 0 => {
            DeletePausedAction::ReadMaterialization(fence as u64)
        }
        DeletePausedEvidence::Fence(_) => DeletePausedAction::Conflict,
        DeletePausedEvidence::Materialization {
            ready,
            pinned,
            target,
        } => {
            if let Some(key) = ready.key {
                if matches!(ready.agent, Some(agent) if agent == target.agent)
                    && matches!(ready.worktree_path, Some(path) if path == target.worktree_path)
                {
                    return DeletePausedAction::UseKey(key);
                }
            }
            if let Some(key) = pinned.key {
                if matches!(pinned.agent, Some(agent) if agent == target.agent)
                    && matches!(pinned.workspace, Some(workspace) if workspace == target.workspace)
                    && matches!(pinned.worktree, Some(worktree) if worktree == target.worktree)
                {
                    return DeletePausedAction::UseKey(key);
                }
            }
            DeletePausedAction::ReadJournal
        }
        DeletePausedEvidence::Journal {
            no_runtime_effects,
            markers,
            arrays,
            workspace_control,
        } => delete_paused_journal(no_runtime_effects, markers, arrays, workspace_control),
        DeletePausedEvidence::ManualException(true) => DeletePausedAction::WithoutKey,
        DeletePausedEvidence::ManualException(false) => DeletePausedAction::Conflict,
    }
}

// Rule — A Paused deletion goes on without a key only when the Domain saw no effect and the journal has neither a marker nor an entry; a missing array is not empty. Otherwise only the existing Workspace control may ask for the manual exception.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_delete_paused_journal_rule(no_runtime_effects, markers@, arrays@, workspace_control, action)))]
pub fn delete_paused_journal<'a>(
    no_runtime_effects: bool,
    markers: &[bool],
    arrays: &[Option<usize>],
    workspace_control: bool,
) -> DeletePausedAction<'a> {
    if no_runtime_effects && effect_journal_is_empty(markers, arrays) {
        DeletePausedAction::WithoutKey
    } else if workspace_control {
        DeletePausedAction::CheckManualException
    } else {
        DeletePausedAction::Conflict
    }
}
