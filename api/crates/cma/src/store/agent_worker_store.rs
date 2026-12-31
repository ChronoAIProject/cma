//! Mongo work discovery and fenced lease claims for agents.

use cma_core_store::agent_log_segments::startup_failure::lineage::reject_lineage;
use cma_core_store::agent_restart_receipt::{load_restart_connection, RestartConnectionStore};
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentStartupClaim, AgentStartupPublication,
    AgentStartupReady, AgentWorkClaimError, AgentWorkDiscovery, AgentWorkMutation,
    AgentWorkerStore, Page, PageRequest, SandboxStoreError, StartupWorkFilter, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use super::sandbox_mongo::MongoSandboxStore;

mod claim;
mod skill_claim;
mod startup_claim_transaction;

#[async_trait::async_trait]
impl AgentWorkerStore for MongoSandboxStore {
    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        super::agent_failure_pacing::discovery::due_startup(self, scope, now, after, limit, filter)
            .await
    }

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        self.claim_startup_in(scope, candidate, now, retry_revision)
            .await
    }

    async fn due_skills_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        skill_claim::due(self, scope, now, limit, receiver_holds).await
    }

    async fn claim_skill_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        lease_duration: Duration,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        skill_claim::claim(self, scope, candidate, now, lease_duration).await
    }

    async fn startup_custody(
        &self,
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        super::agent_worker_transaction::startup_custody(self, claim, renew, false).await
    }

    async fn reject_startup_lineage(
        &self,
        claim: &AgentStartupClaim,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let at = layer2_core::now_rfc3339();
        let deadline = super::agent_ownership::admission::store_deadline();
        reject_lineage(self, claim, scope_is_current, &at, deadline).await
    }

    async fn startup_recovery_custody(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        super::agent_worker_transaction::startup_custody(self, claim, None, true).await
    }

    async fn publish_startup_ready(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        appended_at: &str,
    ) -> Result<AgentStartupPublication, SandboxStoreError> {
        super::agent_worker_transaction::publish_startup_ready(self, claim, proof, appended_at)
            .await
    }

    async fn agent_restart_teardown(
        &self,
        claimed: &Agent,
    ) -> Result<layer2_core::sandbox::store::AgentRestartTeardown, SandboxStoreError> {
        super::agent_control_transaction::restart_teardown::load(self, claimed).await
    }

    async fn publish_agent_restart_teardown(
        &self,
        publication: layer2_core::sandbox::store::AgentRestartTeardownPublication,
    ) -> Result<(), SandboxStoreError> {
        super::agent_control_transaction::restart_teardown::publish(self, &publication).await
    }

    async fn agent_restart_work(
        &self,
        claimed: &Agent,
    ) -> Result<layer2_core::sandbox::store::AgentRestartWork, SandboxStoreError> {
        super::agent_control_transaction::load_restart_work(self, claimed).await
    }

    async fn restart_connection_open(
        &self,
        agent: &Agent,
    ) -> Result<Option<layer3_adapter::AgentOpenRequest>, SandboxStoreError> {
        load_restart_connection(
            RestartConnectionStore {
                client: &self.client,
                agents: &self.agents,
                sandboxes: &self.sandboxes,
                read_agent: super::agents::read_agent,
                read_sandbox: super::sandboxes::read_sandbox,
            },
            agent,
        )
        .await
    }

    async fn prepare_agent_restart_dispatch(
        &self,
        request: layer2_core::sandbox::store::AgentRestartDispatch,
    ) -> Result<Agent, SandboxStoreError> {
        super::agent_control_transaction::prepare_restart_dispatch(self, &request).await
    }

    async fn has_owner_stop_receipt(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<bool, SandboxStoreError> {
        super::agent_control_receipt::observe_owner_stop_receipt(self, agent).await
    }

    async fn agent_create_admission(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<Option<layer2_core::sandbox::store::AgentCreateAdmission>, SandboxStoreError> {
        self.core().agent_create_admission(agent).await
    }

    async fn agent_command_admission_generation(
        &self,
        id: &AgentId,
    ) -> Result<Option<u64>, SandboxStoreError> {
        let row = self
            .agents
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {"agent_command_admission_fence": 1,
            "document_schema_version": 1, "agent_log_format": 1,
            "agent_log_incarnation": 1, "agent_log_head_revision": 1})
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Some(row) = row else {
            return Ok(None);
        };
        // This is only a pacing hint. Validate the envelope discriminator;
        // admission and publication still establish their own current authority.
        super::agent_log_segments::read_format(&row)?;
        Ok(super::agent_failure_pacing::command_generation(&row))
    }

    async fn commit_agent_work_retry(
        &self,
        mutation: AgentWorkMutation,
        observed: layer2_core::sandbox::store::AgentRetryObservation,
    ) -> Result<(), SandboxStoreError> {
        super::agent_worker_transaction::commit_agent_work(self, mutation.clone()).await?;
        super::agent_failure_pacing::record(self, &mutation, &observed).await
    }

    async fn try_publish_agent_work(
        &self,
        mutation: AgentWorkMutation,
        parents: layer2_core::sandbox::store::AgentWorkPublicationParents,
    ) -> Result<layer2_core::sandbox::store::AgentWorkPublication, SandboxStoreError> {
        super::agent_worker_transaction::try_publish_agent_work(self, mutation, parents).await
    }

    async fn commit_agent_work_repeated_failure(
        &self,
        retry: layer2_core::sandbox::store::AgentRepeatedFailure,
        observed: Option<layer2_core::sandbox::store::AgentRetryObservation>,
    ) -> Result<(), SandboxStoreError> {
        super::agent_worker_transaction::commit_repeated_failure(self, &retry).await?;
        if let Some(observed) = observed {
            super::agent_failure_pacing::record_with_marker(
                self,
                &retry.mutation,
                &observed,
                Some(&retry.marker.kind),
            )
            .await?;
        }
        Ok(())
    }

    async fn commit_prepared_agent_open_ready(
        &self,
        mutation: AgentWorkMutation,
        observed: layer2_core::sandbox::store::PreparedAgentOpenContext,
        proof: &AgentStartupReady,
    ) -> Result<bool, SandboxStoreError> {
        super::agent_worker_transaction::commit_prepared_agent_open_ready(
            self, mutation, observed, proof,
        )
        .await
    }

    async fn live_agent_connections(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        self.discover_agent_connections(page, None).await
    }

    async fn live_agent_connections_in(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
        if after.is_some_and(|cursor| !scope.accepts_cursor(cursor)) {
            return Err(SandboxStoreError::InvalidPage);
        }
        let page = PageRequest::new(limit, after.map(|cursor| cursor.after.to_string()))
            .map_err(|_| SandboxStoreError::InvalidPage)?;
        let result = self
            .discover_agent_connections(&page, Some(scope.buckets))
            .await?;
        Ok(DuePage {
            candidates: result
                .items
                .into_iter()
                .map(|id| ScopedCandidate {
                    shard_id: layer2_core::sandbox_shard_id(id.sandbox_id.as_str()),
                    sandbox_id: id.sandbox_id.clone(),
                    placement_revision: scope.placement_revision,
                    id,
                })
                .collect(),
            next: result.next.map(|id| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: AgentId(id),
            }),
        })
    }

    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let unrestricted = matches!(filter.startup, StartupWorkFilter::All)
            && filter.acquisition_cooldowns.is_none();
        if unrestricted
            && self
                .empty_discovery
                .empty(
                    super::empty_discovery::Kind::Agents,
                    &self.agents,
                    doc! {"work_pending":true},
                )
                .await
        {
            return Ok(Vec::new());
        }
        if self.agent_ownership.is_some() {
            let ids = if self.ownership_retry_hints_active() {
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    self.due_owned_agent_work(now, limit, filter),
                )
                .await
                .map_err(|_| {
                    SandboxStoreError::Unavailable(
                        crate::sandbox::OWNED_AGENT_DISCOVERY_DEADLINE.into(),
                    )
                })??
            } else {
                self.due_owned_agent_work(now, limit, filter).await?
            };
            if unrestricted {
                self.empty_discovery
                    .observed(super::empty_discovery::Kind::Agents, ids.is_empty());
            }
            return Ok(ids);
        }
        let scope = super::agent_failure_pacing::discovery::probe_scope(self, now, false).await?;
        if scope.is_empty() {
            if unrestricted {
                self.empty_discovery
                    .observed(super::empty_discovery::Kind::Agents, true);
            }
            return Ok(Vec::new());
        }
        let mut read = super::mongo_read_telemetry::Read::find(self.agents.name());
        let mut aggregate = self.agents.aggregate(
            super::agent_failure_pacing::discovery::filtered_pipeline_scoped(
                self, now, limit, filter, scope,
            ),
        );
        if let Some(hint) = super::agent_failure_pacing::discovery::pipeline_hint(scope) {
            aggregate = aggregate.hint(hint);
        }
        let mut cursor = aggregate
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut ids = Vec::new();
        while let Some(document) = read
            .next(&mut cursor)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            ids.push(AgentId(
                document
                    .get_str("_id")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    .to_string(),
            ));
        }
        read.complete();
        if unrestricted {
            self.empty_discovery
                .observed(super::empty_discovery::Kind::Agents, ids.is_empty());
        }
        Ok(ids)
    }

    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<layer2_core::sandbox::Agent>, SandboxStoreError> {
        self.claim_agent_work_observed(id, holder, now, lease_expires_at)
            .await
            .map_err(|error| error.store_error)
    }

    fn agent_inspection_parking_enabled(&self) -> bool {
        self.agent_inspection_parking
    }

    async fn agent_inspection_parked(&self, id: &AgentId) -> Result<bool, SandboxStoreError> {
        super::agent_inspection_park::parked(self, id).await
    }

    async fn park_agent_inspection(
        &self,
        owner: &layer2_core::agent_ownership::OwnershipToken,
        claimed: &Agent,
        lease: &ActiveOpLease,
        binding: &layer2_core::sandbox::RuntimeBinding,
        failure: layer2_core::agent_ownership::OwnershipFailure,
    ) -> Result<bool, SandboxStoreError> {
        super::agent_inspection_park::park(self, owner, claimed, lease, binding, failure).await
    }

    async fn confirm_agent_inspection(
        &self,
        claimed: &Agent,
        lease: &ActiveOpLease,
        binding: &layer2_core::sandbox::RuntimeBinding,
    ) -> Result<(), SandboxStoreError> {
        super::agent_inspection_park::confirm(self, claimed, lease, binding).await
    }

    async fn claim_agent_work_observed(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<layer2_core::sandbox::Agent>, AgentWorkClaimError> {
        self.claim_agent_work_rechecking(id, holder, now, lease_expires_at, None)
            .await
    }

    async fn retry_workspace_wait_claim(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        revision: u64,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        self.claim_agent_work_rechecking(id, holder, now, lease_expires_at, Some(revision))
            .await
    }

    async fn commit_agent_skill_result(
        &self,
        mutation: AgentWorkMutation,
        guard: layer2_core::sandbox::store::AgentSkillResultGuard,
    ) -> Result<(), SandboxStoreError> {
        super::agent_worker_transaction::commit_agent_skill_result(self, mutation, &guard).await
    }

    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        super::agent_worker_transaction::commit_agent_work(self, mutation).await
    }

    async fn commit_agent_connection_work(
        &self,
        mutation: AgentWorkMutation,
        parents: layer2_core::sandbox::store::AgentWorkPublicationParents,
    ) -> Result<(), SandboxStoreError> {
        super::agent_worker_transaction::commit_agent_connection_work(self, mutation, parents).await
    }

    async fn release_displaced_agent_operation_lease(
        &self,
        agent_id: &AgentId,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        if lease.owner_member.is_empty() {
            return Ok(false);
        }
        let fence = i64::try_from(lease.op_fence)
            .map_err(|_| SandboxStoreError::Corrupt("Agent op_fence exceeds i64".into()))?;
        let op_kind = mongodb::bson::serialize_to_bson(&lease.op_kind)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let phases = match lease.phase {
            layer2_core::sandbox::lifecycle::OpExecPhase::Executing => {
                vec!["executing", "fencing_rollback"]
            }
            layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback => {
                vec!["fencing_rollback"]
            }
        };
        let filter = doc! {
            "_id": agent_id.as_str(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": op_kind,
            "op_lease.op_fence": fence,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "op_lease.phase": { "$in": phases },
            "$expr": { "$and": [
                { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
                { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
            ] },
        };
        let updated = self
            .agents
            .update_one(
                filter,
                vec![doc! { "$set": {
                    "op_lease.lease_until_ms": { "$max": [
                        1_i64,
                        { "$subtract": [{ "$toLong": "$$NOW" }, 1_000_i64] },
                    ] },
                } }],
            )
            .write_concern(mongodb::options::WriteConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        Ok(updated.matched_count == 1)
    }
}
