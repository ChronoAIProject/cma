//! Durable receiver-refusal custody for a retained connection recovery.
//!
//! Retained recovery has no admitted operation. Its authority is the owner epoch that admitted
//! it and the exact Agent, parent, Workspace and Worktree rows it observed. The park, its
//! operator retry, and its retirement are written only under that same fence.
use super::rules::{ParkReadback, RetainedObservation, RetryOwner, StoredPark};
use super::*;
use cma_kit_mongo::signed;
use layer2_core::agent_ownership::OwnershipFailure;
use park::{RetainedClaim, RetainedRefusal};

const WORK_EPOCH: &str = "agent_manager_work_epoch";

pub(super) struct Retained {
    prior: Option<Bson>,
    connection: Document,
    binding: Document,
    runtime_id: String,
    claimed: bool,
}

impl Retained {
    // formal: core — Capture the settled connection and the bound runtime, or refuse a park without them. | BSON | Read both documents and the runtime identity. | agent_failure_pacing::retained_connection::rules::retained_observation
    pub(super) fn observe(
        row: &Document,
        sandbox_row: &Document,
    ) -> Result<Option<Self>, SandboxStoreError> {
        let prior = row.get(park::FIELD);
        let connection = park::connection(row);
        let binding = sandbox_row
            .get_document("record")
            .and_then(|record| record.get_document("runtime"))
            .ok();
        let observed =
            rules::retained_observation(connection.is_some(), binding.is_some(), prior.is_some());
        let (RetainedObservation::Captured, Some(connection), Some(binding)) =
            (observed, connection, binding)
        else {
            if matches!(observed, RetainedObservation::Absent) {
                return Ok(None);
            }
            return Err(SandboxStoreError::Corrupt(
                "existing retained inspection park has no settled connection or Sandbox runtime binding".into(),
            ));
        };
        let runtime_id = binding.get_str("runtime_id").map_err(|_| {
            SandboxStoreError::Corrupt("retained Sandbox runtime ID is malformed".into())
        })?;
        Ok(Some(Self {
            prior: prior.cloned(),
            connection,
            runtime_id: runtime_id.to_owned(),
            binding: binding.clone(),
            claimed: false,
        }))
    }
}

impl ConnectionRetryObservation {
    /// The bound runtime this recovery reads. A refusal from any other receiver is not its evidence.
    // formal: blocked — Return the captured runtime identity. | Rust Option borrow | The captured text is borrowed unchanged. | retained_retry::a_park_needs_its_connection_and_runtime
    pub fn inspected_runtime(&self) -> Option<&str> {
        self.inspection
            .as_ref()
            .map(|inspection| inspection.runtime_id.as_str())
    }

    /// This recovery consumed a park. It reports success only after retiring it.
    // formal: blocked — Return the claim that this recovery recorded. | Rust Option | Without a captured park there is no claim. | retained_retry::a_refused_confirmation_reads_the_stored_park
    pub fn consumed_park(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|inspection| inspection.claimed)
    }

    // formal: blocked — Return the admitting owner with its epoch as a stored number. | Kit number conversion | The checked conversion refuses an epoch that the store cannot hold. | retained_retry::only_the_admitting_owner_parks_a_refusal
    fn owner_epoch(&self) -> Result<Option<(&OwnershipToken, i64)>, SandboxStoreError> {
        let Some(owner) = &self.fence.owner else {
            return Ok(None);
        };
        let epoch =
            signed(owner.epoch, "retained owner epoch").map_err(SandboxStoreError::Corrupt)?;
        Ok(Some((owner, epoch)))
    }

    /// Replace or remove exactly `expected` under the admitting owner and settled custody.
    // formal: core — Bind the exact marker, its settled custody and the runtime that the receiver accepted. | BSON | Keep only the row identities of the captured fence. | agent_inspection_park::rules::hold_query
    fn marker_replacement(
        &self,
        expected: &Document,
        next: Option<&Document>,
    ) -> Option<ConnectionRetryWrite> {
        let identity = |filter: &Document| filter.get("_id").map(|id| doc! {"_id": id.clone()});
        let fence = &self.fence;
        let mut agent = identity(&fence.agent)?;
        let mut sandbox = identity(&fence.sandbox)?;
        let workspace = identity(&fence.workspace)?;
        let worktree = identity(&fence.worktree)?;
        agent.insert(park::FIELD, doc! {"$eq": expected.clone()});
        agent.insert("$expr", park::retained_custody());
        // The park and its parent still name the runtime binding the receiver accepted.
        let binding = expected.get_document("binding").ok()?;
        sandbox.insert("record.runtime", doc! {"$eq": binding.clone()});
        let mutation = match next {
            Some(next) => doc! {"$set": {park::FIELD: next.clone()}},
            None => doc! {"$unset": {park::FIELD: ""}},
        };
        Some(ConnectionRetryWrite {
            fence: RetryWriteFence {
                owner: fence.owner.clone(),
                agent,
                sandbox,
                workspace,
                worktree,
            },
            mutation: mutation.into(),
            committed: None,
        })
    }
}

