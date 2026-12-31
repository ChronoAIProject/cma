//! Admission, refusal and lookup of one creation request and its stored proof.

use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    options::{DatabaseOptions, ReadConcern, ReadPreference, SelectionCriteria},
    ClientSession, Collection, Database,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use layer2_core::SubjectId;

use crate::account_fence::AccountDeletionFence;
use crate::creation_coverage::CreationCoverage;
use crate::creation_legacy::{LegacyCreation, LegacyOperation};
use crate::DOCUMENT_SCHEMA_VERSION;

mod admission;
mod lookup;
pub mod rules;
mod validation;

#[doc(hidden)]
pub use admission::failure_label;
pub use admission::AdmittedOperation;
pub use validation::StoredCode;

use rules::{
    operation_name, stored_proof, CreationPeriod, CreationRefusal, CreationState, ProofFacts,
    RequestScope, StatusRow, StoredProof,
};

/// The proofs of one deployment, and what their answers need from other stores.
pub struct CreationRequests<'a> {
    pub coverage: CreationCoverage<'a>,
    /// The rows from before the certificate.
    pub legacy: LegacyCreation,
    pub accounts: &'a dyn AccountDeletionFence,
    /// The collection of the account deletions.
    pub deletions: &'a str,
    /// The hash of a list of fields, each with its length.
    pub hash: fn(&[&str]) -> String,
}

/// One creation request in the words of its stored proof.
pub struct CreationRequest<'a> {
    pub operation: LegacyOperation,
    pub owner: &'a SubjectId,
    pub deployment: &'a str,
    pub key: &'a str,
    /// The id of the proof of this owner, operation and key.
    pub record_id: String,
    /// The digest of everything that identifies the request.
    pub identity: String,
    /// A key from before the certificate has no period.
    pub period: Result<Option<CreationPeriod<'a>>, CreationRefusal>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CreationRecord<Code> {
    #[serde(rename = "_id")]
    record_id: String,
    #[serde(rename = "document_schema_version")]
    version: i64,
    owner: String,
    deployment: String,
    operation: String,
    epoch: String,
    day: i64,
    identity: String,
    generation: String,
    lease_until: DateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    state: CreationState<Code>,
}

// formal: no decision — Report every failed read as unavailable evidence.
fn unavailable<E>(_: E) -> CreationRefusal {
    CreationRefusal::Unavailable
}

// formal: core — Name the facts that a stored proof must share with its request. | creation_requests::rules::operation_name
fn asked_facts<'a>(request: &'a CreationRequest<'_>, period: CreationPeriod<'a>) -> ProofFacts<'a> {
    ProofFacts {
        deployment: request.deployment,
        operation: operation_name(request.operation),
        epoch: period.epoch,
        day: period.day,
        identity: &request.identity,
    }
}

impl<Code> CreationRecord<Code> {
    // formal: blocked — Name the facts of a stored proof for the rule. | Rust String and Option | The stored fields without a change. No choice here. | creation_requests::a_stored_proof_is_checked_before_it_answers
    fn stored(&self) -> StoredProof<'_> {
        StoredProof {
            version: self.version,
            facts: ProofFacts {
                deployment: &self.deployment,
                operation: &self.operation,
                epoch: &self.epoch,
                day: self.day,
                identity: &self.identity,
            },
            generation: &self.generation,
            operation_id: self.operation_id.as_deref(),
        }
    }
}

// formal: blocked — Read the version and the status of a row. | BSON Document | A field of another type counts as absent. The rules decide what that means. | creation_requests::a_row_of_another_store_gives_its_version_and_status
#[doc(hidden)]
pub fn status_row(row: &Document) -> StatusRow<'_> {
    StatusRow {
        version: row.get_i64("document_schema_version").ok(),
        status: row.get_str("status").ok(),
    }
}

// formal: core — Read the proof of a request and check it before it answers. | MongoDB driver and serde | A row that does not decode is unavailable. A request without a row has no proof. | creation_requests::rules::stored_proof
async fn read_record<Code: DeserializeOwned>(
    records: &Collection<Document>,
    requests: &CreationRequests<'_>,
    request: &CreationRequest<'_>,
    period: CreationPeriod<'_>,
    session: &mut ClientSession,
) -> Result<Option<CreationRecord<Code>>, CreationRefusal> {
    let row = records
        .find_one(doc! {"_id": &request.record_id, "owner": request.owner.as_str()})
        .max_time(requests.coverage.io_budget)
        .session(session)
        .await
        .map_err(unavailable)?;
    let Some(row) = row else { return Ok(None) };
    let row: CreationRecord<Code> = deserialize_from_document(row).map_err(unavailable)?;
    stored_proof(
        row.stored(),
        asked_facts(request, period),
        DOCUMENT_SCHEMA_VERSION,
    )?;
    Ok(Some(row))
}

impl CreationRequests<'_> {
    // formal: no decision — Name the scope of a request next to the own deployment.
    fn scope<'a>(&'a self, request: &'a CreationRequest<'_>) -> RequestScope<'a> {
        RequestScope {
            operation: request.operation,
            deployment: request.deployment,
            configured: self.coverage.deployment,
        }
    }
}

// formal: blocked — Open one snapshot of the primary for all reads of a request. | MongoDB driver | Fixed options. No choice here. | creation_requests::a_lookup_reads_one_snapshot
async fn read_snapshot(database: &Database) -> Result<(Database, ClientSession), CreationRefusal> {
    let client = database.client();
    let session = client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    // The driver keeps an inherited read concern level when it adds the
    // session's snapshot time. Supply snapshot explicitly on this handle.
    let options = DatabaseOptions::builder()
        .read_concern(ReadConcern::snapshot())
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .build();
    Ok((
        client.database_with_options(database.name(), options),
        session,
    ))
}
