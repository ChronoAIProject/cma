//! Decide who may recover the Worktree of a failed Agent, what the recovery locks and what proves it.

use crate::compared::rules::{same_values, Compared};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The rights of the caller beside the owner of the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoveryCaller<'a> {
    pub controls_any: bool,
    pub uses_own: bool,
    pub subject: &'a str,
    pub owner: &'a str,
}

// Rule — An Agent exists for a caller who may control every Sandbox, or who may use Sandboxes and owns this one.
#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures recovery_caller_rule(caller, visible)))]
pub fn recovery_is_visible(caller: RecoveryCaller<'_>) -> bool {
    caller.controls_any || (caller.uses_own && caller.subject == caller.owner)
}

// Rule — More live Agents than the counter of the plan can hold count as its largest value.
#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures recovery_count_rule(live, counted)))]
pub fn counted_agents(live: u64) -> u8 {
    if live > 255 {
        255
    } else {
        live as u8
    }
}

/// Why one attempt of the recovery ended before its commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptFailure {
    /// The records refused the recovery.
    Refused,
    /// The driver reported an error.
    Driver { transient: bool, duplicate: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptEnd {
    /// Return the refusal unchanged.
    Refusal,
    /// Start a new transaction.
    Again,
    /// Another recovery took the ID of this one.
    Conflict,
    Unavailable,
}

// Rule — Only a transient driver error starts again. A duplicate key is a conflict, a refusal stays as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures recovery_attempt_rule(failure, end)))]
pub fn attempt_end(failure: AttemptFailure) -> AttemptEnd {
    match failure {
        AttemptFailure::Refused => AttemptEnd::Refusal,
        AttemptFailure::Driver {
            transient,
            duplicate,
        } => {
            if transient {
                AttemptEnd::Again
            } else if duplicate {
                AttemptEnd::Conflict
            } else {
                AttemptEnd::Unavailable
            }
        }
    }
}

/// What follows a commit whose result is unknown.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UncertainCommit<M, T> {
    /// The transaction wrote nothing that could be proved.
    Report,
    /// The session has no time for the proof.
    Untimed,
    /// Search this change at this time.
    Prove { written: M, at: T },
}

// Rule — No new transaction starts after an uncertain commit. Its written change is searched at the time of the session.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures recovery_uncertain_rule(written, at, next)))]
pub fn uncertain_commit<M, T>(written: Option<M>, at: Option<T>) -> UncertainCommit<M, T> {
    match written {
        None => UncertainCommit::Report,
        Some(written) => match at {
            None => UncertainCommit::Untimed,
            Some(at) => UncertainCommit::Prove { written, at },
        },
    }
}

/// One condition on a stored row that the recovery changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LockTerm {
    Id,
    Version,
    Revision,
    /// The row has no field of this name.
    Absent(&'static str),
    /// The Agent that the Worktree belongs to.
    ChildAgent,
    /// The number of the next Worktree.
    NextNumber,
    /// The last sequence of the Agent log, in its column.
    LastSequence,
    /// The last sequence of the Agent log, in its record.
    RecordedSequence,
}

// Rule — Each term stands under its own path of the stored row.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures recovery_path_rule(term, path)))]
pub fn lock_path(term: LockTerm) -> &'static str {
    match term {
        LockTerm::Id => "_id",
        LockTerm::Version => "document_schema_version",
        LockTerm::Revision => "revision",
        LockTerm::Absent(field) => field,
        LockTerm::ChildAgent => "record.agent_id",
        LockTerm::NextNumber => "next_worktree_number",
        LockTerm::LastSequence => "last_seq",
        LockTerm::RecordedSequence => "record.conversation.last_seq",
    }
}

// Rule — Sandbox and Workspace are fenced as they were read, and never while one of the two cleanups holds them.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures worktree_recovery_parent_rule(terms)))]
pub fn parent_lock_terms() -> [LockTerm; 5] {
    [
        LockTerm::Id,
        LockTerm::Version,
        LockTerm::Revision,
        LockTerm::Absent("channel_reuse_cleanup_execution"),
        LockTerm::Absent("owned_workspace_cleanup_admission_v1"),
    ]
}

// Rule — The abandoned Worktree is kept only while it still belongs to this Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures recovery_worktree_rule(terms)))]
pub fn worktree_lock_terms() -> [LockTerm; 5] {
    [
        LockTerm::Id,
        LockTerm::Version,
        LockTerm::Revision,
        LockTerm::Absent("channel_reuse_cleanup_execution"),
        LockTerm::ChildAgent,
    ]
}

