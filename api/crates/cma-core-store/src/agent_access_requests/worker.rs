//! Single-collection worker custody for persisted Agent access requests.

use layer2_core::sandbox::agent_access::AgentAccessError;
use mongodb::{bson::doc, bson::Document, ClientSession, Collection};

use super::worker_rules::exactly_one_match;
use super::{document, lease_filter, read, AgentAccessLease, AgentAccessRecord};
use cma_kit_mongo::integer::signed_value;

/// Stored phase spellings used by admission and worker discovery.
pub const ACTIVE: [&str; 8] = [
    "pending",
    "connecting",
    "waiting_quiet",
    "updating",
    "pausing",
    "granting",
    "reviving",
    "notifying",
];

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

// formal: blocked — Preserve the exact active phases, retry time, pending age and lease expiry predicate. | BSON | The BSON document carries the supplied cutoff and the retained phase and lease predicates. | agent_access_worker::worker_discovery_uses_inclusive_cutoffs_and_stable_order
pub fn claimable_filter(now: i64, pending_cutoff: &str) -> Document {
    doc! {
        "record.phase": {"$in": ACTIVE},
        "record.retry_at": {"$lte": now},
        "$and": [
            {"$or": [
                {"record.phase": {"$ne": "pending"}},
                {"record.created_at": {"$lte": pending_cutoff}},
            ]},
            {"$or": [
                {"record.lease": null},
                {"record.lease.expires_at": {"$lte": now}},
            ]},
        ],
    }
}

// formal: blocked — Preserve the stable Worker discovery order. | BSON | The BSON sort supplies the original three ordered keys. | agent_access_worker::worker_discovery_uses_inclusive_cutoffs_and_stable_order
pub fn claimable_sort() -> Document {
    doc! {"record.retry_at": 1, "record.created_at": 1, "_id": 1}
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

// formal: blocked — Preserve the exact revision and schema predicates of the initial claim. | BSON | Project the signed observed revision and the supplied request and schema into BSON. | agent_access_worker::worker_replacements_fence_the_exact_revision_and_live_lease
pub fn claim_replacement_filter(
    id: &str,
    previous_revision: u64,
    schema_version: i64,
) -> Result<Document, AgentAccessError> {
    let revision = signed_value(previous_revision).ok_or(AgentAccessError::Unavailable)?;
    Ok(doc! {"_id": id, "record.revision": revision, "document_schema_version": schema_version})
}

// formal: blocked — Extend the exact lease predicate with the previously observed revision. | BSON | Add the signed observed revision to the existing BSON lease predicate. | agent_access_worker::worker_replacements_fence_the_exact_revision_and_live_lease
pub fn leased_replacement_filter(
    lease: &AgentAccessLease,
    now: i64,
    previous_revision: u64,
    schema_version: i64,
) -> Result<Document, AgentAccessError> {
    let mut predicate = lease_filter(lease, now, schema_version);
    let revision = signed_value(previous_revision).ok_or(AgentAccessError::Unavailable)?;
    predicate.insert("record.revision", revision);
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
