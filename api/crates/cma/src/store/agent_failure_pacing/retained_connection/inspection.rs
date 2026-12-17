//! Durable receiver-refusal custody for a retained connection recovery.
//!
//! Retained recovery has no admitted operation. Its authority is the owner epoch that admitted
//! it and the exact Agent, parent, Workspace and Worktree rows it observed. The park, its
//! operator retry, and its retirement are written only under that same fence.
use super::*;
use crate::store::agent_inspection_park::{self as park, RetainedClaim, RetainedRefusal};
use crate::store::agent_ownership::WORK_EPOCH;
use crate::store::sandbox_mongo::signed;
use layer2_core::agent_ownership::OwnershipFailure;

pub(super) struct Retained {
    prior: Option<Bson>,
    connection: Document,
    binding: Document,
    runtime_id: String,
    claimed: bool,
}

impl Retained {
    pub(super) fn observe(
        row: &Document,
        sandbox_row: &Document,
    ) -> Result<Option<Self>, SandboxStoreError> {
        let prior = row.get(park::FIELD);
        let binding = sandbox_row
            .get_document("record")
            .and_then(|record| record.get_document("runtime"));
        let (Some(connection), Ok(binding)) = (park::connection(row), binding) else {
            if prior.is_some() {
                return Err(SandboxStoreError::Corrupt(
                    "existing retained inspection park has no settled connection or Sandbox runtime binding".into(),
                ));
            }
            return Ok(None);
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
    pub(crate) fn inspected_runtime(&self) -> Option<&str> {
        self.inspection
            .as_ref()
            .map(|inspection| inspection.runtime_id.as_str())
    }

    /// This recovery consumed a park. It reports success only after retiring it.
    pub(crate) fn consumed_park(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|inspection| inspection.claimed)
    }

    fn owner_epoch(&self) -> Result<Option<(&OwnershipToken, i64)>, SandboxStoreError> {
        let Some(owner) = &self.fence.owner else {
            return Ok(None);
        };
        let epoch =
            signed(owner.epoch, "retained owner epoch").map_err(SandboxStoreError::Corrupt)?;
        Ok(Some((owner, epoch)))
    }
}

impl MongoSandboxStore {
    /// Consume an operator retry or a due probe under this owner before any receiver I/O.
    /// A crash after this point leaves the consumed park holding the conversation.
    pub(crate) async fn claim_retained_inspection(
        &self,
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
                self.replace_retained_marker(&observed, &confirmed, None)
                    .await?;
                return Ok(Superseded);
            }
        };
        let committed = committed(agent, &marker, epoch)?;
        let mut fence = (*observed.fence).clone();
        fence.agent.insert("$expr", due);
        let mutation = doc! {"$set": {park::FIELD: &marker, WORK_EPOCH: epoch}};
        if !self
            .write_connection_retry(&fence, mutation, Some(committed))
            .await?
        {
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
    pub(crate) async fn complete_retained_inspection(
        &self,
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
            if self
                .replace_retained_marker(observed, &expected, Some(&confirmed))
                .await?
            {
                break confirmed;
            }
            // An operator may requeue this same review after its receiver accepted the
            // attachment. That acceptance completes the requeued review too.
            match self.requeued_review(agent, marker).await? {
                Some(requeued) if requeued != expected => expected = requeued,
                _ => {
                    return self.retained_marker_settled(agent, &expected_custody).await;
                }
            }
        };
        // The confirmed park no longer holds the conversation; a later sweep removes it.
        if let Err(error) = self
            .replace_retained_marker(observed, &confirmed, None)
            .await
        {
            tracing::warn!(%error, "Removing a confirmed Agent inspection park failed");
        }
        Ok(true)
    }

    /// The consumed review exactly as accepted, with only the operator's requeue added.
    async fn requeued_review(
        &self,
        agent: &str,
        accepted: &Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let Some(mut current) = self.current_retained_marker(agent).await? else {
            return Ok(None);
        };
        if !park::marker_custody(agent, &current)?.flags.retry {
            return Ok(None);
        }
        let requeued = current.clone();
        current.remove("retry");
        Ok((&current == accepted).then_some(requeued))
    }

    async fn current_retained_marker(
        &self,
        agent: &str,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let row = self
            .agents
            .find_one(doc! {"_id": agent})
            .projection(doc! {park::FIELD: 1})
            .await
            .map_err(unavailable)?;
        match row.and_then(|mut row| row.remove(park::FIELD)) {
            None => Ok(None),
            Some(Bson::Document(marker)) => Ok(Some(marker)),
            Some(_) => Err(SandboxStoreError::Corrupt(
                "invalid retained park document".into(),
            )),
        }
    }

    /// Replace or remove exactly `expected` under the admitting owner and settled custody.
    async fn replace_retained_marker(
        &self,
        observed: &ConnectionRetryObservation,
        expected: &Document,
        next: Option<&Document>,
    ) -> Result<bool, SandboxStoreError> {
        let identity = |filter: &Document| filter.get("_id").map(|id| doc! {"_id": id.clone()});
        let fence = &observed.fence;
        let (Some(mut agent), Some(mut sandbox), Some(workspace), Some(worktree)) = (
            identity(&fence.agent),
            identity(&fence.sandbox),
            identity(&fence.workspace),
            identity(&fence.worktree),
        ) else {
            return Ok(false);
        };
        agent.insert(park::FIELD, doc! {"$eq": expected.clone()});
        agent.insert("$expr", park::retained_custody());
        // The park and its parent still name the runtime binding the receiver accepted.
        let Ok(binding) = expected.get_document("binding") else {
            return Ok(false);
        };
        sandbox.insert("record.runtime", doc! {"$eq": binding.clone()});
        let fence = RetryWriteFence {
            owner: fence.owner.clone(),
            agent,
            sandbox,
            workspace,
            worktree,
        };
        let mutation = match next {
            Some(next) => doc! {"$set": {park::FIELD: next.clone()}},
            None => doc! {"$unset": {park::FIELD: ""}},
        };
        self.write_connection_retry(&fence, mutation, None).await
    }

    /// A refused confirmation: the park is settled once it is removed, superseded by another
    /// park, or confirmed. An operator requeue keeps its identity unconfirmed and is not.
    async fn retained_marker_settled(
        &self,
        agent: &str,
        expected: &park::MarkerCustody<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let Some(current) = self.current_retained_marker(agent).await? else {
            return Ok(true);
        };
        let current = park::marker_custody(agent, &current)?;
        Ok(current.id != expected.id
            || (current.connection == expected.connection
                && current.binding == expected.binding
                && current.flags.inspection_confirmed))
    }

    /// Record a receiver refusal of this retained recovery under the epoch that admitted it.
    pub(crate) async fn park_retained_inspection(
        &self,
        observed: &ConnectionRetryObservation,
        refused: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<bool, SandboxStoreError> {
        let (Some(inspection), Some((owner, epoch))) =
            (&observed.inspection, observed.owner_epoch()?)
        else {
            return Ok(false);
        };
        if owner != refused {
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
        let parked = self
            .write_connection_retry(&observed.fence, mutation, Some(committed))
            .await?;
        if parked {
            park::log_retained_park(&owner.agent_id, &id, epoch, failure);
        }
        Ok(parked)
    }
}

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
