//! Transfer a recovered operation back to ordinary exact-claim effect recovery.
use super::rules::{
    confirmation_admitted, confirmation_plan, confirmation_proof, confirmation_query,
    ConfirmMarker, ConfirmOwner, ConfirmPlan, ParkPair, StoredProof,
};
use super::*;
use crate::agent_access_requests::worker_rules::exactly_one_match;

/// The exact Agent claim, its consumed park and the parent binding that one answer confirms.
pub struct InspectionConfirmation {
    parent: Document,
    agent: Document,
}

impl From<Option<&Bson>> for StoredProof {
    // formal: blocked — Name the type of the stored proof and whether it has an identity and a binding. | BSON value type | The verifier does not see the value; the test stores every BSON type. | agent_inspection_park::each_stored_type_is_read_by_its_field
    fn from(stored: Option<&Bson>) -> Self {
        match stored {
            Some(Bson::Null) => Self::Null,
            Some(Bson::Document(proof)) => Self::Document {
                id: proof.get_str("id").is_ok(),
                binding: proof.get_document("binding").is_ok(),
            },
            _ => Self::Other,
        }
    }
}

impl CoreStore {
    /// Read the claim that consumed a park. `None` means that nothing is left to confirm.
    // formal: core — Confirm only the park that this exact live claim consumed. | MongoDB driver, BSON and binding types | Encode the owner, operation and clock conditions, read the claim and compare the stored proof and park. | agent_inspection_park::rules::confirmation_plan
    pub async fn inspection_confirmation(
        &self,
        claimed: &Agent,
        owner: Option<&OwnershipToken>,
        lease: &ActiveOpLease,
        binding: &RuntimeBinding,
    ) -> Result<Option<InspectionConfirmation>, SandboxStoreError> {
        let executing = owner.map(|token| ConfirmOwner {
            agent: token.agent_id.as_str(),
            instance: &token.instance_id,
        });
        let (true, Some(token)) = (
            confirmation_admitted(claimed.id.as_str(), executing.as_ref(), lease),
            owner,
        ) else {
            return Err(SandboxStoreError::Conflict);
        };
        let agent = exact_claim(claimed, token, lease)?;
        let row = self
            .agents()
            .find_one(agent.clone())
            .projection(doc! {FIELD: 1, CLAIM_PROOF: 1})
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let marker = row.get_document(FIELD).ok();
        match confirmation_proof(row.get(CLAIM_PROOF).into(), marker.is_some()) {
            ConfirmPlan::Settled => return Ok(None),
            ConfirmPlan::Conflict => return Err(SandboxStoreError::Conflict),
            ConfirmPlan::Confirm => {}
        }
        let conflict = |_| SandboxStoreError::Conflict;
        let marker = marker.ok_or(SandboxStoreError::Conflict)?;
        let proof = row.get_document(CLAIM_PROOF).map_err(conflict)?;
        let proof_id = proof.get_str("id").map_err(conflict)?;
        let data = proof.get_document("binding").map_err(conflict)?;
        let parked: RuntimeBinding =
            mongodb::bson::deserialize_from_document(data.clone()).map_err(unavailable)?;
        let observed = ConfirmMarker {
            proof_id,
            id: marker.get_str("id").ok(),
            retry_claimed: marker.get_bool("retry_claimed").ok(),
            operation: marker.get_str("operation").ok(),
            fence: marker.get_i64("fence").ok(),
            originating_fence: marker.get_i64("originating_fence").ok(),
            inspection_confirmed: marker.get_bool("inspection_confirmed").ok(),
        };
        let runtime = ParkPair {
            stored: Some(&parked),
            current: Some(binding),
        };
        let documents = ParkPair {
            stored: marker.get_document("binding").ok(),
            current: Some(data),
        };
        let same_runtime = |stored: &RuntimeBinding, current: &RuntimeBinding| stored == current;
        let same_document = |stored: &Document, proved: &Document| stored == proved;
        match confirmation_plan(
            &observed,
            lease,
            &runtime,
            same_runtime,
            &documents,
            same_document,
        ) {
            ConfirmPlan::Settled => return Ok(None),
            ConfirmPlan::Conflict => return Err(SandboxStoreError::Conflict),
            ConfirmPlan::Confirm => {}
        }
        let mut exact = agent;
        exact.insert(CLAIM_PROOF, proof.clone());
        exact.insert(FIELD, marker.clone());
        Ok(Some(InspectionConfirmation {
            parent: doc! {"_id": claimed.sandbox_id.as_str(), "owner": claimed.owner.as_str(),
            "record.runtime": data.clone()},
            agent: exact,
        }))
    }

    /// Fence the parent, then mark the exact park confirmed in the caller's transaction.
    // formal: core — Report whether both exact rows matched, parent first. | MongoDB driver | Fence the parent, then update the Agent only after the one parent matched. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn confirm_inspected_work(
        &self,
        confirmation: &InspectionConfirmation,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let locked = self
            .sandboxes()
            .update_one(
                confirmation.parent.clone(),
                doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if !exactly_one_match(locked.matched_count) {
            return Ok(false);
        }
        let updated = self
            .agents()
            .update_one(
                confirmation.agent.clone(),
                doc! {"$set": {format!("{FIELD}.inspection_confirmed"): true}},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(exactly_one_match(updated.matched_count))
    }

    /// Whether a commit with an unknown result stored this confirmation.
    // formal: blocked — Read the same claim with its confirmed park, without the clock conditions. | MongoDB driver | The driver returns one projected row or none. | agent_inspection_park::a_confirmation_needs_its_own_claim
    pub async fn inspection_confirmed(
        &self,
        confirmation: &InspectionConfirmation,
    ) -> Result<bool, mongodb::error::Error> {
        let mut confirmed = confirmation.agent.clone();
        confirmed.remove("$expr");
        confirmed
            .get_document_mut(FIELD)
            .map_err(mongodb::error::Error::custom)?
            .insert("inspection_confirmed", true);
        let durable = self
            .agents()
            .find_one(confirmed)
            .projection(doc! {"_id": 1})
            .await?;
        Ok(durable.is_some())
    }
}

/// The proof is written with this exact claim. An older read cannot say whether this claim
/// consumed a retry, even if ownership still matches.
// formal: core — Bind the exact owner epoch, revision and live operation. | BSON and signed integers | Encode the stored original fence and the clock conditions that apply to this operation. | agent_inspection_park::rules::confirmation_query
fn exact_claim(
    claimed: &Agent,
    token: &OwnershipToken,
    lease: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let query = confirmation_query(lease);
    let number = |value, name| signed(value, name).map_err(SandboxStoreError::Corrupt);
    let revision = number(claimed.revision, "inspection revision")?;
    let epoch = number(token.epoch, "inspection owner epoch")?;
    let fence = number(lease.op_fence, "inspection operation fence")?;
    let originating_fence = number(lease.originating_fence(), "inspection originating fence")?;
    let mut live = vec![doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}];
    // Stop and Delete retain cleanup custody beyond their original deadline.
    if query.before_deadline {
        live.push(doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]});
    }
    Ok(doc! {
        "_id": claimed.id.as_str(), "revision": revision, "record.revision": revision,
        "owner": claimed.owner.as_str(), "record.sandbox_id": claimed.sandbox_id.as_str(),
        "agent_manager_work_epoch": epoch,
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&lease.op_kind).map_err(unavailable)?,
        "op_lease.op_fence": fence,
        "op_lease.admitted_fence": query.origin_stored.then_some(originating_fence),
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase).map_err(unavailable)?,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "$expr": {"$and": live},
    })
}