impl CoreStore {
    /// Consume an operator retry or a due probe under this owner before any receiver I/O.
    /// A crash after this point leaves the consumed park holding the conversation.
    // formal: core — Retire, consume, hold or pass the park before any receiver exchange. | MongoDB driver | Write the consumed park under its due condition, or remove a confirmed one, through the caller's transaction. | agent_inspection_park::rules::recovery_plan
    pub async fn claim_retained_inspection(
        &self,
        writer: &impl ConnectionRetryWriter,
        mut observed: ConnectionRetryObservation,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        use ConnectionRetryAdmission::{Due, Held, Superseded};

        let (Some(inspection), Some((owner, epoch))) =
            (&observed.inspection, observed.owner_epoch()?)
        else {
            return Ok(Due(observed));
        };
        let agent = owner.agent_id.as_str();
        let claim = park::for_recovery(
            agent,
            inspection.prior.as_ref(),
            &inspection.connection,
            &inspection.binding,
            epoch,
        )?;
        let (marker, due) = match claim {
            RetainedClaim::Proceed => return Ok(Due(observed)),
            RetainedClaim::Hold => return Ok(Held),
            RetainedClaim::Consume { marker, due } => (marker, due),
            RetainedClaim::Retire(confirmed) => {
                // Cleanup only: this sweep ends, and a later one decides any reconnect.
                replace_retained_marker(writer, &observed, &confirmed, None).await?;
                return Ok(Superseded);
            }
        };
        let committed = committed(agent, &marker, epoch)?;
        let mutation = doc! {"$set": {park::FIELD: &marker, WORK_EPOCH: epoch}};
        let mut write = observed.write(mutation, Some(committed));
        write.fence.agent.insert("$expr", due);
        if !writer.write_connection_retry(&write).await? {
            return Ok(Superseded);
        }
        let marker = Bson::Document(marker);
        exact(&mut observed.fence.agent, park::FIELD, Some(&marker));
        if let Some(inspection) = observed.inspection.as_mut() {
            inspection.prior = Some(marker);
            inspection.claimed = true;
        }
        Ok(Due(observed))
    }

    /// After a verified attachment, record that the receiver accepted the consumed park's
    /// custody, then remove it. Returns true once the park is confirmed, removed or
    /// superseded. A confirmed park no longer holds the conversation, and any later sweep
    /// removes it without a receiver exchange.
    // formal: core — Confirm the exact consumed park, and once more for each requeue of the same review. | MongoDB driver | Write the confirmation, read the current park after a refusal, then remove the confirmed park. | agent_failure_pacing::retained_connection::rules::requeued_review_continues
    pub async fn complete_retained_inspection(
        &self,
        writer: &impl ConnectionRetryWriter,
        observed: &ConnectionRetryObservation,
    ) -> Result<bool, SandboxStoreError> {
        let Some(Bson::Document(marker)) = observed
            .inspection
            .as_ref()
            .filter(|inspection| inspection.claimed)
            .and_then(|inspection| inspection.prior.as_ref())
        else {
            return Ok(true);
        };
        let agent = observed.fence.agent.get_str("_id").map_err(|_| {
            SandboxStoreError::Corrupt("invalid retained park Agent identity".into())
        })?;
        let expected_custody = park::marker_custody(agent, marker)?;
        let mut expected = marker.clone();
        let confirmed = loop {
            let mut confirmed = expected.clone();
            confirmed.remove("retry");
            confirmed.insert("inspection_confirmed", true);
            if replace_retained_marker(writer, observed, &expected, Some(&confirmed)).await? {
                break confirmed;
            }
            // An operator may requeue this same review after its receiver accepted the
            // attachment. That acceptance completes the requeued review too.
            match self.requeued_review(agent, marker, &expected).await? {
                Some(requeued) => expected = requeued,
                None => {
                    return self.retained_marker_settled(agent, &expected_custody).await;
                }
            }
        };
        // The confirmed park no longer holds the conversation; a later sweep removes it.
        if let Err(error) = replace_retained_marker(writer, observed, &confirmed, None).await {
            tracing::warn!(%error, "Removing a confirmed Agent inspection park failed");
        }
        Ok(true)
    }

