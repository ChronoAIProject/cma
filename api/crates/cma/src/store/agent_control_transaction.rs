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
    commit_transaction, is_transient, signed, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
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
mod retry_history;

const RETRY_FIELD: &str = "agent_control_retry";

pub(in crate::store) async fn legacy_publication_matches(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &mongodb::bson::Document,
    expected: Option<&layer2_core::sandbox::AgentLogEntry>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, SandboxStoreError> {
    use crate::store::agent_log_integrity::{
        parse_integrity, trusted_summary_and_tail_at_head, TransactionLogError,
    };

    use cma_core_store::operation_rules::control_publication_rules::{legacy_tail, LegacyTail};
    let Some(proof) = parse_integrity(row)? else {
        return Ok(matches!(
            legacy_tail(false, false, None, expected, false),
            LegacyTail::Verified
        ));
    };
    let retry = row
        .get_document(RETRY_FIELD)
        .map_err(|_| SandboxStoreError::Corrupt("Agent retry receipt missing".into()))?;
    let head = retry
        .get_binary_generic("published_raw_tail_hash")
        .ok()
        .map(Vec::as_slice)
        == Some(proof.head_hash.as_slice());
    if !matches!(
        legacy_tail(true, head, None, expected, false),
        LegacyTail::ReadTail
    ) {
        return Ok(false);
    }
    let qualified = trusted_summary_and_tail_at_head(store.logs(), agent, row, session)
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => error,
            TransactionLogError::Driver(error) => database_error(error),
        })?;
    let Some((_, tail)) = qualified.as_ref() else {
        return Ok(false);
    };
    let observed = tail.as_ref();
    Ok(matches!(
        legacy_tail(true, head, Some(observed), expected, observed == expected),
        LegacyTail::Verified
    ))
}

fn is_capacity_marker(tail: Option<&layer2_core::sandbox::AgentLogEntry>) -> bool {
    use layer2_core::sandbox::{store::AGENT_LOG_CAPACITY_FAILURE, AgentLogKind};
    tail.is_some_and(|entry| {
        matches!(&entry.kind, AgentLogKind::LifecycleCapacityExhausted { failure }
            if failure.class == AGENT_LOG_CAPACITY_FAILURE)
    })
}

