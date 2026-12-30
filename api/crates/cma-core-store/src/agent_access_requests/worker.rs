//! Single-collection worker custody for persisted Agent access requests.

use layer2_core::sandbox::agent_access::AgentAccessError;
use mongodb::{bson::doc, bson::Document, ClientSession, Collection};

pub use super::query_rules::ACTIVE;
use super::worker_rules::exactly_one_match;
use super::{
    document, encode_live_lease, lease_filter, query_rules, read, AgentAccessLease,
    AgentAccessRecord,
};

#[derive(Debug)]
pub enum WorkerStoreError {
    Domain(AgentAccessError),
    Driver(mongodb::error::Error),
}

impl From<AgentAccessError> for WorkerStoreError {
    // formal: no decision — Wrap the existing domain error without changing it.
    fn from(value: AgentAccessError) -> Self {
        Self::Domain(value)
    }
}

impl From<mongodb::error::Error> for WorkerStoreError {
    // formal: no decision — Wrap the original MongoDB error for the caller’s retry handling.
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

// formal: core — Encode the proved active phases, due time, Pending age and lease expiry. | BSON Document | The filter keeps the two disjunctions within the same conjunction. | agent_access_requests::query_rules::claimable
pub fn claimable_filter(now: i64, pending_cutoff: &str) -> Document {
    let query = query_rules::claimable(now, pending_cutoff);
    doc! {
        "record.phase": {(query.phase_membership): query.phases},
        "record.retry_at": {(query.cutoff_comparison): query.retry_through},
        (query.conjunction): [
            {(query.alternative): [
                {"record.phase": {(query.pending_comparison): query.pending}},
                {"record.created_at": {(query.cutoff_comparison): query.pending_through}},
            ]},
            {(query.alternative): Vec::from(query.lease_options.map(encode_claim_lease))},
        ],
    }
}

// formal: core — Encode the proved missing or expired lease alternatives. | BSON Document | Map the selected variant to a null test or an exact cutoff. | agent_access_requests::query_rules::claimable
fn encode_claim_lease(lease: query_rules::ClaimLease) -> Document {
    match lease {
        query_rules::ClaimLease::Missing(field) => doc! {(field): null},
        query_rules::ClaimLease::Expired(field, comparison, sample) => {
            doc! {(field): {(comparison): sample}}
        }
    }
}

// formal: core — Encode the stable Worker discovery order. | BSON Document | Emit the three proved sort keys in order. | agent_access_requests::query_rules::claim_order
pub fn claimable_sort() -> Document {
    let order = query_rules::claim_order();
    doc! {(order.retry.0): order.retry.1, (order.creation.0): order.creation.1, (order.identity.0): order.identity.1}
}

// formal: blocked — Read one due request in the caller's MongoDB snapshot. | MongoDB driver | The driver performs the projected query and sort in the supplied session. | agent_access_worker::worker_discovery_uses_inclusive_cutoffs_and_stable_order
pub async fn find_claimable(
    requests: &Collection<Document>,
    session: &mut ClientSession,
    now: i64,
    pending_cutoff: &str,
) -> Result<Option<Document>, mongodb::error::Error> {
    requests
        .find_one(claimable_filter(now, pending_cutoff))
        .sort(claimable_sort())
        .session(session)
        .await
}

// formal: blocked — Return only the request still bound to this worker lease. | MongoDB and BSON decoder | The driver finds the exact lease before the caller-supplied decoder runs. | agent_access_worker::worker_replacements_fence_the_exact_revision_and_live_lease
pub async fn read_leased(
    requests: &Collection<Document>,
    session: &mut ClientSession,
    lease: &AgentAccessLease,
    now: i64,
    schema_version: i64,
    decode: impl FnOnce(&Document) -> Result<AgentAccessRecord, String>,
) -> Result<AgentAccessRecord, WorkerStoreError> {
    let value = requests
        .find_one(lease_filter(lease, now, schema_version))
        .session(session)
        .await?
        .ok_or(AgentAccessError::Conflict)?;
    let record = read(&value, decode)?;
    if record.phase.terminal() {
        return Err(AgentAccessError::Conflict.into());
    }
    Ok(record)
}

// formal: core — Encode the exact initial claim revision and schema. | BSON Document | Map an unrepresentable revision to Unavailable. | agent_access_requests::query_rules::replacement
pub fn claim_replacement_filter(
    id: &str,
    previous_revision: u64,
    schema_version: i64,
) -> Result<Document, AgentAccessError> {
    let plan = query_rules::replacement(id, previous_revision, schema_version, ())
        .ok_or(AgentAccessError::Unavailable)?;
    Ok(
        doc! {"_id": plan.id, "record.revision": plan.revision, "document_schema_version": plan.schema},
    )
}

// formal: core — Bind the exact previous revision to the proved live lease. | BSON Document | Encode the retained lease before its revision predicate. | agent_access_requests::query_rules::replacement
pub fn leased_replacement_filter(
    lease: &AgentAccessLease,
    now: i64,
    previous_revision: u64,
    schema_version: i64,
) -> Result<Document, AgentAccessError> {
    let live = query_rules::live_lease(&lease.id, &lease.token, &lease.holder, now, schema_version);
    let plan = query_rules::replacement(&lease.id, previous_revision, schema_version, live)
        .ok_or(AgentAccessError::Unavailable)?;
    let mut predicate = encode_live_lease(plan.lease);
    predicate.insert("record.revision", plan.revision);
    Ok(predicate)
}

// formal: blocked — Accept a replacement when exactly one request was matched. | Awaited MongoDB driver | The match count is proved by worker_rules::exactly_one_match, and worker_discovery_and_replacement_share_the_callers_snapshot records the driver calls. | agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
pub async fn replace_one(
    requests: &Collection<Document>,
    session: &mut ClientSession,
    predicate: Document,
    record: &AgentAccessRecord,
    schema_version: i64,
) -> Result<(), WorkerStoreError> {
    let write = requests
        .replace_one(predicate, document(record, schema_version)?)
        .session(session)
        .await?;
    if exactly_one_match(write.matched_count) {
        Ok(())
    } else {
        Err(AgentAccessError::Conflict.into())
    }
}
