//! Drive one scoped reconciliation page with its original cursor and time budget.

use std::time::Duration;

use layer2_core::{
    agent_ownership::{ForeignReconciliationOwners, WorkScope},
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
    AgentId,
};
use tokio::time::Instant;

use super::{
    page::{settle_connection_visit, AdmittedConnectionPage},
    visits,
};
use crate::agent_worker::{
    connection_batch_rules::{connection_visit_dispatch, ConnectionVisitDispatch},
    connection_sweep_rules::{
        connection_slice_should_yield, start_connection_slice, StalledAdmissions,
    },
    startup_discovery_rules::startup_discovery_scope,
};

#[async_trait::async_trait]
pub trait ConnectionVisitPort: Sync {
    fn requested(&self, candidate: &AgentConnectionRecoveryCandidate) -> bool;

    fn foreign_deadline(
        &self,
        owners: &mut ForeignReconciliationOwners,
        agent: &AgentId,
    ) -> Option<Instant>;

    async fn reconcile(
        &self,
        candidate: AgentConnectionRecoveryCandidate,
        counts: &mut ReconcileCounts,
        foreign_deadline: Option<Instant>,
    ) -> Result<(), SandboxStoreError>;
}

/// Per Scheduler progress. Durable reads and ownership are revalidated on each
/// admission. Restarting with no cursor safely begins at the first Agent.
#[derive(Default)]
pub struct ConnectionSweep {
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
    // formal: no decision — Read the two diagnostic counters for the existing scheduler tests.
    pub fn visited(&self) -> (u64, u64) {
        (self.pages, self.candidates)
    }

    // formal: core — Retain progress for the same member, protocol and revision. | agent_worker::startup_discovery_rules::startup_discovery_scope
    pub fn enter_scope(&mut self, scope: &WorkScope<'_>) {
        let active = (
            scope.member_instance_id,
            scope.protocol,
            scope.placement_revision,
        );
        let original = self
            .placement
            .as_ref()
            .map(|(member, protocol, revision)| (member.as_str(), *protocol, *revision));
        if !startup_discovery_scope(original, active) {
            *self = Self {
                placement: Some((active.0.to_owned(), active.1, active.2)),
                ..Self::default()
            };
        }
    }

    // formal: core — Rewind only the cursor and stall counter selected by the rule. The diagnostic count records each selected rewind. | agent_worker::connection_sweep_rules::start_connection_slice
    pub fn start_slice(&mut self) {
        let start = start_connection_slice(self.cursor.take(), self.stalled_admissions);
        self.cursor = start.cursor;
        self.stalled_admissions = start.stalls;
        if start.rewound {
            self.rewinds += 1;
        }
    }

    // formal: blocked — Apply the library Store disposition to the original cursor and reset its stall count on advancement. | SandboxStoreError, diagnostics and owned cursor | connection_visit_progress | retained_connection::connection_visit_settlement_preserves_the_original_store_error
    fn settle(
        &mut self,
        agent_id: &AgentId,
        promoted: bool,
        resumable: bool,
        result: Result<(), SandboxStoreError>,
    ) -> Result<(), SandboxStoreError> {
        let progress = settle_connection_visit(agent_id, promoted, resumable, result)?;
        self.resume_in_order = progress.resume_in_order;
        if let Some(cursor) = progress.cursor {
            self.cursor = Some(cursor.to_owned());
            self.stalled_admissions = StalledAdmissions::Initial;
        }
        Ok(())
    }

