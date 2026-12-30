//! Durable original publication receipts and their head/seal binding.
use super::{
    corrupt, digest,
    publication::{self, Publication, PublicationIdentity},
    writer_plan::ensure_append_batch_size,
    Head, Seal, TransactionLogError,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Binary, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

pub enum Outcome {
    Recorded(Box<Publication>),
    Unknown,
}

#[path = "writer_keyed_replay.rs"]
pub mod keyed;

// formal: open — Bind the attempted result to the exact stored receipt and original entry positions.
pub async fn attempted_receipt(
    publications: &Collection<Document>,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Publication>, SandboxStoreError> {
    operation.validate()?;
    ensure_append_batch_size(logs.len())?;
    let incarnation = digest::incarnation(expected);
    let query = publications.find_one(doc! {
        "_id":publication::identity(expected.id.as_str(), &incarnation, &operation.key),
    });
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let receipt = query.session(&mut *session).await.map_err(driver)?;
    let Some(row) = receipt else {
        return Ok(None);
    };
    let receipt = Publication::read(row)?;
    receipt.matches_request(expected, operation)?;
    if receipt.result_digest != *result
        || u64::try_from(receipt.result_revision).ok() != Some(expected.revision)
        || u64::try_from(receipt.last_seq).ok() != Some(expected.conversation.last_seq)
        || receipt.last_seq - receipt.expected_seq != logs.len() as i64
        || logs.iter().enumerate().any(|(offset, entry)| {
            entry.agent_id != expected.id
                || u64::try_from(receipt.first_seq + offset as i64).ok() != Some(entry.seq)
        })
    {
        return Err(corrupt());
    }
    Ok(Some(receipt))
}

// formal: open — Read the exact retained publication without widening the caller snapshot.
pub async fn require_retained_receipt(
    publications: &Collection<Document>,
    expected: &Publication,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    let query = publications.find_one(doc! {"_id":&expected.id});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let actual = query
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
    if Publication::read(actual)? != *expected {
        return Err(corrupt().into());
    }
    Ok(())
}

// formal: open — Bind receipt progression to the current head and exact predecessor seal.
pub async fn verify_head(
    seals: &Collection<Document>,
    receipt: &Publication,
    current: &Agent,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    if head.incarnation != receipt.incarnation
        || current.revision < receipt.result_revision as u64
        || head.last_seq < receipt.last_seq
        || head.revision < receipt.head_revision
        || head.active_ordinal < receipt.active_ordinal
        || (head.revision == receipt.head_revision && head.last_seq != receipt.last_seq)
        || (head.active_ordinal == receipt.active_ordinal
            && head.previous_seal != receipt.previous_seal)
    {
        return Err(corrupt());
    }
    if receipt.active_ordinal > 0 {
        let ordinal = receipt.active_ordinal - 1;
        let query =
            seals.find_one(doc! {"_id":Seal::identity(&head.agent_id, &head.incarnation, ordinal)});
        let query = if snapshot {
            query.read_concern(ReadConcern::snapshot())
        } else {
            query
        };
        let seal = query
            .session(&mut *session)
            .await
            .map_err(driver)?
            .ok_or_else(corrupt)?;
        let seal = Seal::read(seal)?;
        if seal.agent_id != head.agent_id
            || seal.incarnation != head.incarnation
            || seal.ordinal != ordinal
            || receipt.previous_seal.as_ref() != Some(&seal.seal_digest)
            || receipt.expected_seq < seal.end_seq
        {
            return Err(corrupt());
        }
    }
    Ok(())
}

// formal: no decision — Construct the original unresolved-driver outcome.
pub fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log publication outcome remains unresolved".into())
}
