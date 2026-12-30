//! Receipt and predecessor point reads in the caller's existing snapshot.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{self, doc, Binary, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::{
    current_publication_rows,
    publication_receipt::{agent_digest, Publication},
};
use crate::{
    agent_log_reader_rules::{
        bounded_read_bytes, classify_current_publication_witness, publication_head_covers,
        publication_position_matches, publication_predecessor, publication_result_matches,
        publication_row_matches, publication_seal_matches, publication_witness_count,
        publication_witness_eligible, CurrentPublicationWitness, PublicationCoverage,
        PublicationPosition, PublicationResultPosition,
    },
    agent_log_segments::{corrupt, digest, Head, Seal},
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

const MAX_RECEIPT_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub enum CurrentPublicationReadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for CurrentPublicationReadError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

/// Read the latest current witness and check the optional older witness.
// formal: blocked — Walk the bounded BSON cursor in the supplied transaction and apply the verified row bounds and witness selection. | MongoDB driver | current_publication_uses_unique_head_lookup_and_refuses_index_drift_or_ambiguity
pub async fn read_current_publication(
    publications: &Collection<Document>,
    current: &Agent,
    head: &Head,
    index: &str,
    session: &mut ClientSession,
) -> Result<Publication, CurrentPublicationReadError> {
    let mut rows = current_publication_rows(
        publications,
        current.id.as_str(),
        &head.incarnation,
        head.revision,
        index,
    )
    .session(&mut *session)
    .await
    .map_err(CurrentPublicationReadError::Driver)?;
    let mut receipt: Option<Publication> = None;
    let mut seen = 0;
    while let Some(row) = rows.next(&mut *session).await {
        let row = row.map_err(CurrentPublicationReadError::Driver)?;
        seen += 1;
        if !publication_witness_count(seen)
            || bounded_read_bytes(
                0,
                bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len(),
                MAX_RECEIPT_BYTES,
            )
            .is_none()
        {
            return Err(corrupt().into());
        }
        let candidate = Publication::read(row)?;
        match classify_current_publication_witness(
            receipt.as_ref().map(|latest| latest.head_revision),
            candidate.head_revision,
        ) {
            CurrentPublicationWitness::Select => receipt = Some(candidate),
            CurrentPublicationWitness::KeepFirst => {}
            CurrentPublicationWitness::Refuse => return Err(corrupt().into()),
        }
    }

    let publication = receipt.ok_or_else(|| {
        SandboxStoreError::Unavailable("current Agent publication witness is unavailable".into())
    })?;
    require_current_publication_binding(current, head, &publication)?;
    Ok(publication)
}

/// Bind the immutable receipt to the exact current Agent and certified head.
// formal: blocked — Observe and decode the retained BSON fields, then check the current Agent digest. | BSON and Agent digest | current_publication_binds_the_agent_and_source_position
pub fn require_current_publication_binding(
    current: &Agent,
    head: &Head,
    receipt: &Publication,
) -> Result<(), SandboxStoreError> {
    receipt.validate()?;
    head.validate()?;
    if !publication_witness_eligible(
        receipt.format_version,
        &receipt.agent_id,
        current.id.as_str(),
    ) || !publication_position_matches(
        &PublicationPosition {
            agent: &receipt.agent_id,
            incarnation: &receipt.incarnation,
            head_revision: receipt.head_revision,
            last_seq: receipt.last_seq,
            active_ordinal: receipt.active_ordinal,
        },
        &PublicationPosition {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            head_revision: head.revision,
            last_seq: head.last_seq,
            active_ordinal: head.active_ordinal,
        },
        PublicationResultPosition {
            revision: u64::try_from(receipt.result_revision).ok(),
            last_seq: u64::try_from(receipt.last_seq).ok(),
        },
        (
            &digest::incarnation(current),
            current.revision,
            current.conversation.last_seq,
        ),
    ) || receipt.previous_seal != head.previous_seal
        || receipt.agent_digest.as_ref() != Some(&agent_digest(current)?)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
