//! Single-update segmented Agent retirement publication for ordered bulk batches.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
    DeterministicKeyTree,
};
use mongodb::bson::{doc, Bson, Document};

use crate::{
    agent_log_codec::log_event,
    agent_log_segments::{
        capture::{self, CaptureScope, PrefetchedSegmentedCapture},
        publication,
        writer_commit::{
            self, rules::adoption_fits, AggregateUpdate, PublicationInput, QueuedWrites,
        },
        writer_plan::AppendCapacity,
        TransactionLogError,
    },
    sandbox_storage::agent_records::agent_replacement_fields,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    lease_of, retirement_closes, retirement_condition, retirement_fence, retirement_settlement,
    ClosingEntry, FenceCell, FenceRefusal, LeaseCell, RetirementFacts, RetirementSettlement,
    StoredLease,
};

/// One retired Agent, its last log entries and the lease of the operation that retires it.
pub struct RetirementPublication<'a> {
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub lease: Document,
}

/// Prepare and queue a segmented Agent retirement onto the caller's ordered
/// `bulk_write` batch, merging lease preemption, aggregate deletion, and
/// optional `agent_settled_operation` into ONE `agents.update_one`.
// formal: core — Refuse a second retirement, take the next fence and queue the closing publication against the read row. | MongoDB driver, BSON and typed equality | The caller's transaction runs the batch, and the writer guards the Agent row itself. Also decided by agent_log_segments::conversation::retirement::rules::retirement_fence, agent_log_segments::conversation::retirement::rules::retirement_condition, agent_log_segments::conversation::retirement::rules::retirement_settlement, agent_log_segments::writer_commit::rules::adoption_fits. | agent_log_segments::conversation::retirement::rules::retirement_closes
pub async fn plan_retirement<A: Sync, P: ReadPort, B>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    retirement: RetirementPublication<'_>,
    agent_row: &Document,
    prefetched: Option<PrefetchedSegmentedCapture>,
    include_settlement: bool,
    writes: QueuedWrites<'_, B>,
) -> Result<(u64, u64), TransactionLogError> {
    let RetirementPublication {
        current,
        next,
        logs,
        mut lease,
    } = retirement;
    let terminal = logs.last();
    let op_id = lease.get_str("op_id").ok().map(str::to_owned);
    let facts = RetirementFacts {
        agent: current.id.as_str(),
        entry: terminal.map(|entry| ClosingEntry {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            event: log_event(&entry.kind),
        }),
        head: next.conversation.last_seq,
        status: next.status,
        active_turn: next.conversation.active_turn.is_some(),
        operation: op_id.as_ref().map(|id| id.as_bytes()),
        stored_status: agent_row.get_str("status").ok(),
    };
    let (true, Some(terminal), Some(op_id)) = (retirement_closes(facts), terminal, op_id) else {
        return Err(SandboxStoreError::Conflict.into());
    };
    let fence = retirement_fence(stored_lease(agent_row)).map_err(refused_fence)?;
    let next_fence = u64::try_from(fence.next)
        .map_err(|_| SandboxStoreError::Corrupt("invalid op_fence".into()))?;

    let captured =
        capture::capture_transaction_segmented_row(store, current, agent_row, prefetched, scope)
            .await?;
    if !adoption_fits::<()>(captured.format(), None) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let operation = publication::PublicationIdentity {
        key: DeterministicKeyTree::new(current.id.as_str(), &op_id, next_fence)
            .supervisor_operation_key("agent_retirement_log")
            .as_str()
            .to_owned(),
        fingerprint: publication::request_digest(&(
            &op_id,
            current.revision,
            current.conversation.last_seq,
            logs,
        ))?,
        appended_at: terminal.appended_at.clone(),
    };
    let prepared = writer_commit::prepare(
        store,
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current,
            next,
            logs,
            capacity: AppendCapacity::Delete,
            result_digest: publication::result_digest(&(next, logs))?,
        },
        None,
        None,
    )
    .await?;

    lease.insert("op_fence", fence.next);
    let mut fields = agent_replacement_fields(next)?;
    fields.insert("op_lease", lease);
    match retirement_settlement(include_settlement, next.revision) {
        RetirementSettlement::Unasked => {}
        RetirementSettlement::Observed(revision) => {
            fields.insert(
                "agent_settled_operation",
                doc! {
                    "operation_id": &op_id,
                    "op_fence": fence.next,
                    "observation_generation": revision,
                },
            );
        }
        RetirementSettlement::Overflow => {
            let overflow = "Agent retirement revision overflow";
            return Err(SandboxStoreError::Corrupt(overflow.into()).into());
        }
    }
    let condition = retirement_condition(fence.current);
    let filter = doc! {
        condition.fence.0: condition.fence.1,
        condition.closed.0: { "$nin": condition.closed.1.to_vec() },
    };
    writer_commit::plan_persist_writes(
        store,
        scope,
        prepared,
        AggregateUpdate { filter, fields },
        writes,
    )?;
    Ok((next_fence, terminal.seq))
}

/// The operation lease of the stored row, before anything is decided about it.
// formal: core — Name the BSON type of the lease and of its fence, with the fence value. | BSON | Every value is passed as stored and the answer is returned unchanged. | agent_log_segments::conversation::retirement::rules::lease_of
pub fn stored_lease(row: &Document) -> StoredLease {
    lease_of(match row.get("op_lease") {
        None => LeaseCell::Missing,
        Some(Bson::Null) => LeaseCell::Null,
        Some(Bson::Document(lease)) => LeaseCell::Record(match lease.get("op_fence") {
            None => FenceCell::Missing,
            Some(Bson::Int32(fence)) => FenceCell::Int32(*fence),
            Some(Bson::Int64(fence)) => FenceCell::Int64(*fence),
            Some(_) => FenceCell::Other,
        }),
        Some(_) => LeaseCell::Other,
    })
}

/// The message that a refused fence has always had.
// formal: blocked — Name each refusal of a stored fence as the store error it has always been. | layer2_core SandboxStoreError | The error type of the application has no specification here. | agent_log_retirement::a_refused_fence_keeps_its_message
pub fn refused_fence(refusal: FenceRefusal) -> SandboxStoreError {
    let message = match refusal {
        FenceRefusal::InvalidFence => "invalid stored op_fence",
        FenceRefusal::InvalidLease => "invalid stored op_lease",
        FenceRefusal::Exhausted => "op_fence exceeds the BSON integer range",
    };
    SandboxStoreError::Corrupt(message.into())
}
