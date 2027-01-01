//! BSON evidence and writes supplied to the outbox retirement transaction.

use std::collections::BTreeSet;

use crate::guarded::GuardedWriteError;

use cma_sandbox_domain::outbox_debt::CredentialTarget;
use cma_types::{OutboxStatus, SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, SessionCursor,
};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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

impl From<GuardedWriteError> for WriterError {
    // formal: blocked — Keep the original Mongo driver error and the lifecycle fence refusal. | MongoDB driver error and guarded write classification | Both variants retain the existing writer answer. | operator_retirement::a_retirement_guard_preserves_the_exact_read_answer
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Mongo(error),
            GuardedWriteError::Invalid(_) => Self::Invalid("lifecycle fence"),
        }
    }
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

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SealedCredentialAuthority<Grant> {
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub targets: Vec<SealedCredentialTargetAuthority<Grant>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(deny_unknown_fields, bound(deserialize = "Grant: Deserialize<'de>"))
)]
pub struct SealedCredentialTargetAuthority<Grant> {
    pub target: CredentialTarget,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub issuance: Option<SealedCredentialIssuance>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub connection_ref: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub original_grant: Option<Grant>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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

// formal: blocked — Encode the original scalar-only Mongo owner and released-slot filter. | outbox_debt_storage::quota_acknowledgement_keeps_original_bson
pub fn owner_quota_release_filter(owner: &str) -> Document {
    doc! {
        "owner": owner, "owner_slot_released": true,
        "quota_release_acknowledgement": {"$exists": false},
        // Query equality can also match an array member, so require scalar facts.
        "$expr": {"$and": [
            {"$eq": [{"$type": "$owner"}, "string"]},
            {"$eq": ["$owner", {"$literal": owner}]},
            {"$eq": ["$owner_slot_released", true]},
        ]},
    }
}

// formal: blocked — Read the original owner admission record on the caller's MongoDB session. | outbox_debt_storage::quota_acknowledgement_keeps_original_session
pub async fn read_owner_quota_admission(
    admissions: &Collection<Document>,
    owner: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, WriterError> {
    Ok(admissions
        .find_one(doc! {"_id": owner})
        .session(session)
        .await?)
}

// formal: blocked — Scan the original bounded projection on the caller's MongoDB session. | outbox_debt_storage::quota_acknowledgement_keeps_original_session
pub async fn scan_owner_quota_releases(
    sandboxes: &Collection<Document>,
    filter: &Document,
    session: &mut ClientSession,
) -> Result<SessionCursor<Document>, WriterError> {
    Ok(sandboxes
        .find(filter.clone())
        .projection(doc! {
            "_id": 1, "op_lease": 1, "owner_slot_release_origin": 1,
            "record.work.next_fence": 1, "revision": 1, "status": 1,
        })
        .session(session)
        .await?)
}

/// The typed preimage and release lineage supplied by the quota admission caller.
pub struct OwnerQuotaAcknowledgement<'a> {
    pub id: &'a str,
    pub revision: i64,
    pub op_lease: Option<&'a Bson>,
    pub release_origin: Option<&'a Bson>,
    pub fence: i64,
    pub operation: Option<&'a str>,
}

// formal: blocked — Encode the exact revision and native or historical BSON predecessor; missing optional row fields compare with null. | outbox_debt_storage::quota_acknowledgement_keeps_original_bson
pub fn owner_quota_acknowledgement_write(
    filter: &Document,
    evidence: OwnerQuotaAcknowledgement<'_>,
) -> (Document, Document) {
    let mut exact = filter.clone();
    exact.insert("_id", evidence.id);
    exact.insert("revision", evidence.revision);
    exact.insert("op_lease", evidence.op_lease.cloned().unwrap_or(Bson::Null));
    exact.insert(
        "owner_slot_release_origin",
        evidence.release_origin.cloned().unwrap_or(Bson::Null),
    );
    let update = doc! {"$set": {
        "quota_release_acknowledgement": {
            "origin_fence": evidence.fence, "op_id": evidence.operation,
        },
    }};
    (exact, update)
}

// formal: blocked — Apply the exact quota acknowledgement with the original MongoDB session and return the matched count. | outbox_debt_storage::quota_acknowledgement_keeps_original_session
pub async fn write_owner_quota_acknowledgement(
    sandboxes: &Collection<Document>,
    filter: &Document,
    evidence: OwnerQuotaAcknowledgement<'_>,
    session: &mut ClientSession,
) -> Result<u64, WriterError> {
    let (filter, update) = owner_quota_acknowledgement_write(filter, evidence);
    let changed = sandboxes
        .update_one(filter, update)
        .session(session)
        .await?;
    Ok(changed.matched_count)
}