    /// The consumed review exactly as accepted, with only the operator's requeue added.
    // formal: core — Return the current park only as a new requeue of the accepted review. | MongoDB driver and BSON | Read and decode the park, then compare it without its retry. | agent_failure_pacing::retained_connection::rules::requeued_review_continues
    async fn requeued_review(
        &self,
        agent: &str,
        accepted: &Document,
        tried: &Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let requeued = match self.current_retained_marker(agent).await? {
            ParkReadback::Settled => return Ok(None),
            ParkReadback::Compare(requeued) => requeued,
            ParkReadback::Corrupt => return Err(invalid_park()),
        };
        let retry = park::marker_custody(agent, &requeued)?.flags.retry;
        let mut review = requeued.clone();
        review.remove("retry");
        let park = rules::RequeuedReview {
            retry,
            review: &review,
            accepted,
            requeued: &requeued,
            tried,
        };
        let continues = rules::requeued_review_continues(&park, park::same_document);
        Ok(continues.then_some(requeued))
    }

    // formal: core — Read the park that is stored now. | MongoDB driver and BSON | Read the projected row once and name the stored value as missing, a document or any other type. | agent_failure_pacing::retained_connection::rules::park_readback
    async fn current_retained_marker(
        &self,
        agent: &str,
    ) -> Result<ParkReadback<Document>, SandboxStoreError> {
        let row = self
            .agents()
            .find_one(doc! {"_id": agent})
            .projection(doc! {park::FIELD: 1})
            .await
            .map_err(unavailable)?;
        Ok(rules::park_readback(
            match row.and_then(|mut row| row.remove(park::FIELD)) {
                None => StoredPark::Missing,
                Some(Bson::Document(marker)) => StoredPark::Document(marker),
                Some(_) => StoredPark::Other,
            },
        ))
    }

    /// A refused confirmation: the park is settled once it is removed, superseded by another
    /// park, or confirmed. An operator requeue keeps its identity unconfirmed and is not.
    // formal: core — Settle a refused confirmation by the park that is stored now. | MongoDB driver, BSON and UUID types | Read and decode the park, then compare both custody documents. | agent_failure_pacing::retained_connection::rules::retained_review_settled
    async fn retained_marker_settled(
        &self,
        agent: &str,
        expected: &park::MarkerCustody<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let current = match self.current_retained_marker(agent).await? {
            ParkReadback::Settled => return Ok(true),
            ParkReadback::Compare(current) => current,
            ParkReadback::Corrupt => return Err(invalid_park()),
        };
        let current = park::marker_custody(agent, &current)?;
        Ok(rules::retained_review_settled(
            &retained_review(&current),
            &retained_review(expected),
            park::same_document,
        ))
    }

