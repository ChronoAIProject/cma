//! Folded `operation_claims` lookup, evaluation, and atomic completed insert
//! for `DELETE /api/v1/sandboxes/{id}` retirement transactions.

use std::future::Future;
use std::time::SystemTime;

use cma_kit_mongo::{retry::contention_backoff, transactions::is_duplicate_key};
use layer2_core::sandbox::store::{RetireOutcomeEncoder, SandboxStoreError};
use layer2_core::OperationClaim;
use mongodb::bson::{doc, spec::BinarySubtype, Bson, DateTime, Document};
use mongodb::error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::rules::{
    claim_insert_collision, committed_claim_selector, completion_write, folded_claim_decision,
    FoldedClaimEvidence, FoldedOutcome,
};
use super::selectors::{binary, claim_scope, encode_scope};
use super::system_time_nanos;
use crate::sandbox_storage::retirement_receipt::rules::{
    retirement_receipt_attempts, retirement_receipt_step, RetirementReceiptStep,
};
use crate::sandbox_transactions::ApplyError;
use crate::CoreStore;

pub use super::rules::FoldedClaimDecision;

pub struct FoldedClaim<'a> {
    pub claim: &'a OperationClaim,
    pub encode_outcome: &'a RetireOutcomeEncoder,
}

pub enum FoldedClaimOutcome<O> {
    /// Retirement sealed or replayed and persisted the completed operation claim.
    Committed { outcome: O, encoded: Vec<u8> },
    /// Replayed an already-completed claim from `operation_claims` (read-only).
    Replayed(Vec<u8>),
    /// Active claim exists with a different request fingerprint (read-only).
    FingerprintMismatch,
    /// Claim or sandbox state requires standard outer reservation fallback.
    Fallback,
}

/// Another writer already owns this operation claim.
#[derive(Debug)]
pub struct OperationClaimCollision(pub Error);

// formal: no decision — Keep the original driver error inside the collision marker.
pub fn operation_claim_collision(error: Error) -> ApplyError {
    ApplyError::Driver(Error::custom(OperationClaimCollision(error)))
}

/// Exact `_id` BSON shape of the operation ledger.
// formal: no decision — Encode the claim's compound key in its historical field order.
pub fn claim_id_bson(claim: &OperationClaim) -> Bson {
    encode_scope(claim_scope(claim))
}

/// Evaluate a prefetched `operation_claims` row with the reservation's meaning.
// formal: core — Read each BSON field once and replay only the verified identical claim. | BSON values and system clock | folded_claim_decision decides from the observed schema, outcome, expiry and fingerprint. | operation_claims::rules::folded_claim_decision
pub fn evaluate_prefetched_claim(
    claim: &OperationClaim,
    row: &Document,
) -> FoldedClaimDecision<Vec<u8>> {
    let stored = FoldedClaimEvidence {
        schema: match row.get("document_schema_version") {
            Some(Bson::Int64(version)) => Some(*version),
            Some(Bson::Int32(version)) => Some(i64::from(*version)),
            _ => None,
        },
        outcome: match row.get("outcome") {
            Some(Bson::Binary(binary)) if binary.subtype == BinarySubtype::Generic => {
                FoldedOutcome::Stored(binary.bytes.as_slice())
            }
            None | Some(Bson::Null) => FoldedOutcome::Absent,
            _ => FoldedOutcome::Unreadable,
        },
        expires_at_ms: match row.get("expires_at") {
            Some(Bson::DateTime(expires_at)) => Some(expires_at.timestamp_millis()),
            _ => None,
        },
        fingerprint: match row.get("fingerprint") {
            Some(Bson::Binary(binary)) if binary.subtype == BinarySubtype::Generic => {
                Some(binary.bytes.as_slice())
            }
            _ => None,
        },
    };
    match folded_claim_decision(
        stored,
        claim.fingerprint().as_slice(),
        system_time_nanos(SystemTime::now()),
    ) {
        FoldedClaimDecision::Replay(outcome) => FoldedClaimDecision::Replay(outcome.to_vec()),
        FoldedClaimDecision::FingerprintMismatch => FoldedClaimDecision::FingerprintMismatch,
        FoldedClaimDecision::Fallback => FoldedClaimDecision::Fallback,
    }
}

