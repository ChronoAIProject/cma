//! Folded `operation_claims` lookup, evaluation, and atomic completed insert
//! for `DELETE /api/v1/sandboxes/{id}` retirement transactions.

use std::time::SystemTime;

use layer2_core::sandbox::store::{RetireOutcomeEncoder, SandboxStoreError};
use layer2_core::OperationClaim;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document};
use mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT;
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::corrupt;
use crate::sandbox::native_retire::RetirementOutcome;
use crate::store::native_retirement_action::operation_claim_collision;
use crate::store::sandbox_mongo::{
    is_duplicate_key, wait_for_reconciliation, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

pub(in crate::store) const OPERATION_CLAIMS: &str = "operation_claims";

pub(in crate::store) struct FoldedClaim<'a> {
    pub claim: &'a OperationClaim,
    pub encode_outcome: &'a RetireOutcomeEncoder,
}

pub(in crate::store) enum FoldedClaimOutcome {
    /// Retirement sealed or replayed and persisted the completed operation claim.
    Committed {
        outcome: RetirementOutcome,
        encoded: Vec<u8>,
    },
    /// Replayed an already-completed claim from `operation_claims` (read-only).
    Replayed(Vec<u8>),
    /// Active claim exists with a different request fingerprint (read-only).
    FingerprintMismatch,
    /// Claim or sandbox state requires standard outer reservation fallback.
    Fallback,
}

pub(super) enum FoldedClaimDecision {
    Replay(Vec<u8>),
    FingerprintMismatch,
    Fallback,
}

/// Exact `_id` BSON shape matching `cma/src/store/operation.rs::id_bson`.
pub(super) fn claim_id_bson(claim: &OperationClaim) -> Bson {
    Bson::Document(doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    })
}

/// Evaluate a prefetched `operation_claims` row with exact parity to
/// `cma/src/store/operation.rs::reserve_with_expiry`.
pub(super) fn evaluate_prefetched_claim(
    claim: &OperationClaim,
    row: &Document,
) -> FoldedClaimDecision {
    let schema_ok = match row.get("document_schema_version") {
        Some(Bson::Int64(version)) => *version == DOCUMENT_SCHEMA_VERSION,
        Some(Bson::Int32(version)) => i64::from(*version) == DOCUMENT_SCHEMA_VERSION,
        _ => false,
    };
    if !schema_ok {
        return FoldedClaimDecision::Fallback;
    }
    let outcome = match row.get("outcome") {
        Some(Bson::Binary(binary)) if binary.subtype == BinarySubtype::Generic => {
            Some(binary.bytes.as_slice())
        }
        None | Some(Bson::Null) => None,
        _ => return FoldedClaimDecision::Fallback,
    };
    let now = SystemTime::now();
    if outcome.is_some()
        && matches!(
            row.get("expires_at"),
            Some(Bson::DateTime(expires_at)) if expires_at.to_system_time() <= now
        )
    {
        return FoldedClaimDecision::Fallback;
    }
    let Some(Bson::Binary(fingerprint)) = row.get("fingerprint") else {
        return FoldedClaimDecision::Fallback;
    };
    if fingerprint.subtype != BinarySubtype::Generic || fingerprint.bytes.len() != 32 {
        return FoldedClaimDecision::Fallback;
    }
    if fingerprint.bytes.as_slice() != claim.fingerprint() {
        return FoldedClaimDecision::FingerprintMismatch;
    }
    match outcome {
        Some(bytes) => FoldedClaimDecision::Replay(bytes.to_vec()),
        None => FoldedClaimDecision::Fallback,
    }
}

/// Build the completed `operation_claims` document matching `operation.rs`'s
/// exact BSON schema, binary subtypes, and TTL expiry field.
pub(super) fn completed_claim_document(
    claim: &OperationClaim,
    outcome: Vec<u8>,
) -> Result<Document, ApplyError> {
    let expires_at = SystemTime::now()
        .checked_add(claim.outcome_retention())
        .ok_or_else(|| corrupt("operation outcome retention overflowed"))?;
    Ok(doc! {
        "_id": claim_id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": claim.claim_id(),
        "fingerprint": Binary {
            subtype: BinarySubtype::Generic,
            bytes: claim.fingerprint().to_vec(),
        },
        "outcome": Binary {
            subtype: BinarySubtype::Generic,
            bytes: outcome,
        },
        "lease_expires_at": DateTime::from_system_time(claim.lease_expires_at()),
        "recovery_required": false,
        "expires_at": DateTime::from_system_time(expires_at),
    })
}

pub(super) async fn insert_completed_claim_in_tx(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    claim: &OperationClaim,
    encoded: Vec<u8>,
) -> Result<(), ApplyError> {
    let document = completed_claim_document(claim, encoded)?;
    let database = store.client.database(&store.sandboxes.namespace().db);
    database
        .collection::<Document>(OPERATION_CLAIMS)
        .insert_one(document)
        .session(&mut *tx)
        .await
        .map_err(|error| {
            if !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_duplicate_key(&error)
            {
                operation_claim_collision(error)
            } else {
                ApplyError::Driver(error)
            }
        })?;
    Ok(())
}

/// Confirm an ambiguous (`UnknownTransactionCommitResult`) folded retirement
/// commit via majority readback of the transaction's unique `claim_id`.
pub(in crate::store) async fn confirm_folded_claim_commit(
    store: MongoSandboxStore,
    claim: OperationClaim,
    result: FoldedClaimOutcome,
) -> Result<Option<FoldedClaimOutcome>, SandboxStoreError> {
    if !matches!(result, FoldedClaimOutcome::Committed { .. }) {
        return Ok(Some(result));
    }
    let filter = doc! {
        "_id": claim_id_bson(&claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": claim.claim_id(),
        "outcome": { "$type": "binData" },
    };
    let collection = store
        .client
        .database(&store.sandboxes.namespace().db)
        .collection::<Document>(OPERATION_CLAIMS);
    let confirmed: bool = wait_for_reconciliation("folded retirement claim commit", async move {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let row = collection
                .find_one(filter.clone())
                .read_concern(ReadConcern::majority())
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if row.is_some() {
                return Ok::<bool, SandboxStoreError>(true);
            }
        }
        Ok(false)
    })
    .await
    .map_err(SandboxStoreError::Unavailable)??;
    Ok(confirmed.then_some(result))
}
