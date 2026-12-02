//! Fenced Agent writer claims and exact Workspace wait recovery.
use std::time::SystemTime;

use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::{
    agent_failure_pacing, agent_inspection_park, agent_worker_transaction, agents,
    child_writer_claims::{persist_observed, ChildWriterClaim},
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::{
    store::{
        AgentStartupClaim, AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError,
        AgentWorkerStore, SandboxStoreError,
    },
    Agent, AgentStatus,
};
use layer2_core::AgentId;
use mongodb::bson::doc;

use crate::store::sandbox_mongo::{commit_transaction, is_transient, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;

#[cfg(test)]
use crate::store::agent_log_segments::admission::startup_claim::assign_startup_member;
use crate::store::agent_log_segments::admission::startup_claim::StartupClaim;
#[cfg(test)]
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

impl MongoSandboxStore {
    pub(super) async fn claim_startup_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        if !scope.accepts(candidate)
            || scope.protocol != PROTOCOL_VERSION
            || scope.member_instance_id.is_empty()
            || scope.member_instance_id == agents::STARTUP_UNCLAIMED
            || self
                .agent_manager_instance
                .as_deref()
                .is_some_and(|id| id != scope.member_instance_id)
        {
            return Ok(None);
        }
        let now = layer2_core::rfc3339_at(now);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let mut session = self.client.start_session().await.map_err(guard_error)?;
            let mut transaction = TransactionScope::start(&mut session)
                .await
                .map_err(guard_error)?;
            let result = self
                .try_claim_startup(scope, candidate, &now, retry_revision, &mut transaction)
                .await;
            let session = transaction.release();
            match result {
                Ok(Some(outcome)) => match commit_transaction(session).await {
                    CommitOutcome::Committed => {
                        let StartupClaim::Claimed(claim) = outcome else {
                            return Ok(None);
                        };
                        tracing::debug!(agent_id = %claim.agent.id, sandbox_id = %claim.sandbox.id,
                            fence = claim.lease.op_fence, placement_revision = scope.placement_revision,
                            "Claimed Agent startup");
                        return Ok(Some(*claim));
                    }
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                        return Err(guard_error(error));
                    }
                },
                result => {
                    if let Err(error) = session.abort_guarded().await {
                        return Err(guard_error(error));
                    }
                    match result {
                        Ok(None) => return Ok(None),
                        Err(GuardedWriteError::Mongo(error)) if is_transient(&error) => continue,
                        Err(error) => return Err(guard_error(error)),
                        Ok(Some(_)) => unreachable!("a claimed operation enters commit"),
                    }
                }
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }
}

fn guard_error(error: impl std::fmt::Display) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(
        SandboxStoreError::Unavailable(error.to_string()),
        ClaimDetail::Read,
    )
}

impl MongoSandboxStore {
    pub(super) async fn claim_agent_work_rechecking(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        retry_revision: Option<u64>,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        if let Some(revision) = retry_revision {
            let Some(authority) =
                layer2_core::agent_ownership::execution_authority().filter(|authority| {
                    authority.is_current() && authority.token.instance_id == holder
                })
            else {
                return Ok(None);
            };
            let Some(target) = authority
                .placement_target()
                .filter(|target| &target.agent_id == id)
            else {
                return Ok(None);
            };
            let Some(view) = self
                .sandbox_admission_routing()
                .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            else {
                return Ok(None);
            };
            let Some(scope) = view.work_scope() else {
                return Ok(None);
            };
            if scope.member_instance_id != holder {
                return Ok(None);
            }
            let Some(now) = layer2_core::seconds_from_rfc3339(&now).and_then(|seconds| {
                SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(seconds))
            }) else {
                return Ok(None);
            };
            let candidate = ScopedCandidate {
                id: id.clone(),
                sandbox_id: target.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(target.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            };
            return self
                .claim_in(&scope, &candidate, now, Some(revision))
                .await
                .map(|claim| claim.map(|claim| claim.agent));
        }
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
            if row
                .get_document("op_lease")
                .ok()
                .and_then(|lease| lease.get_str("op_kind").ok())
                == Some("start_agent")
            {
                return Ok(None);
            }
            if agent_inspection_park::has_marker(&row) && self.agent_inspection_parked(id).await? {
                return Ok(None);
            }
            let mut agent = agents::read_agent(&row)?;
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
            if agent.status != AgentStatus::Ready
                || agent.requested_stop_reason.is_some()
                || !agent.work.skill_is_due(&now)
            {
                return Ok(None);
            }
            let expected = agent.revision;
            agent
                .work
                .claim_skill(holder.to_string(), &now, lease_expires_at.clone())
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

#[cfg(test)]
mod tests;
