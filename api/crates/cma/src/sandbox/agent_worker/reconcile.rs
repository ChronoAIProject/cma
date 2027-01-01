use std::time::SystemTime;

use tokio::time::Instant;

use layer2_core::agent_ownership::{
    execution_authority, DuePage, ForeignReconciliationOwners, OwnershipCoordinator,
    ScopedCandidate, ScopedCursor, WorkScope,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError};

use super::connection_retry::RetainedRun;
use super::AgentWorker;
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;
use layer2_core::AgentId;

type ConnectionScope<'a> = (&'a MongoSandboxStore, &'a WorkScope<'a>);

pub(crate) use cma_sandbox_ops::agent_worker::reconcile::sweep::ConnectionSweep;
use cma_sandbox_ops::agent_worker::{
    capacity_reconnect_rules::ReconnectAction,
    connection_demand_rules::{connection_demand, ConnectionDemand},
    reconcile::{
        candidate::{reconcile_connection_candidate, ConnectionCandidatePort},
        driver::{self, ConnectionSweepPort},
        maintenance,
        ownership::{defer_connection_ownership, qualify_connection_custody},
        sweep::{ConnectionVisitPort, ReconcileCounts},
    },
};
pub(super) use maintenance::MaintenanceChecks;

impl AgentWorker {
    // formal: no decision — Bind the original scoped Store and Agent effects for the full sweep.
    pub(super) async fn reconcile_scoped_connections(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        _now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        driver::reconcile_scoped_connections(&ConnectionVisitEffects {
            worker: self,
            connection_scope: (store, scope),
        })
        .await
    }

    // formal: no decision — Bind the same scope and scheduler progress for one bounded slice.
    pub(super) async fn reconcile_scoped_connection_slice(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        _now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        driver::reconcile_scoped_connection_slice(
            &ConnectionVisitEffects {
                worker: self,
                connection_scope: (store, scope),
            },
            sweep,
        )
        .await
    }

    fn reconciliation_target(candidate: &AgentConnectionRecoveryCandidate) -> LiveAgentTarget {
        LiveAgentTarget {
            agent_id: candidate.agent_id.clone(),
            conversation_id: candidate.conversation_id.clone(),
            runtime_generation: candidate.runtime_generation,
        }
    }

    fn foreign_deadline(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> Option<Instant> {
        self.config
            .ownership
            .as_ref()?
            .foreign_reconciliation_defer_until(owners, id)
    }

    fn skip_reconciliation_ownership(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        target: &LiveAgentTarget,
    ) -> bool {
        // Discovery proves recovery ineligibility for this observation. Only a
        // matching attachment can still need maintenance.
        let attached = self.dependencies.registry.target_is_attached(target);
        defer_connection_ownership(
            candidate,
            attached,
            self.config.skip_ineligible_reconciliation,
            self.config
                .lazy_idle_attachments
                .as_ref()
                .map(|demand| move |id: &AgentId| demand.is_requested(id)),
        )
    }

    async fn reconcile_candidate_with_ownership(
        &self,
        candidate: AgentConnectionRecoveryCandidate,
        counts: &mut ReconcileCounts,
        foreign_deadline: Option<Instant>,
        connection_scope: ConnectionScope<'_>,
    ) -> Result<(), SandboxStoreError> {
        let target = Self::reconciliation_target(&candidate);
        let (_, scope) = connection_scope;
        let Some(authority) = qualify_connection_custody(
            self.config.ownership.as_deref(),
            scope,
            &candidate,
            counts,
            foreign_deadline,
            || self.skip_reconciliation_ownership(&candidate, &target),
            self.parked_for_reconciliation(connection_scope.0, &target),
        )
        .await?
        else {
            return Ok(());
        };
        let work = Box::pin(self.reconcile_candidate(candidate, &target, counts, connection_scope));
        let outcome = self
            .run_parking_retained(connection_scope.0, &authority, Default::default(), work)
            .await?;
        match outcome {
            RetainedRun::Completed(()) | RetainedRun::Parked => Ok(()),
        }
    }

    // formal: no decision — Bind the original candidate and retained effect adapters to the shared connection driver.
    async fn reconcile_candidate(
        &self,
        candidate: AgentConnectionRecoveryCandidate,
        target: &LiveAgentTarget,
        counts: &mut ReconcileCounts,
        connection_scope: ConnectionScope<'_>,
    ) -> Result<(), SandboxStoreError> {
        reconcile_connection_candidate(
            &ConnectionCandidateEffects {
                worker: self,
                target,
                connection_scope,
            },
            connection_scope.1,
            candidate,
            counts,
            self.config.managed_documents_enabled,
        )
        .await
    }
}

struct ConnectionVisitEffects<'worker, 'scope> {
    worker: &'worker AgentWorker,
    connection_scope: ConnectionScope<'scope>,
}

#[async_trait::async_trait]
impl ConnectionVisitPort for ConnectionVisitEffects<'_, '_> {
    // formal: blocked — Observe demand only for the originally eligible Agent. | on-demand registry | connection_demand | retained_connection::connection_demand_reads_only_an_admitted_idle_agent
    fn requested(&self, candidate: &AgentConnectionRecoveryCandidate) -> bool {
        let demand = self.worker.config.lazy_idle_attachments.as_ref();
        let route = connection_demand(
            false,
            true,
            candidate.recovery_eligible,
            false,
            demand.map(|_| None),
        );
        match route {
            ConnectionDemand::ReadDemand => demand
                .expect("configured demand")
                .is_requested(&candidate.agent_id),
            ConnectionDemand::Skip | ConnectionDemand::Retain => false,
        }
    }

