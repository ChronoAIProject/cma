//! Ordinary Workspace transaction query and terminal write plans.

use super::create_workspace_publication::WorkspaceTerminalSelection;
use cma_sandbox_domain::lease::{ActiveOpLease, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_write_frame_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspacePublicationGuard<'a, W, T> {
    pub workspace: &'a str,
    pub from: &'static str,
    pub kind: &'static str,
    pub revision: i64,
    pub operation: &'a str,
    pub member: &'a str,
    pub phase: OpExecPhase,
    pub fence: u64,
    pub deadline_at_ms: i64,
    pub clock_comparison: &'static str,
    pub clock_conversion: &'static str,
    pub server_clock: &'static str,
    pub lease_clock_field: &'static str,
    pub deadline_clock_field: Option<&'static str>,
    pub work: W,
    pub target: T,
    pub cleanup_execution_field: &'static str,
    pub cleanup_admission_field: &'static str,
    pub cleanup_exists: bool,
}

// Rule — The guarded publication query carries the exact selected Workspace revision, ordinary authority, numbered lease and pinned target, with both cleanup exclusions. The numbered lease always uses strict server time, and only Ready or executing removal also applies the strict execution deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures workspace_publication_guard_result(workspace, revision, lease, selection, work, target, guard)))]
pub fn workspace_publication_guard<'a, F, W, T>(
    workspace: &'a str,
    revision: i64,
    lease: &'a ActiveOpLease,
    selection: &WorkspaceTerminalSelection<F>,
    work: W,
    target: T,
) -> WorkspacePublicationGuard<'a, W, T> {
    let lease = lease.observe();
    let (from, kind, deadline_clock_field) = match selection {
        WorkspaceTerminalSelection::Ready => (
            "preparing",
            "create_workspace",
            Some("$op_lease.deadline_at_ms"),
        ),
        WorkspaceTerminalSelection::Failed(_) => ("preparing", "create_workspace", None),
        WorkspaceTerminalSelection::Removed => (
            "removing",
            "remove_workspace",
            if matches!(lease.phase, OpExecPhase::FencingRollback) {
                None
            } else {
                Some("$op_lease.deadline_at_ms")
            },
        ),
    };
    WorkspacePublicationGuard {
        workspace,
        from,
        kind,
        revision,
        operation: lease.id,
        member: lease.owner,
        phase: lease.phase,
        fence: lease.fence,
        deadline_at_ms: lease.deadline_ms,
        clock_comparison: "$lt",
        clock_conversion: "$toLong",
        server_clock: "$$NOW",
        lease_clock_field: "$op_lease.lease_until_ms",
        deadline_clock_field,
        work,
        target,
        cleanup_execution_field: "channel_reuse_cleanup_execution",
        cleanup_admission_field: "owned_workspace_cleanup_admission_v1",
        cleanup_exists: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceDiscardWitness<D, E> {
    Unread,
    Read(Result<D, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceTerminalWrite<D, E> {
    ReadDiscarded {
        fields: D,
        field: &'static str,
    },
    Discard {
        fields: D,
        retained: D,
        retained_field: &'static str,
        unset_lease: &'static str,
        unset_claim: &'static str,
        unset_target: &'static str,
        unset_pod: &'static str,
    },
    Fenced {
        fields: D,
        unset_pod: &'static str,
    },
    Corrupt(E),
}

// Rule — Ready and Removed apply the selected replacement through the fenced transition without reading a discarded lease. Failed first reads the old numbered lease, keeps any read error, and writes the exact old witness while clearing all four custody fields.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_terminal_write_result(selection, fields, witness, action)))]
pub fn workspace_terminal_write<F, D, E>(
    selection: &WorkspaceTerminalSelection<F>,
    fields: D,
    witness: WorkspaceDiscardWitness<D, E>,
) -> WorkspaceTerminalWrite<D, E> {
    if !matches!(selection, WorkspaceTerminalSelection::Failed(_)) {
        return WorkspaceTerminalWrite::Fenced {
            fields,
            unset_pod: "workspace_effect_predecessor_pod_v1",
        };
    }
    match witness {
        WorkspaceDiscardWitness::Unread => WorkspaceTerminalWrite::ReadDiscarded {
            fields,
            field: "op_lease",
        },
        WorkspaceDiscardWitness::Read(Err(error)) => WorkspaceTerminalWrite::Corrupt(error),
        WorkspaceDiscardWitness::Read(Ok(retained)) => WorkspaceTerminalWrite::Discard {
            fields,
            retained,
            retained_field: "discarded_initialization_lease",
            unset_lease: "op_lease",
            unset_claim: "workspace_operation_claim",
            unset_target: "workspace_effect_target",
            unset_pod: "workspace_effect_predecessor_pod_v1",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceFencedWrite {
    Applied,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceWriteObservation<D, E> {
    Discard(Result<u64, D>),
    Fenced(Result<WorkspaceFencedWrite, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceWriteFailure<D, E> {
    Conflict,
    Driver(D),
    Guard(E),
}

// Rule — Append the terminal event only after exactly one discard matched or an applied fenced transition. Preserve the original driver or guard error, and refuse both nonmatching counts and stale or superseded fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_terminal_ack_result(observed, result)))]
pub fn workspace_terminal_ack<D, E>(
    observed: WorkspaceWriteObservation<D, E>,
) -> Result<(), WorkspaceWriteFailure<D, E>> {
    match observed {
        WorkspaceWriteObservation::Discard(Err(error)) => Err(WorkspaceWriteFailure::Driver(error)),
        WorkspaceWriteObservation::Fenced(Err(error)) => Err(WorkspaceWriteFailure::Guard(error)),
        WorkspaceWriteObservation::Discard(Ok(1))
        | WorkspaceWriteObservation::Fenced(Ok(WorkspaceFencedWrite::Applied)) => Ok(()),
        _ => Err(WorkspaceWriteFailure::Conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceCommitReadback<T, D, E> {
    Compare { observed: T, commit_error: E },
    ReadFailed(D),
    Absent(E),
}

// Rule — Keep a majority read or decode error as its exact observed error; an absent row preserves the original uncertain commit error. Only a found decoded row reaches whole-record comparison with that same commit error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_commit_readback_result(observed, original, action)))]
pub fn workspace_commit_readback<T, D, E>(
    observed: Result<Option<T>, D>,
    original: E,
) -> WorkspaceCommitReadback<T, D, E> {
    match observed {
        Err(error) => WorkspaceCommitReadback::ReadFailed(error),
        Ok(None) => WorkspaceCommitReadback::Absent(original),
        Ok(Some(observed)) => WorkspaceCommitReadback::Compare {
            observed,
            commit_error: original,
        },
    }
}
