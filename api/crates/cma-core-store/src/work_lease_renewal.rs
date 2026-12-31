//! Renew existing work claims without changing their generation or revision.

use layer2_core::sandbox::store::{SandboxStoreError, WorkLeaseGrant, WORK_LEASE_SECONDS};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::options::ReturnDocument;

pub mod rules;
use rules::{legacy_remaining_millis, renewal_deadline, renewal_expiry_millis, RenewalDeadline};

#[derive(Debug)]
pub enum RenewalError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for RenewalError {
    // formal: no decision — Carry the original store error in the domain variant.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<mongodb::error::Error> for RenewalError {
    // formal: no decision — Carry the original driver error and all of its labels.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

// formal: core — Request the checked short deadline and relay the typed renewal result. | work_lease_renewal::rules::renewal_deadline
pub async fn grant(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: Option<&mut mongodb::ClientSession>,
    versions: fn() -> Document,
) -> Result<Option<WorkLeaseGrant>, RenewalError> {
    extend(rows, identity, requested_until, session, true, versions).await
}

// formal: core — Request the checked short deadline using the supplied session. | work_lease_renewal::rules::renewal_deadline
pub async fn grant_in_transaction(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: &mut mongodb::ClientSession,
    versions: fn() -> Document,
) -> Result<Option<WorkLeaseGrant>, RenewalError> {
    extend(
        rows,
        identity,
        requested_until,
        Some(session),
        true,
        versions,
    )
    .await
}

// formal: core — Apply the checked numeric and plan choices before projecting the renewal receipt from MongoDB. | work_lease_renewal::rules::renewal_expiry_millis
async fn extend(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: Option<&mut mongodb::ClientSession>,
    short: bool,
    versions: fn() -> Document,
) -> Result<Option<WorkLeaseGrant>, RenewalError> {
    let requested_until = renewal_expiry_millis(layer2_core::seconds_from_rfc3339(requested_until))
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    let mode = renewal_deadline(short);
    let filter = doc! {"$and":[identity,{
        "document_schema_version":versions(),
        "$expr":{"$gt":[requested_until,"$$NOW"]},
    }]};
    let deadline = render_renewal_deadline(requested_until, short);
    let update = rows
        .find_one_and_update(
            filter,
            vec![doc! {"$set":{
                "work_lease_expires_at":deadline.clone(),
                "record.work.lease.expires_at":deadline,
            }}],
        )
        .return_document(ReturnDocument::After)
        .projection(doc! {"work_lease_expires_at":1,
        "remaining_millis":{"$subtract":[{"$toDate":"$work_lease_expires_at"},"$$NOW"]}});
    let result = match session {
        Some(session) => update.session(session).await,
        None => update.await,
    }?;
    Ok(result
        .map(|row| {
            let until = row
                .get_str("work_lease_expires_at")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let remaining = row
                .get_i64("remaining_millis")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            if matches!(mode, RenewalDeadline::Short) {
                WorkLeaseGrant::new(until.to_owned(), remaining)
            } else {
                Ok(WorkLeaseGrant {
                    expires_at: until.to_owned(),
                    valid_for: std::time::Duration::from_millis(legacy_remaining_millis(remaining)),
                })
            }
        })
        .transpose()?)
}

/// MongoDB applies the same cap and expiry floor in both renewal entry points.
// formal: core — Render the checked deadline mode with MongoDB date expressions. | work_lease_renewal::rules::renewal_deadline
pub fn render_renewal_deadline(requested_until: DateTime, short: bool) -> Document {
    let capped = doc! {"$min":[requested_until,
    {"$dateAdd":{"startDate":"$$NOW","unit":"second",
        "amount":WORK_LEASE_SECONDS as i64}}]};
    let requested = match renewal_deadline(short) {
        RenewalDeadline::Short => capped,
        RenewalDeadline::Legacy => {
            // A compatible OFF caller cannot bypass a retained short-claim floor
            // through the older expiry-only API. Never-activated rows stay legacy.
            doc! {"$cond":[{"$eq":["$record.work.authority_protocol","renewed_v1"]},
            capped, requested_until]}
        }
    };
    let deadline = doc! {"$dateToString":{"format":"%Y-%m-%dT%H:%M:%SZ",
    "date":requested,"timezone":"UTC"}};
    doc! {"$max":["$work_lease_expires_at",deadline]}
}

// Legacy callers retain their expiry-only receipt and long-lease semantics.
// formal: core — Request the checked legacy deadline and return the original expiry text. | work_lease_renewal::rules::renewal_deadline
pub async fn renew(
    rows: &mongodb::Collection<Document>,
    identity: Document,
    requested_until: &str,
    session: Option<&mut mongodb::ClientSession>,
    versions: fn() -> Document,
) -> Result<Option<String>, RenewalError> {
    extend(rows, identity, requested_until, session, false, versions)
        .await
        .map(|grant| grant.map(|grant| grant.expires_at))
}