    // formal: no decision — Forward the page-local observation and original Agent to the configured coordinator.
    fn foreign_deadline(
        &self,
        owners: &mut ForeignReconciliationOwners,
        agent: &AgentId,
    ) -> Option<Instant> {
        self.worker.foreign_deadline(owners, agent)
    }

    // formal: no decision — Forward the original candidate, counters, and observed deadline to the retained work port.
    async fn reconcile(
        &self,
        candidate: AgentConnectionRecoveryCandidate,
        counts: &mut ReconcileCounts,
        foreign_deadline: Option<Instant>,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .reconcile_candidate_with_ownership(
                candidate,
                counts,
                foreign_deadline,
                self.connection_scope,
            )
            .await
    }
}

#[async_trait::async_trait]
impl ConnectionSweepPort for ConnectionVisitEffects<'_, '_> {
    // formal: no decision — Forward the original placement snapshot for every page.
    fn scope(&self) -> &WorkScope<'_> {
        self.connection_scope.1
    }

    // formal: no decision — Borrow the configured ownership coordinator.
    fn ownership(&self) -> Option<&OwnershipCoordinator> {
        self.worker.config.ownership.as_deref()
    }

    // formal: no decision — Return the unchanged foreign-reconciliation switch.
    fn defer_foreign_reconciliation(&self) -> bool {
        self.worker.config.defer_foreign_reconciliation
    }

    // formal: blocked — Observe attachment and demand for the exact original row. | Runtime registry and demand clock | connection_demand | retained_connection::connection_demand_reads_only_an_admitted_idle_agent
    fn skip_ownership(&self, candidate: &AgentConnectionRecoveryCandidate) -> bool {
        self.worker.skip_reconciliation_ownership(
            candidate,
            &AgentWorker::reconciliation_target(candidate),
        )
    }

    // formal: no decision — Project the installed migration configuration to presence.
    fn migration_configured(&self) -> bool {
        self.worker.config.access_transport_migration.is_some()
    }

    // formal: no decision — Forward the observed deadline to the original scheduler wake port.
    fn set_foreign_wake(&self, earliest: Option<Instant>) {
        self.worker.set_foreign_reconcile_wake(earliest);
    }

    // formal: blocked — Read the next original owner-routed Store page. | AgentLifecycleStore | retained_connection::connection_page_qualifies_the_actual_store_rows
    async fn read_store_page(
        &self,
        after: Option<ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .live_agent_connections_in(self.connection_scope.1, after.as_ref(), limit)
            .await
    }
}

struct ConnectionCandidateEffects<'worker, 'target, 'scope> {
    worker: &'worker AgentWorker,
    target: &'target LiveAgentTarget,
    connection_scope: ConnectionScope<'scope>,
}