    // formal: blocked — Report the finished sweep and retain its original scheduled count and earliest foreign deadline. | Tokio elapsed clock and tracing | Preserve the exact scheduled count and earliest deadline | retained_connection::connection_sweep_retains_order_and_failed_cursor
    pub fn finish(&mut self) -> (usize, Option<Instant>) {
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
    // formal: blocked — Sample the original page deadline and retain the first sample for diagnostics. | Tokio Instant | Retain the first start sample until completion | retained_connection::connection_sweep_retains_order_and_failed_cursor
    pub fn begin_page(&mut self) -> Instant {
        let started = Instant::now();
        self.started.get_or_insert(started);
        started
    }

    // formal: no decision — Borrow the last admitted Agent's cursor.
    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    // formal: no decision — Count one Store page after it is admitted and before owner effects begin.
    pub fn record_page(&mut self) {
        self.pages += 1;
    }

    // formal: blocked — Preserve Store order before promotion, visit each admitted batch, and settle the original ordered results before the next clock sample. | coordinator, native iterator, async visits and Tokio elapsed clock | requested_prefix, visit_promoted, connection_visit_dispatch, connection_visit_progress, connection_slice_should_yield | retained_connection::connection_sweep_retains_order_and_failed_cursor
    pub async fn visit_page(
        &mut self,
        port: &impl ConnectionVisitPort,
        page: AdmittedConnectionPage,
        mut owners: ForeignReconciliationOwners,
        started: Instant,
        budget: Option<Duration>,
        migration: bool,
    ) -> Result<bool, SandboxStoreError> {
        // A claimed command has a short execution window. Visit its requested
        // live receiver before unrelated maintenance in this scoped page.
        let page = page.into_page();
        let candidates = page
            .candidates
            .into_iter()
            .map(|row| {
                let candidate = row.id;
                let requested = port.requested(&candidate);
                (requested, (requested, candidate))
            })
            .collect::<Vec<_>>();
        let mut resume = self.resume_in_order;
        let ordered: Vec<_> = visits::ordered(candidates, &mut resume)
            .map(|(promoted, (requested, candidate))| (requested, (promoted, candidate)))
            .collect();
        let mut candidates = ordered.into_iter();
        loop {
            match connection_visit_dispatch(candidates.as_slice(), migration) {
                ConnectionVisitDispatch::Empty => break,
                ConnectionVisitDispatch::Single => {
                    let (_, (promoted, candidate)) = candidates.next().expect("an admitted visit");
                    self.resume_in_order = promoted;
                    self.candidates += 1;
                    let agent_id = candidate.agent_id.clone();
                    let defer = port.foreign_deadline(&mut owners, &agent_id);
                    let result = port.reconcile(candidate, &mut self.counts, defer).await;
                    self.settle(&agent_id, promoted, budget.is_some(), result)?;
                }
                ConnectionVisitDispatch::Parallel(size) => {
                    let batch = candidates.by_ref().take(size).collect::<Vec<_>>();
                    self.resume_in_order = batch[0].1.0;
                    self.candidates += batch.len() as u64;
                    let pending = batch.into_iter().map(|(_, (moved, candidate))| {
                        let agent_id = candidate.agent_id.clone();
                        let defer = port.foreign_deadline(&mut owners, &agent_id);
                        async move {
                            let mut counts = ReconcileCounts::default();
                            let result = port.reconcile(candidate, &mut counts, defer).await;
                            (agent_id, moved, counts, result)
                        }
                    });
                    // A cancelled batch keeps the original cursor and any receivers
                    // already published. Settle its replies in the selected visit order.
                    for (id, moved, counts, result) in futures_util::future::join_all(pending).await {
                        self.counts.merge(counts);
                        self.settle(&id, moved, budget.is_some(), result)?;
                    }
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
        self.cursor = page.next.map(|cursor| cursor.after.to_string());
        Ok(self.cursor.is_none())
    }
}

#[derive(Default)]
pub struct ReconcileCounts {
    pub ownership_attempted: u64,
    pub ownership_skipped: u64,
    pub foreign_ownership_deferred: u64,
    pub earliest_foreign_deadline: Option<Instant>,
    pub scheduled: usize,
    pub context_runtime_deferred: u64,
    pub recovery_deferred: u64,
    pub context_current: u64,
    pub context_deferred: u64,
    pub context_checks: u64,
    pub context_throttled: u64,
    pub transport_attempts: u64,
}

impl ReconcileCounts {
    // formal: blocked — Accumulate the selected visits and retain the earliest observed foreign deadline. | Tokio Instant | Keep the earliest available foreign deadline | retained_connection::connection_sweep_merges_parallel_results_in_visit_order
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
