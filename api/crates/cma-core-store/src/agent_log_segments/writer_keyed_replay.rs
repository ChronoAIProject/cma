//! Exact keyed publication receipt and response witness.
use super::*;
use layer2_core::{sandbox::AgentLogKind, AgentId};

// formal: open — Find the exact original receipt and require its single-entry range.
pub async fn read_receipt(
    publications: &Collection<Document>,
    id: &AgentId,
    current: &Agent,
    operation: &PublicationIdentity,
    session: &mut ClientSession,
) -> Result<Option<Publication>, SandboxStoreError> {
    let incarnation = digest::incarnation(current);
    let receipt = publications
        .find_one(doc! {
            "_id":publication::identity(id.as_str(), &incarnation, &operation.key)
        })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(driver)?;
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    let receipt = Publication::read(receipt)?;
    receipt.matches_request(current, operation)?;
    if receipt.first_seq != receipt.last_seq || receipt.last_seq - receipt.expected_seq != 1 {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(receipt))
}

// formal: open — Match the original reply payload and request timestamp before acknowledging replay.
pub fn validate_entry(
    entry: &AgentLogEntry,
    kind: &AgentLogKind,
    operation: &PublicationIdentity,
    receipt: &Publication,
) -> Result<(), SandboxStoreError> {
    if &entry.kind != kind
        || entry.appended_at != operation.appended_at
        || publication::result_digest(entry)? != receipt.result_digest
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