#[async_trait::async_trait]
impl ConnectionCandidatePort for ConnectionCandidateEffects<'_, '_, '_> {
    // formal: blocked — Observe the currently executing receiver in the original registry. | task local and registry | retained_connection::connection_candidate_keeps_maintenance_and_retained_recovery_disjoint
    fn attached(&self) -> bool {
        execution_authority().is_some_and(|authority| {
            self.worker
                .dependencies
                .registry
                .owned_target_is_recording(self.target, &authority.token)
        })
    }

    // formal: no decision — Clear the demand observation for the same Agent.
    fn clear_demand(&self, agent: &AgentId) {
        self.worker.clear_on_demand_attachment(agent)
    }

    // formal: no decision — Project the optional on-demand registry to its presence.
    fn demand_configured(&self) -> bool {
        self.worker.config.lazy_idle_attachments.is_some()
    }

    // formal: blocked — Query demand for the actual selected Agent. | on-demand registry and clock | retained_connection::connection_candidate_keeps_maintenance_and_retained_recovery_disjoint
    fn demand_requested(&self, agent: &AgentId) -> bool {
        self.worker
            .config
            .lazy_idle_attachments
            .as_ref()
            .is_some_and(|demand| demand.is_requested(agent))
    }

    // formal: no decision — Bind the original concrete Store to the existing retirement confirmation.
    async fn complete_attached_retirement(&self) -> Result<(), SandboxStoreError> {
        self.worker
            .complete_attached_retirement(self.connection_scope.0, self.target)
            .await
    }

    // formal: blocked — Supply the unchanged configured migration selection and runtime/refresh observations. | registry, Store and provider futures | maintain_attached_connection | retained_connection::connection_maintenance_reads_runtime_before_throttle
    async fn maintain(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        counts: &mut ReconcileCounts,
    ) {
        let migration = self
            .worker
            .config
            .access_transport_migration
            .as_ref()
            .filter(|migration| migration.includes(candidate.agent_id.as_str()));
        maintenance::maintain_attached_connection(
            candidate,
            migration.map(|migration| (migration.revision, migration.origin.as_str())),
            counts,
            || async {
                let target = layer2_core::sandbox::AgentRuntimeTarget {
                    agent_id: candidate.agent_id.clone(),
                    conversation_id: candidate.conversation_id.clone(),
                    runtime_generation: candidate.runtime_generation,
                };
                layer2_core::sandbox::AgentRuntimeRegistry::resolve(
                    self.worker.dependencies.registry.as_ref(),
                    &target,
                )
                .await
                .ok()
                .map(|connection| connection.input)
            },
            |input| async move { input.managed_context_may_be_ready().await },
            |candidate, desired| self.worker.maintenance.should_check(candidate, desired),
            |desired, origin| {
                let agent_id = &candidate.agent_id;
                async move {
                    self.worker
                        .dependencies
                        .operations
                        .refresh_managed_context_at_origin(
                            agent_id,
                            desired,
                            cma_sandbox_ops::lifecycle_guidance::managed_v3(),
                            &[
                                cma_sandbox_ops::lifecycle_guidance::managed_v3().into(),
                                cma_sandbox_ops::lifecycle_guidance::managed_v2().into(),
                                cma_sandbox_ops::lifecycle_guidance::GITHUB_API_V1.into(),
                            ],
                            origin,
                        )
                        .await
                }
            },
        )
        .await;
    }

    // formal: blocked — Query the installed capacity recovery service with the original Agent. | recovery port | retained_connection::connection_candidate_keeps_maintenance_and_retained_recovery_disjoint
    async fn capacity_reconnect(
        &self,
        agent: &AgentId,
    ) -> Option<Result<ReconnectAction, RecoveryError>> {
        let recovery = self.worker.capacity_restart.get()?;
        Some(recovery.route(agent).await)
    }

    // formal: no decision — Forward the original routed candidate and its unchanged scope.
    async fn attach_retained(
        &self,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    ) -> Result<bool, SandboxStoreError> {
        self.worker
            .reconcile_retained_connection(
                self.connection_scope.0,
                self.connection_scope.1,
                candidate,
            )
            .await
    }
}
