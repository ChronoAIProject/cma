//! The operator-provisioned transaction drain qualification (PE ruling D1).
//!
//! Configuration never mints this authority, and neither does a readable Mongo
//! parameter. The operator's qualification procedure records its evidence
//! digest and verified limits in one document; every record-erasure batch
//! re-reads it, and the barrier checks it against the live server's
//! `transactionLifetimeLimitSeconds` (`TransactionDrainQualification::seconds`).
//! The record is bound to one deployment, database and writer cohort; an
//! absent, malformed or mismatched record blocks the cohort.
use super::{CohortBlock, Error, TransactionDrainQualification};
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
pub(crate) fn writer_cohort(deployment_id: &str, database: &str) -> String {
    format!("{deployment_id}/{database}")
}

/// The current qualification for this deployment and database, with its
/// evidence digest, or the cohort block that stops erasure.
pub(crate) async fn current(
    db: &Database,
    deployment_id: &str,
) -> Result<(TransactionDrainQualification, Identity), Error> {
    let required = || Error::cohort(CohortBlock::TransactionDrainQualificationRequired);
    let row = majority_collection::<Document>(db, QUALIFICATIONS)
        .find_one(doc! {"_id": CURRENT})
        .await?
        .ok_or_else(required)?;
    let record: Record = mongodb::bson::deserialize_from_document(row).map_err(|_| required())?;
    if record.deployment_id != deployment_id
        || record.database != db.name()
        || record.writer_cohort != writer_cohort(deployment_id, db.name())
    {
        return Err(required());
    }
    let identity = Identity {
        writer_cohort: record.writer_cohort.clone(),
        evidence_sha256: record.evidence_sha256.clone(),
        qualified_lifetime_secs: record.qualified_lifetime_secs,
        finality_secs: record.finality_secs,
        execution_erasure_sha256: record.execution_erasure_sha256.clone(),
        sandbox_claims_sha256: record.sandbox_claims_sha256.clone(),
    };
    let lifetime = u64::try_from(record.qualified_lifetime_secs).map_err(|_| required())?;
    let finality = u64::try_from(record.finality_secs).map_err(|_| required())?;
    let mut qualification = TransactionDrainQualification::from_verified_limits(
        digest(&record.evidence_sha256).ok_or_else(required)?,
        lifetime,
        finality,
    )?;
    if let Some(evidence) = record.execution_erasure_sha256 {
        qualification = qualification
            .with_execution_erasure(digest(&evidence).ok_or_else(|| {
                Error::cohort(CohortBlock::ExecutionErasureQualificationRequired)
            })?)?;
    }
    if let Some(evidence) = record.sandbox_claims_sha256 {
        qualification =
            qualification
                .with_sandbox_claims(digest(&evidence).ok_or_else(|| {
                    Error::cohort(CohortBlock::SandboxClaimQualificationRequired)
                })?)?;
    }
    Ok((qualification, identity))
}

/// The server's transaction lifetime. Only a successful, in-range read counts:
/// a permission or transport error is a failure, never an absent value.
pub(crate) async fn live_lifetime(db: &Database) -> Result<u64, Error> {
    let row = db
        .client()
        .database("admin")
        .run_command(doc! {"getParameter": 1, "transactionLifetimeLimitSeconds": 1})
        .await?;
    let seconds = row
        .get_i64("transactionLifetimeLimitSeconds")
        .or_else(|_| {
            row.get_i32("transactionLifetimeLimitSeconds")
                .map(i64::from)
        })
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| (1..=super::drain_qualification::MAX_LIFETIME_SECONDS).contains(value))
        .ok_or_else(|| Error::Store("transactionLifetimeLimitSeconds is unreadable".into()))?;
    Ok(seconds)
}

/// A lowercase hex SHA-256 digest.
fn digest(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut out = [0; 32];
    for (index, pair) in hex.as_bytes().chunks(2).enumerate() {
        out[index] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[path = "qualification_record_tests.rs"]
mod tests;