    /// Record a receiver refusal of this retained recovery under the epoch that admitted it.
    // formal: core — Park only the refusal of the exact admitting owner. | MongoDB driver and BSON | Build the park, keep an identical one, and write a new one with its probe through the caller's transaction. | agent_failure_pacing::retained_connection::rules::refusal_owner_matches
    pub async fn park_retained_inspection(
        &self,
        writer: &impl ConnectionRetryWriter,
        observed: &ConnectionRetryObservation,
        refused: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<bool, SandboxStoreError> {
        let (Some(inspection), Some((owner, epoch))) =
            (&observed.inspection, observed.owner_epoch()?)
        else {
            return Ok(false);
        };
        if !rules::refusal_owner_matches(&owner_facts(owner), &owner_facts(refused)) {
            return Ok(false);
        }
        let agent = owner.agent_id.as_str();
        let refusal = RetainedRefusal {
            agent,
            revision: signed(observed.revisions.agent_revision, "retained Agent revision")
                .map_err(SandboxStoreError::Corrupt)?,
            epoch,
            connection: &inspection.connection,
            binding: &inspection.binding,
            failure,
        };
        let (id, marker, probe) = refusal.marker(inspection.prior.as_ref())?;
        if inspection.prior.as_ref().and_then(Bson::as_document) == Some(&marker) {
            return Ok(true);
        }
        let committed = committed(agent, &marker, epoch)?;
        let mut value = doc! {"$literal": marker};
        if probe {
            // One bounded probe; a repeated failure after it stays parked for the operator.
            value = doc! {"$mergeObjects": [value, {"probe_at": {"$add": ["$$NOW", 60_000_i64]}}]};
        }
        let mutation = vec![doc! {"$set": {park::FIELD: value, WORK_EPOCH: epoch}}];
        let parked = writer
            .write_connection_retry(&observed.write(mutation, Some(committed)))
            .await?;
        if parked {
            park::log_retained_park(&owner.agent_id, &id, epoch, failure);
        }
        Ok(parked)
    }
}

// formal: blocked — Name a stored park that is not a document. | shared store error | The fixed text reaches the caller unchanged. | retained_retry::a_refused_confirmation_reads_the_stored_park
fn invalid_park() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid retained park document".into())
}

// formal: core — Write the marker change, or nothing without a complete captured fence. | caller transaction writer | Bind the exact marker to the captured fence, then hand the write to the caller. | agent_inspection_park::rules::hold_query
async fn replace_retained_marker(
    writer: &impl ConnectionRetryWriter,
    observed: &ConnectionRetryObservation,
    expected: &Document,
    next: Option<&Document>,
) -> Result<bool, SandboxStoreError> {
    match observed.marker_replacement(expected, next) {
        Some(write) => writer.write_connection_retry(&write).await,
        None => Ok(false),
    }
}

// formal: blocked — Borrow the identity, both documents and the confirmation of one park. | UUID type | The identity is read as its number and both documents are borrowed unchanged. | retained_retry::a_refused_confirmation_reads_the_stored_park
fn retained_review<'a>(custody: &park::MarkerCustody<'a>) -> rules::RetainedReview<'a, Document> {
    rules::RetainedReview {
        id: custody.id.as_u128(),
        connection: custody.connection,
        binding: custody.binding,
        confirmed: custody.flags.inspection_confirmed,
    }
}

// formal: blocked — Borrow every field of the owner. | Layer 2 ownership token | The exhaustive pattern names each field; texts are borrowed and numbers are copied. | retained_retry::only_the_admitting_owner_parks_a_refusal
fn owner_facts(token: &OwnershipToken) -> RetryOwner<'_> {
    let OwnershipToken {
        agent_id,
        instance_id,
        epoch,
        protocol,
    } = token;
    RetryOwner {
        agent: agent_id.as_str(),
        instance: instance_id,
        epoch: *epoch,
        protocol: *protocol,
    }
}

// formal: blocked — Name the Agent row that one park write leaves behind. | BSON | The written identity and epoch are copied into the query; a park without an identity is corrupt. | retained_retry::a_refused_confirmation_reads_the_stored_park
fn committed(agent: &str, marker: &Document, epoch: i64) -> Result<Document, SandboxStoreError> {
    let id = marker
        .get_str("id")
        .map_err(|_| SandboxStoreError::Corrupt("retained park identity is missing".into()))?;
    Ok(doc! {
        "_id": agent,
        format!("{}.id", park::FIELD): id,
        format!("{}.epoch", park::FIELD): epoch,
        WORK_EPOCH: epoch,
    })
}
