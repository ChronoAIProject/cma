//! Bounded worker claim, ownership and continuation orchestration.

use cma_sandbox_ops::agent_worker::ownership_pacing;
use futures_util::FutureExt as _;
use layer2_core::agent_ownership::{AgentPlacementTarget, ScopedCandidate, WorkScope};
use layer2_core::sandbox::AgentStatus;

#[cfg(test)]
use super::super::lifecycle_failure::Phase;
use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
use super::attempt_timing::{elapsed_ms, AttemptTiming, ScheduledTiming};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;

pub(super) use cma_sandbox_ops::agent_worker::startup_discovery::StartupDiscovery;
use cma_sandbox_ops::agent_worker::startup_discovery_rules::startup_discovery_limit;
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter, MAX_PAGE_SIZE};

pub(in crate::sandbox) use super::attempt_timing::ScheduleOutcome;

impl AgentWorker {
    #[cfg(test)]
    pub(crate) async fn due_work_in(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        self.due_page_in(now, limit, scope).await.map(|page| page.0)
    }

    // formal: blocked — Lock scoped discovery and bind the original coordinator and Store reads. | Tokio lock and Store futures | startup_discovery_limit and startup_discovery_lane | startup_discovery::keeps_scope_cursor_and_lane_order
    pub(in crate::sandbox) async fn due_page_in(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<(Vec<ScopedCandidate<AgentId>>, bool), SandboxStoreError> {
        if !startup_discovery_limit(limit, MAX_PAGE_SIZE) {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut discovery = self.startup_discovery.lock().await;
        if !discovery.enter(scope) {
            return Ok((Vec::new(), false));
        }
        let operations = self
            .scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?;
        let holds = match &self.config.ownership {
            Some(coordinator) => coordinator.background_cleanup_holds().await,
            None => Default::default(),
        };
        let cooldowns = self
            .acquisition_backoff
            .cooling(tokio::time::Instant::now());
        let startup_filter = AgentWorkDiscovery {
            receiver_holds: &holds,
            startup: StartupWorkFilter::All,
            acquisition_cooldowns: (!cooldowns.is_empty()).then_some(&cooldowns),
        };
        discovery
            .due_page_in(
                self.dependencies.store.as_ref(),
                scope,
                now,
                limit,
                startup_filter,
                &holds,
                async {
                    operations
                        .effects
                        .controls
                        .due_control_in(scope, now, limit, &Default::default())
                        .await
                },
                self.startup_hold_discovery(limit),
            )
            .await
    }

    pub(in crate::sandbox) async fn run_scheduled_outcome_in(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        routing: &DispatchRouting,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        let mut scheduled = ScheduledTiming::new();
        let mut timing = AttemptTiming::new();
        let result = Box::pin(self.run_scoped_attempt(
            candidate,
            now,
            attempt,
            routing,
            &mut scheduled,
            &mut timing,
        ))
        .await;
        timing.outcome = match &result {
            Ok(ScheduleOutcome::Idle) => "idle",
            Ok(ScheduleOutcome::Completed) => "completed",
            Ok(ScheduleOutcome::RediscoverDueWait) => "rediscover_due_wait",
            Ok(ScheduleOutcome::WorkspaceWaitRetrySuperseded) => "workspace_wait_retry_superseded",
            Err(_) => "error",
        };
        timing.emit(attempt, result.is_ok());
        scheduled.emit(attempt, result.as_ref().ok().copied());
        result
    }

    async fn run_scoped_attempt(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        routing: &DispatchRouting,
        scheduled: &mut ScheduledTiming,
        timing: &mut AttemptTiming,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        let current = routing.snapshot(tokio::time::Instant::now());
        let Some(scope) = current
            .as_ref()
            .and_then(|view| view.work_scope())
            .filter(|scope| scope.accepts(candidate))
        else {
            return Ok(ScheduleOutcome::Idle);
        };
        let hold = self.defer_ownership_retry(&candidate.id).await;
        scheduled.record_pacing(hold);
        if hold {
            return Ok(ScheduleOutcome::Idle);
        }
        let admitting = tokio::time::Instant::now();
        let startup_admission = self.startup_admission(&candidate.id, now).await;
        timing.startup_admission_ms = elapsed_ms(admitting);
        let _startup_probe = match startup_admission {
            super::startup_holds::Admission::Proceed => None,
            super::startup_holds::Admission::Probe(permit) => Some(permit),
            super::startup_holds::Admission::Hold => return Ok(ScheduleOutcome::Idle),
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
        // A parked inspection waits for its operator retry or bounded probe. A new
        // owner must not take custody of the refused receiver's work.
        if self
            .dependencies
            .store
            .agent_inspection_parked(&candidate.id)
            .await
            .map_err(|error| attempt.store(Origin::OwnershipAcquire, error))?
        {
            return Ok(ScheduleOutcome::Idle);
        }
        let acquiring = tokio::time::Instant::now();
        let acquired = self.acquire_pending_work(ownership, &target).await;
        timing.ownership_acquire_ms = Some(elapsed_ms(acquiring));
        let Some(authority) =
            acquired.map_err(|error| attempt.ownership(Origin::OwnershipAcquire, error))?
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
        let owns_shard = || {
            routing
                .snapshot(tokio::time::Instant::now())
                .is_some_and(|view| {
                    view.work_scope().is_some_and(|scope| {
                        scope.member_instance_id == authority.token.instance_id
                            && scope.protocol == authority.token.protocol
                            && candidate.shard_id
                                == layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str())
                            && scope.buckets.binary_search(&candidate.shard_id).is_ok()
                    })
                })
        };
        let scope_is_current = || authority.is_current() && owns_shard();
        let claimed_lease =
            std::sync::OnceLock::<layer2_core::sandbox::lifecycle::ActiveOpLease>::new();
        let inspection = self
            .dependencies
            .store
            .agent_inspection_parking_enabled()
            .then(|| Arc::new(OnceLock::new()));
        // Keep the claim and execution future out of the authority cancellation frame.
        let result = authority
            .run(super::inspection_park::ATTEMPT.scope(
                inspection.clone(),
                Box::pin(async {
                    if !scope_is_current() {
                        return Ok(ScheduleOutcome::Idle);
                    }
                    let store = self.dependencies.store.as_ref();
                    // Register before the read so a readiness commit during
                    // the claim can trigger one fresh fenced observation.
                    let mut readiness = self
                        .config
                        .parent_readiness
                        .as_ref()
                        .map(|notify| Box::pin(notify.notified()));
                    if let Some(hint) = readiness.as_mut() {
                        hint.as_mut().enable();
                    }
                    let claim_startup = || {
                        store.claim_in(&scope, candidate, now, attempt.workspace_wait_revision())
                    };
                    let claiming = timing.start_claim();
                    let mut startup = claim_startup()
                        .await
                        .map_err(|error| attempt.claim(error))?;
                    if startup.is_none()
                        && scope_is_current()
                        && readiness
                            .as_mut()
                            .is_some_and(|hint| hint.as_mut().now_or_never().is_some())
                    {
                        startup = claim_startup()
                            .await
                            .map_err(|error| attempt.claim(error))?;
                    }
                    let claim = match startup {
                        Some(startup) => Some(
                            super::support::effects::AgentOperationClaim::from_startup(startup)
                                .map_err(|error| attempt.store(Origin::Claim, error))?,
                        ),
                        None if scope_is_current() => operations
                            .effects
                            .controls
                            .claim_control_in(
                                &scope,
                                candidate,
                                now,
                                attempt.workspace_wait_revision(),
                            )
                            .await
                            .map_err(|error| attempt.store(Origin::Claim, error))?,
                        None => return Ok(ScheduleOutcome::Idle),
                    };
                    timing.claim_ms = Some(elapsed_ms(claiming));
                    let Some(claim) = claim else {
                        if let Some(revision) = attempt.workspace_wait_revision() {
                            attempt.continuation(1);
                            let reading = tokio::time::Instant::now();
                            let current =
                                self.workspace_wait_retry_observation(&candidate.id).await;
                            scheduled.record_continuation(attempt, reading, &current);
                            let current = current
                                .map_err(|error| attempt.store(Origin::ContinuationRead, error))?;
                            return Ok(if current.is_none_or(|agent| agent.revision > revision) {
                                ScheduleOutcome::WorkspaceWaitRetrySuperseded
                            } else {
                                ScheduleOutcome::Idle
                            });
                        }
                        return super::support::constructed(|| {
                            self.run_pending_skill_in(
                                &scope,
                                candidate,
                                now,
                                attempt,
                                &scope_is_current,
                            )
                        })
                        .await;
                    };
                    if !claim.matches_candidate(
                        candidate,
                        scope.member_instance_id,
                        authority.token.epoch,
                    ) {
                        return Err(attempt.store(
                            Origin::Claim,
                            SandboxStoreError::InvalidTransaction(
                                "Agent claim returned different lineage",
                            ),
                        ));
                    }
                    let _ = claimed_lease.set(claim.context.lease.clone());
                    if !scope_is_current() {
                        return Ok(ScheduleOutcome::Idle);
                    }
                    use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
                    timing.operation = Some(claim.context.lease.op_kind);
                    let executing = tokio::time::Instant::now();
                    let execute = || claim.execute(self, operations, &scope_is_current);
                    let outcome = super::support::constructed(execute).await;
                    timing.execution_ms = Some(elapsed_ms(executing));
                    let outcome = outcome.map_err(|error| {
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
                }),
            ))
            .await;
        if let Some(inspection) =
            inspection.filter(|_| result.is_err() && authority.receiver_cancelled())
        {
            if self
                .park_failed_inspection(attempt, &authority.token, &inspection)
                .await?
            {
                return Ok(ScheduleOutcome::Idle);
            }
        }
        let result = result.map_err(|error| attempt.ownership(Origin::AuthorityScope, error))??;
        if !owns_shard() {
            if let Some(lease) = claimed_lease.get() {
                if let Err(error) = self
                    .dependencies
                    .store
                    .release_displaced_agent_operation_lease(&candidate.id, lease)
                    .await
                {
                    tracing::warn!(
                        agent_id = %candidate.id,
                        op_id = %lease.op_id,
                        error = %error,
                        "Failed to release displaced Agent operation lease"
                    );
                }
            }
            if authority.is_current() {
                self.dependencies.registry.detach_owner(&authority.token);
                if let Err(error) = ownership.handoff_background(&authority).await {
                    tracing::warn!(
                        agent_id = %candidate.id,
                        epoch = authority.token.epoch,
                        error = %error,
                        "Failed to hand off displaced Agent receiver ownership"
                    );
                }
            }
            return Ok(result);
        }
        if result == ScheduleOutcome::Completed {
            let finishing = tokio::time::Instant::now();
            let finished = self
                .finish_ownership_attempt(&candidate.id, ownership, &authority, attempt)
                .await;
            timing.ownership_finish_ms = Some(elapsed_ms(finishing));
            finished?;
        }
        Ok(result)
    }

    async fn run_pending_skill_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        attempt: &LifecycleAttempt,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        if !scope_is_current() {
            return Ok(ScheduleOutcome::Idle);
        }
        let Some(agent) = self
            .dependencies
            .store
            .claim_skill_in(scope, candidate, now, self.config.lease_duration)
            .await
            .map_err(|error| attempt.store(Origin::Claim, error))?
        else {
            return Ok(ScheduleOutcome::Idle);
        };
        if agent.id != candidate.id
            || agent.sandbox_id != candidate.sandbox_id
            || agent.status != AgentStatus::Ready
            || agent.operation_lease().is_some()
            || agent
                .work
                .pending_skill()
                .and_then(|skill| skill.origin.as_ref())
                .is_none()
            || agent
                .work
                .lease
                .as_ref()
                .is_none_or(|lease| lease.holder != scope.member_instance_id || lease.fence == 0)
        {
            return Err(attempt.store(
                Origin::Claim,
                SandboxStoreError::InvalidTransaction(
                    "Agent skill claim returned different custody",
                ),
            ));
        }
        if !scope_is_current() {
            return Ok(ScheduleOutcome::Idle);
        }
        self.install_skill(agent, now)
            .await
            .map_err(|error| attempt.store(Origin::Execute, error))?;
        Ok(ScheduleOutcome::Completed)
    }

    #[cfg(test)]
    pub async fn run_one(&self, id: &AgentId, now: SystemTime) -> Result<bool, SandboxStoreError> {
        self.run_one_diagnostic(id, now)
            .await
            .map_err(LifecycleTaskFailure::into_compatibility)
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn run_one_diagnostic(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> Result<bool, LifecycleTaskFailure> {
        self.run_scheduled_observed(id, now, &LifecycleAttempt::new(Phase::Execution, Some(id)))
            .await
    }

    #[cfg(test)]
    pub(crate) async fn run_scheduled(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        self.run_one(id, now).await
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
        use crate::agent_manager::shard_router::ShardRouter;

        let owner =
            self.config.ownership.as_ref().ok_or_else(|| {
                attempt.store(Origin::OwnershipAcquire, scoped_store_unavailable())
            })?;
        let router = Arc::new(ShardRouter::new(owner.instance_id.clone()));
        let membership = owner.subscribe_membership().borrow().clone();
        router
            .replace_membership(&membership, tokio::time::Instant::now())
            .map_err(|error| attempt.ownership(Origin::OwnershipAcquire, error))?;
        let routing = DispatchRouting::new(owner.clone(), router);
        let Some(view) = routing.snapshot(tokio::time::Instant::now()) else {
            return Ok(ScheduleOutcome::Idle);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(ScheduleOutcome::Idle);
        };
        let Some(agent) = self
            .dependencies
            .store
            .get_agent(id)
            .await
            .map_err(|error| attempt.store(Origin::Claim, error))?
        else {
            return Ok(ScheduleOutcome::Idle);
        };
        let candidate = ScopedCandidate {
            id: agent.id,
            shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
            sandbox_id: agent.sandbox_id,
            placement_revision: scope.placement_revision,
        };
        self.run_scheduled_outcome_in(&candidate, now, attempt, &routing)
            .await
    }

    pub(in crate::sandbox) async fn workspace_wait_retry_superseded(
        &self,
        id: &AgentId,
        revision: u64,
    ) -> bool {
        matches!(self.workspace_wait_retry_observation(id).await, Ok(agent) if agent.as_ref().is_none_or(|agent| agent.revision > revision))
    }

    async fn workspace_wait_retry_observation(
        &self,
        id: &AgentId,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        tokio::time::timeout(
            Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
            self.dependencies.store.get_agent(id),
        )
        .await
        .map_err(|_| {
            SandboxStoreError::Unavailable("Workspace wait retry observation timed out".into())
        })?
    }
}

pub(super) fn scoped_store_unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("scoped Agent store is unavailable".into())
}

impl AgentWorker {
    // formal: blocked — Supply the original Agent observation, receiver detachment and foreground or background handoff. | Sandbox store and ownership coordinator futures | ownership_finish_plan | sandbox::agent_worker_tests::ownership_pacing_tests::failed_agent_handoff_records_cleanup_debt_without_replaying_terminal_work
    pub(in crate::sandbox) async fn finish_ownership_attempt(
        &self,
        id: &AgentId,
        coordinator: &layer2_core::agent_ownership::OwnershipCoordinator,
        authority: &Arc<layer2_core::agent_ownership::Authority>,
        attempt: &LifecycleAttempt,
    ) -> Result<(), LifecycleTaskFailure> {
        ownership_pacing::finish_ownership_attempt(
            self.dependencies.store.get_agent(id),
            || self.dependencies.registry.detach_owner(&authority.token),
            || {
                coordinator.handoff(
                    authority,
                    authority.revoke_transports_with_pauses(coordinator.pause_lookup()),
                )
            },
            || async { coordinator.handoff_background(authority).await.map(|_| ()) },
            attempt,
        )
        .await
    }

    // formal: blocked — Read the original coordinator and provide the lazy, bounded Agent observation. | Optional ownership coordinator, Store future and Tokio timeout | allows_background_ownership_delay | sandbox::agent_worker_tests::ownership_pacing_tests::real_stop_and_delete_intents_bypass_the_background_cooldown_without_losing_fences
    async fn defer_ownership_retry(&self, id: &AgentId) -> bool {
        let Some(coordinator) = &self.config.ownership else {
            return false;
        };
        ownership_pacing::defer_ownership_retry(coordinator.background_cleanup_deferred(id), || {
            self.dependencies.store.get_agent(id)
        })
        .await
    }
}
