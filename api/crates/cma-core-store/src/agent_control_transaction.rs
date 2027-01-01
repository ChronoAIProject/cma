//! What every Agent control transaction shares: its errors, its next fence, the Agent and lease that its writes name, and what an unknown commit left behind.
use crate::{
    agent_control_errors::{store_error, unavailable, unknown_control},
    agent_control_lineage::{
        has_settled_agent_delete,
        snapshot::{load_control_snapshot, ControlSnapshot, LineageError, LineageReaders},
    },
    agent_control_receipt::ControlOperation,
    agent_control_retry::published_head_matches,
    agent_log_reads::transaction_error,
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort},
    agent_log_storage::{legacy_proof::trusted_summary_and_tail_at_head, parse_integrity},
    agent_restart_receipt::RecordedRestart,
    agent_stop_evidence::rules::required_value,
    control_publication_error::{rules::ControlFailure, PublicationError},
    guarded::GuardedWriteError,
    CoreStore,
};
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::lease::MajorOpKind;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentControlResult, AgentControlStoreError, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::{
    bson::{deserialize_from_document, doc, Bson, Document, Timestamp},
    error::Error,
    ClientSession,
};
use std::time::Duration;

pub mod publication;
pub mod restart_admission;
pub mod restart_dispatch;
pub mod restart_pin;
pub mod restart_plan;
pub mod restart_rollback;
pub mod rules;
use rules::{
    control_kept, held_operation, held_outcome, held_receipt, next_control_fence, origin_guard,
    proved_tail_kept, renewed_agent, reservation_of, reserved_successor, same_incarnation,
    workflow_outcome, AgentState, Incarnation, OriginGuard, ScheduledControl, StoredReservation,
};

pub const CONTROL_ATTEMPTS: usize = 8;
pub const CONTROL_WRITER_WAIT: Duration = Duration::from_secs(5);
/// The holder of a scheduled operation that no worker has claimed yet.
pub const CONTROL_UNCLAIMED: &str = "unclaimed";

/// The fields of a lease that a renewal never changes.
const HELD_FIELDS: [&str; 6] = [
    "op_id",
    "op_kind",
    "op_fence",
    "owner_member",
    "deadline_at_ms",
    "phase",
];

/// Why one attempt of a control transaction ended.
#[derive(Debug)]
pub enum ApplyError {
    Domain(AgentControlStoreError),
    Driver(Error),
}

impl From<LineageError> for ApplyError {
    // formal: blocked — Give each refusal of the lineage its control error. | Layer 2 control error and MongoDB driver error | The verifier does not see either error; the test names every variant. | control_transaction::each_refusal_keeps_its_kind_and_text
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

impl From<PublicationError> for ApplyError {
    // formal: core — Turn the exact retained publication outcome into the local control error. | Driver and domain error types | Invoke the proved routing, then use the original control mapping. | control_publication_error::rules::control_failure
    fn from(error: PublicationError) -> Self {
        match error.into_control() {
            ControlFailure::TurnUnsettled => {
                Self::Domain(AgentControlStoreError::RestartTurnUnsettled)
            }
            ControlFailure::Conflict => Self::Domain(AgentControlStoreError::Conflict),
            ControlFailure::Domain(error) => Self::Domain(store_error(error)),
            ControlFailure::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<GuardedWriteError> for ApplyError {
    // formal: blocked — Keep a driver error and report an invalid guard as corruption. | MongoDB driver error | The verifier does not see either error; the test names both. | control_transaction::each_refusal_keeps_its_kind_and_text
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(detail) => {
                Self::Domain(AgentControlStoreError::Corrupt(detail))
            }
        }
    }
}

// formal: core — Allocate the next fence of a control, or refuse it as a conflict. | Layer 2 control error | The refusal is a fixed error. | agent_control_transaction::rules::next_control_fence
pub fn advance_fence(fence: u64) -> Result<u64, ApplyError> {
    next_control_fence(fence).ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))
}

/// Report whether a stored retry still ends the proved legacy log of this Agent.
// formal: core — Compare the last proved entry with the one that the caller observed. | MongoDB driver and BSON document | A missing proof or another published head ends the check before the log is read. Also decided by agent_control_retry::rules::digest_kept and agent_log_storage::legacy_proof::rules::anchor_current. | agent_control_transaction::rules::proved_tail_kept
pub async fn legacy_publication_matches<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    expected: Option<&AgentLogEntry>,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let Some(proof) = parse_integrity(row)? else {
        return Ok(false);
    };
    if !published_head_matches(row, &proof)? {
        return Ok(false);
    }
    let qualified = trusted_summary_and_tail_at_head(store, agent, row, session)
        .await
        .map_err(transaction_error)?;
    let proved = qualified.as_ref().map(|(_, tail)| tail.as_ref());
    Ok(proved_tail_kept(proved, expected, |stored, observed| {
        stored == observed
    }))
}

