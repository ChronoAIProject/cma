//! Bounded worker claim, ownership and continuation orchestration.

use layer2_core::agent_ownership::{
    AgentPlacementTarget, ScopedCandidate, ScopedCursor, WorkScope,
};
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};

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
