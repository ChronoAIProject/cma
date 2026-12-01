//! Bounded worker claim, ownership and continuation orchestration.

use futures_util::FutureExt as _;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, ScopedCandidate, ScopedCursor, WorkScope,
};
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
use layer2_core::sandbox::AgentStatus;

#[cfg(test)]
use super::super::lifecycle_failure::Phase;
use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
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

#[derive(Clone, Copy)]
enum DiscoveryLane {
    Control,
    Startup,
    Skill,
}

const DISCOVERY_LANES: [DiscoveryLane; 3] = [
    DiscoveryLane::Control,
    DiscoveryLane::Startup,
    DiscoveryLane::Skill,
];

#[derive(Default)]
pub(super) struct StartupDiscovery {
    placement: Option<(String, u32, u64)>,
    after: Option<ScopedCursor<(String, AgentId)>>,
    next_lane: usize,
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
                    || self
                        .after
                        .as_ref()
                        .is_some_and(|after| next.after <= after.after)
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
        // Rotate the first lane so single-slot polls also service every kind
        // of work. A larger page reserves one slot for each unvisited lane.
        let mut lanes = DISCOVERY_LANES;
        lanes.rotate_left(discovery.next_lane);
        discovery.next_lane = (discovery.next_lane + 1) % lanes.len();
        let mut due = Vec::with_capacity(usize::from(limit));
        let mut seen = std::collections::BTreeSet::new();
        for (index, lane) in lanes.into_iter().enumerate() {
            let remaining = usize::from(limit) - due.len();
            if remaining == 0 {
                break;
            }
            let reserved = lanes.len() - index - 1;
            let allowance = u16::try_from(remaining.saturating_sub(reserved).max(1))
                .map_err(|_| SandboxStoreError::InvalidPage)?;
            let candidates = match lane {
                DiscoveryLane::Control => {
                    operations
                        .effects
                        .controls
                        .due_control_in(scope, now, allowance, &holds)
                        .await?
                }
                DiscoveryLane::Startup => {
                    discovery
                        .page(self, scope, now, allowance, startup_filter)
                        .await?
                }
                DiscoveryLane::Skill => {
                    self.dependencies
                        .store
                        .due_skills_in(scope, now, allowance, &holds)
                        .await?
                }
            };
            if candidates.len() > usize::from(allowance)
                || candidates.iter().any(|candidate| !scope.accepts(candidate))
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Invalid scoped Agent work page",
                ));
            }
            due.extend(
                candidates
                    .into_iter()
                    .filter(|candidate| seen.insert(candidate.id.clone())),
            );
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
        let inspection = self
            .dependencies
            .store
            .agent_inspection_parking_enabled()
            .then(|| Arc::new(OnceLock::new()));
        let result = authority
            .run(
                super::inspection_park::ATTEMPT.scope(inspection.clone(), async {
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
                    let Some(claim) = claim else {
                        if let Some(revision) = attempt.workspace_wait_revision() {
                            return Ok(
                                if self
                                    .workspace_wait_retry_superseded(&candidate.id, revision)
                                    .await
                                {
                                    ScheduleOutcome::WorkspaceWaitRetrySuperseded
                                } else {
                                    ScheduleOutcome::Idle
                                },
                            );
                        }
                        return self
                            .run_pending_skill_in(
                                &scope,
                                candidate,
                                now,
                                attempt,
                                &scope_is_current,
                            )
                            .await;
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
                }),
            )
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
        result.map_err(|error| attempt.ownership(Origin::AuthorityScope, error))?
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
        let observed = tokio::time::timeout(
            Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
            self.dependencies.store.get_agent(id),
        )
        .await;
        matches!(observed, Ok(Ok(agent)) if agent.as_ref().is_none_or(|agent| agent.revision > revision))
    }
}

pub(super) fn scoped_store_unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("scoped Agent store is unavailable".into())
}
