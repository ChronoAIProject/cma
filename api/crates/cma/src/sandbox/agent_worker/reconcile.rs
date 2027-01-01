use std::time::{Duration, SystemTime};

use tokio::time::Instant;

use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, ForeignReconciliationOwners, ScopedCandidate,
    ScopedCursor, WorkScope,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, SandboxStoreError, MAX_PAGE_SIZE,
};

use super::connection_retry::RetainedRun;
use super::{AgentWorker, ReconnectAction};
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;
use layer2_core::AgentId;

type ConnectionScope<'a> = (&'a MongoSandboxStore, &'a WorkScope<'a>);

use cma_sandbox_ops::agent_worker::{
    connection_maintenance_rules::{connection_maintenance, ConnectionMaintenance},
    connection_page_rules::{connection_page_valid, ConnectionPageRow},
    connection_sweep_owner_rules::{connection_sweep_owner_matches, ConnectionSweepOwner},
    connection_sweep_rules::{
        connection_slice_should_yield, connection_visit_cursor, start_connection_slice, StalledAdmissions,
    },
    startup_discovery_rules::startup_discovery_scope,
    reconcile::{maintenance, visits},
};
use cma_sandbox_ops::worker::authority_rules::lifecycle_roster_fits;
pub(super) use maintenance::MaintenanceChecks;

const MANAGED_GUIDANCE_REVISION: u64 = 1;
const SLICE_PAGE_SIZE: u16 = 32;
// Check between candidates. The background deadline still bounds a single slow
// operation and its cancellation must leave the cursor at the preceding Agent.
const SLICE_BUDGET: Duration = Duration::from_secs(1);

/// Per Scheduler progress. Durable reads and ownership are revalidated on each
/// admission. Restarting with no cursor safely begins at the first Agent.
#[derive(Default)]
pub(crate) struct ConnectionSweep {
    cursor: Option<String>,
    resume_in_order: bool,
    placement: Option<(String, u32, u64)>,
    started: Option<Instant>,
    pages: u64,
    candidates: u64,
    stalled_admissions: StalledAdmissions,
    rewinds: u64,
    counts: ReconcileCounts,
}

impl ConnectionSweep {
    #[cfg(test)]
    pub(crate) fn visited(&self) -> (u64, u64) {
        (self.pages, self.candidates)
    }

    // formal: core — Retain progress for the same member, protocol and revision. | cma_sandbox_ops::agent_worker::startup_discovery_rules::startup_discovery_scope
    fn enter_scope(&mut self, scope: &WorkScope<'_>) {
        let active = (scope.member_instance_id, scope.protocol, scope.placement_revision);
        let original = self.placement.as_ref().map(|(member, protocol, revision)| {
            (member.as_str(), *protocol, *revision)
        });
        if !startup_discovery_scope(original, active) {
            *self = Self {
                placement: Some((active.0.to_owned(), active.1, active.2)),
                ..Self::default()
            };
        }
    }

    // formal: core — Rewind only the cursor and stall counter selected by the rule. The diagnostic count records each selected rewind. | cma_sandbox_ops::agent_worker::connection_sweep_rules::start_connection_slice
    fn start_slice(&mut self) {
        let start = start_connection_slice(self.cursor.take(), self.stalled_admissions);
        self.cursor = start.cursor;
        self.stalled_admissions = start.stalls;
        if start.rewound {
            self.rewinds += 1;
        }
    }

    fn settle(
        &mut self,
        agent_id: &AgentId,
        promoted: bool,
        resumable: bool,
        result: Result<(), SandboxStoreError>,
    ) -> Result<(), SandboxStoreError> {
        match result {
            Ok(()) => {}
            Err(SandboxStoreError::Corrupt(_)) => {
                tracing::warn!(%agent_id, "Stored Agent attachment evidence is corrupt");
            }
            Err(error) => return Err(error),
        }
        self.resume_in_order = promoted;
        if let Some(cursor) = connection_visit_cursor(agent_id.as_str(), promoted, resumable) {
            self.cursor = Some(cursor.to_owned());
            self.stalled_admissions = StalledAdmissions::Initial;
        }
        Ok(())
    }

