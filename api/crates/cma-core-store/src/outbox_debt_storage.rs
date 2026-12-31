//! BSON evidence and writes supplied to the outbox retirement transaction.

use std::collections::BTreeSet;

use cma_sandbox_domain::outbox_debt::CredentialTarget;
use cma_types::{OutboxStatus, SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

pub const CREDENTIAL_ISSUANCE_AUTHORITY: &str = "credential_issuance_authority";

/// Prefetched retirement evidence from the caller's transaction.
#[derive(Clone, Copy, Default)]
pub struct RetireDebtPlanContext<'a> {
    pub parent: Option<&'a Document>,
    pub guard_row: Option<&'a Document>,
    pub known_debt_ids: Option<&'a BTreeSet<String>>,
}

/// One BSON write prepared for the existing ordered retirement batch.
pub enum DebtWriteOp {
    Insert(Document),
    UpdateMatchedOne { filter: Document, update: Document },
}

/// A durable outbox write refusal or the original MongoDB error.
#[derive(Debug, thiserror::Error)]
pub enum WriterError {
    #[error("outbox identity or payload is invalid: {0}")]
    Invalid(&'static str),
    #[error("outbox origin fence changed")]
    StaleFence,
    #[error("outbox origin or phase was superseded")]
    Superseded,
    #[error("exact outbox row is missing")]
    Missing,
    #[error("outbox immutable identity conflicts with the existing row")]
    DuplicateConflict,
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

// formal: blocked — Perform the original Mongo conditional update using the supplied session when present. | outbox_debt_storage::finished_claim_write_uses_original_session
pub async fn write_finished_claim(
    rows: &Collection<Document>,
    filter: Document,
    update: Document,
    session: Option<&mut ClientSession>,
) -> Result<u64, WriterError> {
    let write = rows.update_one(filter, update);
    let result = match session {
        Some(session) => write.session(session).await?,
        None => write.await?,
    };
    Ok(result.matched_count)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedCredentialAuthority<Grant> {
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub targets: Vec<SealedCredentialTargetAuthority<Grant>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Grant: Deserialize<'de>"))]
pub struct SealedCredentialTargetAuthority<Grant> {
    pub target: CredentialTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance: Option<SealedCredentialIssuance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_grant: Option<Grant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedCredentialIssuance {
    pub mint_op_id: String,
    pub request_digest: String,
    pub generation: u64,
}

// formal: blocked — Read the original credential row by its BSON identity on the caller's transaction session. | outbox_debt_storage::credential_seal_write_uses_original_session
pub async fn read_credential_seal_row(
    rows: &Collection<Document>,
    identity: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, WriterError> {
    Ok(rows.find_one(identity).session(session).await?)
}

// formal: blocked — Encode the pending, unsealed credential row predicate and replace only the authority field. | outbox_debt_storage::credential_seal_write_keeps_original_bson
pub fn credential_seal_write(identity: Document, authority: Document) -> (Document, Document) {
    let mut filter = identity;
    filter.insert("status", OutboxStatus::Pending.as_str());
    filter.insert(CREDENTIAL_ISSUANCE_AUTHORITY, doc! {"$exists": false});
    let update = doc! {"$set": {CREDENTIAL_ISSUANCE_AUTHORITY: authority}};
    (filter, update)
}

// formal: blocked — Execute credential_seal_write against the original collection and session and return Mongo's matched count. | outbox_debt_storage::credential_seal_write_uses_original_session
pub async fn write_credential_seal(
    rows: &Collection<Document>,
    identity: Document,
    authority: Document,
    session: &mut ClientSession,
) -> Result<u64, WriterError> {
    let (filter, update) = credential_seal_write(identity, authority);
    let changed = rows.update_one(filter, update).session(session).await?;
    Ok(changed.matched_count)
}
