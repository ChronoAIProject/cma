use std::time::{Duration, SystemTime};

use tokio::time::Instant;

use layer2_core::agent_ownership::{
    execution_authority, ForeignReconciliationOwners, ScopedCandidate, WorkScope,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, SandboxStoreError, MAX_PAGE_SIZE,
};

use super::connection_retry::RetainedRun;
use super::AgentWorker;
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;
use layer2_core::AgentId;

type ConnectionScope<'a> = (&'a MongoSandboxStore, &'a WorkScope<'a>);

pub(crate) use cma_sandbox_ops::agent_worker::reconcile::sweep::ConnectionSweep;
use cma_sandbox_ops::agent_worker::{
    capacity_reconnect_rules::{capacity_reconnect_visit, CapacityReconnectVisit},
    connection_batch_rules::CONNECTION_SLICE_PAGE_SIZE,
    connection_demand_rules::{connection_demand, ConnectionDemand},
    connection_maintenance_rules::{connection_maintenance, ConnectionMaintenance},
    reconcile::{
        maintenance,
        ownership::{acquire_connection_owner, defer_connection_ownership},
        page::read_connection_page,
        sweep::{ConnectionVisitPort, ReconcileCounts},
    },
};
pub(super) use maintenance::MaintenanceChecks;

const MANAGED_GUIDANCE_REVISION: u64 = 1;
// Check between candidates. The background deadline still bounds a single slow
// operation and its cancellation must leave the cursor at the preceding Agent.
const SLICE_BUDGET: Duration = Duration::from_secs(1);

impl AgentWorker {
    pub(super) async fn reconcile_scoped_connections(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        _now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        if scope.buckets.is_empty() {
            self.set_foreign_reconcile_wake(None);
            return Ok(0);
        }
        let mut sweep = ConnectionSweep::default();
        sweep.enter_scope(scope);
        while !self
            .reconcile_page(&mut sweep, MAX_PAGE_SIZE, None, (store, scope))
            .await?
        {}
        let (scheduled, earliest) = sweep.finish();
        self.set_foreign_reconcile_wake(earliest);
        Ok(scheduled)
    }

    pub(super) async fn reconcile_scoped_connection_slice(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        _now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        if scope.buckets.is_empty() {
            *sweep = ConnectionSweep::default();
            self.set_foreign_reconcile_wake(None);
            return Ok(true);
        }
        sweep.enter_scope(scope);
        sweep.start_slice();
        if self
            .reconcile_page(
                sweep,
                CONNECTION_SLICE_PAGE_SIZE,
                Some(SLICE_BUDGET),
                (store, scope),
            )
            .await?
        {
            let (_, earliest) = sweep.finish();
            self.set_foreign_reconcile_wake(earliest);
            return Ok(true);
        }
        Ok(false)
    }

    // formal: blocked — Observe the original page under the selected Store cursor before ownership, order and bounded visit effects. | Store, coordinator and elapsed time | connection_page_valid, lifecycle_roster_fits, requested_prefix, visit_promoted, connection_visit_batch | retained_connection::connection_page_qualifies_the_actual_store_rows
    async fn reconcile_page(
        &self,
        sweep: &mut ConnectionSweep,
        limit: u16,
        budget: Option<Duration>,
        connection_scope: ConnectionScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let started = sweep.begin_page();
        let (_, scope) = connection_scope;
        let page = read_connection_page(scope, sweep.cursor(), limit, |after, limit| async move {
            self.dependencies
                .store
                .live_agent_connections_in(scope, after.as_ref(), limit)
                .await
        })
        .await?;
        sweep.record_page();
        let owners = match &self.config.ownership {
            Some(coordinator) if self.config.defer_foreign_reconciliation => {
                let eligible: Vec<_> = page
                    .candidates()
                    .iter()
                    .map(|candidate| &candidate.id)
                    .filter_map(|candidate| {
                        let target = Self::reconciliation_target(candidate);
                        (!self.skip_reconciliation_ownership(candidate, &target))
                            .then_some(&candidate.agent_id)
                    })
                    .collect();
                coordinator
                    .observe_foreign_reconciliation_owners(eligible)
                    .await
            }
            _ => ForeignReconciliationOwners::default(),
        };
        sweep
            .visit_page(
                &ConnectionVisitEffects {
                    worker: self,
                    connection_scope,
                },
                page,
                owners,
                started,
                budget,
                self.config.access_transport_migration.is_some(),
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
                let (desired_revision, origin) = match connection_maintenance(
                    candidate.managed_guidance_revision,
                    candidate.managed_context_eligible,
                    MANAGED_GUIDANCE_REVISION,
                    migration.map(|migration| (migration.revision, migration.origin.as_str())),
                    counts.transport_attempts,
                ) {
                    ConnectionMaintenance::Current => {
                        counts.context_current += 1;
                        return Ok(());
                    }
                    ConnectionMaintenance::Deferred => {
                        counts.context_deferred += 1;
                        return Ok(());
                    }
                    ConnectionMaintenance::Fresh { desired, origin } => (desired, origin),
                };
                let runtime_target = layer2_core::sandbox::AgentRuntimeTarget {
                    agent_id: candidate.agent_id.clone(),
                    conversation_id: candidate.conversation_id.clone(),
                    runtime_generation: candidate.runtime_generation,
                };
                if let Ok(connection) = layer2_core::sandbox::AgentRuntimeRegistry::resolve(
                    self.dependencies.registry.as_ref(),
                    &runtime_target,
                )
                .await
                {
                    // A local refusal grants no authority and performs no
                    // runtime IO. Recheck it every sweep; a positive hint
                    // still takes the ordinary fresh admission/write path.
                    // Explicit transport migration can prove native-goal
                    // absence after reattachment without a replayed goal
                    // snapshot. Leave that proof behind fresh admission.
                    if origin.is_none() && !connection.input.managed_context_may_be_ready().await {
                        counts.context_runtime_deferred += 1;
                        return Ok(());
                    }
                }
                // Do not record a maintenance throttle for a local
                // refusal: the attachment may become ready before the
                // retry interval, and the next sweep must observe it.
                if !self.maintenance.should_check(&candidate, desired_revision) {
                    counts.context_throttled += 1;
                    return Ok(());
                }
                counts.context_checks += 1;
                // Retain the charge when cancellation leaves the outcome uncertain.
                if origin.is_some() {
                    counts.transport_attempts += 1;
                }
                let result = Box::pin(
                    self.dependencies
                        .operations
                        .refresh_managed_context_at_origin(
                            &candidate.agent_id,
                            desired_revision,
                            crate::agent_lifecycle::guidance::managed_v3(),
                            &[
                                crate::agent_lifecycle::guidance::managed_v3().into(),
                                crate::agent_lifecycle::guidance::managed_v2().into(),
                                crate::agent_lifecycle::guidance::GITHUB_API_V1.into(),
                            ],
                            origin,
                        ),
                )
                .await;
                if origin.is_some() && matches!(&result, Ok(false)) {
                    counts.transport_attempts -= 1;
                }
                if let Err(error) = result {
                    tracing::debug!(agent_id=%candidate.agent_id, error=%error, "managed context refresh deferred");
                }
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
