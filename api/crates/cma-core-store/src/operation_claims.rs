//! Durable operation claims and replay outcomes in MongoDB.

use std::time::{Duration, SystemTime};

use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError};
#[cfg(test)]
use mongodb::Client;
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime},
    error::{Error, ErrorKind, WriteFailure},
    options::IndexOptions,
    IndexModel,
};
use serde::{Deserialize, Serialize};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{
    completion_replay, reservation_decision, CompletionEvidence, CompletionReplay,
    ReservationDecision, ReservationEvidence,
};

pub const OPERATIONS: &str = "operation_claims";
const EXPIRY_INDEX: &str = "operation_outcome_expiry";
const DUPLICATE_KEY: i32 = 11_000;
const RESERVATION_RETRIES: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct OperationIdDoc {
    subject: String,
    operation: String,
    key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OperationDoc {
    #[serde(rename = "_id")]
    id: OperationIdDoc,
    document_schema_version: i64,
    #[serde(default)]
    claim_id: Option<String>,
    fingerprint: Binary,
    outcome: Option<Binary>,
    #[serde(default)]
    lease_expires_at: Option<DateTime>,
    #[serde(default)]
    recovery_required: bool,
    #[serde(default)]
    expires_at: Option<DateTime>,
}

impl CoreStore {
    async fn held(&self, claim: &OperationClaim) -> Result<Option<OperationDoc>, StoreError> {
        let document = self
            .operation_rows()
            .find_one(id_filter(claim))
            .await
            .map_err(|error| StoreError::Unavailable(format!("read operation claim: {error}")))?;
        if let Some(document) = &document {
            if document.document_schema_version != DOCUMENT_SCHEMA_VERSION {
                return Err(StoreError::Malformed(format!(
                    "unsupported document schema version {}",
                    document.document_schema_version
                )));
            }
        }
        Ok(document)
    }

    // formal: core — Apply the bounded acquisition and recovery decisions. | MongoDB and system clock | reservation_decision fixes expiry, fingerprint, stored outcome and recovery order. | operation_claims::tests::agreement::mongo_operation_ledger_agreement
    async fn reserve_with_expiry(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        let mut replaced_expired = false;
        for _ in 0..RESERVATION_RETRIES {
            let now = SystemTime::now();
            match self.operation_rows().insert_one(to_doc(claim)).await {
                Ok(_) => return Ok((OperationReservation::Acquired, replaced_expired)),
                Err(error) if is_duplicate_key(&error) => {}
                Err(error) => {
                    return Err(StoreError::Unavailable(format!(
                        "reserve operation claim: {error}"
                    )))
                }
            }

            let mut stored = self.held(claim).await?;
            let stored = stored.as_mut().map(|stored| ReservationEvidence {
                fingerprint: &stored.fingerprint.bytes,
                outcome: stored.outcome.take().map(|outcome| outcome.bytes),
                expires_at_ms: stored.expires_at.map(|time| time.timestamp_millis()),
                lease_expires_at_ms: stored.lease_expires_at.map(|time| time.timestamp_millis()),
                recovery_required: stored.recovery_required,
            });
            match reservation_decision(stored, claim.fingerprint(), system_time_nanos(now)) {
                ReservationDecision::RetryMissing => {
                    // The expiry monitor may have removed the conflicting row.
                    replaced_expired = true;
                    continue;
                }
                ReservationDecision::ExpireCompleted => {
                    self.operation_rows()
                        .delete_one(expired_filter(claim, now))
                        .await
                        .map_err(|error| {
                            StoreError::Unavailable(format!("expire operation claim: {error}"))
                        })?;
                    replaced_expired = true;
                    continue;
                }
                ReservationDecision::MalformedFingerprint { width } => {
                    return Err(StoreError::Malformed(format!(
                        "operation claim fingerprint has {width} bytes instead of 32",
                    )));
                }
                ReservationDecision::ChangedFingerprint => {
                    return Ok((OperationReservation::FingerprintMismatch, false));
                }
                ReservationDecision::Complete(outcome) => {
                    return Ok((OperationReservation::Complete(outcome), false));
                }
                ReservationDecision::RecoveryRequired => {
                    return Ok((OperationReservation::RecoveryRequired, false));
                }
                ReservationDecision::Pending => {
                    return Ok((OperationReservation::Pending, false));
                }
                ReservationDecision::FenceForRecovery => {}
            }

            // The execution owner disappeared or exceeded its finite lease.
            // Fence the claim durably before reporting recovery so no replica
            // can infer that lease expiry permits a second domain mutation.
            let result = self
                .operation_rows()
                .update_one(
                    recovery_filter(claim, now),
                    doc! { "$set": { "recovery_required": true } },
                )
                .await
                .map_err(|error| {
                    StoreError::Unavailable(format!("fence operation claim for recovery: {error}"))
                })?;
            if crate::worktrees::rules::cas_matched_one(result.matched_count) {
                return Ok((OperationReservation::RecoveryRequired, false));
            }
            // Completion or another recovery observer may have won between
            // the read and the fence. Re-read rather than guessing its state.
        }

        Err(StoreError::Unavailable(
            "operation claim changed repeatedly during reservation".into(),
        ))
    }
}

#[async_trait::async_trait]
impl OperationStore for CoreStore {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        self.reserve_with_expiry(claim)
            .await
            .map(|(reservation, _)| reservation)
    }

    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        self.reserve_with_expiry(claim).await
    }

    // formal: core — Publish once and read back the exact outcome after an uncertain acknowledgement. | MongoDB | cas_matched_one and completion_replay preserve the original confirmation and refusal order. | operation_claims::tests::agreement::mongo_operation_ledger_agreement
    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        let (filter, update) = completion_update(claim, outcome.clone())?;
        let result = self
            .operation_rows()
            .update_one(filter, update)
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("complete operation claim: {error}"))
            })?;
        if crate::worktrees::rules::cas_matched_one(result.matched_count) {
            return Ok(());
        }

        // A completion whose acknowledgement was lost is a normal retry. It
        // succeeds only when the already-recorded opaque bytes are identical.
        let stored = self.held(claim).await?;
        let record = stored.as_ref().map(|row| CompletionEvidence {
            owner: row.claim_id.as_deref(),
            fingerprint: &row.fingerprint.bytes,
            outcome: row.outcome.as_ref().map(|outcome| outcome.bytes.as_slice()),
        });
        let reason =
            match completion_replay(record, claim.claim_id(), claim.fingerprint(), &outcome) {
                CompletionReplay::Confirmed => return Ok(()),
                CompletionReplay::Missing => "operation claim disappeared before completion",
                CompletionReplay::Replaced => "operation claim was replaced before completion",
                CompletionReplay::MalformedFingerprint { width } => {
                    return Err(StoreError::Malformed(format!(
                        "operation claim fingerprint has {width} bytes instead of 32",
                    )));
                }
                CompletionReplay::ChangedFingerprint => {
                    "operation claim fingerprint changed before completion"
                }
                CompletionReplay::DifferentOutcome => {
                    "operation claim already holds a different outcome"
                }
                CompletionReplay::Unfinished => "operation claim expired before completion",
            };
        Err(StoreError::Malformed(reason.into()))
    }

    fn supports_folded_command_claim(&self) -> bool {
        true
    }
}

