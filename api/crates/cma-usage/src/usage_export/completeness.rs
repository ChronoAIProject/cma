//! Completeness statement records and the write data for a single minute.
use super::{
    allocated_payload::billing_id,
    completeness_rules::{
        allocated_fact_coverage, allocated_resource, allocated_retry_update, completeness_revision,
        completeness_size_allowed, coverage_fields, outcome_attempts, outcome_fields,
        predecessor_digest, retained_text_matches, AllocatedResource, RetainedRevision,
    },
    contract::evidence_millis,
    records::{hash, number, Captured},
    EvidenceError, FrozenUsageEvent,
};
use crate::completeness_contract::{
    Basis, Coverage, Dimension, FactRef, Number, Resource, Statement,
};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, DateTime, Document};
use serde_json::Value;

pub use super::completeness_rules::{MinuteOutcome, RetryUpdate};

// formal: no decision — Format the BSON head key from the namespace, stream, minute and basis.
pub fn head_id(namespace: &str, stream: &str, minute: u64, basis: Basis) -> Document {
    doc! {"usage_completeness_head_v1":format!("{}/{}/{minute:016x}/{basis:?}", hash(namespace.as_bytes()), stream)}
}

// formal: no decision — Format the BSON outbox key from the namespace and statement ID.
pub fn outbox_id(namespace: &str, id: &str) -> Document {
    doc! {"usage_completeness_outbox_v1":format!("{}/{id}", hash(namespace.as_bytes()))}
}

// formal: no decision — Pass the statement coordinates to DeterministicKeyTree and billing_id.
pub fn statement_id(
    namespace: &str,
    source: &str,
    minute: u64,
    basis: Basis,
    revision: u64,
) -> String {
    let identity = DeterministicKeyTree::new(source, namespace, revision);
    billing_id(
        &identity,
        "completeness-statement",
        &format!("{basis:?}/{minute}"),
    )
}

// formal: core — Wrap the checked evidence_millis result in Number.
pub fn millis(seconds: u64) -> Result<Number, EvidenceError> {
    evidence_millis(seconds).map(Number)
}

// formal: blocked — Serde JSON array indexing and iteration supply the first matching fact. retained_text_matches proves its exact minute comparison.
pub fn event_fact(event: &Value, minute: Number) -> Result<&Value, EvidenceError> {
    let minute = minute.0.to_string();
    let facts = event["facts"].as_array().ok_or(EvidenceError::Corrupt)?;
    facts
        .iter()
        .find(|fact| retained_text_matches(fact["bucket_start_ms"].as_str(), &minute))
        .ok_or(EvidenceError::Corrupt)
}

// formal: no decision — Read the required Serde JSON text field.
pub fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, EvidenceError> {
    value[name].as_str().ok_or(EvidenceError::Corrupt)
}

// formal: core — Apply allocated_resource and project the corresponding retained ID and generation.
pub fn resource(capture: &Captured, dimension: Dimension) -> Option<Resource> {
    let allocation = &capture.source.allocation;
    match allocated_resource(dimension, allocation.running, allocation.disk_gib)? {
        AllocatedResource::Runtime => Some(Resource {
            id: capture.resource.runtime_id.clone()?,
            generation: capture.resource.runtime_generation?.to_string(),
        }),
        AllocatedResource::Home => Some(Resource {
            id: capture.resource.home_id.clone()?,
            generation: capture.resource.home_generation.clone()?,
        }),
    }
}

// formal: no decision — Project the event fields and decode the required text and integer fact fields.
pub fn fact_reference(event: &FrozenUsageEvent, fact: &Value) -> Result<FactRef, EvidenceError> {
    Ok(FactRef {
        stream_id: event.stream_id.clone(),
        fact_id: field(fact, "fact_id")?.into(),
        event_id: event.event_id.clone(),
        event_digest: event.digest.clone(),
        evidence_revision: Number(
            field(fact, "evidence_revision")?
                .parse()
                .map_err(|_| EvidenceError::Corrupt)?,
        ),
    })
}

// formal: blocked — Serde JSON indexing supplies the quality and quantity. coverage_fields and allocated_fact_coverage prove the field selection and decoded coverage.
pub fn coverage(
    fact: &Value,
    dimension: Dimension,
    basis: Basis,
) -> Result<Coverage, EvidenceError> {
    let (dimension_name, metric) = coverage_fields(dimension, basis);
    let quantity = fact["quantities"][metric].as_str();
    let quality = field(&fact["coverage"][dimension_name], "quality")?;
    allocated_fact_coverage(quality, quantity)
}

// formal: blocked — BSON binary access, SHA-256 and Serde JSON decoding supply the retained bytes and digest. retained_text_matches proves the digest gate and Statement validates the decoded shape and contents.
pub fn read_retained(row: &Document) -> Result<Statement, EvidenceError> {
    let bytes = row
        .get_binary_generic("canonical")
        .map_err(|_| EvidenceError::Corrupt)?;
    if !retained_text_matches(row.get_str("digest").ok(), &hash(bytes)) {
        return Err(EvidenceError::Corrupt);
    }
    let value = serde_json::from_slice(bytes).map_err(|_| EvidenceError::Corrupt)?;
    Statement::from_value(value).map_err(|_| EvidenceError::Corrupt)
}

