//! Exact keyed publication receipt and response witness.
use super::*;
use crate::agent_log_storage::rollout_slots::rules::slot_fingerprint_matches;
use layer2_core::{sandbox::AgentLogKind, AgentId};

// formal: core — Read the exact receipt of one key on the caller's snapshot. | BSON and MongoDB | Encode the planned ID and read concern. | agent_log_segments::writer_reconcile::rules::keyed_lookup
async fn find_receipt(
    publications: &Collection<Document>,
    identity: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    let lookup = rules::keyed_lookup(identity);
    let query = publications.find_one(doc! { (lookup.id_field): lookup.id });
    let query = if lookup.snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    query.session(session).await.map_err(driver)
}

// formal: core — Accept only a receipt of one entry. | BSON and MongoDB | Read the receipt of this key, match the original request and then check its range. The read and the request name their own rules. | agent_log_segments::writer_reconcile::rules::keyed_range
pub async fn read_receipt(
    publications: &Collection<Document>,
    id: &AgentId,
    current: &Agent,
    operation: &PublicationIdentity,
    session: &mut ClientSession,
) -> Result<Option<Publication>, SandboxStoreError> {
    let incarnation = digest::incarnation(current);
    let identity = publication::identity(id.as_str(), &incarnation, &operation.key);
    let receipt = find_receipt(publications, &identity, session).await?;
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    let receipt = Publication::read(receipt)?;
    receipt.matches_request(current, operation)?;
    if !rules::keyed_range(receipt.expected_seq, receipt.first_seq, receipt.last_seq) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(receipt))
}

// formal: core — Match the original reply payload and request timestamp before acknowledging replay. | Typed Agent event and BSON digest | Compare the event kind and the request time, then the digest with its own rule. | agent_log_segments::writer_reconcile::rules::keyed_request_matches
pub fn validate_entry(
    entry: &AgentLogEntry,
    kind: &AgentLogKind,
    operation: &PublicationIdentity,
    receipt: &Publication,
) -> Result<(), SandboxStoreError> {
    if !rules::keyed_request_matches(
        &entry.kind,
        kind,
        &operation.appended_at,
        &entry.appended_at,
        <AgentLogKind as PartialEq>::eq,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    check_result(entry, receipt)
}

// formal: core — Match the original entry with the stored result digest. | BSON digest | Digest the entry again and report a difference as a conflict. | agent_log_storage::rollout_slots::rules::slot_fingerprint_matches
fn check_result(entry: &AgentLogEntry, receipt: &Publication) -> Result<(), SandboxStoreError> {
    if !slot_fingerprint_matches(
        &fingerprint(&publication::result_digest(entry)?),
        &fingerprint(&receipt.result_digest),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
