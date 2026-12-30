//! Evidence required to refund the last charged object and its Document slot.
use super::{
    deletion,
    quota::{self, QuotaError},
};
use crate::document_artifacts::{DocumentError, DocumentSourceReservation};
use crate::rules::mongo_quota::{publication_slot, PublicationSlot};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

// formal: no decision — Format the ledger key from the selected publication slot.
fn key(slot: PublicationSlot<'_>) -> String {
    format!("{}:{}:{}", slot.kind, slot.owner, slot.document)
}

// formal: blocked — The BSON doc macro renders every field of publication_slot.
fn identity(slot: PublicationSlot<'_>) -> Document {
    doc! {
        "_id": key(slot), "document_schema_version": slot.schema, "kind": slot.kind,
        "owner_hash": slot.owner, "document_id": slot.document,
    }
}

// formal: blocked — MongoDB Collection::update_one with upsert and setOnInsert creates a never-published slot under the transaction binding.
pub(super) async fn open(
    ledger: &Collection<Document>,
    source: &DocumentSourceReservation,
    session: &mut ClientSession,
) -> Result<(), QuotaError> {
    let slot = publication_slot(source);
    let mut row = identity(slot);
    row.insert("published", false);
    ledger
        .update_one(doc! { "_id": key(slot) }, doc! { "$setOnInsert": row })
        .upsert(true)
        .session(session)
        .await?;
    Ok(())
}

// formal: blocked — MongoDB Collection::update_one writes the publication flag for the bound slot and returns the match result.
pub(super) async fn publish(
    ledger: &Collection<Document>,
    source: &DocumentSourceReservation,
    session: &mut ClientSession,
) -> Result<(), QuotaError> {
    // A predecessor slot has no durable proof of its full publication history.
    ledger
        .update_one(identity(publication_slot(source)), doc! { "$set": { "published": true } })
        .session(session)
        .await?;
    Ok(())
}

// formal: blocked — MongoDB find_one and BSON Document::get_bool supply the optional publication flag. slot_release evaluates that evidence and the terminal result.
pub(super) async fn can_release(
    ledger: &Collection<Document>,
    source: &DocumentSourceReservation,
    session: &mut ClientSession,
) -> Result<bool, QuotaError> {
    if terminal(ledger, source, session).await? {
        return Ok(crate::rules::slot_release(true, None));
    }
    let proof = ledger.find_one(identity(publication_slot(source))).session(session).await?;
    let published = proof
        .as_ref()
        .map(|row| {
            row.get_bool("published")
                .map_err(|_| DocumentError::Corrupt)
        })
        .transpose()?;
    Ok(crate::rules::slot_release(false, published))
}

/// The deletion obligation survives ordinary source reclamation and account
/// erasure of the private audit. Bind it to the current baseline before use.
// formal: blocked — MongoDB find_one supplies activation and deletion obligation. BSON getters and RFC3339 parsing supply terminal_evidence with the exact identities and timestamp status.
pub(super) async fn terminal(
    ledger: &Collection<Document>,
    source: &DocumentSourceReservation,
    session: &mut ClientSession,
) -> Result<bool, QuotaError> {
    let Some(row) = ledger
        .find_one(doc! {"_id": deletion::obligation_id(&source.owner_hash, &source.document_id)})
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    quota::validate_row(&row, "deletion")?;
    let state = ledger
        .find_one(doc! {"_id":quota::STATE})
        .session(session)
        .await?
        .ok_or(DocumentError::Unavailable)?;
    use crate::rules::TerminalIdentity;
    crate::rules::terminal_evidence(
        quota::ready(&state),
        TerminalIdentity {
            owner: row.get_str("owner_hash").ok(),
            document: row.get_str("document_id").ok(),
            activation: row.get_str("activation_id").ok(),
            inventory: row.get_str("inventory_sha256").ok(),
        },
        TerminalIdentity {
            owner: Some(&source.owner_hash),
            document: Some(&source.document_id),
            activation: state.get_str("activation_id").ok(),
            inventory: state.get_str("inventory_sha256").ok(),
        },
        row.get_str("request_hash")
            .is_ok_and(crate::document_artifacts::valid_digest),
        row.get_str("deleted_at")
            .is_ok_and(|v| cma_types::seconds_from_rfc3339(v).is_some()),
        row.get_i64("revision").ok(),
    )
    .map_err(Into::into)
}