#[derive(Debug)]
pub enum Publication {
    Unchanged,
    Oversized,
    Write {
        outbox: Document,
        head: Document,
        insert_head: bool,
    },
}

/// Prepare both writes before the caller inserts the outbox and replaces the head.
// formal: blocked — Serde JSON canonicalization, SHA-256 and BSON document construction encode the write data. completeness_revision, retained_text_matches, predecessor_digest, Statement::validate and completeness_size_allowed prove the guards.
pub fn plan_publication(
    mut statement: Statement,
    source: &str,
    minute: u64,
    head_id: &Document,
    previous: Option<&Document>,
) -> Result<Publication, EvidenceError> {
    let mut comparable = serde_json::to_value(&statement).map_err(|_| EvidenceError::Corrupt)?;
    let object = comparable.as_object_mut().ok_or(EvidenceError::Corrupt)?;
    for key in [
        "statement_id",
        "revision",
        "previous_statement_digest",
        "positions",
    ] {
        object.remove(key);
    }
    let semantic =
        hash(&serde_json_canonicalizer::to_vec(&comparable).map_err(|_| EvidenceError::Corrupt)?);
    let retained = previous.map(|row| {
        if retained_text_matches(row.get_str("semantic").ok(), &semantic) {
            RetainedRevision::Unchanged
        } else {
            RetainedRevision::Changed(row.get_i64("revision").ok())
        }
    });
    let Some(revision) = completeness_revision(retained)? else {
        return Ok(Publication::Unchanged);
    };
    statement.revision = Number(revision);
    statement.previous_statement_digest =
        predecessor_digest(previous.map(|row| row.get_str("digest").ok()))?.map(str::to_owned);
    statement.statement_id = statement_id(
        &statement.producer_namespace,
        source,
        minute,
        statement.basis,
        revision,
    );
    statement.validate().map_err(|_| EvidenceError::Corrupt)?;
    let bytes = serde_json_canonicalizer::to_vec(&statement).map_err(|_| EvidenceError::Corrupt)?;
    if !completeness_size_allowed(bytes.len()) {
        return Ok(Publication::Oversized);
    }
    let digest = hash(&bytes);
    let canonical = Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    };
    let outbox = doc! {"_id":outbox_id(&statement.producer_namespace,&statement.statement_id),"document_schema_version":1_i64,"canonical":&canonical,"digest":&digest,"status":"pending","generation":0_i64};
    let head = doc! {"_id":head_id,"document_schema_version":1_i64,"canonical":canonical,"digest":digest,"semantic":semantic,"revision":number(revision)?};
    Ok(Publication::Write {
        outbox,
        head,
        insert_head: previous.is_none(),
    })
}

// formal: no decision — Format the shared namespace and stream key prefix.
fn prefix(namespace: &str, stream: &str) -> String {
    format!("{}/{stream}/", hash(namespace.as_bytes()))
}

// formal: no decision — Format the minute and basis as the BSON outcome key.
pub fn outcome_id(namespace: &str, stream: &str, minute: u64, basis: Basis) -> Document {
    doc! {"usage_completeness_outcome_v1":format!("{}{minute:016x}/{basis:?}",prefix(namespace,stream))}
}

// formal: no decision — Format the allocated retry minute as a BSON key.
pub fn retry_id(namespace: &str, stream: &str, minute: u64) -> Document {
    doc! {"usage_completeness_retry_v1":format!("{}{minute:016x}",prefix(namespace,stream))}
}

// formal: no decision — Encode the inclusive lower and exclusive upper BSON keys for the stream.
pub fn retry_bounds(namespace: &str, stream: &str) -> (Document, Document) {
    let prefix = prefix(namespace, stream);
    let upper = format!("{}0", prefix.trim_end_matches('/'));
    (
        doc! {"usage_completeness_retry_v1":prefix},
        doc! {"usage_completeness_retry_v1":upper},
    )
}

// formal: blocked — BSON document construction and BSON DateTime encode the record. outcome_attempts, outcome_fields, signed_storage and allocated_retry_update prove the decisions.
pub fn plan_outcome(
    id: &Document,
    minute: u64,
    basis: Basis,
    outcome: MinuteOutcome,
    previous_attempts: Option<i64>,
    updated_at: DateTime,
) -> Result<(Document, RetryUpdate), EvidenceError> {
    let attempts = outcome_attempts(previous_attempts)?;
    let (status, reason) = outcome_fields(outcome);
    let row = doc! {"_id":id,"document_schema_version":1_i64,"status":status,"reason":reason,"attempts":attempts,"minute":number(minute)?,"updated_at":updated_at};
    Ok((row, allocated_retry_update(basis, outcome, attempts)))
}