    fn finish(&mut self) -> (usize, Option<Instant>) {
        let sweep = std::mem::take(self);
        let counts = sweep.counts;
        tracing::info!(
            parent: None,
            pages = sweep.pages,
            candidates = sweep.candidates,
            rewinds = sweep.rewinds,
            ownership_attempted = counts.ownership_attempted,
            ownership_skipped = counts.ownership_skipped,
            foreign_ownership_deferred = counts.foreign_ownership_deferred,
            recovery_deferred = counts.recovery_deferred,
            context_runtime_deferred = counts.context_runtime_deferred,
            context_current = counts.context_current,
            context_deferred = counts.context_deferred,
            context_checks = counts.context_checks,
            context_throttled = counts.context_throttled,
            transport_attempts = counts.transport_attempts,
            scheduled = counts.scheduled,
            elapsed_ms = sweep.started.expect("admitted sweep").elapsed().as_millis() as u64,
            "Agent connection reconciliation completed"
        );
        (counts.scheduled, counts.earliest_foreign_deadline)
    }
}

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
            .reconcile_page(sweep, SLICE_PAGE_SIZE, Some(SLICE_BUDGET), (store, scope))
            .await?
        {
            let (_, earliest) = sweep.finish();
            self.set_foreign_reconcile_wake(earliest);
            return Ok(true);
        }
        Ok(false)
    }

    // formal: blocked — Observe the original page under the selected Store cursor before ownership, order and bounded visit effects. | Store, coordinator and elapsed time | connection_page_valid, lifecycle_roster_fits, requested_prefix, visit_promoted | retained_connection::connection_page_checks_every_row_and_the_strict_cursor
    async fn reconcile_page(
        &self,
        sweep: &mut ConnectionSweep,
        limit: u16,
        budget: Option<Duration>,
        connection_scope: ConnectionScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let started = Instant::now();
        sweep.started.get_or_insert(started);
        let (_, scope) = connection_scope;
        let after = sweep.cursor.as_ref().map(|id| ScopedCursor {
            placement_revision: scope.placement_revision,
            after: AgentId(id.clone()),
        });
        let page = self
            .dependencies
            .store
            .live_agent_connections_in(scope, after.as_ref(), limit)
            .await?;
        if !lifecycle_roster_fits(page.candidates.len(), usize::from(limit)) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Invalid scoped Agent connection page",
            ));
        }
        let placed: Vec<_> = page.candidates.iter().map(|candidate| ConnectionPageRow {
            scoped: scope.accepts(candidate),
            observed_sandbox: candidate.id.sandbox_id.as_str(),
            routed_sandbox: candidate.sandbox_id.as_str(),
        }).collect();
        if !connection_page_valid(
            &placed,
            limit,
            scope.placement_revision,
            after.as_ref().map(|cursor| cursor.after.as_str().as_bytes()),
            page.next.as_ref().map(|cursor| (
                cursor.placement_revision,
                cursor.after.as_str().as_bytes(),
            )),
        ) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Invalid scoped Agent connection page",
            ));
        }
        sweep.pages += 1;
        let mut owners = match &self.config.ownership {
            Some(coordinator) if self.config.defer_foreign_reconciliation => {
                let eligible: Vec<_> = page
                    .candidates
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
        // A claimed command has a short execution window. Visit its requested
        // live receiver before unrelated maintenance in this scoped page.
        let candidates = page
            .candidates
            .into_iter()
            .map(|row| {
                let candidate = row.id;
                let requested = candidate.recovery_eligible
                    && self
                        .config
                        .lazy_idle_attachments
                        .as_ref()
                        .is_some_and(|demand| demand.is_requested(&candidate.agent_id));
                (requested, (requested, candidate))
            })
            .collect::<Vec<_>>();
        let mut resume = sweep.resume_in_order;
        let mut candidates = visits::ordered(candidates, &mut resume).peekable();
        while let Some((promoted, (requested, candidate))) = candidates.next() {
            sweep.resume_in_order = promoted;
            // Keep maintenance serial, including its cancellation-sensitive migration
            // budget. Independent commands can publish and wake as soon as they attach.
            let mut batch = vec![(promoted, candidate)];
            if requested && self.config.access_transport_migration.is_none() {
                while batch.len() < usize::from(SLICE_PAGE_SIZE) {
                    let Some((moved, (_, next))) = candidates.next_if(|(_, (due, _))| *due) else {
                        break;
                    };
                    batch.push((moved, next));
                }
            }
            sweep.candidates += batch.len() as u64;
            if batch.len() == 1 {
                let (_, candidate) = batch.pop().unwrap();
                let agent_id = candidate.agent_id.clone();
                let defer = self.foreign_deadline(&mut owners, &agent_id);
                let result = Box::pin(self.reconcile_candidate_with_ownership(
                    candidate,
                    &mut sweep.counts,
                    defer,
                    connection_scope,
                ))
                .await;
                sweep.settle(&agent_id, promoted, budget.is_some(), result)?;
            } else {
                let pending = batch.into_iter().map(|(moved, candidate)| {
                    let agent_id = candidate.agent_id.clone();
                    let defer = self.foreign_deadline(&mut owners, &agent_id);
                    async move {
                        let mut counts = ReconcileCounts::default();
                        let result = Box::pin(self.reconcile_candidate_with_ownership(
                            candidate,
                            &mut counts,
                            defer,
                            connection_scope,
                        ))
                        .await;
                        (agent_id, moved, counts, result)
                    }
                });
                // Consume results in store order. A cancelled batch leaves its
                // cursor unchanged and reuses any already-published receivers.
                for (id, moved, counts, result) in futures_util::future::join_all(pending).await {
                    sweep.counts.merge(counts);
                    sweep.settle(&id, moved, budget.is_some(), result)?;
                }
            }
            let remaining = candidates.len();
            let timing = if remaining != 0 {
                budget.map(|budget| (started.elapsed().as_nanos(), budget.as_nanos()))
            } else {
                None
            };
            if connection_slice_should_yield(remaining, timing) {
                return Ok(false);
            }
        }
        sweep.cursor = page.next.map(|cursor| cursor.after.to_string());
        Ok(sweep.cursor.is_none())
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
        !self.dependencies.registry.target_is_attached(target)
            && ((self.config.skip_ineligible_reconciliation && !candidate.recovery_eligible)
                || self.defer_idle_ready(candidate))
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
        let placement = AgentPlacementTarget {
            agent_id: candidate.agent_id.clone(),
            sandbox_id: candidate.sandbox_id.clone(),
        };
        let authority = coordinator
            .acquire_target(&placement)
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        let Some(authority) = authority else {
            return Ok(());
        };
        let observed = ConnectionSweepOwner {
            placement: authority.placement_target().map(|target| (
                target.agent_id.as_str(), target.sandbox_id.as_str(),
            )),
            member: authority.token.instance_id.as_str(),
            protocol: authority.token.protocol,
        };
        let expected = (
            placement.agent_id.as_str(),
            placement.sandbox_id.as_str(),
            scope.member_instance_id,
            scope.protocol,
        );
        if !connection_sweep_owner_matches(observed, expected) {
            return Err(SandboxStoreError::Conflict);
        }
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
                    if origin.is_none() && !connection.input.managed_context_may_be_ready().await
                    {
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
        if !candidate.recovery_eligible || self.defer_idle_ready(&candidate) {
            counts.recovery_deferred += 1;
            return Ok(());
        }
        if let Some(recovery) = self.capacity_restart.get() {
            match recovery.route(&candidate.agent_id).await {
                Ok(ReconnectAction::Ordinary { expected_revision })
                    if expected_revision == candidate.revision => {}
                Ok(ReconnectAction::Recovered) => {
                    counts.scheduled += 1;
                    return Ok(());
                }
                Ok(ReconnectAction::Ordinary { .. } | ReconnectAction::Deferred) => {
                    counts.recovery_deferred += 1;
                    return Ok(());
                }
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

#[derive(Default)]
struct ReconcileCounts {
    ownership_attempted: u64,
    ownership_skipped: u64,
    foreign_ownership_deferred: u64,
    earliest_foreign_deadline: Option<Instant>,
    scheduled: usize,
    context_runtime_deferred: u64,
    recovery_deferred: u64,
    context_current: u64,
    context_deferred: u64,
    context_checks: u64,
    context_throttled: u64,
    transport_attempts: u64,
}

impl ReconcileCounts {
    fn merge(&mut self, other: Self) {
        self.ownership_attempted += other.ownership_attempted;
        self.ownership_skipped += other.ownership_skipped;
        self.foreign_ownership_deferred += other.foreign_ownership_deferred;
        if let Some(deadline) = other.earliest_foreign_deadline {
            self.earliest_foreign_deadline = Some(
                self.earliest_foreign_deadline
                    .map_or(deadline, |known| known.min(deadline)),
            );
        }
        self.scheduled += other.scheduled;
        self.context_runtime_deferred += other.context_runtime_deferred;
        self.recovery_deferred += other.recovery_deferred;
        self.context_current += other.context_current;
        self.context_deferred += other.context_deferred;
        self.context_checks += other.context_checks;
        self.context_throttled += other.context_throttled;
        self.transport_attempts += other.transport_attempts;
    }
}
