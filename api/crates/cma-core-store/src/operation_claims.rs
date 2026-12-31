//! Durable operation claims and replay outcomes in MongoDB.

use std::time::{Duration, SystemTime};

use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError};
use mongodb::{
    bson::{doc, Bson, DateTime},
    error::{Error, ErrorKind, WriteFailure},
    options::IndexOptions,
    IndexModel,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

mod document;
pub mod folded_retirement;
pub mod rules;
mod selectors;

pub(crate) use document::OperationDoc;
use document::OperationIdDoc;
use selectors::{binary, claim_scope, encode_scope, expired_filter, id_filter, recovery_filter};

use rules::{
    completion_replay, completion_write, folded_command_claim_enabled, operation_schema_matches,
    reservation_attempts, reservation_decision, reservation_reply, single_write_duplicate_key,
    CompletionEvidence, CompletionReplay, ReservationDecision, ReservationEvidence,
};

pub const OPERATIONS: &str = "operation_claims";
const EXPIRY_INDEX: &str = "operation_outcome_expiry";

impl CoreStore {
    // formal: core — Retain the exact scoped read and reject a returned row with a different schema. | MongoDB | operation_schema_matches validates the observed schema value. | operation_claims::rules::operation_schema_matches
    async fn held(&self, claim: &OperationClaim) -> Result<Option<OperationDoc>, StoreError> {
        let document = self
            .operation_rows()
            .find_one(id_filter(claim))
            .await
            .map_err(|error| StoreError::Unavailable(format!("read operation claim: {error}")))?;
        if let Some(document) = &document {
            if !operation_schema_matches(document.document_schema_version) {
                return Err(StoreError::Malformed(format!(
                    "unsupported document schema version {}",
                    document.document_schema_version
                )));
            }
        }
        Ok(document)
    }

    // formal: core — Apply the bounded acquisition and recovery decisions. | MongoDB and system clock | reservation_attempts fixes the attempt range and reservation_decision fixes the expiry and recovery order. | operation_claims::rules::reservation_decision
    async fn reserve_with_expiry(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        let mut replaced_expired = false;
        for _ in reservation_attempts() {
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
            match reservation_decision(
                stored,
                claim.fingerprint().as_slice(),
                system_time_nanos(now),
            ) {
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

    // formal: core — Return the original reservation or error while omitting the replacement flag. | MongoDB | Project the exact awaited reservation result. | operation_claims::rules::reservation_reply
    async fn reserve_claim(
        &self,
        claim: &OperationClaim,
    ) -> Result<OperationReservation, StoreError> {
        reservation_reply(self.reserve_with_expiry(claim).await)
    }

    // formal: core — Publish once and read back the exact outcome after an uncertain acknowledgement. | MongoDB | cas_matched_one and completion_replay preserve the original confirmation and refusal order. | operation_claims::rules::completion_replay
    async fn complete_claim(
        &self,
        claim: &OperationClaim,
        outcome: Vec<u8>,
    ) -> Result<(), StoreError> {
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
        let reason = match completion_replay(
            record,
            claim.claim_id(),
            claim.fingerprint().as_slice(),
            &outcome,
        ) {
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
}

#[async_trait::async_trait]
impl OperationStore for CoreStore {
    // formal: blocked — Forward the claim and return the reservation of the shared attempts. | async trait | No choice here. Decided by operation_claims::rules::reservation_reply. | operation_claims::the_store_port_forwards_one_reservation_and_its_completion
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        self.reserve_claim(claim).await
    }

    // formal: blocked — Forward the original claim and complete reservation result with its replacement flag. | async trait | No choice here. Decided by operation_claims::rules::reservation_decision. | operation_claims::the_store_port_forwards_one_reservation_and_its_completion
    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        self.reserve_with_expiry(claim).await
    }

    // formal: blocked — Forward the claim and its outcome to the guarded publication. | async trait | No choice here. Decided by operation_claims::rules::completion_replay. | operation_claims::the_store_port_forwards_one_reservation_and_its_completion
    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        self.complete_claim(claim, outcome).await
    }

    // formal: core — Report the folded command capability of this shared ledger. | operation_claims::rules::folded_command_claim_enabled
    fn supports_folded_command_claim(&self) -> bool {
        folded_command_claim_enabled()
    }
}

// formal: core — Encode a single guarded publication with the observed completion expiry. | MongoDB BSON and system clock | completion_write binds every original scope and replay field and refuses a missing clock result. | operation_claims::rules::completion_write
pub fn completion_update(
    claim: &OperationClaim,
    outcome: Vec<u8>,
) -> Result<(mongodb::bson::Document, mongodb::bson::Document), StoreError> {
    let expires_at = SystemTime::now().checked_add(claim.outcome_retention());
    let write = completion_write(
        claim_scope(claim),
        claim.claim_id(),
        claim.fingerprint(),
        outcome,
        expires_at,
    )
    .ok_or_else(|| StoreError::Malformed("operation outcome retention overflowed".into()))?;
    let filter = doc! {
        write.scope_path: encode_scope(write.scope),
        write.schema_path: write.schema,
        write.owner_path: write.claim_id,
        write.fingerprint_path: binary(write.fingerprint.to_vec()),
        write.outcome_path: Bson::Null,
    };
    let update = doc! {
        "$set": {
            write.outcome_path: binary(write.outcome),
            write.recovery_path: write.recovery_required,
            write.expiry_path: DateTime::from_system_time(write.expires_at),
        }
    };
    Ok((filter, update))
}

// formal: no decision — Populate the new operation document with the claim's original identity, fingerprint and lease.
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

// formal: no decision — Own the original compound key strings for the stored row.
fn operation_id(claim: &OperationClaim) -> OperationIdDoc {
    let scope = claim_scope(claim);
    OperationIdDoc {
        subject: scope.subject.to_owned(),
        operation: scope.operation.to_owned(),
        key: scope.key.to_owned(),
    }
}

#[cfg(test)]
fn id_bson(claim: &OperationClaim) -> Bson {
    encode_scope(claim_scope(claim))
}

// formal: core — Express the system clock's signed Unix offset in nanoseconds. | System clock | Supply the distance to 1970 and its direction. | operation_claims::rules::epoch_offset_nanos
fn system_time_nanos(time: SystemTime) -> i128 {
    let parts = |distance: Duration| (distance.as_secs(), distance.subsec_nanos());
    rules::epoch_offset_nanos(
        time.duration_since(SystemTime::UNIX_EPOCH)
            .map(parts)
            .map_err(|before| parts(before.duration())),
    )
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

// formal: core — Expire completed outcomes at their stored time. | MongoDB driver and BSON | Render the key, covered rows and delay of the rule. | operation_claims::rules::outcome_expiry
pub fn expiry_index() -> IndexModel {
    let expiry = rules::outcome_expiry();
    let (outcome, type_of, completed) = expiry.outcome;
    IndexModel::builder()
        .keys(doc! { (expiry.key.0): expiry.key.1 })
        .options(
            IndexOptions::builder()
                .name(EXPIRY_INDEX.to_string())
                .expire_after(Duration::from_secs(expiry.delay_seconds))
                .partial_filter_expression(doc! { (outcome): { (type_of): completed } })
                .build(),
        )
        .build()
}

// formal: core — Retry only for a duplicate reported by a single write. | MongoDB error types | single_write_duplicate_key checks the observed code only on that error variant. | operation_claims::rules::single_write_duplicate_key
fn is_duplicate_key(error: &Error) -> bool {
    let code = match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        _ => None,
    };
    single_write_duplicate_key(code)
}

#[cfg(test)]
mod tests;