/// Read what an unknown commit left behind, at the time of that commit.
// formal: core — Accept the control only while its Agent keeps it, then only with every published restart. | MongoDB driver and Layer 2 Agent | Read one snapshot at the commit's own time; any refusal keeps the text of the commit. Also decided by agent_control_transaction::rules::held_outcome, agent_control_transaction::rules::workflow_outcome and agent_log_segments::writer_commit::rules::stored_exactly. | agent_control_transaction::rules::held_receipt
pub async fn reconcile_control<A: Sync, P: ReadPort>(
    store: (AgentLogs<'_, A, P>, &CoreStore),
    readers: LineageReaders,
    (operation, expected): (&ControlOperation, &Agent),
    recorded: &[RecordedRestart],
    snapshot_time: Timestamp,
    commit_error: Error,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let (log, core) = store;
    let mut session = log
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(unavailable)?;
    let target = operation.request.target();
    let snapshot = load_control_snapshot(core, readers, target, &mut session, true)
        .await
        .map_err(|error| reconciliation_error(error, &commit_error))?;
    if !control_snapshot_matches(operation, expected, &snapshot) {
        return Err(unknown_control(commit_error));
    }
    for recorded in recorded {
        recorded.verify(log, &mut session).await?;
    }
    Ok(AgentControlResult::Scheduled(snapshot.agent))
}

/// Report whether the Agent of this snapshot still keeps the control that was scheduled.
// formal: core — A Stop or Delete under way needs its operation and its first receipt; every other control needs its workflow. | Layer 2 Agent and Serde decoder | An unreadable operation refuses. Also decided by agent_control_transaction::rules::held_operation, agent_control_transaction::rules::held_receipt, agent_control_transaction::rules::held_outcome, agent_control_transaction::rules::workflow_outcome and agent_control_receipt::rules::receipt_replayed. | agent_control_transaction::rules::control_kept
pub fn control_snapshot_matches(
    operation: &ControlOperation,
    expected: &Agent,
    snapshot: &ControlSnapshot,
) -> bool {
    let current = &snapshot.agent;
    let request = &operation.request;
    let recorded = |revision| {
        let mut scheduled = expected.clone();
        scheduled.revision = revision;
        operation.was_recorded(&snapshot.receipts, &scheduled)
    };
    let same = || same_agent_incarnation(current, expected);
    let Some(held) = held_operation(request.kind(), expected.status) else {
        return control_kept(Some(expected.revision), recorded, same, || {
            workflow_outcome(
                current.revision,
                expected.revision,
                || current == expected,
                || request.durable_replay(current, expected),
            )
        });
    };
    let lease = stored_lease(&snapshot.row);
    let control = ScheduledControl {
        kind: request.kind(),
        operation: operation.id(),
        target_revision: request.target().expected_revision,
    };
    let stored = lease.as_ref().map(operation_view);
    let states = (state(current), state(expected));
    let revision = held_receipt(held, &control, stored, states);
    control_kept(revision, recorded, same, || {
        held_outcome(
            held,
            current.status,
            || has_settled_agent_delete(&snapshot.row, current),
            || current == expected,
        )
    })
}

// formal: blocked — Decode the operation of one row. | BSON getters and Serde decoder | A missing or unreadable operation is absent. | control_transaction::a_scheduled_stop_needs_its_operation_and_receipt
fn stored_lease(row: &Document) -> Option<ActiveOpLease> {
    let lease = row.get_document("op_lease").cloned().ok()?;
    deserialize_from_document(lease).ok()
}

// formal: blocked — Borrow the ID and the kind of one operation. | Layer 2 lease | Both values are passed unchanged. | control_transaction::a_scheduled_stop_needs_its_operation_and_receipt
fn operation_view(lease: &ActiveOpLease) -> (&str, MajorOpKind) {
    (lease.op_id.as_str(), lease.op_kind)
}

// formal: blocked — Copy the status and the revision of one Agent. | Layer 2 Agent | Both values are passed unchanged. | control_transaction::a_scheduled_stop_needs_its_operation_and_receipt
fn state(agent: &Agent) -> AgentState {
    AgentState {
        status: agent.status,
        revision: agent.revision,
    }
}

/// Report whether two reads show one Agent from the same creation.
// formal: core — Compare the values that never change during the life of an Agent. | Layer 2 Agent | Borrow both; profile and origin use the equality of their own types. | agent_control_transaction::rules::same_incarnation
pub fn same_agent_incarnation(current: &Agent, expected: &Agent) -> bool {
    same_incarnation(
        incarnation(current),
        incarnation(expected),
        |left, right| left == right,
        |left, right| left == right,
    )
}

// formal: blocked — Borrow the values that an Agent keeps from its creation. | Layer 2 Agent | Each value is borrowed unchanged. | control_transaction::another_agent_never_answers_for_this_one
fn incarnation(
    agent: &Agent,
) -> Incarnation<'_, layer2_core::profiles::AgentProfileSnapshot, layer2_core::sandbox::AgentOrigin>
{
    Incarnation {
        subject: crate::agent_control_lineage::subject(agent),
        creation_key: &agent.creation_key,
        creation_fingerprint: &agent.creation_fingerprint,
        created_at: &agent.created_at,
        profile: &agent.profile,
        origin: &agent.origin,
    }
}

// formal: blocked — Keep damaged receipts, and report every other failure under the unknown commit. | Layer 2 control error and Rust formatting | The verifier does not see either error; the test names every variant. | control_transaction::an_unknown_commit_keeps_its_text
pub fn reconciliation_error(error: LineageError, commit_error: &Error) -> AgentControlStoreError {
    match error {
        LineageError::ReceiptCorrupt(detail) => AgentControlStoreError::Corrupt(detail),
        LineageError::Domain(_) => unknown_control(commit_error),
        LineageError::Driver(error) => AgentControlStoreError::Unavailable(format!(
            "agent control commit remained unknown: {commit_error}; reconciliation failed: {error}"
        )),
    }
}

/// Report whether this is the expected Agent, with no change but a renewal of its lease.
// formal: core — Accept a renewed lease and no other change. | Layer 2 Agent | Put the expected lease into a copy and compare both Agents. | agent_control_transaction::rules::renewed_agent
pub fn same_agent_with_renewed_lease(
    current: &Agent,
    expected: &Agent,
    lease: &ActiveOpLease,
) -> bool {
    let held = expected.operation_lease();
    renewed_agent(current.operation_lease(), lease, held, || {
        let mut normalized = current.clone();
        normalized.hydrate_operation_lease(held.cloned());
        normalized == *expected
    })
}

/// Name every field of this lease in the filter and return the lower bound of its expiry.
// formal: core — Select the operation by every field that a renewal keeps, and its expiry by a lower bound. | BSON encoder | A lease without one of the fixed fields is a conflict. | agent_control_transaction::rules::origin_guard
pub fn insert_renewed_lease_filter(
    filter: &mut Document,
    lease: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let Bson::Document(document) = record_bson(lease).map_err(SandboxStoreError::Corrupt)? else {
        return Err(SandboxStoreError::Corrupt(
            "op_lease is not a document".into(),
        ));
    };
    for key in HELD_FIELDS {
        let value = document
            .get(key)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)?;
        filter.insert(format!("op_lease.{key}"), value);
    }
    let origin = match origin_guard(document.get("admitted_fence").cloned()) {
        OriginGuard::Equal(fence) => fence,
        OriginGuard::Absent => Bson::Document(doc! {"$exists": false}),
    };
    filter.insert("op_lease.admitted_fence", origin);
    Ok(doc! {"$gte": ["$op_lease.lease_until_ms", lease.lease_until_ms]})
}

