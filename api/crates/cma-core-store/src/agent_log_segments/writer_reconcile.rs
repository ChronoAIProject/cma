//! Durable original publication receipts and their head/seal binding.
use super::{
    corrupt, digest,
    publication::{self, Publication, PublicationIdentity},
    writer_plan::ensure_append_batch_size,
    Head, Seal, TransactionLogError,
};
use crate::agent_log_storage::publication_admission::fingerprint;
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
#[doc(hidden)]
#[path = "writer_reconcile_rules.rs"]
pub mod rules;

// formal: core — Bind the attempted result to the exact stored receipt and original entry positions. | BSON and MongoDB | Decode the retained receipt and pass its exact fields and the original entries. | rules::receipt_lookup, rules::attempted_receipt_matches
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
    let id = publication::identity(expected.id.as_str(), &incarnation, &operation.key);
    let lookup = rules::receipt_lookup(&id, snapshot);
    let query = publications.find_one(doc! { (lookup.id_field): lookup.id });
    let query = if lookup.snapshot {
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
    let entries: Vec<_> = logs
        .iter()
        .map(|entry| rules::EntryPosition {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
        })
        .collect();
    if !rules::attempted_receipt_matches(
        &rules::AttemptPosition {
            revision: receipt.result_revision,
            first: receipt.first_seq,
            expected: receipt.expected_seq,
            last: receipt.last_seq,
        },
        &fingerprint(&receipt.result_digest),
        &fingerprint(result),
        expected.id.as_str(),
        expected.revision,
        expected.conversation.last_seq,
        &entries,
    ) {
        return Err(corrupt());
    }
    Ok(Some(receipt))
}

// formal: core — Require the exact retained publication without widening the caller snapshot. | BSON and MongoDB | Decode and project the complete receipt from the caller's session. | rules::receipt_lookup, rules::retained_receipt_matches
pub async fn require_retained_receipt(
    publications: &Collection<Document>,
    expected: &Publication,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    let lookup = rules::receipt_lookup(&expected.id, snapshot);
    let query = publications.find_one(doc! { (lookup.id_field): lookup.id });
    let query = if lookup.snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let actual = query
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
    if !rules::retained_receipt_matches(
        &receipt_fields(expected),
        &receipt_fields(&Publication::read(actual)?),
    ) {
        return Err(corrupt().into());
    }
    Ok(())
}

// formal: no decision — Project each stored receipt field at its original BSON width.
fn receipt_fields(receipt: &Publication) -> rules::RetainedReceipt<'_> {
    rules::RetainedReceipt {
        text: [
            &receipt.id,
            &receipt.agent_id,
            &receipt.incarnation,
            &receipt.publication_key,
            &receipt.appended_at,
        ],
        positions: [
            receipt.format_version,
            receipt.expected_revision,
            receipt.expected_seq,
            receipt.first_seq,
            receipt.last_seq,
            receipt.result_revision,
            receipt.head_revision,
            receipt.active_ordinal,
        ],
        fingerprint: fingerprint(&receipt.fingerprint),
        predecessor: receipt.previous_seal.as_ref().map(fingerprint),
        result: fingerprint(&receipt.result_digest),
        agent: receipt.agent_digest.as_ref().map(fingerprint),
    }
}

// formal: core — Bind receipt progression to the current head and exact predecessor seal. | BSON and MongoDB | Fetch only the planned predecessor on the caller's session and decode its fields. | rules::receipt_head, rules::receipt_lookup, rules::receipt_predecessor_matches
pub async fn verify_head(
    seals: &Collection<Document>,
    receipt: &Publication,
    current: &Agent,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    let retained = rules::ReceiptPosition {
        incarnation: &receipt.incarnation,
        revision: receipt.head_revision,
        last: receipt.last_seq,
        ordinal: receipt.active_ordinal,
        predecessor: receipt.previous_seal.as_ref().map(fingerprint),
    };
    let observed = rules::ReceiptPosition {
        incarnation: &head.incarnation,
        revision: head.revision,
        last: head.last_seq,
        ordinal: head.active_ordinal,
        predecessor: head.previous_seal.as_ref().map(fingerprint),
    };
    let ordinal = match rules::receipt_head(
        current.revision,
        receipt.result_revision,
        &retained,
        &observed,
    ) {
        rules::ReceiptHead::Invalid => return Err(corrupt()),
        rules::ReceiptHead::Current => return Ok(()),
        rules::ReceiptHead::Predecessor(ordinal) => ordinal,
    };
    let id = Seal::identity(&head.agent_id, &head.incarnation, ordinal);
    let lookup = rules::receipt_lookup(&id, snapshot);
    let query = seals.find_one(doc! { (lookup.id_field): lookup.id });
    let query = if lookup.snapshot {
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
    if !rules::receipt_predecessor_matches(
        &head.agent_id,
        &head.incarnation,
        ordinal,
        receipt.expected_seq,
        &retained.predecessor,
        &rules::SealPosition {
            agent: &seal.agent_id,
            incarnation: &seal.incarnation,
            ordinal: seal.ordinal,
            end: seal.end_seq,
            digest: fingerprint(&seal.seal_digest),
        },
    ) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: no decision — Construct the original unresolved-driver outcome.
pub fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log publication outcome remains unresolved".into())
}
