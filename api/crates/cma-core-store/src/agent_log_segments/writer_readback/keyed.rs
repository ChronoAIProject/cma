//! Exact single-entry replay after process restart or later head advancement.
use super::*;
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use layer2_core::{sandbox::AgentLogKind, AgentId};

// formal: blocked — Replay one recorded entry only for its original request. | BSON and MongoDB driver | Read the receipt, the head and the single row in one snapshot session. Decided by agent_log_segments::writer_reconcile::rules::keyed_range and agent_log_segments::writer_reconcile::rules::keyed_request_matches. | agent_log_segment_readback::an_unanswered_read_never_settles_a_publication
pub async fn replay<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    operation: &PublicationIdentity,
    kind: &AgentLogKind,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    operation.validate()?;
    let mut snapshot = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(driver)?;
    let row = store
        .agents
        .find_one(doc! {"_id":id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let current = P::read_agent(&row)?;
    let Some(receipt) = storage::keyed::read_receipt(
        &store.segments.publications,
        id,
        &current,
        operation,
        &mut snapshot,
    )
    .await?
    else {
        return Ok(None);
    };
    let head = read_head(store, &row, &mut snapshot, true)
        .await
        .map_err(publication_error)?;
    verify_head(store, &receipt, &current, &head, &mut snapshot, true).await?;
    let mut found = None;
    visit_range(
        store,
        &head,
        LogRange {
            after: receipt.expected_seq as u64,
            through: receipt.last_seq as u64,
            limit: 1,
        },
        &mut snapshot,
        true,
        |entry| {
            storage::keyed::validate_entry(&entry, kind, operation, &receipt)?;
            found = Some(entry);
            Ok(())
        },
    )
    .await
    .map_err(publication_error)?;
    found.map(Some).ok_or_else(corrupt)
}