pub fn completion_update(
    claim: &OperationClaim,
    outcome: Vec<u8>,
) -> Result<(mongodb::bson::Document, mongodb::bson::Document), StoreError> {
    let expires_at = SystemTime::now()
        .checked_add(claim.outcome_retention())
        .ok_or_else(|| StoreError::Malformed("operation outcome retention overflowed".into()))?;
    let filter = doc! {
        "_id": id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": claim.claim_id(),
        "fingerprint": binary(claim.fingerprint().to_vec()),
        "outcome": Bson::Null,
    };
    let update = doc! {
        "$set": {
            "outcome": binary(outcome),
            "recovery_required": false,
            "expires_at": DateTime::from_system_time(expires_at),
        }
    };
    Ok((filter, update))
}

fn to_doc(claim: &OperationClaim) -> OperationDoc {
    OperationDoc {
        id: operation_id(claim),
        document_schema_version: DOCUMENT_SCHEMA_VERSION,
        claim_id: Some(claim.claim_id().to_string()),
        fingerprint: binary(claim.fingerprint().to_vec()),
        outcome: None,
        lease_expires_at: Some(DateTime::from_system_time(claim.lease_expires_at())),
        recovery_required: false,
        expires_at: None,
    }
}

fn operation_id(claim: &OperationClaim) -> OperationIdDoc {
    OperationIdDoc {
        subject: claim.subject().0.clone(),
        operation: claim.operation().to_string(),
        key: claim.key().to_string(),
    }
}

fn id_bson(claim: &OperationClaim) -> Bson {
    Bson::Document(doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    })
}

fn id_filter(claim: &OperationClaim) -> mongodb::bson::Document {
    doc! {
        "_id": id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    }
}

fn expired_filter(claim: &OperationClaim, now: SystemTime) -> mongodb::bson::Document {
    doc! {
        "_id": id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "outcome": { "$type": "binData" },
        "expires_at": { "$lte": DateTime::from_system_time(now) },
    }
}

fn recovery_filter(claim: &OperationClaim, now: SystemTime) -> mongodb::bson::Document {
    doc! {
        "_id": id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "fingerprint": binary(claim.fingerprint().to_vec()),
        "outcome": Bson::Null,
        "recovery_required": { "$ne": true },
        "$or": [
            { "lease_expires_at": { "$exists": false } },
            { "lease_expires_at": Bson::Null },
            { "lease_expires_at": { "$lte": DateTime::from_system_time(now) } },
        ],
    }
}

fn binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

// formal: no decision — Express the system clock's signed Unix offset in nanoseconds.
fn system_time_nanos(time: SystemTime) -> i128 {
    // Duration has a u64 seconds component, so even its largest value fits in i128 nanoseconds.
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

#[cfg(test)]
fn fingerprint_bytes(stored: &OperationDoc) -> Result<&[u8; 32], StoreError> {
    stored.fingerprint.bytes.as_slice().try_into().map_err(|_| {
        StoreError::Malformed(format!(
            "operation claim fingerprint has {} bytes instead of 32",
            stored.fingerprint.bytes.len()
        ))
    })
}

pub fn expiry_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "expires_at": 1 })
        .options(
            IndexOptions::builder()
                .name(EXPIRY_INDEX.to_string())
                .expire_after(Duration::ZERO)
                .partial_filter_expression(doc! { "outcome": { "$type": "binData" } })
                .build(),
        )
        .build()
}

fn is_duplicate_key(error: &Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::Write(WriteFailure::WriteError(write)) if write.code == DUPLICATE_KEY
    )
}

#[cfg(test)]
mod tests;
