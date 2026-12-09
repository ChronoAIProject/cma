//! Single-update segmented Agent retirement publication for ordered bulk batches.

use super::super::{
    capture::{self, CapturedFormat, PrefetchedSegmentedCapture},
    publication,
    transaction_scope::TransactionScope,
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use crate::store::{
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agents::agent_replacement_fields,
    native_retirement_action::bulk_batch::RetirementWriteBatch,
    sandbox_mongo::MongoSandboxStore,
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus},
    DeterministicKeyTree,
};
use mongodb::bson::{doc, Bson, Document};

const TERMINAL_STATUSES: [&str; 3] = ["retired", "deleted", "removed"];

pub(in crate::store) struct RetirementPublication<'a> {
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub lease: Document,
}

/// Prepare and queue a segmented Agent retirement onto the caller's ordered
/// `bulk_write` batch, merging lease preemption, aggregate deletion, and
/// optional `agent_settled_operation` into ONE `agents.update_one`.
pub(in crate::store) async fn plan_retirement(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    retirement: RetirementPublication<'_>,
    agent_row: &Document,
    prefetched: Option<PrefetchedSegmentedCapture>,
    include_settlement: bool,
    batch: &mut RetirementWriteBatch,
) -> Result<(u64, u64), TransactionLogError> {
    let RetirementPublication {
        current,
        next,
        logs,
        mut lease,
    } = retirement;
    let terminal = logs
        .last()
        .filter(|entry| {
            entry.agent_id == current.id
                && entry.seq == next.conversation.last_seq
                && matches!(entry.kind, AgentLogKind::Deleted)
        })
        .ok_or(SandboxStoreError::Conflict)?;
    if next.status != AgentStatus::Deleted || next.conversation.active_turn.is_some() {
        return Err(SandboxStoreError::Conflict.into());
    }
    let op_id = lease
        .get_str("op_id")
        .ok()
        .filter(|id| !id.is_empty())
        .ok_or(SandboxStoreError::Conflict)?
        .to_owned();
    if agent_row
        .get_str("status")
        .is_ok_and(|status| TERMINAL_STATUSES.contains(&status))
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    let current_fence = stored_fence(agent_row)?;
    let next_fence_i64 = current_fence
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| {
            SandboxStoreError::Corrupt("op_fence exceeds the BSON integer range".into())
        })?;
    let fence = u64::try_from(next_fence_i64)
        .map_err(|_| SandboxStoreError::Corrupt("invalid op_fence".into()))?;

    let captured =
        capture::capture_transaction_segmented_row(store, current, agent_row, prefetched, scope)
            .await?;
    if captured.format() != CapturedFormat::Segmented {
        return Err(SandboxStoreError::Conflict.into());
    }
    let operation = publication::PublicationIdentity {
        key: DeterministicKeyTree::new(current.id.as_str(), &op_id, fence)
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

    lease.insert("op_fence", next_fence_i64);
    let mut fields = agent_replacement_fields(next)?;
    fields.insert("op_lease", lease);
    if include_settlement {
        let revision = i64::try_from(next.revision)
            .map_err(|_| SandboxStoreError::Corrupt("Agent retirement revision overflow".into()))?;
        fields.insert(
            "agent_settled_operation",
            doc! {
                "operation_id": &op_id,
                "op_fence": next_fence_i64,
                "observation_generation": revision,
            },
        );
    }
    let filter = doc! {
        "op_lease.op_fence": current_fence,
        "status": { "$nin": TERMINAL_STATUSES },
    };
    writer_commit::plan_persist_writes(
        store,
        scope,
        prepared,
        AggregateUpdate { filter, fields },
        batch,
    )?;
    Ok((fence, terminal.seq))
}

/// Preempt a segmented child and append its terminal batch inside the
/// caller's retirement transaction with one merged `agents` update.
#[allow(dead_code)]
pub(in crate::store) async fn publish_retirement(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    retirement: RetirementPublication<'_>,
) -> Result<(u64, u64), TransactionLogError> {
    let row = scope
        .find_one(
            &store.agents,
            doc! { "_id": retirement.current.id.as_str() },
        )
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::Conflict)?;
    let mut batch = RetirementWriteBatch::with_capacity(8);
    let result = plan_retirement(store, scope, retirement, &row, None, false, &mut batch).await?;
    batch
        .execute(&store.client, scope.session())
        .await
        .map_err(|error| match error {
            crate::store::sandbox_transactions::ApplyError::Driver(driver) => {
                TransactionLogError::Driver(driver)
            }
            crate::store::sandbox_transactions::ApplyError::Domain(domain) => {
                TransactionLogError::Domain(domain)
            }
        })?;
    Ok(result)
}

fn stored_fence(document: &Document) -> Result<Option<i64>, SandboxStoreError> {
    match document.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(lease)) => {
            let fence = match lease.get("op_fence") {
                Some(Bson::Int32(value)) => i64::from(*value),
                Some(Bson::Int64(value)) => *value,
                _ => return Err(SandboxStoreError::Corrupt("invalid stored op_fence".into())),
            };
            if fence < 0 {
                return Err(SandboxStoreError::Corrupt("invalid stored op_fence".into()));
            }
            Ok(Some(fence))
        }
        _ => Err(SandboxStoreError::Corrupt("invalid stored op_lease".into())),
    }
}
