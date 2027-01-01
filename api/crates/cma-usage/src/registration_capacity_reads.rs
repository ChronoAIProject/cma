//! Read the original registration marker and retained cohort evidence.

use std::time::Duration;

use cma_kit_mongo::require_version;
use cma_types::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    ClientSession, Collection, Database,
};

use crate::registration_capacity_rules::{
    registration_evidence_next, registration_retained_count, RegistrationCountError,
    RegistrationEvidence, REGISTRATION_EVIDENCE_COUNT,
};

const QUERY_TIME: Duration = Duration::from_secs(3);

pub const EXISTING_EVIDENCE: &[(&str, &str); REGISTRATION_EVIDENCE_COUNT] = &[
    ("users", "_id"),
    ("auth_subjects", "_id"),
    ("auth_api_bearers", "subject"),
    ("sandboxes", "owner"),
    ("agents", "owner"),
    ("sandbox_profiles", "owner"),
    ("workspace_profiles", "owner"),
    ("agent_profiles", "owner"),
    ("event_worker_profiles", "owner"),
    ("trigger_definitions", "owner"),
    ("trigger_launches", "owner"),
    ("bots", "owner"),
    ("provider_bindings", "record.owner"),
    ("cma_document_artifacts", "owner_subject"),
];

pub enum RegistrationActivationError {
    Driver(Error),
    Unreadable(StoreError),
}

// formal: blocked — Encode the original MongoDB marker key read before the proved registration_retained_count decision. | registration_keys_preserve_the_retained_bson
pub fn capacity_key() -> Document {
    doc! {"_id":{"scope":"registration_capacity"}}
}

// formal: blocked — Encode the original MongoDB receipt key read before legacy or active registration admission. | registration_keys_preserve_the_retained_bson
pub fn registration_key(subject: &SubjectId) -> Document {
    doc! {"_id":{"scope":"registration","subject":subject.as_str()}}
}

// formal: core — Validate the actual schema and signed BSON timestamp and count. | registration_capacity_rules::registration_retained_count
pub fn registration_count(document: &Document, schema_version: i64) -> Result<u64, StoreError> {
    require_version(document, schema_version).map_err(StoreError::Malformed)?;
    let signed = |field| match document.get(field) {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    };
    registration_retained_count(signed("activated_at"), signed("count")).map_err(|failure| {
        match failure {
            RegistrationCountError::Activation => {
                StoreError::Malformed("registration activation is invalid".into())
            }
            RegistrationCountError::Count => {
                StoreError::Malformed("registration count is invalid".into())
            }
        }
    })
}

// formal: core — Read the original marker and validate it before accepting activation. | registration_capacity_rules::registration_retained_count
pub async fn read_activation(
    admissions: &Collection<Document>,
    schema_version: i64,
    session: Option<&mut ClientSession>,
) -> Result<bool, RegistrationActivationError> {
    let query = admissions.find_one(capacity_key()).max_time(QUERY_TIME);
    let marker = match session {
        Some(session) => query.session(session).await,
        None => query.await,
    }
    .map_err(RegistrationActivationError::Driver)?;
    if let Some(marker) = marker {
        registration_count(&marker, schema_version)
            .map_err(RegistrationActivationError::Unreadable)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

// formal: blocked — Supply the actual MongoDB receipt presence to the proved public owner and home reserve paths. | public_lookup_uses_only_receipt_presence
pub async fn is_public(
    admissions: &Collection<Document>,
    owner: &SubjectId,
    session: Option<&mut ClientSession>,
) -> Result<bool, Error> {
    let query = admissions
        .find_one(registration_key(owner))
        .projection(doc! {"_id":1});
    let receipt = match session {
        Some(session) => query.session(session).await?,
        None => query.await?,
    };
    Ok(receipt.is_some())
}

// formal: core — The actual receipt and each observed retained row determine whether to stop or read the next original collection. | registration_capacity_rules::registration_evidence_next
pub async fn known_subject(
    admissions: &Collection<Document>,
    database: &Database,
    subject: &SubjectId,
    mut session: Option<&mut ClientSession>,
) -> Result<bool, Error> {
    let query = admissions.find_one(registration_key(subject));
    let registered = match session.as_deref_mut() {
        Some(session) => query.session(session).await?,
        None => query.await?,
    };
    let mut found = registered.is_some();
    let mut next = 0;
    loop {
        let index = match registration_evidence_next(found, next) {
            RegistrationEvidence::Known => return Ok(true),
            RegistrationEvidence::Unknown => return Ok(false),
            RegistrationEvidence::Find { index } => index,
        };
        let (collection, field) = EXISTING_EVIDENCE[index];
        let mut filter = Document::new();
        filter.insert(field, subject.as_str());
        let rows = database.collection::<Document>(collection);
        let query = rows
            .find_one(filter)
            .projection(doc! {"_id":1})
            .max_time(QUERY_TIME);
        let existing = match session.as_deref_mut() {
            Some(session) => query.session(session).await?,
            None => query.await?,
        };
        found = existing.is_some();
        next = index + 1;
    }
}
