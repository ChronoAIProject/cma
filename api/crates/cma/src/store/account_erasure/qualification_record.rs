//! The operator-provisioned transaction drain qualification.
//!
//! Configuration never mints this authority, and neither does a readable Mongo
//! parameter. The operator's qualification procedure records its evidence
//! digest and verified limits in one document; every record-erasure batch
//! re-reads it, and the barrier checks it against the live server's
//! `transactionLifetimeLimitSeconds` (`TransactionDrainQualification::seconds`).
//! The record is bound to one deployment, database and writer cohort; an
//! absent, malformed or mismatched record blocks the cohort.
use super::drain_qualification::{
    decode_drain_hex, live_lifetime_admitted, observe_optional_drain_evidence,
    qualify_drain_record, DrainQualificationError, DrainRecordEvidence,
};
use super::{Error, TransactionDrainQualification};
use crate::store::durability::majority_collection;
use mongodb::{
    bson::{doc, Document},
    Database,
};

pub(crate) const QUALIFICATIONS: &str = "account_erasure_qualifications";
const CURRENT: &str = "current";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    _id: String,
    evidence_sha256: String,
    deployment_id: String,
    database: String,
    writer_cohort: String,
    qualified_lifetime_secs: i64,
    finality_secs: i64,
    #[serde(default)]
    execution_erasure_sha256: Option<String>,
    #[serde(default)]
    sandbox_claims_sha256: Option<String>,
}

/// Everything a drain window was qualified under. Any change to it restarts
/// the window, so elapsed time under other evidence never counts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Identity {
    pub writer_cohort: String,
    pub evidence_sha256: String,
    pub qualified_lifetime_secs: i64,
    pub finality_secs: i64,
    pub execution_erasure_sha256: Option<String>,
    pub sandbox_claims_sha256: Option<String>,
}

/// The writer cohort a qualification covers: every writer of one database in
/// one deployment.
// formal: no decision — Format the supplied deployment and database as the existing slash-delimited cohort string.
pub(crate) fn writer_cohort(deployment_id: &str, database: &str) -> String {
    format!("{deployment_id}/{database}")
}

/// The current qualification for this deployment and database, with its
/// evidence digest, or the cohort block that stops erasure.
// formal: core — Read the majority qualification for this deployment and database and forward the checked verdict. | MongoDB and BSON | Use the fixed current-record key and pass the row and actual database to the checked reader. | store::account_erasure::drain_qualification::qualify_drain_record
pub(crate) async fn current(
    db: &Database,
    deployment_id: &str,
) -> Result<(TransactionDrainQualification, Identity), Error> {
    let row = majority_collection::<Document>(db, QUALIFICATIONS)
        .find_one(doc! {"_id": CURRENT})
        .await?
        .ok_or(DrainQualificationError::Required)?;
    read_record(row, deployment_id, db.name()).map_err(Error::from)
}

// formal: core — Apply the checked identity, limits and optional-authority rule to the stored record. | BSON | Carry each decoded field and present evidence value into the rule and retain the original checkpoint identity. | store::account_erasure::drain_qualification::qualify_drain_record
fn read_record(
    row: Document,
    deployment: &str,
    database: &str,
) -> Result<(TransactionDrainQualification, Identity), DrainQualificationError> {
    let record: Record = mongodb::bson::deserialize_from_document(row)
        .map_err(|_| DrainQualificationError::Required)?;
    let cohort = writer_cohort(deployment, database);
    let qualification = qualify_drain_record(
        DrainRecordEvidence {
            deployment: &record.deployment_id,
            database: &record.database,
            cohort: &record.writer_cohort,
            digest: digest(&record.evidence_sha256),
            lifetime: record.qualified_lifetime_secs,
            finality: record.finality_secs,
            execution: observe_optional_drain_evidence(
                record.execution_erasure_sha256.is_some(),
                record.execution_erasure_sha256.as_deref().and_then(digest),
            ),
            sandbox: observe_optional_drain_evidence(
                record.sandbox_claims_sha256.is_some(),
                record.sandbox_claims_sha256.as_deref().and_then(digest),
            ),
        },
        deployment,
        database,
        &cohort,
    )?;
    let identity = Identity {
        writer_cohort: record.writer_cohort,
        evidence_sha256: record.evidence_sha256,
        qualified_lifetime_secs: record.qualified_lifetime_secs,
        finality_secs: record.finality_secs,
        execution_erasure_sha256: record.execution_erasure_sha256,
        sandbox_claims_sha256: record.sandbox_claims_sha256,
    };
    Ok((qualification, identity))
}

/// The server's transaction lifetime. Only a successful, in-range read counts:
/// a permission or transport error is a failure, never an absent value.
// formal: core — Require a readable server lifetime admitted by the checked bound. | MongoDB and BSON | Preserve the driver error and send the decoded nonnegative BSON integer to the lifetime rule. | store::account_erasure::drain_qualification::live_lifetime_admitted
pub(crate) async fn live_lifetime(db: &Database) -> Result<u64, Error> {
    let row = db
        .client()
        .database("admin")
        .run_command(doc! {"getParameter": 1, "transactionLifetimeLimitSeconds": 1})
        .await?;
    let observed = row
        .get_i64("transactionLifetimeLimitSeconds")
        .or_else(|_| {
            row.get_i32("transactionLifetimeLimitSeconds")
                .map(i64::from)
        })
        .ok()
        .and_then(|value| u64::try_from(value).ok());
    if let Some(seconds) = observed {
        if live_lifetime_admitted(seconds) {
            return Ok(seconds);
        }
    }
    Err(Error::Store(
        "transactionLifetimeLimitSeconds is unreadable".into(),
    ))
}

/// A lowercase hex SHA-256 digest.
// formal: core — Decode the full lowercase evidence digest. | UTF-8 | Send every byte of the original string to the checked decoder. | store::account_erasure::drain_qualification::decode_drain_hex
fn digest(hex: &str) -> Option<[u8; 32]> {
    decode_drain_hex(hex.as_bytes())
}

#[cfg(test)]
#[path = "qualification_record_tests.rs"]
mod tests;
