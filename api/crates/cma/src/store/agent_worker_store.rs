//! Give the core store's Agent worker reads and claims the readers and sessions of this store.

use cma_core_store::agent_log_segments::startup_failure::lineage::reject_lineage;
use cma_core_store::agent_restart_receipt::{load_restart_connection, RestartConnectionStore};
use cma_core_store::agent_worker_store::{
    due_work::{
        connection_page, due_agent_work, placed_connections, DueWorkSource, ReadOwnedWork, RowCount,
    },
    startup_claim::startup_scope_accepted,
    work_claim::{retried_sandbox, retried_startup, AskedWork, WorkClaimSteps},
};
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentStartupClaim, AgentStartupPublication,
    AgentStartupReady, AgentWorkClaimError, AgentWorkDiscovery, AgentWorkMutation,
    AgentWorkerStore, Page, PageRequest, SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use super::empty_discovery::Kind;
use super::mongo_read_telemetry::Read;
use super::sandbox_mongo::MongoSandboxStore;
use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};

mod skill_claim;
mod startup_claim_transaction;

fn work_claim_steps(store: &MongoSandboxStore) -> WorkClaimSteps<MongoSandboxStore> {
    WorkClaimSteps {
        readers: super::agent_failure_pacing::READERS,
        parking: store.agent_inspection_parking,
        adoption: store.segment_adoption_enabled,
        hint_holds: |store, id| {
            Box::pin(async move {
                store.ownership_retry_hints_active()
                    && store.preflight(id).await == AdvisoryDecision::Hold
            })
        },
        recover_owner: |store, agent| Box::pin(store.recover_agent_work_owner(agent)),
        persist: |store, revision, agent| {
            Box::pin(super::child_writer_claims::persist_observed(
                store, revision, agent,
            ))
        },
    }
}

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
        if !startup_scope_accepted(scope, candidate, self.agent_manager_instance.as_deref()) {
            return Ok(None);
        }
        let now = layer2_core::rfc3339_at(now);
        startup_claim_transaction::claim(self, scope, candidate, &now, retry_revision).await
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
        self.core().agent_command_admission_generation(id).await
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
        let page = connection_page(scope, after, limit)?;
        let page = self
            .discover_agent_connections(&page, Some(scope.buckets))
            .await?;
        Ok(placed_connections(scope, page))
    }

    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        let owned: ReadOwnedWork<Self> =
            |store, now, limit, filter| Box::pin(store.due_owned_agent_work(now, limit, filter));
        let source = DueWorkSource {
            store: self,
            core: self.core(),
            known_empty: |store| {
                let pending = doc! {"work_pending":true};
                Box::pin(
                    store
                        .empty_discovery
                        .empty(Kind::Agents, &store.agents, pending),
                )
            },
            observed: |store, empty| store.empty_discovery.observed(Kind::Agents, empty),
            owned: self.agent_ownership.is_some().then_some(owned),
            hints_active: self.ownership_retry_hints_active(),
            late: crate::sandbox::OWNED_AGENT_DISCOVERY_DEADLINE,
            context: super::agent_failure_pacing::discovery::context,
            count: RowCount {
                begin: Read::find,
                next: |read, cursor| Box::pin(read.next(cursor)),
                complete: Read::complete,
            },
        };
        due_agent_work(&source, now, limit, filter).await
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
        let asked = AskedWork {
            id,
            holder,
            now: &now,
            expires_at: &lease_expires_at,
        };
        let steps = work_claim_steps(self);
        self.core().claim_work((self, &steps), &asked).await
    }

    async fn retry_workspace_wait_claim(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        revision: u64,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        let asked = AskedWork {
            id,
            holder,
            now: &now,
            expires_at: &lease_expires_at,
        };
        let Some(authority) = layer2_core::agent_ownership::execution_authority() else {
            return Ok(None);
        };
        let placement = || authority.placement_target();
        let Some(sandbox_id) = retried_sandbox(&authority, placement, &asked) else {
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
        let Some((candidate, now)) = retried_startup(&scope, sandbox_id, &asked) else {
            return Ok(None);
        };
        let claim = self
            .claim_in(&scope, &candidate, now, Some(revision))
            .await?;
        Ok(claim.map(|claim| claim.agent))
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
        self.core()
            .release_displaced_agent_operation_lease(agent_id, lease)
            .await
    }
}
