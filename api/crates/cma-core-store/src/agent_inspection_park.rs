//! Durable disposition of a bound-runtime read after receiver cancellation.
use cma_kit_mongo::signed;
use layer2_core::agent_ownership::{OwnershipFailure, OwnershipToken};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, RuntimeBinding, Sandbox,
};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use crate::{core_store::SANDBOXES, sandbox_transactions::ApplyError, CoreStore};

mod claim;
mod confirm;
pub mod parking;
mod recovery;
mod retained;
pub mod rules;
pub mod settlement;
pub use claim::{
    claim_in_session, for_claim, ClaimPark, ClaimProbe, ClaimStep, ParkedClaim, ReadServerTime,
};
pub use confirm::InspectionConfirmation;
pub(crate) use retained::same_document;
pub use retained::{
    connection, for_recovery, log_retained_park, marker_custody, MarkerCustody, RetainedClaim,
    RetainedRefusal,
};
use rules::{
    hold_query, next_generation, numbered_refusal, observation_key_accepted, owner_holds_operation,
    park_filter, ParkFilter, ParkFlags, ParkNumber, ParkText, PriorNumbered, RefusalPlan,
};

pub const FIELD: &str = "runtime_inspection_park_v1";
pub const CLAIM_PROOF: &str = "runtime_inspection_claim_v1";
const PARENT: &str = "__inspection_park_parent";

// formal: blocked — Report whether the row stores a park field. | BSON document | The document reports the presence of the fixed key. | agent_inspection_park::only_a_complete_park_is_readable
pub fn has_marker(row: &Document) -> bool {
    row.contains_key(FIELD)
}

/// Keep the Agent rows whose active park matches the current parent binding, or the other rows.
/// Disabled parking keeps every row.
// formal: core — Select the parked rows, all others, or every row while parking is disabled. | MongoDB aggregation | Encode the active park and join the parent by its owner and binding. | agent_inspection_park::rules::park_filter
pub fn filter(enabled: bool, matching: bool) -> Vec<Document> {
    let parked = doc! {"$gt": [{"$size": format!("${PARENT}")}, 0]};
    let selected = match park_filter(enabled, matching) {
        ParkFilter::Unfiltered => return vec![],
        ParkFilter::Parked => parked,
        ParkFilter::Others => doc! {"$not": [parked]},
    };
    let marker = format!("${FIELD}");
    let same_parent = doc! {"$and": [
        {"$eq": ["$owner", "$$owner"]},
        {"$eq": ["$record.runtime", "$$binding"]},
    ]};
    vec![
        doc! {"$lookup": {
            "from": SANDBOXES, "localField": "record.sandbox_id", "foreignField": "_id",
            "let": {"active": active(&marker), "owner": "$owner",
                "binding": format!("{marker}.binding")},
            "pipeline": [
                {"$match": {"$expr": {"$and": ["$$active", same_parent]}}},
                {"$project": {"_id": 1}}
            ],
            "as": PARENT,
        }},
        doc! {"$match": {"$expr": selected}},
        doc! {"$unset": PARENT},
    ]
}

/// Whether the park still holds: no retry, confirmation or due probe has released it.
// formal: core — Hold only a complete park without a retry, a confirmation or a due probe. | MongoDB aggregation | Encode the resolved version, types, flags and server time. | agent_inspection_park::rules::hold_query
fn active(marker: &str) -> Document {
    let query = hold_query();
    let probe_at = format!("{marker}.probe_at");
    let [retry, confirmed] = query.released_by;
    doc! {"$and": [
        {"$eq": [format!("{marker}.version"), query.version]},
        {"$eq": [{"$type": format!("{marker}.id")}, query.text_type]},
        {"$or": [numbered_custody(marker), retained::custody(marker)]},
        {"$ne": [format!("{marker}.{retry}"), true]},
        {"$ne": [format!("{marker}.{confirmed}"), true]},
        {"$or": [
            {"$ne": [{"$type": &probe_at}, query.probe_type]},
            {"$gt": [&probe_at, query.server_time]},
        ]},
    ]}
}

