//! Decide how the commit of one Sandbox aggregate ends and whom it wakes.

use crate::sandbox_transactions::phase_write_rules::PhaseResult;
use crate::sandbox_transactions::repository_failure::rules::SealAnswer;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the event of a transaction says about its Sandbox or its Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateEvent {
    StatusChanged {
        from: SandboxStatus,
        to: SandboxStatus,
    },
    WorkspaceReady,
    /// Every event that wakes nobody by itself.
    Other,
}

/// Who asked for the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateOrigin {
    Manual,
    Trigger,
    Lifecycle,
}

/// What one aggregate transaction has changed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateChange {
    /// A new Worktree with its Agent.
    Children,
    Sandbox {
        has_operation: bool,
        status: SandboxStatus,
        key_delivered: bool,
        event: AggregateEvent,
    },
    Workspace {
        /// The failed preparation names the runtime that reported it.
        names_runtime: bool,
        status: WorkspaceStatus,
        event: AggregateEvent,
    },
}

/// The workers that have something to do after a commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitWakes {
    pub sandbox: bool,
    pub agents: bool,
    pub workspaces: bool,
}

/// Rule — A Sandbox with an operation or a retirement wakes its own worker. A Sandbox that has just become active wakes its Workspaces and Agents, a ready Workspace only its Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures commit_wakes_rule(change, retires, wakes)))]
pub fn commit_wakes(change: AggregateChange, retires: bool) -> CommitWakes {
    let (works, became_active, became_ready) = match change {
        AggregateChange::Children => (false, false, false),
        AggregateChange::Sandbox {
            has_operation,
            status,
            key_delivered,
            event,
        } => {
            let started = match event {
                AggregateEvent::StatusChanged { from, to } => {
                    !matches!(from, SandboxStatus::Active) && matches!(to, SandboxStatus::Active)
                }
                AggregateEvent::WorkspaceReady | AggregateEvent::Other => false,
            };
            let active = matches!(status, SandboxStatus::Active) && key_delivered && started;
            (has_operation, active, false)
        }
        AggregateChange::Workspace {
            names_runtime,
            status,
            event,
        } => {
            let ready = matches!(status, WorkspaceStatus::Ready)
                && matches!(event, AggregateEvent::WorkspaceReady);
            (names_runtime, false, ready)
        }
    };
    CommitWakes {
        sandbox: works || retires,
        agents: became_active || became_ready,
        workspaces: became_active,
    }
}

/// Rule — Only the repair of a failed launch is measured: a Sandbox of a Trigger that provisions again after a failure.
#[cfg_attr(verus_keep_ghost, verus_spec(measured => ensures measured_repair_rule(origin, status, event, measured)))]
pub fn repair_is_measured(
    origin: AggregateOrigin,
    status: SandboxStatus,
    event: AggregateEvent,
) -> bool {
    let provisions_again = match event {
        AggregateEvent::StatusChanged { from, to } => {
            matches!(from, SandboxStatus::Failed) && matches!(to, SandboxStatus::Provisioning)
        }
        AggregateEvent::WorkspaceReady | AggregateEvent::Other => false,
    };
    matches!(origin, AggregateOrigin::Trigger)
        && matches!(status, SandboxStatus::Provisioning)
        && provisions_again
}

/// Whose standing is read before the transaction of a save.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavePayer<L, P> {
    /// The payer of the stored launch that is repaired.
    Launch(L),
    /// The payer that the proof of a command names.
    Command(P),
    Nobody,
}

/// Rule — The repair of a launch reads the payer of its stored launch, also when a command revives the Sandbox. Every other save reads the payer of its command, and nobody without one.
#[cfg_attr(verus_keep_ghost, verus_spec(payer => ensures save_payer_rule(origin, status, event, launch, revival, payer)))]
pub fn save_payer<L, P>(
    origin: AggregateOrigin,
    status: SandboxStatus,
    event: AggregateEvent,
    launch: L,
    revival: Option<P>,
) -> SavePayer<L, P> {
    if repair_is_measured(origin, status, event) {
        return SavePayer::Launch(launch);
    }
    match revival {
        Some(proof) => SavePayer::Command(proof),
        None => SavePayer::Nobody,
    }
}

