use std::{sync::{Arc, Weak}, time::SystemTime};

use tokio::time::Instant;

use cma_operation_runner::{ownership::OwnerIdentity, receiver::startup_receiver_owner_matches};
use cma_sandbox_ops::agent_worker::{
    capacity_reconnect_rules::ReconnectAction,
    connection_demand_rules::{connection_demand, ConnectionDemand},
    prepared_connection::PreparedConnectionTarget,
    prepared_ready::attach_prepared_ready,
    reconcile::{
        candidate::{reconcile_connection_candidate, ConnectionCandidatePort},
        driver::{self, ConnectionSweepPort},
        maintenance,
        ownership::{defer_connection_ownership, qualify_connection_custody},
        sweep::{ConnectionVisitPort, ReconcileCounts},
    },
    startup_discovery_rules::startup_discovery_scope_present,
};
use layer2_core::agent_ownership::{
    execution_authority, DuePage, ForeignReconciliationOwners, OwnershipCoordinator,
    ScopedCandidate, ScopedCursor, WorkScope,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentStartupReady, SandboxStoreError,
};
use layer2_core::{AgentId, SandboxId};

use super::attempt::scoped_store_unavailable;
use super::connection_retry::RetainedRun;
use super::prepared_connection_ports::PreparedReadyEffects;
use super::support::effects::{AgentOperationClaim, ScopedAgentConnections};
use super::{AgentWorker, ConnectionSweep};
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::MongoSandboxStore;

impl AgentWorker {
    // formal: blocked — Preserve empty-scope success before the installed reconciliation port. | reconciliation port and placement scope | startup_discovery_scope_present
    pub(crate) async fn reconcile_connections_in(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        if !startup_discovery_scope_present(scope.buckets) {
            return Ok(0);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_in(scope, now)
            .await
    }

    // formal: blocked — Reset the original sweep when its placement scope is empty. | reconciliation port and placement scope | startup_discovery_scope_present
    pub(crate) async fn reconcile_connection_slice_in(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        if !startup_discovery_scope_present(scope.buckets) {
            *sweep = ConnectionSweep::default();
            return Ok(true);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_slice_in(scope, now, sweep)
            .await
    }
}

struct ScopedConnections {
    worker: Weak<AgentWorker>,
    store: Arc<MongoSandboxStore>,
}

impl AgentWorker {
    // formal: no decision — Retain the existing weak Worker and shared Store for composition.
    pub(crate) fn scoped_connections(
        self: &Arc<Self>,
        store: Arc<MongoSandboxStore>,
    ) -> Arc<dyn ScopedAgentConnections> {
        Arc::new(ScopedConnections {
            worker: Arc::downgrade(self),
            store,
        })
    }

    // formal: core — Compose the confirmed receipt generation and reserved roster. | cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets
    pub(in crate::sandbox) fn prepared_ready_targets(
        receipt: &PreparedCreateReceipt,
        runtime_generation: u64,
    ) -> Vec<PreparedConnectionTarget> {
        cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets(
            &receipt.lineage.reserved.workspaces,
            receipt.resources.receipt.conversation_id.0.as_ref(),
            runtime_generation,
        )
    }

    // formal: blocked — Forward the original coordinator and Sandbox notification to the prepared Ready driver. | ownership coordinator and Store | prepared_connection::prepared_ready_wakes_after_confirmed_ownership
    pub(in crate::sandbox) async fn attach_prepared_ready(
        &self,
        store: &MongoSandboxStore,
        sandbox_id: &SandboxId,
        targets: &[PreparedConnectionTarget],
    ) {
        attach_prepared_ready(
            &PreparedReadyEffects { worker: self, store },
            self.config.ownership.as_deref(),
            sandbox_id,
            targets,
        ).await;
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for ScopedConnections {
    // formal: blocked — Upgrade the Worker before running its Store reconciliation. | weak Worker and MongoDB
    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connections(self.store.as_ref(), scope, now)
            .await
    }

    // formal: blocked — Upgrade the Worker before running its Store reconciliation slice. | weak Worker and MongoDB
    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connection_slice(self.store.as_ref(), scope, now, sweep)
            .await
    }

    // formal: blocked — Read the task-local owner and keep attach before the original first-command wake. | live ownership and Store | startup_receiver_owner_matches
    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let authority = execution_authority()
            .filter(|authority| {
                if !startup_receiver_owner_matches(
                    OwnerIdentity {
                        agent_id: authority.token.agent_id.as_str(),
                        instance_id: &authority.token.instance_id,
                        epoch: authority.token.epoch,
                        protocol: authority.token.protocol,
                    },
                    receipt.agent_id.as_str(),
                    startup.receiver_epoch,
                ) {
                    return false;
                }
                authority.is_current()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let target = LiveAgentTarget {
            agent_id: receipt.agent_id.clone(),
            conversation_id: receipt.conversation_id.clone(),
            runtime_generation: receipt.runtime_generation,
        };
        worker
            .attach_runtime_witness(
                self.store.as_ref(),
                &authority,
                &target,
                &startup.sandbox.id,
                Some((startup, receipt)),
            )
            .await?;
        if startup.first_command.is_some() {
            worker.wake_command_scheduler(&receipt.agent_id);
        }
        Ok(())
    }
}

type ConnectionScope<'a> = (&'a MongoSandboxStore, &'a WorkScope<'a>);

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

    // formal: no decision — Project the original Agent, conversation and runtime generation for the registry.
    fn reconciliation_target(candidate: &AgentConnectionRecoveryCandidate) -> LiveAgentTarget {
        LiveAgentTarget {
            agent_id: candidate.agent_id.clone(),
            conversation_id: candidate.conversation_id.clone(),
            runtime_generation: candidate.runtime_generation,
        }
    }

    // formal: blocked — Read a one-use deadline from the existing original coordinator. | Ownership coordinator | retained_connection::scoped_sweep_entries_keep_page_and_wake_order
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

    // formal: blocked — Observe the matching registry entry before forwarding the original demand selection. | Runtime registry and clock | connection_demand | retained_connection::connection_demand_reads_only_an_admitted_idle_agent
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

    // formal: blocked — Bind the same typed candidate, Store park and private retained task context. | Store, live registry and task-local authority | qualify_connection_custody, run_parking_retained | retained_connection::connection_custody_keeps_original_before_park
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
    // formal: blocked — Read a one-use deadline from the existing original coordinator. | Ownership coordinator | retained_connection::scoped_sweep_entries_keep_page_and_wake_order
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
