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
pub(super) mod restart_publication;
mod restart_receipt;
pub(super) mod restart_teardown;
pub(in crate::store) mod stop;
pub(in crate::store) mod undispatched;
pub(super) use restart::schedule_restart;
pub(super) use restart_dispatch::{
    live_restart_expression as restart_live_lease_expression, load_restart_connection,
    load_restart_work, prepare_restart_dispatch,
};

mod retry;

const RETRY_FIELD: &str = "agent_control_retry";

async fn legacy_publication_matches(
    store: &MongoSandboxStore,
    row: &mongodb::bson::Document,
    expected: Option<&layer2_core::sandbox::AgentLogEntry>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, SandboxStoreError> {
    use crate::store::{
        agent_log::{log_id, read_entry},
        agent_log_integrity::parse_integrity,
    };
    use mongodb::{
        bson::{Document, RawDocumentBuf},
        options::ReadConcern,
    };
    use sha2::Digest;

    let Some(proof) = parse_integrity(row)? else {
        return Ok(false);
    };
    let retry = row
        .get_document(RETRY_FIELD)
        .map_err(|_| SandboxStoreError::Corrupt("Agent retry receipt missing".into()))?;
    if retry
        .get_binary_generic("published_raw_tail_hash")
        .ok()
        .map(Vec::as_slice)
        != Some(proof.head_hash.as_slice())
    {
        return Ok(false);
    }
    let Some(expected) = expected else {
        return Ok(proof.head_seq == 0);
    };
    let raw = store.agent_log.clone_with_type::<RawDocumentBuf>()
        .find_one(doc! {"_id": log_id(&expected.agent_id, expected.seq), "agent_id": expected.agent_id.as_str()})
        .session(session).read_concern(ReadConcern::snapshot()).await.map_err(database_error)?;
    let Some(raw) = raw else { return Ok(false) };
    let document =
        Document::try_from(&raw).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let raw_hash: [u8; 32] = sha2::Sha256::digest(raw.as_bytes()).into();
    Ok(proof.head_seq == expected.seq
        && raw_hash == proof.head_hash
        && read_entry(&document)? == *expected)
}

fn retry_capacity(
    agent: &Agent,
    row: &mongodb::bson::Document,
    observed_tail: Option<&layer2_core::sandbox::AgentLogEntry>,
    logs: &[layer2_core::sandbox::AgentLogEntry],
) -> Result<crate::store::agent_log_integrity::AppendCapacity, SandboxStoreError> {
    use crate::store::agent_log_integrity::{
        parse_integrity, AppendCapacity, NORMAL_AGENT_LOG_BYTES, NORMAL_AGENT_LOG_ENTRIES,
    };
    use layer2_core::sandbox::{store::AGENT_LOG_CAPACITY_FAILURE, AgentLogKind};
    if agent.conversation.last_seq >= NORMAL_AGENT_LOG_ENTRIES
        || observed_tail.is_some_and(|entry| {
            matches!(&entry.kind, AgentLogKind::LifecycleCapacityExhausted { failure }
                if failure.class == AGENT_LOG_CAPACITY_FAILURE)
        })
    {
        return Ok(AppendCapacity::StopOrFailure);
    }
    if let Some(entry) = logs.first() {
        let mut active_turn = agent.conversation.active_turn;
        let bytes = mongodb::bson::serialize_to_vec(
            &crate::store::agent_log_codec::turn_log_document(entry, &mut active_turn)?,
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
        .len();
        // This is only a scan attribution hint. The complete audit below must
        // qualify or quarantine malformed integrity metadata in its own transaction.
        if parse_integrity(row).ok().flatten().is_some_and(|proof| {
            proof.head_seq == agent.conversation.last_seq
                && proof.bound_agent_revision == agent.revision
                && proof.encoded_bytes.saturating_add(bytes) > NORMAL_AGENT_LOG_BYTES
        }) {
            return Ok(AppendCapacity::StopOrFailure);
        }
    }
    Ok(AppendCapacity::Normal)
}

// A single capacity marker preserves the terminal publication reserve on
// arbitrarily many receiver retries, including changed adapter failures.
fn select_capacity_marker(
    agent: &Agent,
    next: &mut Agent,
    observed_tail: Option<&layer2_core::sandbox::AgentLogEntry>,
    logs: &mut Vec<layer2_core::sandbox::AgentLogEntry>,
) {
    use layer2_core::sandbox::{store::AGENT_LOG_CAPACITY_FAILURE, AgentLogKind, TypedFailure};
    if observed_tail.is_some_and(|entry| {
        matches!(&entry.kind, AgentLogKind::LifecycleCapacityExhausted { failure }
            if failure.class == AGENT_LOG_CAPACITY_FAILURE)
    }) {
        logs.clear();
        next.conversation.last_seq = agent.conversation.last_seq;
    } else if let Some(entry) = logs.first_mut() {
        entry.kind = AgentLogKind::LifecycleCapacityExhausted {
            failure: TypedFailure {
                class: AGENT_LOG_CAPACITY_FAILURE.into(),
                detail: "Agent history has reached its normal capacity. Cleanup remains pending."
                    .into(),
            },
        };
    }
}

fn retry_delay(base: Duration, attempts: u32) -> Duration {
    let base = base.max(Duration::from_secs(1));
    base.saturating_mul(1_u32 << attempts.min(4))
        .min(Duration::from_secs(300).max(base))
}

fn database_error(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn guard_error(error: cma_am_mongo_primitives::guarded::GuardedWriteError) -> SandboxStoreError {
    use cma_am_mongo_primitives::guarded::GuardedWriteError;
    match error {
        GuardedWriteError::Mongo(error) => database_error(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
    }
}

pub(super) enum ApplyError {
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
    recorded: &[restart_publication::RecordedRestart],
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
    for recorded in recorded {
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
            .cloned()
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

fn advance_fence(fence: u64) -> Result<u64, ApplyError> {
    fence
        .checked_add(1)
        .filter(|next| i64::try_from(*next).is_ok())
        .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))
}