/// Rule — A refusal of the store is a known answer. A failure of the driver starts another attempt only when it may be repeated.
/// `failure` is the error of the driver, or nothing for a refusal of the store.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires failure is Some ==> repeatable.requires((failure->0,)) && one_judgement(repeatable, failure->0),
    ensures body_failure_rule(failure, repeatable, result)
))]
pub fn body_failure<D>(failure: Option<D>, repeatable: impl FnOnce(D) -> bool) -> PhaseResult {
    match failure {
        None => PhaseResult::Refused,
        Some(error) => PhaseResult::WriteFailed {
            transient: repeatable(error),
        },
    }
}

/// Rule — A new row is confirmed only when it is stored exactly as it was written.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires stored is Some ==> same.requires((stored->0, written)) && one_comparison(same, stored->0, written),
    ensures stored_row_rule(stored, written, same, confirmed)
))]
pub fn row_is_stored<T>(
    stored: Option<&T>,
    written: &T,
    same: impl FnOnce(&T, &T) -> bool,
) -> bool {
    match stored {
        Some(stored) => same(stored, written),
        None => false,
    }
}

/// What the caller of an aggregate learns when its transaction did not commit for certain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateRefusal {
    /// Nothing was written. The answer of the store stands.
    Store,
    /// The commit was sent and its result is not known.
    Unresolved,
}

/// Rule — After a commit was sent its failure stays unresolved. Before that the store answers, and nothing was written.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures aggregate_refusal_rule(result, refusal)))]
pub fn aggregate_refusal(result: PhaseResult) -> AggregateRefusal {
    match result {
        PhaseResult::CommitUnknown | PhaseResult::CommitFailed => AggregateRefusal::Unresolved,
        PhaseResult::StartFailed { .. }
        | PhaseResult::Applied
        | PhaseResult::Replayed
        | PhaseResult::Refused
        | PhaseResult::WriteFailed { .. }
        | PhaseResult::Committed
        | PhaseResult::CommitAborted => AggregateRefusal::Store,
    }
}

/// Rule — Only a new seal leaves work for the Sandbox. A readback that finds it retired already wakes nobody.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures seal_wakes_rule(seal, wakes)))]
pub fn seal_wakes(seal: Option<SealAnswer<'_>>) -> bool {
    matches!(seal, Some(SealAnswer::Sealed))
}

/// One part of an unknown commit that its readback has looked for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundPart {
    /// The repair of a launch with its guard.
    Repair(bool),
    /// The receipt of the command, when the save has one.
    Command(bool),
    /// Every written row.
    Rows(bool),
    /// The event, and whether the commit also sealed the Sandbox.
    Event { found: bool, sealed: bool },
    /// The row of the sealed Sandbox.
    Seal(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadbackNext {
    /// The commit is not confirmed.
    Missing,
    Command,
    Rows,
    Event,
    Seal,
    Confirmed,
}

/// Rule — An unknown commit is confirmed only when its repair, command receipt, rows, event and seal are found in this order. The first missing part ends the readback.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures readback_next_rule(part, next)))]
pub fn readback_next(part: FoundPart) -> ReadbackNext {
    match part {
        FoundPart::Repair(true) => ReadbackNext::Command,
        FoundPart::Command(true) => ReadbackNext::Rows,
        FoundPart::Rows(true) => ReadbackNext::Event,
        FoundPart::Event {
            found: true,
            sealed: true,
        } => ReadbackNext::Seal,
        FoundPart::Event {
            found: true,
            sealed: false,
        }
        | FoundPart::Seal(true) => ReadbackNext::Confirmed,
        FoundPart::Repair(false)
        | FoundPart::Command(false)
        | FoundPart::Rows(false)
        | FoundPart::Event { found: false, .. }
        | FoundPart::Seal(false) => ReadbackNext::Missing,
    }
}

/// Rule — The children of a commit are stored only when both rows are, each exactly as it was written. The Agent is compared only after its Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(stored =>
    requires
        worktree.0 is Some ==> same_worktree.requires((worktree.0->0, worktree.1)) && one_comparison(same_worktree, worktree.0->0, worktree.1),
        agent.0 is Some ==> same_agent.requires((agent.0->0, agent.1)) && one_comparison(same_agent, agent.0->0, agent.1),
    ensures stored_children_rule(worktree, same_worktree, agent, same_agent, stored)
))]
pub fn child_rows_are_stored<W, A>(
    worktree: (Option<&W>, &W),
    same_worktree: impl FnOnce(&W, &W) -> bool,
    agent: (Option<&A>, &A),
    same_agent: impl FnOnce(&A, &A) -> bool,
) -> bool {
    row_is_stored(worktree.0, worktree.1, same_worktree)
        && row_is_stored(agent.0, agent.1, same_agent)
}
