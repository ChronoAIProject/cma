//! Owner renewal, release and member accounting within an existing transaction.

use super::{
    records::{owner_from, token_filter, token_identity_filter},
    OwnershipError, OwnershipLease, OwnershipToken, DEFAULT_LEASE_MS, PROTOCOL_VERSION,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    error::{self, ErrorKind, WriteFailure},
};
use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acquisition_ops_spec.rs");

/// The existing session and the instrumented member writes on that session.
pub trait OwnerAttemptPort: Send {
    fn open_with_read(&mut self, instance: &str) -> impl Future<Output = error::Result<()>> + Send;

    fn write_member(
        &mut self,
        operation: &'static str,
        instance: &str,
        token: Option<&OwnershipToken>,
        command: impl FnOnce() -> (Document, Document) + Send,
    ) -> impl Future<Output = error::Result<u64>> + Send;

    fn renew_owner(
        &mut self,
        filter: Document,
        change: Vec<Document>,
    ) -> impl Future<Output = error::Result<Option<Document>>> + Send;

    fn release_owner(
        &mut self,
        filter: Document,
        change: Document,
    ) -> impl Future<Output = error::Result<u64>> + Send;
}

/// Preserve the Mongo error and its labels for the transaction's retry decision.
#[derive(Debug)]
pub enum OwnerAttemptError {
    Domain(OwnershipError),
    Driver(error::Error),
}

impl From<OwnershipError> for OwnerAttemptError {
    // formal: no decision — Carry the original ownership error in the Domain variant.
    fn from(error: OwnershipError) -> Self {
        Self::Domain(error)
    }
}

impl From<error::Error> for OwnerAttemptError {
    // formal: no decision — Carry the original driver error in the Driver variant.
    fn from(error: error::Error) -> Self {
        Self::Driver(error)
    }
}

/// Rule — Only a single exact match authorizes a follow-on owner or accounting write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_write_match_result(matched_count, result)))]
pub fn owner_write_matched(matched_count: u64) -> bool {
    matched_count == 1
}

/// Rule — A renewal that matched nothing no longer owns the exact fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_owner_row_result(row, result)))]
pub fn renewed_owner_row<T>(row: Option<T>) -> Result<T, OwnershipError> {
    match row {
        Some(row) => Ok(row),
        None => Err(OwnershipError::Stale),
    }
}

// formal: blocked — Await the initial member read and fence before the owner write. Apply owner_write_matched and renewed_owner_row to the two acknowledgments and decode via owner_from. | acquisition_ops::renewal_reads_then_fences_then_renews_the_exact_owner
pub async fn renew_attempt(
    port: &mut impl OwnerAttemptPort,
    token: &OwnershipToken,
    mut phase: impl FnMut(&'static str) + Send,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<OwnershipLease, OwnerAttemptError> {
    let id = &token.instance_id;
    phase("read_member");
    port.open_with_read(id).await?;
    phase("fence_member");
    // Writing the member row conflicts with drain and prevents renewing an
    // owner from a stale snapshot of membership.
    let matched = port
        .write_member("renew", id, Some(token), || {
            (
                doc! {
                    "_id": id, "draining": false,
                    "protocol": i64::from(PROTOCOL_VERSION),
                    "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                },
                doc! {"$inc": {"renewal_revision": 1_i64}},
            )
        })
        .await?;
    if !owner_write_matched(matched) {
        return Err(OwnershipError::Stale.into());
    }
    phase("renew_owner");
    let row = port
        .renew_owner(
            token_filter(token)?,
            vec![doc! {"$set": {
                "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
            }}],
        )
        .await?;
    Ok(owner_from(&renewed_owner_row(row)?, require_version)?)
}

// formal: blocked — Await the initial member read and release using the token_identity_filter identity. Apply owner_write_matched before decrementing. | acquisition_ops::release_accepts_the_expired_exact_token_and_only_decrements_once
pub async fn release_attempt(
    port: &mut impl OwnerAttemptPort,
    token: &OwnershipToken,
) -> Result<Option<OwnershipLease>, OwnerAttemptError> {
    port.open_with_read(&token.instance_id).await?;
    // An expired exact token can release its accounting too; a successor's
    // epoch never matches. Repeated/ambiguous releases are idempotent.
    let filter = token_identity_filter(token)?;
    let matched = port
        .release_owner(
            filter,
            doc! {"$set": {"instance_id": Bson::Null, "expires_at": DateTime::from_millis(0)}},
        )
        .await?;
    if owner_write_matched(matched) {
        decrement(port, "release", &token.instance_id).await?;
    }
    Ok(None)
}

// formal: blocked — Write the positive-accounting selector inside the supplied transaction; release accounting follows owner_write_matched. | acquisition_ops::release_accepts_the_expired_exact_token_and_only_decrements_once
pub async fn decrement(
    port: &mut impl OwnerAttemptPort,
    operation: &'static str,
    instance: &str,
) -> Result<(), OwnerAttemptError> {
    port.write_member(operation, instance, None, || {
        (
            doc! {"_id": instance, "owned_agents": {"$gt": 0_i64}},
            doc! {"$inc": {"owned_agents": -1_i64}},
        )
    })
    .await?;
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcquisitionCasOutcome {
    Applied,
    StaleFence,
    WriteConflict,
    Unknown,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AcquisitionCasObservation {
    Applied,
    Miss,
    StatementError(i32),
    Uncertain,
    Other,
}

/// MongoDB WriteConflict, from mongodb/mongo v8.0 src/mongo/base/error_codes.yml.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const WRITE_CONFLICT: i32 = 112;

/// Rule — Classify a write conflict from the statement error code, and keep uncertain outcomes distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_cas_result(observation, result)))]
pub fn classify_acquisition_cas(observation: AcquisitionCasObservation) -> AcquisitionCasOutcome {
    match observation {
        AcquisitionCasObservation::Applied => AcquisitionCasOutcome::Applied,
        AcquisitionCasObservation::Miss => AcquisitionCasOutcome::StaleFence,
        AcquisitionCasObservation::StatementError(code) if code == WRITE_CONFLICT => {
            AcquisitionCasOutcome::WriteConflict
        }
        AcquisitionCasObservation::Uncertain => AcquisitionCasOutcome::Unknown,
        AcquisitionCasObservation::StatementError(_) | AcquisitionCasObservation::Other => {
            AcquisitionCasOutcome::Other
        }
    }
}

// formal: blocked — Read MongoDB's opaque result and error kind, then apply classify_acquisition_cas for the diagnostic. | acquisition_ops::acquisition_cas_preserves_driver_error_classes
pub fn acquisition_outcome(result: &error::Result<Option<Document>>) -> AcquisitionCasOutcome {
    classify_acquisition_cas(match result {
        Ok(Some(_)) => AcquisitionCasObservation::Applied,
        Ok(None) => AcquisitionCasObservation::Miss,
        Err(error) => statement_observation(error),
    })
}

// formal: blocked — Name the variant of the driver's open ErrorKind and keep its statement code. | acquisition_ops::acquisition_cas_preserves_driver_error_classes
pub fn statement_observation(error: &error::Error) -> AcquisitionCasObservation {
    match error.kind.as_ref() {
        ErrorKind::Command(failure) => AcquisitionCasObservation::StatementError(failure.code),
        ErrorKind::Write(WriteFailure::WriteError(failure)) => {
            AcquisitionCasObservation::StatementError(failure.code)
        }
        ErrorKind::Io(_) | ErrorKind::Write(WriteFailure::WriteConcernError(_)) => {
            AcquisitionCasObservation::Uncertain
        }
        _ => AcquisitionCasObservation::Other,
    }
}