/// Raise a successor above the fence that the ended operation reserved for it.
// formal: core — Refuse a reservation of this operation without a usable fence as a conflict. | BSON document access | A Start keeps its reservation for the purge. A Restart keeps it in its rollback, or in the end of that rollback. Also decided by agent_control_transaction::rules::reservation_of and agent_stop_evidence::rules::required_value. | agent_control_transaction::rules::reserved_successor
pub fn successor_fence(
    row: &Document,
    previous: &ActiveOpLease,
    successor: u64,
) -> Result<u64, ApplyError> {
    let finished = row.get_document("agent_restart_rollback_finality").ok();
    let reservation = reservation_of(
        previous.op_kind,
        row.get("startup_purge_reservation"),
        row.get("restart_rollback_reservation"),
        finished.and_then(|witness| witness.get("reservation")),
    );
    let fence = reserved_successor(
        stored_reservation(reservation),
        &previous.op_id,
        previous.op_fence,
        successor,
    );
    let refused = ApplyError::Domain(AgentControlStoreError::Conflict);
    required_value(fence, refused)
}

// formal: blocked — Read the operation and the fence of a reservation, and keep an absent field apart from one that is no document. | BSON document access | Text and number are read by their own type only. | restart_admission::a_reservation_is_read_by_its_own_types
fn stored_reservation(reservation: Option<&Bson>) -> StoredReservation<'_> {
    let Some(reservation) = reservation else {
        return StoredReservation::Absent;
    };
    match reservation.as_document() {
        None => StoredReservation::Unreadable,
        Some(named) => StoredReservation::Named {
            operation: named.get_str("operation_id").ok(),
            fence: named.get_i64("authority_fence").ok(),
        },
    }
}