/// Aggregation custody of a retained park on the Agent row being matched.
// formal: core — Bind the retained custody expression to the stored park field. | MongoDB aggregation | Encode the resolved types and fences for the fixed field. | agent_inspection_park::rules::hold_query
pub fn retained_custody() -> Document {
    retained::custody(&format!("${FIELD}"))
}

/// Aggregation custody of a numbered park: the exact operation lease that observed it.
// formal: core — Match the park's operation and fence with the stored lease. | MongoDB aggregation | Encode the resolved text type and the two stored field pairs. | agent_inspection_park::rules::hold_query
fn numbered_custody(marker: &str) -> Document {
    doc! {"$and": [
        {"$eq": [{"$type": format!("{marker}.operation")}, hold_query().text_type]},
        {"$eq": [format!("{marker}.operation"), "$op_lease.op_id"]},
        {"$eq": [format!("{marker}.fence"), "$op_lease.op_fence"]},
    ]}
}

/// One refused inspection of a numbered operation, ready to be recorded.
pub struct NumberedPark {
    agent: Document,
    marker: Document,
    reason: &'static str,
    pub epoch: i64,
}

impl NumberedPark {
    /// Bind the refusal to the exact Agent revision and live operation, if this owner holds it.
    // formal: core — Prepare a park only for the owner that holds the Agent's named operation. | BSON | Encode the observed identity, revision, live lease and reported failure in their stored fields. | agent_inspection_park::rules::owner_holds_operation
    pub fn new(
        owner: &OwnershipToken,
        claimed: &Agent,
        lease: &ActiveOpLease,
        failure: OwnershipFailure,
    ) -> Result<Option<Self>, SandboxStoreError> {
        if !owner_holds_operation(
            claimed.id.as_str(),
            owner.agent_id.as_str(),
            &owner.instance_id,
            lease,
        ) {
            return Ok(None);
        }
        let signed = |value, field| signed(value, field).map_err(SandboxStoreError::Corrupt);
        let revision = signed(claimed.revision, "Agent revision")?;
        let epoch = signed(owner.epoch, "owner epoch")?;
        let agent = doc! {
            "_id": claimed.id.as_str(), "owner": claimed.owner.as_str(), "revision": revision,
            "record.revision": revision, "record.sandbox_id": claimed.sandbox_id.as_str(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": signed(lease.op_fence, "Agent operation fence")?,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase).map_err(unavailable)?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        };
        let marker = doc! {
            "version": 1_i64, "revision": revision, "operation": &lease.op_id,
            "fence": signed(lease.op_fence, "Agent operation fence")?, "epoch": epoch,
            "originating_fence": signed(lease.originating_fence(), "Agent originating fence")?,
            "phase": failure.phase.as_str(), "reason": failure.reason.as_str(),
            "http_status": failure.http_status.map(i32::from),
        };
        Ok(Some(Self {
            agent,
            marker,
            reason: failure.reason.as_str(),
            epoch,
        }))
    }
}

impl CoreStore {
    /// Whether an active park of the current parent binding holds this Agent.
    // formal: core — Report a park only while parking is enabled. | MongoDB driver | Read at most the Agent's own row through the active park filter. | agent_inspection_park::rules::park_filter
    pub async fn inspection_parked(
        &self,
        enabled: bool,
        id: &AgentId,
    ) -> Result<bool, SandboxStoreError> {
        if park_filter(enabled, true) == ParkFilter::Unfiltered {
            return Ok(false);
        }
        let mut query = vec![doc! {"$match": {"_id": id.as_str(), FIELD: {"$exists": true}}}];
        query.extend(filter(enabled, true));
        query.push(doc! {"$project": {"_id": 1}});
        let mut cursor = self.agents().aggregate(query).await.map_err(unavailable)?;
        cursor.advance().await.map_err(unavailable)
    }

    /// Record the park in the caller's transaction and return its identity. `None` means that the
    /// parent binding, the Agent revision or the live operation is no longer the observed one.
    // formal: core — Keep a repeated park, or fence the parent and replace the park with one bounded probe. | MongoDB driver and BSON | Compare the stored report fields, then write the parent fence before the Agent in the supplied session. | agent_inspection_park::rules::numbered_refusal
    pub async fn park_inspected_work(
        &self,
        claimed: &Agent,
        binding: &RuntimeBinding,
        park: &NumberedPark,
        read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
        session: &mut ClientSession,
    ) -> Result<Option<String>, ApplyError> {
        let parent_filter =
            doc! {"_id": claimed.sandbox_id.as_str(), "owner": claimed.owner.as_str()};
        let Some(parent) = self
            .sandboxes()
            .find_one(parent_filter.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let sandbox = read_sandbox(&parent).map_err(ApplyError::Domain)?;
        if sandbox.runtime.as_ref() != Some(binding) {
            return Ok(None);
        }
        let parent_binding = parent
            .get_document("record")
            .and_then(|record| record.get_document("runtime"))
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let mut marker = park.marker.clone();
        marker.insert("binding", parent_binding.clone());
        let Some(agent) = self
            .agents()
            .find_one(park.agent.clone())
            .projection(doc! {FIELD: 1, "op_lease": 1})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let previous = prior_park(claimed.id.as_str(), &agent).map_err(ApplyError::Domain)?;
        let prior = previous.map(|(marker, flags)| PriorNumbered { marker, flags });
        let previous = prior.as_ref().map(|prior| prior.marker);
        let plan = numbered_refusal(prior.as_ref(), &marker, retained::same_field, park.reason);
        let (probe_spent, probe) = match plan {
            RefusalPlan::Replay => {
                return previous
                    .and_then(|previous| previous.get_str("id").ok())
                    .map(|id| Some(id.to_owned()))
                    .ok_or_else(|| {
                        ApplyError::Domain(SandboxStoreError::Corrupt(
                            "inspection park identity is missing".into(),
                        ))
                    });
            }
            RefusalPlan::Park { probe_spent, probe } => (probe_spent, probe),
        };
        let mut parent_filter = parent_filter;
        parent_filter.insert(
            "revision",
            parent.get("revision").cloned().unwrap_or(Bson::Null),
        );
        if self
            .sandboxes()
            .update_one(
                parent_filter,
                doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .matched_count
            != 1
        {
            return Ok(None);
        }
        let generation = next_observation_generation(previous).map_err(ApplyError::Domain)?;
        let lease = row_lease(&agent).map_err(ApplyError::Domain)?;
        let id = observation_id(&claimed.id, &lease, generation).map_err(ApplyError::Domain)?;
        marker.insert("generation", generation);
        marker.insert("id", &id);
        if probe_spent {
            marker.insert("probe_spent", true);
        }
        let mut update = doc! {"$literal": marker};
        if probe {
            // A repeated failure after this probe stays parked for operator recovery.
            update = doc! {"$mergeObjects": [update, {"probe_at": {"$add": ["$$NOW", 5_000_i64]}}]};
        }
        let changed = self
            .agents()
            .update_one(park.agent.clone(), vec![doc! {"$set": {FIELD: update}}])
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok((changed.matched_count == 1).then_some(id))
    }

    /// Whether this exact park was stored by a commit whose result is unknown.
    // formal: blocked — Read the same exact Agent filter with the new park identity. | MongoDB driver | The driver returns one projected row or none. | agent_inspection_park::a_numbered_park_schedules_one_probe
    pub async fn inspection_park_recorded(
        &self,
        park: &NumberedPark,
        id: &str,
    ) -> Result<bool, mongodb::error::Error> {
        let mut exact = park.agent.clone();
        exact.insert(format!("{FIELD}.id"), id);
        let stored = self
            .agents()
            .find_one(exact)
            .projection(doc! {"_id": 1})
            .await?;
        Ok(stored.is_some())
    }
}

// formal: core — Decode the stored park, if any, through the checked marker custody. | BSON | A missing field is no park; any other value must pass the marker check. | agent_inspection_park::rules::retained_marker_valid
fn prior_park<'a>(
    agent_id: &str,
    row: &'a Document,
) -> Result<Option<(&'a Document, ParkFlags)>, SandboxStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let previous = value.as_document().ok_or_else(invalid_observation)?;
    let custody = marker_custody(agent_id, previous)?;
    Ok(Some((previous, custody.flags)))
}

// formal: blocked — Name the exact stored width of a number, or its absence. | BSON value type | Each BSON integer keeps its width and value; any other type is named as other. | agent_inspection_park::a_numbered_park_schedules_one_probe
fn number(document: &Document, key: &str) -> ParkNumber {
    match document.get(key) {
        None => ParkNumber::Absent,
        Some(Bson::Int32(value)) => ParkNumber::Int32(*value),
        Some(Bson::Int64(value)) => ParkNumber::Int64(*value),
        Some(_) => ParkNumber::Other,
    }
}

// formal: blocked — Borrow a stored text, or name its absence or other type. | BSON value type | A BSON string is borrowed unchanged; any other type is named as other. | agent_inspection_park::a_numbered_park_schedules_one_probe
fn text<'a>(document: &'a Document, key: &str) -> ParkText<'a> {
    match document.get(key) {
        None => ParkText::Absent,
        Some(Bson::String(value)) => ParkText::Text(value),
        Some(_) => ParkText::Other,
    }
}

// formal: core — Number the next observation after the stored one. | BSON | Read the exact stored width of the earlier generation. | agent_inspection_park::rules::next_generation
fn next_observation_generation(previous: Option<&Document>) -> Result<i64, SandboxStoreError> {
    let stored = previous.map_or(ParkNumber::Absent, |row| number(row, "generation"));
    next_generation(stored).ok_or_else(invalid_observation)
}

// formal: blocked — Decode the stored operation lease. | BSON and Serde decoder | The decoder yields the whole typed lease or the fixed corrupt error. | agent_inspection_park::only_the_lease_owner_may_park
fn row_lease(row: &Document) -> Result<ActiveOpLease, SandboxStoreError> {
    let lease = row
        .get_document("op_lease")
        .map_err(|_| invalid_observation())?;
    mongodb::bson::deserialize_from_document(lease.clone()).map_err(|_| invalid_observation())
}

// formal: core — Pass the operation and its original fence to the observation key. | Layer 2 operation lease | Read the original fence of the lease. | agent_inspection_park::rules::observation_key_accepted
fn observation_id(
    agent: &AgentId,
    lease: &ActiveOpLease,
    generation: i64,
) -> Result<String, SandboxStoreError> {
    observation_key(
        agent.as_str(),
        &lease.op_id,
        lease.originating_fence(),
        generation,
    )
}

// formal: core — Derive an identity only for a named operation, its fence and a positive generation. | digest and UUID libraries | Hash the four values and format the first 32 digits. | agent_inspection_park::rules::observation_key_accepted
fn observation_key(
    agent: &str,
    operation: &str,
    fence: u64,
    generation: i64,
) -> Result<String, SandboxStoreError> {
    if !observation_key_accepted(operation.as_bytes(), fence, generation) {
        return Err(invalid_observation());
    }
    let key = DeterministicKeyTree::new(agent, operation, fence)
        .supervisor_operation_key(&format!("inspection-observation-{generation}"));
    // Preserve the operator command's UUID-shaped argument for existing and new markers.
    uuid::Uuid::parse_str(&key.as_str()[..32])
        .map(|id| id.to_string())
        .map_err(|_| invalid_observation())
}

// formal: blocked — Construct the fixed corrupt observation error. | Rust String conversion | The fixed text is copied into the shared error. | agent_inspection_park::only_a_complete_park_is_readable
fn invalid_observation() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid persisted Agent inspection observation".into())
}

// formal: blocked — Hash the Agent identity for an operator log line. | SHA-256 library | The digest is written as lowercase hexadecimal. | agent_inspection_park::an_operator_line_names_only_the_digest
pub fn agent_hash(agent: &AgentId) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(agent.as_str().as_bytes()))
}

// formal: blocked — Keep the driver's text in the unavailable error. | MongoDB error text | The driver formats its own error. | work_discovery_documents::an_unreachable_store_keeps_the_driver_text
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests;
