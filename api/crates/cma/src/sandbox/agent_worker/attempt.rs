//! Bounded worker claim, ownership and continuation orchestration.

use layer2_core::agent_ownership::{
    AgentPlacementTarget, ScopedCandidate, ScopedCursor, WorkScope,
};
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};

#[cfg(test)]
use super::super::lifecycle_failure::Phase;
use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
#[cfg(test)]
use super::attempt_timing::{elapsed_ms, still_due_workspace_wait, AttemptTiming, ScheduledTiming};
#[cfg(test)]
use super::startup_holds::{Admission, ProbePermit};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::sandbox) enum ScheduleOutcome {
    Idle,
    Completed,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "C3b publishes the scoped Workspace-wait claim result"
        )
    )]
    RediscoverDueWait,
    WorkspaceWaitRetrySuperseded,
}

#[derive(Default)]
pub(super) struct StartupDiscovery {
    placement: Option<(String, u32, u64)>,
    after: Option<ScopedCursor<(String, AgentId)>>,
    startup_first: bool,
}

impl StartupDiscovery {
    fn enter(&mut self, scope: &WorkScope<'_>) {
        if self
            .placement
            .as_ref()
            .is_some_and(|(member, protocol, revision)| {
                member == scope.member_instance_id
                    && *protocol == scope.protocol
                    && *revision == scope.placement_revision
            })
        {
            return;
        }
        *self = Self {
            placement: Some((
                scope.member_instance_id.into(),
                scope.protocol,
                scope.placement_revision,
            )),
            ..Self::default()
        };
    }

    async fn page(
        &mut self,
        worker: &AgentWorker,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let page = worker
            .dependencies
            .store
            .due_in(scope, now, self.after.as_ref(), limit, filter)
            .await?;
        if page.candidates.len() > usize::from(limit)
            || page
                .candidates
                .iter()
                .any(|candidate| !scope.accepts(candidate))
            || page.next.as_ref().is_some_and(|next| {
                !scope.accepts_cursor(next)
                    || self.after.as_ref().is_some_and(|after| next == after)
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Invalid scoped Agent startup page",
            ));
        }
        self.after = page.next;
        Ok(page.candidates)
    }
}

