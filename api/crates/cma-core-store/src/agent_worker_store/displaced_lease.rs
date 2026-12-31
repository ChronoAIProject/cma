//! End the lease of an Agent operation that its member no longer serves.
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use mongodb::{
    bson::{doc, serialize_to_bson, Document},
    options::WriteConcern,
};

use crate::{
    sandbox_transactions::operation_claim_rules::released_phases,
    worktrees::rules::cas_matched_one, CoreStore,
};

pub mod rules;
use rules::{ended_lease, lease_release, LeaseRelease};

// formal: core — Match the live lease of this member in the phases that it may give up. | BSON | Every other condition is a stored field of the lease. | sandbox_transactions::operation_claim_rules::released_phases
fn displaced_lease(
    agent_id: &AgentId,
    lease: &ActiveOpLease,
    fence: i64,
) -> Result<Document, SandboxStoreError> {
    let kind = serialize_to_bson(&lease.op_kind).map_err(corrupt)?;
    let phases = serialize_to_bson(&released_phases(lease.phase)).map_err(corrupt)?;
    Ok(doc! {
        "_id": agent_id.as_str(),
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": kind,
        "op_lease.op_fence": fence,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "op_lease.phase": { "$in": phases },
        "$expr": { "$and": [
            { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
            { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
        ] },
    })
}

// formal: core — Set the end of the lease before the time of the server. | BSON | The server takes the later of the two times. | agent_worker_store::displaced_lease::rules::ended_lease
fn ended() -> Document {
    let ended = ended_lease();
    doc! { "$set": { "op_lease.lease_until_ms": { "$max": [
        ended.first_ms,
        { "$subtract": [{ "$toLong": "$$NOW" }, ended.before_now_ms] },
    ] } } }
}

impl CoreStore {
    /// End the live lease of this Agent operation, so that another member can take it over at once.
    /// The caller has already stopped its own work under the lease.
    // formal: core — End only the exact live lease of its named owner. | MongoDB driver | One majority write under every field of the lease. Also decided by worktrees::rules::cas_matched_one. | agent_worker_store::displaced_lease::rules::lease_release
    pub async fn release_displaced_agent_operation_lease(
        &self,
        agent_id: &AgentId,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        let fence = match lease_release(&lease.owner_member, lease.op_fence) {
            LeaseRelease::Unowned => return Ok(false),
            LeaseRelease::Unreadable => {
                let refusal = "Agent op_fence exceeds i64";
                return Err(SandboxStoreError::Corrupt(refusal.into()));
            }
            LeaseRelease::Held { fence } => fence,
        };
        let held = displaced_lease(agent_id, lease, fence)?;
        let updated = self
            .agents()
            .update_one(held, vec![ended()])
            .write_concern(WriteConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        Ok(cas_matched_one(updated.matched_count))
    }
}

// formal: blocked — Report a lease that cannot be stored with the text of its encoder. | Rust formatting | Every kind and phase of a lease is encoded. | agent_displaced_lease::a_release_names_the_whole_lease
fn corrupt(error: mongodb::bson::error::Error) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