fn encode_retry_pending(
    agent: &Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry],
) -> Result<Vec<mongodb::bson::RawDocumentBuf>, SandboxStoreError> {
    let mut active_turn = agent.conversation.active_turn;
    logs.iter()
        .map(|entry| {
            mongodb::bson::RawDocumentBuf::try_from(
                &cma_core_store::agent_log_codec::turn_log_document(entry, &mut active_turn)?,
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
        .collect()
}

fn legacy_capacity_hint(
    agent: &Agent,
    row: &mongodb::bson::Document,
    pending: &[mongodb::bson::RawDocumentBuf],
    retained_marker: bool,
) -> bool {
    use crate::store::agent_log_integrity::{
        parse_integrity, NORMAL_AGENT_LOG_BYTES, NORMAL_AGENT_LOG_ENTRIES,
    };
    let bytes: usize = pending.iter().map(|raw| raw.as_bytes().len()).sum();
    // Before the complete audit this is only a scan-attribution hint.
    retained_marker
        || agent.conversation.last_seq >= NORMAL_AGENT_LOG_ENTRIES
        || parse_integrity(row).ok().flatten().is_some_and(|proof| {
            proof.head_seq == agent.conversation.last_seq
                && proof.bound_agent_revision == agent.revision
                && proof.encoded_bytes.saturating_add(bytes) > NORMAL_AGENT_LOG_BYTES
        })
}

fn legacy_retry_capacity(
    summary: &crate::store::agent_log_integrity::LogSummary,
    pending: &[mongodb::bson::RawDocumentBuf],
    retained_marker: bool,
) -> Result<crate::store::agent_log_integrity::AppendCapacity, SandboxStoreError> {
    use crate::store::agent_log_integrity::{ensure_append_capacity, AppendCapacity};
    if retained_marker {
        return Ok(AppendCapacity::StopOrFailure);
    }
    match ensure_append_capacity(summary, pending, AppendCapacity::Normal) {
        Ok(()) => Ok(AppendCapacity::Normal),
        Err(SandboxStoreError::AgentLogCapacityExceeded) => Ok(AppendCapacity::StopOrFailure),
        Err(error) => Err(error),
    }
}

fn segmented_retry_capacity(
    head: &crate::store::agent_log_segments::Head,
    pending: &[mongodb::bson::RawDocumentBuf],
    retained_marker: bool,
) -> crate::store::agent_log_integrity::AppendCapacity {
    use crate::store::agent_log_integrity::{
        AppendCapacity, NORMAL_AGENT_LOG_BYTES, NORMAL_AGENT_LOG_ENTRIES,
    };
    let bytes: i64 = pending.iter().map(|raw| raw.as_bytes().len() as i64).sum();
    if retained_marker
        || head.active_count.saturating_add(pending.len() as i64) > NORMAL_AGENT_LOG_ENTRIES as i64
        || head.active_bytes.saturating_add(bytes) > NORMAL_AGENT_LOG_BYTES as i64
    {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}

// A single capacity marker preserves the terminal publication reserve on
// arbitrarily many receiver retries, including changed adapter failures.
fn select_capacity_marker(
    agent: &Agent,
    next: &mut Agent,
    retained_marker: bool,
    logs: &mut Vec<layer2_core::sandbox::AgentLogEntry>,
) {
    use cma_core_store::operation_rules::control_retry_rules::{
        control_retry_capacity, RetryCapacityPlan,
    };
    use layer2_core::sandbox::{store::AGENT_LOG_CAPACITY_FAILURE, AgentLogKind, TypedFailure};

    match control_retry_capacity(
        retained_marker,
        agent.conversation.last_seq,
        logs.first_mut(),
    ) {
        RetryCapacityPlan::RestoreTail(sequence) => {
            logs.clear();
            next.conversation.last_seq = sequence;
        }
        RetryCapacityPlan::UseFirst(entry) => {
            entry.kind = AgentLogKind::LifecycleCapacityExhausted {
                failure: TypedFailure {
                    class: AGENT_LOG_CAPACITY_FAILURE.into(),
                    detail:
                        "Agent history has reached its normal capacity. Cleanup remains pending."
                            .into(),
                },
            };
        }
        RetryCapacityPlan::Keep => {}
    }
}

fn retry_publication_fields(
    agent: &Agent,
    next: &Agent,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    row: &mongodb::bson::Document,
    observed_tail: Option<&layer2_core::sandbox::AgentLogEntry>,
    logs: &[layer2_core::sandbox::AgentLogEntry],
    failure_class: &str,
) -> Result<(mongodb::bson::Document, mongodb::bson::Document, i64), SandboxStoreError> {
    use crate::store::agent_log_segments::publication;
    use mongodb::bson::Bson;

    let tail_digest = observed_tail.map(publication::result_digest).transpose()?;
    let published_digest = logs
        .last()
        .or(observed_tail)
        .map(publication::result_digest)
        .transpose()?;
    let signed = |value, label| signed(value, label).map_err(SandboxStoreError::Corrupt);
    let published_seq = signed(next.conversation.last_seq, "published retry sequence")?;
    let receipt = doc! {
        "operation_id": &lease.op_id,
        "originating_fence": signed(lease.originating_fence(), "Agent control origin")?,
        "write_fence": signed(lease.op_fence, "Agent control fence")?,
        "revision": signed(next.revision, "Agent retry revision")?,
        "tail_seq": signed(agent.conversation.last_seq, "Agent log sequence")?,
        "tail_digest": tail_digest.map(Bson::Binary), "failure_class": failure_class,
        "published_tail_seq": published_seq, "published_tail_digest": published_digest.map(Bson::Binary),
        "attempts": i64::from(next.work.attempts), "ready_at": &next.work.ready_at,
    };
    let mut fields = agent_replacement_fields(next)?;
    fields.insert(RETRY_FIELD, &receipt);
    crate::store::agent_conversation_store::carry_checkpoint_fields(row, agent, next, &mut fields)?;
    Ok((receipt, fields, published_seq))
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

// formal: no decision — Match the same Agent after compatible renewal by normalizing only its lease. Uses cma_operation_runner::fenced_timeout::control_helper_rules::renewed_control_agent.
pub(in crate::store) fn same_agent_with_renewed_lease(
    current: &Agent,
    expected: &Agent,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> bool {
    cma_operation_runner::fenced_timeout::control_helper_rules::renewed_control_agent(
        current.operation_lease(),
        lease,
        expected.operation_lease(),
        current,
        expected,
        |current, expected| {
            let mut normalized = current.clone();
            normalized.hydrate_operation_lease(expected.operation_lease().cloned());
            normalized == *expected
        },
    )
}

pub(in crate::store) fn insert_renewed_lease_filter(
    filter: &mut mongodb::bson::Document,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<mongodb::bson::Document, SandboxStoreError> {
    let mongodb::bson::Bson::Document(document) =
        super::sandbox_mongo::record_bson(lease).map_err(SandboxStoreError::Corrupt)?
    else {
        return Err(SandboxStoreError::Corrupt(
            "op_lease is not a document".into(),
        ));
    };
    use cma_core_store::operation_rules::control_publication_rules::{
        lease_filter, LeaseField, LeaseFields,
    };
    let fields = lease_filter(LeaseFields {
        id: document.get("op_id"),
        kind: document.get("op_kind"),
        fence: document.get("op_fence"),
        owner: document.get("owner_member"),
        deadline: document.get("deadline_at_ms"),
        phase: document.get("phase"),
        admitted: document.get("admitted_fence"),
        expiry: lease.lease_until_ms,
    })
    .ok_or(SandboxStoreError::Conflict)?;
    for (key, value) in fields.held {
        filter.insert(key, value.clone());
    }
    let (origin_field, origin) = fields.origin;
    match origin {
        LeaseField::Equal(value) => filter.insert(origin_field, value.clone()),
        LeaseField::Absent => filter.insert(origin_field, doc! {"$exists": false}),
    };
    let (comparison, expiry_field, minimum) = fields.minimum;
    Ok(doc! {(comparison): [expiry_field, minimum]})
}

#[cfg(test)]
mod claimed_control_tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    #[test]
    fn same_agent_accepts_only_compatible_renewal_and_identical_remaining_state() {
        let sandbox = crate::store::agent_access_fixtures::sandbox("renewal");
        let workspace = crate::store::agent_access_fixtures::workspace(&sandbox, "renewal");
        let mut expected = crate::store::agent_access_fixtures::admission(&workspace, "renewal")
            .materialize(&workspace)
            .unwrap()
            .agent;
        let lease = ActiveOpLease::successor(
            None,
            "stop".into(),
            MajorOpKind::StopAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        expected.hydrate_operation_lease(Some(lease.clone()));
        let mut current = expected.clone();
        let mut renewed = lease.clone();
        renewed.lease_until_ms += 1;
        current.hydrate_operation_lease(Some(renewed.clone()));
        assert!(same_agent_with_renewed_lease(&current, &expected, &lease));
        assert!(!same_agent_with_renewed_lease(
            &expected, &current, &renewed
        ));
        assert!(!same_agent_with_renewed_lease(&expected, &current, &lease));
        current.revision += 1;
        assert!(!same_agent_with_renewed_lease(&current, &expected, &lease));
    }
}