/// Build the completed `operation_claims` document with the ledger's exact
/// BSON schema, binary subtypes, and TTL expiry field.
// formal: core — Encode one completed row and refuse an overflowed retention. | BSON document builder and system clock | completion_write binds the scope, claim, fingerprint, outcome and expiry. | operation_claims::rules::completion_write
pub fn completed_claim_document(
    claim: &OperationClaim,
    outcome: Vec<u8>,
) -> Result<Document, ApplyError> {
    let expires_at = SystemTime::now().checked_add(claim.outcome_retention());
    let write = completion_write(
        claim_scope(claim),
        claim.claim_id(),
        claim.fingerprint(),
        outcome,
        expires_at,
    )
    .ok_or_else(|| {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "operation outcome retention overflowed".into(),
        ))
    })?;
    Ok(doc! {
        write.scope_path: encode_scope(write.scope),
        write.schema_path: write.schema,
        write.owner_path: write.claim_id,
        write.fingerprint_path: binary(write.fingerprint.to_vec()),
        write.outcome_path: binary(write.outcome),
        "lease_expires_at": DateTime::from_system_time(claim.lease_expires_at()),
        write.recovery_path: write.recovery_required,
        write.expiry_path: DateTime::from_system_time(write.expires_at),
    })
}

/// The exact completed row that proves a retirement commit under this claim.
// formal: core — Match only the completed row of this claim ID. | BSON document builder | committed_claim_selector fixes the scope, schema, claim and outcome type. | operation_claims::rules::committed_claim_selector
pub fn committed_claim_filter(claim: &OperationClaim) -> Document {
    let selector = committed_claim_selector(claim_scope(claim), claim.claim_id());
    doc! {
        selector.scope_path: encode_scope(selector.scope),
        selector.schema_path: selector.schema,
        selector.owner_path: selector.claim_id,
        selector.outcome_path: { "$type": selector.outcome_type },
    }
}

impl CoreStore {
    /// Insert the completed claim on the caller's retirement transaction.
    // formal: blocked — Insert one row on the caller's session and classify a duplicate using claim_insert_collision. | MongoDB driver and error types | Decided by operation_claims::rules::claim_insert_collision. | operation_claims::folded_claim_reads_and_writes_keep_the_ledger_format
    pub async fn insert_completed_claim(
        &self,
        tx: &mut ClientSession,
        claim: &OperationClaim,
        encoded: Vec<u8>,
    ) -> Result<(), ApplyError> {
        let document = completed_claim_document(claim, encoded)?;
        self.operation_documents()
            .insert_one(document)
            .session(&mut *tx)
            .await
            .map_err(|error| {
                let unknown = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
                if claim_insert_collision(unknown, is_duplicate_key(&error)) {
                    operation_claim_collision(error)
                } else {
                    ApplyError::Driver(error)
                }
            })?;
        Ok(())
    }

    /// Confirm an ambiguous (`UnknownTransactionCommitResult`) folded retirement
    /// commit via majority readback of the transaction's unique `claim_id`.
    // formal: blocked — The MongoDB read and Tokio backoff execute the bounded receipt read plan. | MongoDB driver and Tokio timer | Decided by sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts and sandbox_storage::retirement_receipt::rules::retirement_receipt_step. | unanswered_reads::an_unread_receipt_is_not_reported_as_absent
    pub fn committed_claim_reader(
        &self,
        claim: &OperationClaim,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send + 'static {
        let filter = committed_claim_filter(claim);
        let claims = self.operation_documents();
        async move {
            for attempt in retirement_receipt_attempts() {
                contention_backoff(attempt).await;
                let observed = claims
                    .find_one(filter.clone())
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()));
                match retirement_receipt_step(observed) {
                    RetirementReceiptStep::ReadAgain => {}
                    RetirementReceiptStep::Found(_) => return Ok(true),
                    RetirementReceiptStep::Refuse(error) => return Err(error),
                }
            }
            Ok(false)
        }
    }
}
