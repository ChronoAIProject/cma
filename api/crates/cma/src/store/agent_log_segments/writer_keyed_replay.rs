//! Exact single-entry replay after process restart or later head advancement.
use super::*;
use layer2_core::{sandbox::AgentLogKind, AgentId};

pub(in crate::store) async fn replay(
    store: &MongoSandboxStore,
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
    let current = read_agent(&row)?;
    let Some(receipt) = storage::keyed::read_receipt(
        &store.segment_logs.publications,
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
        .map_err(error)?;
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
    .map_err(error)?;
    found.map(Some).ok_or_else(corrupt)
}
