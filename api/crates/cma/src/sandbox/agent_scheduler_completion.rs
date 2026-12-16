//! Retire local task state before recording an advisory rediscovery hint.
use super::*;
use tokio::task::JoinError;

#[async_trait::async_trait]
pub(super) trait AgentScheduleWork: Send + Sync {
    fn next_startup_probe(&self) -> Option<Instant> {
        None
    }
    fn take_foreign_reconcile_wake(&self) -> Option<Instant> {
        None
    }
    async fn due(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<(Vec<Candidate>, bool), SandboxStoreError>;
    async fn workspace_wait_retry_superseded(&self, _id: &AgentId, _revision: u64) -> bool {
        false
    }
    async fn reconcile(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError>;
    async fn reconcile_slice(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError>;
    async fn run_one(
        &self,
        candidate: &Candidate,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        routing: &DispatchRouting,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure>;
}

#[async_trait::async_trait]
impl AgentScheduleWork for AgentWorker {
    fn next_startup_probe(&self) -> Option<Instant> {
        AgentWorker::next_startup_probe(self)
    }

    fn take_foreign_reconcile_wake(&self) -> Option<Instant> {
        AgentWorker::take_foreign_reconcile_wake(self)
    }

    async fn due(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<(Vec<Candidate>, bool), SandboxStoreError> {
        let result = layer2_core::diagnostic_context::DiagnosticContext::background("scheduler")
            .scope(self.due_page_in(now, limit, scope))
            .await;
        let outcome = match &result {
            Ok((rows, _)) => {
                metrics::counter!("cma_worker_discovery_rows_total", "worker" => "agent")
                    .increment(rows.len() as u64);
                "ok"
            }
            Err(_) => "error",
        };
        metrics::counter!("cma_worker_discovery_total", "worker" => "agent", "outcome" => outcome)
            .increment(1);
        result
    }

    async fn workspace_wait_retry_superseded(&self, id: &AgentId, revision: u64) -> bool {
        AgentWorker::workspace_wait_retry_superseded(self, id, revision).await
    }

    async fn reconcile(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        self.reconcile_connections_in(now, scope).await
    }

    async fn reconcile_slice(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        self.reconcile_connection_slice_in(now, sweep, scope).await
    }

    async fn run_one(
        &self,
        candidate: &Candidate,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        routing: &DispatchRouting,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        layer2_core::diagnostic_context::DiagnosticContext::background("agent_worker")
            .scope(self.run_scheduled_outcome_in(candidate, now, attempt, routing))
            .await
    }
}

impl ScheduledWork {
    pub(super) fn refresh_placement(
        &mut self,
    ) -> Option<Arc<crate::agent_manager::shard_router::ShardView>> {
        let view = self.routing.snapshot(Instant::now());
        let revision = view.as_ref().map(|view| view.placement_revision());
        if revision != self.placement_revision {
            self.placement_revision = revision;
            self.queued.clear();
            self.claim_retries.clear();
            self.queued_discovery_id = None;
            self.foreign_reconcile_wake = None;
            if let Some(sweep) = self.reconciliation_sweep.as_mut() {
                *sweep = Arc::new(AsyncMutex::default());
            }
            self.reconciliation_pending = revision.is_some();
            self.reconcile_wake_while_busy = false;
            if self.reconciliation_pending {
                self.reconciliation.wake_idle();
            }
        }
        view
    }

    pub(super) fn wake_reconciliation(&mut self) {
        self.reconciliation.wake_idle();
        if self.reconciling {
            self.reconcile_wake_while_busy = true;
        } else {
            self.reconcile();
        }
    }

    pub(super) fn completed(
        &mut self,
        result: Result<(Id, TaskResult), JoinError>,
        admitted: Option<&Notify>,
    ) {
        let view = self.refresh_placement();
        let scope = view.as_ref().and_then(|view| view.work_scope());
        let task_id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        let metadata = self.kinds.remove(&task_id);
        let phase = metadata
            .as_ref()
            .map_or("execution", |task| task.attempt.phase());
        let outcome = match &result {
            Ok((_, Ok(_))) => "ok",
            Ok((_, Err(_))) => "error",
            Err(_) => "terminated",
        };
        crate::telemetry::worker::completed("agents", phase, outcome);
        if let Some(task) = &metadata {
            match &task.kind {
                TaskKind::Due(_) => self.polling = false,
                TaskKind::Reconcile(_) => self.reconciling = false,
                TaskKind::ClaimRetryReap(_) => self.claim_retries.reaping = false,
                TaskKind::Agent(candidate) => {
                    let id = &candidate.id;
                    self.in_flight.remove(id);
                    let offered_while_busy = self.due_while_in_flight.remove(id);
                    if admitted.is_some()
                        && scope.as_ref().is_some_and(|scope| scope.accepts(candidate))
                    {
                        if let Ok((_, Err(error))) = &result {
                            if let Some(revision) = error.workspace_wait_retry_revision {
                                self.claim_retries
                                    .submit(candidate, revision, task.attempt.id());
                            }
                        }
                    }
                    let (slot_result, wake, hint_id) = match &result {
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::RediscoverDueWait)))) => {
                            self.claim_retries.finish(id);
                            let (wake, hint_id) = self.submit_rediscovery(&task.attempt, admitted);
                            ("rediscover_due_wait", wake, hint_id)
                        }
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::Completed)))) => {
                            self.claim_retries.finish(id);
                            if offered_while_busy {
                                // A page offered this Agent while its operation held
                                // the slot and spent that wake. The operation is done,
                                // so ask for the page again. An attempt that did no
                                // work asks for nothing: it cannot have made work due.
                                let (wake, hint_id) =
                                    self.submit_rediscovery(&task.attempt, admitted);
                                ("completed", wake, hint_id)
                            } else {
                                ("completed", "none", None)
                            }
                        }
                        Ok((
                            _,
                            Ok(TaskOutput::Agent(ScheduleOutcome::WorkspaceWaitRetrySuperseded)),
                        )) => {
                            self.claim_retries.finish(id);
                            ("workspace_wait_retry_superseded", "none", None)
                        }
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::Idle)))) => {
                            ("idle", "none", None)
                        }
                        _ => (outcome, "none", None),
                    };
                    diagnostics::slot_released(&task.attempt, slot_result, wake, hint_id);
                }
            }
        }
        match result {
            Ok((_, Ok(TaskOutput::ReapedClaimRetries(superseded)))) => {
                if metadata.as_ref().is_some_and(|task| {
                    matches!(task.kind, TaskKind::ClaimRetryReap(revision) if Some(revision) == self.placement_revision)
                }) {
                    self.claim_retries.finish_reap(superseded);
                }
            }
            Ok((_, Ok(TaskOutput::Reconciled(complete)))) => {
                if metadata.as_ref().is_some_and(|task| {
                    matches!(task.kind, TaskKind::Reconcile(revision) if Some(revision) == self.placement_revision)
                }) {
                    self.reconciliation_pending = !complete;
                    if std::mem::take(&mut self.reconcile_wake_while_busy) {
                        self.reconciliation.wake_idle();
                        self.reconciliation_pending = true;
                    }
                    self.foreign_reconcile_wake = complete
                        .then(|| self.worker.take_foreign_reconcile_wake())
                        .flatten();
                } else {
                    let _ = self.worker.take_foreign_reconcile_wake();
                    if self.reconciliation_pending {
                        self.reconciliation.wake_idle();
                    }
                }
            }
            Ok((_, Ok(TaskOutput::Due(candidates, more)))) => {
                let Some(scope) = scope else { return };
                if !metadata.as_ref().is_some_and(|task| matches!(task.kind, TaskKind::Due(revision) if revision == scope.placement_revision)) { return; }
                if let Some(wake) = admitted.filter(|_| more) {
                    wake.notify_one();
                }
                self.enqueued_at = Instant::now();
                self.queued_discovery_id = metadata.as_ref().map(|task| task.attempt.id());
                self.queued.clear();
                for candidate in candidates.into_iter().take(usize::from(MAX_PAGE_SIZE)) {
                    if !scope.accepts(&candidate) {
                        continue;
                    }
                    if self.in_flight.contains(&candidate.id) {
                        self.due_while_in_flight.insert(candidate.id);
                    } else {
                        self.queued.push_back(candidate);
                    }
                }
            }
            Ok((_, Ok(TaskOutput::Completed(completed)))) => {
                if metadata.as_ref().is_some_and(|task| {
                    matches!(task.kind, TaskKind::Reconcile(revision) if Some(revision) == self.placement_revision)
                }) {
                    if std::mem::take(&mut self.reconcile_wake_while_busy) {
                        self.reconciliation.wake_idle();
                        self.reconciliation_pending = true;
                    }
                    self.foreign_reconcile_wake = self.worker.take_foreign_reconcile_wake();
                } else {
                    let _ = self.worker.take_foreign_reconcile_wake();
                    if self.reconciliation_pending {
                        self.reconciliation.wake_idle();
                    }
                }
                if completed > 0 {
                    tracing::debug!(completed, "agent lifecycle work completed");
                }
            }
            Ok((_, Ok(_))) => {}
            Ok((_, Err(error))) => {
                if metadata
                    .as_ref()
                    .is_some_and(|task| matches!(task.kind, TaskKind::Reconcile(_)))
                {
                    let _ = self.worker.take_foreign_reconcile_wake();
                }
                diagnostics::failed(&error.observation);
                drop(error.into_compatibility());
            }
            Err(error) => {
                if metadata
                    .as_ref()
                    .is_some_and(|task| matches!(task.kind, TaskKind::Reconcile(_)))
                {
                    let _ = self.worker.take_foreign_reconcile_wake();
                }
                let fallback;
                let attempt = match &metadata {
                    Some(task) => &task.attempt,
                    None => {
                        fallback = LifecycleAttempt::new(Phase::Execution, None);
                        &fallback
                    }
                };
                diagnostics::failed(&attempt.terminated(error.is_panic()));
            }
        }
    }

    fn submit_rediscovery(
        &mut self,
        attempt: &LifecycleAttempt,
        admitted: Option<&Notify>,
    ) -> (&'static str, Option<Uuid>) {
        let Some(admitted) = admitted else {
            return ("shutdown", None);
        };
        // The first release labels the pending hint until a new discovery starts.
        let (outcome, hint_id) = match self.pending_rediscovery {
            Some(hint) => ("coalesced", hint.id),
            None => {
                let id = attempt.id();
                self.pending_rediscovery = Some(RediscoveryHint {
                    id,
                    submitted: Instant::now(),
                });
                ("submitted", id)
            }
        };
        admitted.notify_one();
        (outcome, Some(hint_id))
    }
}
