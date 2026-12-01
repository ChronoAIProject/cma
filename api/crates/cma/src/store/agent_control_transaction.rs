//! Majority-durable Mongo execution for agent control plans.

use std::time::Duration;

use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStoreError, AgentDeleteRequest, AgentStopRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;

use super::agent_control_lineage::{
    fence_control_lineage, load_control_snapshot, ControlSnapshot, LineageError,
};
use super::agent_control_receipt::{ControlOperation, ControlRequest};
use super::agent_log_integrity::carry_integrity_for_revision;
use super::agents::agent_replacement_fields;
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

const CONTROL_ATTEMPTS: usize = 8;
const CONTROL_WRITER_WAIT: Duration = Duration::from_secs(5);
pub(super) const CONTROL_UNCLAIMED: &str = "unclaimed";
pub(in crate::store) mod delete;
pub(super) mod restart;
pub(super) mod restart_cancel;
pub(super) mod restart_dispatch;
mod restart_publication;
mod restart_receipt;
pub(super) mod restart_teardown;
mod stop;
pub(super) use restart::schedule_restart;
pub(super) use restart_dispatch::{
    live_restart_expression as restart_live_lease_expression, load_restart_connection,
    load_restart_work, prepare_restart_dispatch,
};

enum ApplyError {
    Domain(AgentControlStoreError),
    Driver(mongodb::error::Error),
}

impl From<LineageError> for ApplyError {
    fn from(error: LineageError) -> Self {
        match error {
            LineageError::Domain(error) => Self::Domain(error),
            LineageError::ReceiptCorrupt(detail) => {
                Self::Domain(AgentControlStoreError::Corrupt(detail))
            }
            LineageError::Driver(error) => Self::Driver(error),
        }
    }
}

pub(super) async fn schedule_stop(
    store: &MongoSandboxStore,
    request: AgentStopRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Stop(request)).await
}

pub(super) async fn schedule_delete(
    store: &MongoSandboxStore,
    request: AgentDeleteRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Delete(request)).await
}

async fn reconcile_control(
    store: &MongoSandboxStore,
    operation: &ControlOperation,
    expected: &Agent,
    recorded: Option<&restart_publication::RecordedRestart>,
    snapshot_time: mongodb::bson::Timestamp,
    commit_error: mongodb::error::Error,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(unavailable)?;
    let snapshot = load_control_snapshot(store, operation.request.target(), &mut session, true)
        .await
        .map_err(|error| reconciliation_error(error, &commit_error))?;
    if !control_snapshot_matches(operation, expected, &snapshot) {
        return Err(unknown_control(commit_error));
    }
    if let Some(recorded) = recorded {
        recorded.verify(store, &mut session).await?;
    }
    Ok(AgentControlResult::Scheduled(snapshot.agent))
}

pub(super) fn control_snapshot_matches(
    operation: &ControlOperation,
    expected: &Agent,
    snapshot: &ControlSnapshot,
) -> bool {
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        AgentStatus,
    };

    let current = &snapshot.agent;
    let canonical_kind = match (&operation.request, expected.status) {
        (ControlRequest::Stop(_), AgentStatus::Stopping) => Some(MajorOpKind::StopAgent),
        (ControlRequest::Delete(_), AgentStatus::Deleting | AgentStatus::Deleted) => {
            Some(MajorOpKind::DeleteAgent)
        }
        _ => None,
    };
    if let Some(kind) = canonical_kind {
        let Ok(lease) = snapshot
            .row
            .get_document("op_lease")
            .map(|row| row.clone())
            .ok()
            .map(mongodb::bson::deserialize_from_document::<ActiveOpLease>)
            .transpose()
        else {
            return false;
        };
        let Some(lease) = lease else {
            return false;
        };
        let mut admission = expected.clone();
        let Some(revision) = operation.request.target().expected_revision.checked_add(1) else {
            return false;
        };
        admission.revision = revision;
        if current.status == AgentStatus::Deleted
            && !delete::has_settled_agent_delete(&snapshot.row, current)
        {
            return false;
        }
        return lease.op_id == operation.id()
            && lease.op_kind == kind
            && operation.was_recorded(&snapshot.receipts, &admission)
            && same_agent_incarnation(current, expected)
            && current.revision >= expected.revision
            && (current == expected
                || matches!(
                    (kind, current.status),
                    (MajorOpKind::StopAgent, AgentStatus::Stopped)
                        | (MajorOpKind::DeleteAgent, AgentStatus::Deleted)
                ));
    }
    operation.was_recorded(&snapshot.receipts, expected)
        && same_agent_incarnation(current, expected)
        && current.revision >= expected.revision
        && (current == expected || operation.request.durable_replay(current, expected))
}

pub(super) fn same_agent_incarnation(current: &Agent, expected: &Agent) -> bool {
    current.id == expected.id
        && current.worktree_id == expected.worktree_id
        && current.workspace_id == expected.workspace_id
        && current.sandbox_id == expected.sandbox_id
        && current.owner == expected.owner
        && current.creation_key == expected.creation_key
        && current.creation_fingerprint == expected.creation_fingerprint
        && current.profile == expected.profile
        && current.created_at == expected.created_at
        && current.origin == expected.origin
}

fn store_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::NotFound => AgentControlStoreError::NotFound,
        SandboxStoreError::Corrupt(detail) => AgentControlStoreError::Corrupt(detail),
        other => AgentControlStoreError::Unavailable(other.to_string()),
    }
}

fn unavailable(error: mongodb::error::Error) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(error.to_string())
}

pub(super) fn reconciliation_error(
    error: LineageError,
    commit_error: &mongodb::error::Error,
) -> AgentControlStoreError {
    match error {
        LineageError::ReceiptCorrupt(detail) => AgentControlStoreError::Corrupt(detail),
        LineageError::Domain(_) => unknown_control(commit_error),
        LineageError::Driver(error) => AgentControlStoreError::Unavailable(format!(
            "agent control commit remained unknown: {commit_error}; reconciliation failed: {error}"
        )),
    }
}

fn unknown_control(error: impl std::fmt::Display) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(format!("agent control commit remained unknown: {error}"))
}