impl AgentWorker {
    pub(crate) async fn due_work_in(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        if limit == 0 || limit > layer2_core::sandbox::store::MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut discovery = self.startup_discovery.lock().await;
        if scope.buckets.is_empty() {
            *discovery = StartupDiscovery::default();
            return Ok(Vec::new());
        }
        discovery.enter(scope);
        let operations = self
            .scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?;
        let holds = match &self.config.ownership {
            Some(coordinator) => coordinator.background_cleanup_holds().await,
            None => Default::default(),
        };
        let startup_filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
        // A full control page must leave room for startup. Single-slot callers
        // alternate priority and can use the slot for the other lane if idle.
        let startup_first = limit == 1 && discovery.startup_first;
        let mut due = Vec::new();
        if startup_first {
            due = discovery.page(self, scope, now, 1, startup_filter).await?;
        }
        let control_limit = if limit > 1 {
            limit - 1
        } else {
            u16::from(due.is_empty())
        };
        if control_limit > 0 {
            let controls = operations
                .effects
                .controls
                .due_control_in(scope, now, control_limit, &holds)
                .await?;
            if controls.len() > usize::from(control_limit)
                || controls.iter().any(|candidate| !scope.accepts(candidate))
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Invalid scoped Agent control page",
                ));
            }
            due.extend(controls);
        }
        let remaining =
            limit - u16::try_from(due.len()).map_err(|_| SandboxStoreError::InvalidPage)?;
        if !startup_first && remaining > 0 {
            due.extend(
                discovery
                    .page(self, scope, now, remaining, startup_filter)
                    .await?,
            );
        }
        if limit == 1 {
            discovery.startup_first = !startup_first;
        }
        Ok(due)
    }

    pub(in crate::sandbox) async fn run_scheduled_outcome_in(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        routing: &DispatchRouting,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        let current = routing.snapshot(tokio::time::Instant::now());
        let Some(scope) = current
            .as_ref()
            .and_then(|view| view.work_scope())
            .filter(|scope| scope.accepts(candidate))
        else {
            return Ok(ScheduleOutcome::Idle);
        };
        let operations = self
            .scoped_operations
            .get()
            .ok_or_else(|| attempt.store(Origin::Claim, scoped_store_unavailable()))?;
        let ownership = self.config.ownership.as_ref().ok_or_else(|| {
            attempt.store(
                Origin::OwnershipAcquire,
                SandboxStoreError::Unavailable("Agent receiver ownership is unavailable".into()),
            )
        })?;
        let target = AgentPlacementTarget {
            agent_id: candidate.id.clone(),
            sandbox_id: candidate.sandbox_id.clone(),
        };
        let Some(authority) = ownership
            .acquire_target(&target)
            .await
            .map_err(|error| attempt.ownership(Origin::OwnershipAcquire, error))?
        else {
            return Ok(ScheduleOutcome::Idle);
        };
        if authority.placement_target() != Some(&target)
            || authority.token.agent_id != candidate.id
            || authority.token.instance_id != scope.member_instance_id
            || authority.token.protocol != scope.protocol
        {
            return Err(attempt.store(
                Origin::OwnershipAcquire,
                SandboxStoreError::InvalidTransaction(
                    "Agent receiver custody has different lineage",
                ),
            ));
        }
        let scope_is_current = || {
            authority.is_current()
                && routing
                    .snapshot(tokio::time::Instant::now())
                    .is_some_and(|view| {
                        view.work_scope().is_some_and(|scope| {
                            scope.member_instance_id == authority.token.instance_id
                                && scope.protocol == authority.token.protocol
                                && scope.accepts(candidate)
                        })
                    })
        };
        authority
            .run(async {
                if !scope_is_current() {
                    return Ok(ScheduleOutcome::Idle);
                }
                let store = self.dependencies.store.as_ref();
                let startup = store
                    .claim_in(&scope, candidate, now, attempt.workspace_wait_revision())
                    .await
                    .map_err(|error| attempt.claim(error))?;
                let claim = match startup {
                    Some(startup) => Some(
                        super::support::effects::AgentOperationClaim::from_startup(startup)
                            .map_err(|error| attempt.store(Origin::Claim, error))?,
                    ),
                    None if scope_is_current() => operations
                        .effects
                        .controls
                        .claim_control_in(&scope, candidate, now, attempt.workspace_wait_revision())
                        .await
                        .map_err(|error| attempt.store(Origin::Claim, error))?,
                    None => return Ok(ScheduleOutcome::Idle),
                };
                let Some(claim) = claim else {
                    if let Some(revision) = attempt.workspace_wait_revision() {
                        if self
                            .workspace_wait_retry_superseded(&candidate.id, revision)
                            .await
                        {
                            return Ok(ScheduleOutcome::WorkspaceWaitRetrySuperseded);
                        }
                    }
                    return Ok(ScheduleOutcome::Idle);
                };
                if !claim.matches_candidate(candidate, scope.member_instance_id)
                    || claim.context.owner_epoch != authority.token.epoch
                {
                    return Err(attempt.store(
                        Origin::Claim,
                        SandboxStoreError::InvalidTransaction(
                            "Agent claim returned different lineage",
                        ),
                    ));
                }
                if !scope_is_current() {
                    return Ok(ScheduleOutcome::Idle);
                }
                use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
                let outcome = claim
                    .execute(self, operations, &scope_is_current)
                    .await
                    .map_err(|error| {
                        let error = match error {
                            ExecError::Store(error) => error,
                            other => SandboxStoreError::Corrupt(other.to_string()),
                        };
                        attempt.store(Origin::Execute, error)
                    })?;
                Ok(match outcome {
                    Outcome::StaleFence | Outcome::Superseded => ScheduleOutcome::Idle,
                    _ => ScheduleOutcome::Completed,
                })
            })
            .await
            .map_err(|error| attempt.ownership(Origin::AuthorityScope, error))?
    }

    /// Keep the startup/cleanup execution state machine behind a boxed boundary
    /// so callers do not inherit its large stack frame during fixture startup.
    #[cfg(test)]
    pub fn run_one(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move {
            let attempt = LifecycleAttempt::new(Phase::Execution, Some(&id));
            self.run_one_observed(&id, now, &attempt)
                .await
                .map(|execution| execution.is_some())
                .map_err(LifecycleTaskFailure::into_compatibility)
        })
    }

    #[cfg(test)]
    pub(in crate::sandbox) fn run_one_diagnostic(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, LifecycleTaskFailure>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move {
            let attempt = LifecycleAttempt::new(Phase::Execution, Some(&id));
            self.run_one_observed(&id, now, &attempt)
                .await
                .map(|execution| execution.is_some())
        })
    }

    #[cfg(test)]
    async fn run_one_observed(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
    ) -> Result<Option<WorkExecution>, LifecycleTaskFailure> {
        let mut timing = AttemptTiming::new();
        let result = self.run_one_timed(id, now, attempt, &mut timing).await;
        timing.emit(attempt, result.is_ok());
        result
    }

    #[cfg(test)]
    async fn run_one_timed(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        timing: &mut AttemptTiming,
    ) -> Result<Option<WorkExecution>, LifecycleTaskFailure> {
        let started = tokio::time::Instant::now();
        let admission = self.startup_admission(id, None, true).await;
        timing.startup_admission_ms = elapsed_ms(started);
        let startup_probe = match admission {
            Admission::Proceed => None,
            Admission::Probe(permit) => Some(permit),
            Admission::Hold => {
                timing.outcome = "startup_hold";
                return Ok(None);
            }
        };
        if let Some(coordinator) = &self.config.ownership {
            use super::super::ownership_retry_hint::{AdvisoryDecision, CapturedOwnershipProbe};
            if let Some(hints) = &self.config.ownership_retry_hints {
                let started = tokio::time::Instant::now();
                let decision = hints.preflight(id).await;
                timing.preflight_ms = Some(elapsed_ms(started));
                timing.preflight = Some(decision);
                if decision == AdvisoryDecision::Hold {
                    timing.outcome = "advisory_hold";
                    return Ok(None);
                }
            }
            let started = tokio::time::Instant::now();
            let inspection = self.dependencies.store.agent_inspection_parked(id).await;
            timing.inspection_ms = Some(elapsed_ms(started));
            timing.outcome = "inspection";
            if inspection.map_err(|error| attempt.store(Origin::Claim, error))? {
                timing.outcome = "inspection_hold";
                return Ok(None);
            }
            let started = tokio::time::Instant::now();
            let authority = self.acquire_pending_work(coordinator, id).await;
            timing.ownership_acquire_ms = Some(elapsed_ms(started));
            timing.outcome = match &authority {
                Err(layer2_core::agent_ownership::OwnershipError::Stale) => "owner_stale",
                _ => "ownership_acquire",
            };
            let Some(authority) =
                authority.map_err(|error| attempt.ownership(Origin::OwnershipAcquire, error))?
            else {
                timing.outcome = "owner_none";
                return Ok(None);
            };
            let captured: OnceLock<Arc<dyn CapturedOwnershipProbe>> = OnceLock::new();
            let evidence = self
                .config
                .ownership_retry_hints
                .as_ref()
                .and_then(|_| authority.observe_retry_evidence());
            let inspection = self
                .dependencies
                .store
                .agent_inspection_parking_enabled()
                .then(|| Arc::new(OnceLock::new()));
            let outcome = authority
                .run(inspection_park::ATTEMPT.scope(
                    inspection.clone(),
                    Box::pin(self.run_claimed(
                        id,
                        now,
                        attempt,
                        Some((&authority.token, &captured)),
                        startup_probe.as_ref(),
                        timing,
                    )),
                ))
                .await;
            let finishing = tokio::time::Instant::now();
            let result = async {
                if let Some(inspection) =
                    inspection.filter(|_| outcome.is_err() && authority.receiver_cancelled())
                {
                    if self
                        .park_failed_inspection(attempt, &authority.token, &inspection)
                        .await?
                    {
                        return Ok(None);
                    }
                }
                if let (Some(observed), Some(failure)) = (
                    captured.get(),
                    evidence.and_then(|evidence| evidence.first_failure()),
                ) {
                    let _ = observed.record(&failure).await;
                }
                let result =
                    outcome.map_err(|error| attempt.ownership(Origin::AuthorityScope, error))?;
                if result.is_ok() {
                    self.finish_ownership_attempt(id, coordinator, &authority, attempt)
                        .await?;
                }
                result
            }
            .await;
            timing.ownership_finish_ms = Some(elapsed_ms(finishing));
            return result;
        }
        Box::pin(self.run_claimed(id, now, attempt, None, startup_probe.as_ref(), timing)).await
    }

    #[cfg(test)]
    async fn run_claimed(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        observation: Option<(
            &layer2_core::agent_ownership::OwnershipToken,
            &OnceLock<Arc<dyn super::super::ownership_retry_hint::CapturedOwnershipProbe>>,
        )>,
        startup_probe: Option<&ProbePermit<'_>>,
        timing: &mut AttemptTiming,
    ) -> Result<Option<WorkExecution>, LifecycleTaskFailure> {
        if observation.is_some() {
            let started = tokio::time::Instant::now();
            let admission = self.startup_admission(id, startup_probe, false).await;
            timing.startup_admission_ms += elapsed_ms(started);
            if matches!(admission, Admission::Hold) {
                timing.outcome = "startup_hold";
                return Ok(None);
            }
        }
        let started = timing.start_claim();
        let store = &self.dependencies.store;
        let due_at = rfc3339_at(now);
        let lease_expires_at = rfc3339_at(now + self.config.lease_duration);
        let claimed = if let Some(revision) = attempt.workspace_wait_revision() {
            store
                .retry_workspace_wait_claim(
                    id,
                    &self.config.holder,
                    due_at,
                    lease_expires_at,
                    revision,
                )
                .await
        } else {
            store
                .claim_agent_work_observed(id, &self.config.holder, due_at, lease_expires_at)
                .await
        };
        timing.claim_ms = Some(elapsed_ms(started));
        timing.outcome = "claim";
        let Some(agent) = claimed.map_err(|error| attempt.claim(error))? else {
            timing.outcome = "unclaimed";
            return Ok(None);
        };
        if let (Some(hints), Some((owner, captured))) =
            (&self.config.ownership_retry_hints, observation)
        {
            if let Some(observed) = timing.capture(hints.capture(&agent, owner)).await {
                let _ = captured.set(observed);
            }
        }
        timing.step = Some(agent.work.step);
        let executing = tokio::time::Instant::now();
        let result = Box::pin(self.execute_observed(agent, now + started.elapsed())).await;
        timing.execution_ms = Some(elapsed_ms(executing));
        timing.outcome = match &result {
            Err(SandboxStoreError::Conflict) => "execution_conflict",
            Err(SandboxStoreError::Unavailable(_)) => "execution_unavailable",
            _ => "execute",
        };
        let execution = result.map_err(|error| attempt.store(Origin::Execute, error))?;
        timing.outcome = match execution {
            WorkExecution::Completed => "completed",
            WorkExecution::WorkspaceWait(outcome) => outcome.code(),
        };
        Ok(Some(execution))
    }

    /// Follow bounded, committed progress immediately, keeping each durable claim.
    #[cfg(test)]
    pub(crate) async fn run_scheduled(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(id));
        self.run_scheduled_observed(id, now, &attempt)
            .await
            .map_err(LifecycleTaskFailure::into_compatibility)
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn run_scheduled_observed(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
    ) -> Result<bool, LifecycleTaskFailure> {
        self.run_scheduled_outcome(id, now, attempt)
            .await
            .map(|outcome| {
                !matches!(
                    outcome,
                    ScheduleOutcome::Idle | ScheduleOutcome::WorkspaceWaitRetrySuperseded
                )
            })
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn run_scheduled_outcome(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        let mut timing = ScheduledTiming::new();
        // A queue may predate the latest receiver failure. A hold leaves durable
        // intent for the next periodic discovery without claiming it.
        let hold = self.defer_ownership_retry(id).await;
        timing.record_pacing(hold);
        let mut result = if hold {
            Ok(ScheduleOutcome::Idle)
        } else {
            self.run_unpaced(id, now, attempt, &mut timing).await
        };
        if matches!(result, Ok(ScheduleOutcome::Idle)) {
            if let Some(revision) = attempt.workspace_wait_revision() {
                if self.workspace_wait_retry_superseded(id, revision).await {
                    result = Ok(ScheduleOutcome::WorkspaceWaitRetrySuperseded);
                }
            }
        }
        timing.emit(attempt, result.as_ref().ok().copied());
        result
    }

    pub(in crate::sandbox) async fn workspace_wait_retry_superseded(
        &self,
        id: &AgentId,
        revision: u64,
    ) -> bool {
        let observed = tokio::time::timeout(
            Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
            self.dependencies.store.get_agent(id),
        )
        .await;
        matches!(observed, Ok(Ok(agent)) if agent.as_ref().is_none_or(|agent| agent.revision > revision))
    }

    #[cfg(test)]
    async fn run_unpaced(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        timing: &mut ScheduledTiming,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        let started = tokio::time::Instant::now();
        let Some(mut execution) = Box::pin(self.run_one_observed(id, now, attempt)).await? else {
            return Ok(ScheduleOutcome::Idle);
        };
        for index in 1..=6 {
            attempt.continuation(index);
            let read_started = tokio::time::Instant::now();
            let current = self.dependencies.store.get_agent(id).await;
            timing.record_continuation(attempt, read_started, &current);
            let Some(agent) =
                current.map_err(|error| attempt.store(Origin::ContinuationRead, error))?
            else {
                break;
            };
            let at = now + started.elapsed();
            let stamp = rfc3339_at(at);
            if let WorkExecution::WorkspaceWait(WorkspaceWaitOutcome::DeferredDue { next_fence }) =
                execution
            {
                if still_due_workspace_wait(&agent, next_fence, &stamp) {
                    return Ok(ScheduleOutcome::RediscoverDueWait);
                }
            }
            let startup = matches!(
                agent.work.step,
                AgentWorkStep::AddWorktree
                    | AgentWorkStep::MaterializeHome
                    | AgentWorkStep::OpenConversation
                    | AgentWorkStep::PublishReady
                    | AgentWorkStep::PublishConnection
                    | AgentWorkStep::DispatchFirstMessage
            );
            let cleanup = self.config.cleanup_continuation_enabled
                && agent.work.attempts == 0
                && matches!(
                    agent.work.step,
                    AgentWorkStep::FenceInteraction
                        | AgentWorkStep::CloseProcess
                        | AgentWorkStep::PublishStopped
                        | AgentWorkStep::EnsureProcessClosed
                        | AgentWorkStep::RemoveHome
                        | AgentWorkStep::RemoveWorktree
                        | AgentWorkStep::PublishDeleted
                );
            // A published retry is not progress, even when execution exceeded its
            // deadline. Reclaim only committed successful cleanup transitions.
            if !(startup || cleanup) || !agent.work.is_due(&stamp) {
                break;
            }
            let Some(next) = Box::pin(self.run_one_observed(id, at, attempt)).await? else {
                break;
            };
            execution = next;
        }
        Ok(ScheduleOutcome::Completed)
    }
}

pub(super) fn scoped_store_unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("scoped Agent store is unavailable".into())
}
