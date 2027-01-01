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
    capacity_reconnect_rules::{capacity_reconnect_visit, CapacityReconnectVisit},
    connection_demand_rules::{connection_demand, ConnectionDemand},
    reconcile::{
        driver::{self, ConnectionSweepPort},
        maintenance,
        ownership::{acquire_connection_owner, defer_connection_ownership},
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
        let coordinator = self
            .config
            .ownership
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if self.skip_reconciliation_ownership(&candidate, &target) {
            counts.ownership_skipped += 1;
            counts.recovery_deferred += 1;
            return Ok(());
        }
        if let Some(deadline) = foreign_deadline {
            counts.foreign_ownership_deferred += 1;
            counts.earliest_foreign_deadline = Some(
                counts
                    .earliest_foreign_deadline
                    .map_or(deadline, |earliest| earliest.min(deadline)),
            );
            return Ok(());
        }
        if self
            .parked_for_reconciliation(connection_scope.0, &target)
            .await?
        {
            counts.ownership_skipped += 1;
            return Ok(());
        }
        counts.ownership_attempted += 1;
        let Some(authority) = acquire_connection_owner(coordinator, scope, &candidate).await?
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

    async fn reconcile_candidate(
        &self,
        candidate: layer2_core::sandbox::store::AgentConnectionRecoveryCandidate,
        target: &LiveAgentTarget,
        counts: &mut ReconcileCounts,
        connection_scope: ConnectionScope<'_>,
    ) -> Result<(), SandboxStoreError> {
        let attached = execution_authority().is_some_and(|authority| {
            self.dependencies
                .registry
                .owned_target_is_recording(target, &authority.token)
        });
        if attached {
            self.clear_on_demand_attachment(&candidate.agent_id);
            self.complete_attached_retirement(connection_scope.0, target)
                .await?;
            // The scan already validated this monotonic applied revision.
            // Skip completed maintenance without rereading the entire Agent.
            // Pending refreshes still reread and fence all mutable authority.
            if self.config.managed_documents_enabled {
                let migration = self
                    .config
                    .access_transport_migration
                    .as_ref()
                    .filter(|migration| migration.includes(candidate.agent_id.as_str()));
                maintenance::maintain_attached_connection(
                    &candidate,
                    migration.map(|migration| (migration.revision, migration.origin.as_str())),
                    counts,
                    || async {
                        let target = layer2_core::sandbox::AgentRuntimeTarget {
                            agent_id: candidate.agent_id.clone(),
                            conversation_id: candidate.conversation_id.clone(),
                            runtime_generation: candidate.runtime_generation,
                        };
                        layer2_core::sandbox::AgentRuntimeRegistry::resolve(
                            self.dependencies.registry.as_ref(),
                            &target,
                        )
                        .await
                        .ok()
                        .map(|connection| connection.input)
                    },
                    |input| async move { input.managed_context_may_be_ready().await },
                    |candidate, desired| self.maintenance.should_check(candidate, desired),
                    |desired, origin| {
                        let agent_id = &candidate.agent_id;
                        async move {
                            self.dependencies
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
            return Ok(());
        }
        // The same sweep already validated the entire Agent. A paused,
        // stopping or already scheduled candidate cannot be recovered
        // by this observation. Changes remain visible on the next sweep.
        if defer_connection_ownership(
            &candidate,
            false,
            true,
            self.config
                .lazy_idle_attachments
                .as_ref()
                .map(|demand| move |id: &AgentId| demand.is_requested(id)),
        ) {
            counts.recovery_deferred += 1;
            return Ok(());
        }
        if let Some(recovery) = self.capacity_restart.get() {
            match recovery.route(&candidate.agent_id).await {
                Ok(reply) => match capacity_reconnect_visit(reply, candidate.revision) {
                    CapacityReconnectVisit::Attach => {}
                    CapacityReconnectVisit::Scheduled => {
                        counts.scheduled += 1;
                        return Ok(());
                    }
                    CapacityReconnectVisit::Deferred => {
                        counts.recovery_deferred += 1;
                        return Ok(());
                    }
                },
                Err(error) => {
                    match error {
                        RecoveryError::InvalidEvidence => {
                            tracing::error!(agent_id = %candidate.agent_id, "Agent connection reconciliation refused invalid capacity recovery evidence")
                        }
                        RecoveryError::Unavailable => {
                            tracing::warn!(agent_id = %candidate.agent_id, "Agent connection reconciliation capacity check unavailable")
                        }
                        error => {
                            tracing::warn!(agent_id = %candidate.agent_id, %error, "Agent connection reconciliation deferred by capacity recovery")
                        }
                    }
                    counts.recovery_deferred += 1;
                    return Ok(());
                }
            }
        }
        let (store, scope) = connection_scope;
        let candidate = ScopedCandidate {
            shard_id: layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
            sandbox_id: candidate.sandbox_id.clone(),
            placement_revision: scope.placement_revision,
            id: candidate,
        };
        if Box::pin(self.reconcile_retained_connection(store, scope, &candidate)).await? {
            counts.scheduled += 1;
        }
        Ok(())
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