// Rule — The Workspace gives the number of the new Worktree only once.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures recovery_workspace_rule(terms)))]
pub fn workspace_lock_terms() -> [LockTerm; 6] {
    [
        LockTerm::Id,
        LockTerm::Version,
        LockTerm::Revision,
        LockTerm::Absent("channel_reuse_cleanup_execution"),
        LockTerm::Absent("owned_workspace_cleanup_admission_v1"),
        LockTerm::NextNumber,
    ]
}

// Rule — The Agent is replaced only at its last log sequence and while no history seal holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures recovery_agent_rule(terms)))]
pub fn agent_lock_terms() -> [LockTerm; 6] {
    [
        LockTerm::Id,
        LockTerm::Revision,
        LockTerm::Absent("channel_reuse_cleanup_execution"),
        LockTerm::LastSequence,
        LockTerm::RecordedSequence,
        LockTerm::Absent("channel_history_seal"),
    ]
}

// Rule — An Agent that never had an operation has no fence to prove.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures recovery_fence_rule(fence, expected)))]
pub fn predecessor_fence(fence: u64) -> Option<u64> {
    if fence > 0 {
        Some(fence)
    } else {
        None
    }
}

/// How the new Agent is written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentWrite {
    /// Through the writer of the segmented Agent log.
    Publication,
    /// As one replacement that keeps the old envelope version and the log evidence.
    Replacement,
}

// Rule — Only an Agent with a segmented log goes through the log writer.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures recovery_write_rule(format, write)))]
pub fn agent_write<F>(format: Option<F>) -> AgentWrite {
    match format {
        Some(_) => AgentWrite::Publication,
        None => AgentWrite::Replacement,
    }
}

/// The Workspace and the Sandbox of a recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoveryParents<'a> {
    pub workspace: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_revision: u64,
    pub next_number: u64,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
}

// Rule — The parents prove a recovery when they are the same and the Workspace has not gone back.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures recovery_parents_rule(found, expected, proved)))]
pub fn parents_prove_recovery(found: RecoveryParents<'_>, expected: RecoveryParents<'_>) -> bool {
    found.workspace == expected.workspace
        && found.workspace_owner == expected.workspace_owner
        && found.workspace_sandbox == expected.workspace_sandbox
        && found.workspace_revision >= expected.workspace_revision
        && found.next_number >= expected.next_number
        && found.sandbox == expected.sandbox
        && found.sandbox_owner == expected.sandbox_owner
}

/// The stored Agent beside the one that the recovery wrote.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveredAgent<'a, A, E, L, M, R, N> {
    pub agent: Compared<'a, A, A, E>,
    pub revision: u64,
    pub written_revision: u64,
    pub lease: Compared<'a, L, L, M>,
    pub recoveries: Compared<'a, R, R, N>,
}

// Rule — The stored Agent proves the recovery at its written revision with its lease, or later with the same list of recoveries.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    requires one_answer(found.agent), one_answer(found.lease), one_answer(found.recoveries),
    ensures recovery_agent_evidence_rule(found, proved),
))]
pub fn agent_proves_recovery<'a, A, E, L, M, R, N>(
    found: RecoveredAgent<'a, A, E, L, M, R, N>,
) -> bool
where
    E: Fn(&'a A, &'a A) -> bool,
    M: Fn(&'a L, &'a L) -> bool,
    N: Fn(&'a R, &'a R) -> bool,
{
    let RecoveredAgent {
        agent,
        revision,
        written_revision,
        lease,
        recoveries,
    } = found;
    same_values(agent)
        && same_values(recoveries)
        && (revision > written_revision || (revision == written_revision && same_values(lease)))
}

// Rule — The Agent proves the recovery only together with both Worktrees. Each Worktree is read only after the evidence before it has held.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    requires recovery_reads_answer(agent, retained, successor),
    ensures recovery_proof_rule(agent, retained, successor, proved),
))]
pub fn recovery_is_proved<E, F, G>(agent: bool, retained: F, successor: G) -> Result<bool, E>
where
    F: FnOnce() -> Result<bool, E>,
    G: FnOnce() -> Result<bool, E>,
{
    if !agent {
        return Ok(false);
    }
    match retained() {
        Ok(true) => successor(),
        refused => refused,
    }
}
