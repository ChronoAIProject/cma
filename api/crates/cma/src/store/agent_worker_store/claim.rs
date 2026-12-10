//! Fenced Agent writer claims and exact Workspace wait recovery.
use crate::store::{
    agent_failure_pacing, agent_inspection_park, agent_worker_transaction, agents,
    child_writer_claims::{persist_observed, ChildWriterClaim},
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
};
use layer2_core::sandbox::{
    store::{
        AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, AgentWorkerStore,
        SandboxStoreError,
    },
    Agent, AgentStatus, AgentWorkStep,
};
use layer2_core::AgentId;
use mongodb::bson::doc;

impl MongoSandboxStore {
    pub(super) async fn claim_agent_work_rechecking(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        retry_revision: Option<u64>,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(row) = self
                .agents
                .find_one(doc! {"_id": id.as_str()})
                .await
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(
                        SandboxStoreError::Unavailable(error.to_string()),
                        ClaimDetail::Read,
                    )
                })?
            else {
                return Ok(None);
            };
            if agent_inspection_park::has_marker(&row) && self.agent_inspection_parked(id).await? {
                return Ok(None);
            }
            let mut agent = agents::read_agent(&row)?;
            if retry_revision.is_some_and(|revision| {
                agent.revision != revision
                    || agent.status != AgentStatus::Starting
                    || agent.work.step != AgentWorkStep::WaitForWorkspace
                    || !agent.work.is_due(&now)
            }) {
                return Ok(None);
            }
            if agent_worker_transaction::pending_adoption::witness::blocks_claim(self, &row, &agent)
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                })?
            {
                let retired =
                    agent_worker_transaction::pending_adoption::retirement::retire_expired(
                        self, &row, &agent, &now,
                    )
                    .await
                    .map_err(|error| {
                        AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                    })?;
                if retired && self.segment_adoption_enabled {
                    continue;
                }
                return Ok(None);
            }
            if self.ownership_retry_hints_active() {
                use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
                if self.preflight(id).await == AdvisoryDecision::Hold {
                    return Ok(None);
                }
            }
            self.recover_agent_work_owner(&mut agent)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?;
            if agent
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.expires_at > now)
            {
                return Ok(None);
            }
            match agent_failure_pacing::decision(self, &row, &agent, &now)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?
            {
                agent_failure_pacing::Decision::Hold => return Ok(None),
                agent_failure_pacing::Decision::Wake => {
                    agent.work.ready_at = now.clone();
                }
                agent_failure_pacing::Decision::Ordinary => {}
            }
            if !agent.work.is_due(&now) {
                return Ok(None);
            }
            let expected = agent.revision;
            agent
                .work
                .claim(holder.to_string(), &now, lease_expires_at.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            agent.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            match persist_observed(
                self,
                expected,
                ChildWriterClaim::Agent(Box::new(agent.clone())),
            )
            .await
            {
                Ok(true) => return Ok(Some(agent)),
                Ok(false) => return Ok(None),
                Err(error) if matches!(error.store_error, SandboxStoreError::Conflict) => {
                    tokio::task::yield_now().await
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }
}
