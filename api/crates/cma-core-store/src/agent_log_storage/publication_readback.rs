//! Receipt and predecessor point reads in the caller's existing snapshot.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Binary, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::publication_receipt::Publication;
use crate::{
    agent_log_reader_rules::{
        publication_head_covers, publication_predecessor, publication_result_matches,
        publication_row_matches, publication_seal_matches, PublicationCoverage,
    },
    agent_log_segments::{corrupt, Head, Seal},
};

/// A receipt, aggregate or seal is addressed by its complete stored identity.
// formal: blocked — Apply snapshot read concern only for the caller's snapshot path. | MongoDB driver | unknown_commit_is_reconciled_from_original_receipt_after_later_head_advance
pub async fn read_point(
    source: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let query = source.find_one(doc! { "_id": id });
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    query.session(session).await
}

/// Compare the retained result and each source position with the attempted append.
// formal: blocked — Observe the original Agent values and the retained BSON result. | Agent and BSON | unknown_commit_is_reconciled_from_original_receipt_after_later_head_advance
pub fn verify_attempted_result(
    receipt: &Publication,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
) -> Result<(), SandboxStoreError> {
    if !publication_result_matches(
        (receipt.result_revision, expected.revision),
        (receipt.last_seq, expected.conversation.last_seq),
        receipt.expected_seq,
        logs.len(),
        receipt.result_digest == *result,
    ) || logs.iter().enumerate().any(|(offset, entry)| {
        !publication_row_matches(
            receipt.first_seq,
            offset,
            entry.seq,
            entry.agent_id == expected.id,
        )
    }) {
        return Err(corrupt());
    }
    Ok(())
}

/// Verify that this head and its predecessor cover the original receipt.
// formal: blocked — Read the exact predecessor in the supplied session when the verified head requires one. | MongoDB driver | unknown_commit_is_reconciled_from_original_receipt_after_later_head_advance
pub async fn verify_covering_head(
    seals: &Collection<Document>,
    receipt: &Publication,
    current: &Agent,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    if !publication_head_covers(
        &PublicationCoverage {
            agent_revision: receipt.result_revision as u64,
            head_revision: receipt.head_revision,
            last_seq: receipt.last_seq,
            active_ordinal: receipt.active_ordinal,
        },
        &PublicationCoverage {
            agent_revision: current.revision,
            head_revision: head.revision,
            last_seq: head.last_seq,
            active_ordinal: head.active_ordinal,
        },
        head.incarnation == receipt.incarnation,
        head.previous_seal == receipt.previous_seal,
    ) {
        return Err(corrupt());
    }
    if let Some(ordinal) = publication_predecessor(receipt.active_ordinal) {
        let seal = read_point(
            seals,
            &Seal::identity(&head.agent_id, &head.incarnation, ordinal),
            session,
            snapshot,
        )
        .await
        .map_err(unresolved)?
        .ok_or_else(corrupt)?;
        let seal = Seal::read(seal)?;
        if !publication_seal_matches(
            (
                &seal.agent_id,
                &seal.incarnation,
                seal.ordinal,
                seal.end_seq,
            ),
            (
                &head.agent_id,
                &head.incarnation,
                ordinal,
                receipt.expected_seq,
            ),
            receipt.previous_seal.as_ref() == Some(&seal.seal_digest),
        ) {
            return Err(corrupt());
        }
    }
    Ok(())
}

// formal: no decision — Return the fixed unresolved outcome error for a driver read failure.
pub fn unresolved(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log publication outcome remains unresolved".into())
}
