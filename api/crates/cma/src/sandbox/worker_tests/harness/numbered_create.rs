use super::{fenced_mongo::allocation_proof, FixtureWorkspaceProfiles};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, OperationContext, OperationResource, Outcome, QuiescenceTarget,
    RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::native_create::ColdWorkspaceSeed;
use crate::sandbox::worker::{SandboxWorker, ScopedSandboxOperations};
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::profiles::WorkspaceLocation;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{
    InMemorySandboxStore, Sandbox, SandboxStoreError, TypedFailure, Workspace, WorkspaceOrigin,
    WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::{rfc3339_at, DeterministicKeyTree, SandboxId, WorkspaceId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[async_trait::async_trait]
pub(in crate::sandbox) trait NumberedFixtureOperation: Send + Sync {
    fn target(&self, parent: &Sandbox) -> Result<(u64, QuiescenceTarget), SandboxStoreError>;

    async fn execute(
        &self,
        worker: &SandboxWorker,
        store: &InMemorySandboxStore,
        claim: &OperationContext,
        now: SystemTime,
    ) -> Result<Outcome, SandboxStoreError>;
}

pub(super) struct NumberedCreateFixture {
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<FixtureWorkspaceProfiles>,
    effects: Mutex<Vec<(MajorOpKind, Arc<dyn NumberedFixtureOperation>)>>,
    rollback_causes: Mutex<HashMap<(SandboxId, String, u64), RollbackCause>>,
    cursors: Mutex<HashMap<String, ScopedCursor<(i64, SandboxId)>>>,
}

impl NumberedCreateFixture {
    pub(super) fn new(
        store: Arc<InMemorySandboxStore>,
        profiles: Arc<FixtureWorkspaceProfiles>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            profiles,
            effects: Mutex::default(),
            rollback_causes: Mutex::default(),
            cursors: Mutex::default(),
        })
    }

    pub(super) fn register(&self, kind: MajorOpKind, effect: Arc<dyn NumberedFixtureOperation>) {
        let mut effects = self.effects.lock().unwrap();
        assert!(kind != MajorOpKind::ProvisionSandbox);
        assert!(!effects.iter().any(|(registered, _)| *registered == kind));
        effects.push((kind, effect));
    }

    fn effect(&self, kind: MajorOpKind) -> Option<Arc<dyn NumberedFixtureOperation>> {
        self.effects
            .lock()
            .unwrap()
            .iter()
            .find(|(registered, _)| *registered == kind)
            .map(|(_, effect)| Arc::clone(effect))
    }

    fn supports(&self, kind: MajorOpKind) -> bool {
        kind == MajorOpKind::ProvisionSandbox || self.effect(kind).is_some()
    }

    fn pinned_workspaces(
        &self,
        ctx: &OperationContext,
        parent: &Sandbox,
        at: &str,
        now_ms: i64,
    ) -> Result<Vec<Workspace>, SandboxStoreError> {
        (1..parent.profile.content.workspace_profiles.len())
            .map(|index| {
                let profile = self
                    .profiles
                    .get(parent, index)
                    .ok_or(SandboxStoreError::Conflict)?;
                let source = match &profile.content.location {
                    WorkspaceLocation::Directory { .. } => WorkspaceSource::Empty,
                    WorkspaceLocation::GitRepository { url, reference } => {
                        WorkspaceSource::GitRepository {
                            url: url.clone(),
                            reference: reference.clone(),
                        }
                    }
                    WorkspaceLocation::RepositorySnapshot { url, reference, .. } => {
                        WorkspaceSource::RepositorySnapshot {
                            url: url.clone(),
                            reference: reference.clone(),
                            source_commit: None,
                        }
                    }
                    WorkspaceLocation::PublicRepositorySnapshot { .. } => {
                        return Err(SandboxStoreError::InvalidTransaction(
                            "public repository requires the default Workspace",
                        ))
                    }
                };
                let name = profile
                    .content
                    .workspace_name()
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                let key = ctx
                    .keys()
                    .supervisor_operation_key(&format!("profile-workspace-{index}"));
                let id = WorkspaceId(format!("wks_{key}"));
                let mut lease = ActiveOpLease::successor(
                    None,
                    format!("workspace:{id}:create"),
                    MajorOpKind::CreateWorkspace,
                    "workspace-admission".into(),
                    now_ms,
                )
                .ok_or(SandboxStoreError::Conflict)?;
                lease.lease_until_ms = now_ms;
                let mut work = WorkspaceWorkState::new(at.to_owned());
                work.execution = parent.work.execution;
                let mut workspace = Workspace {
                    id,
                    sandbox_id: parent.id.clone(),
                    owner: parent.owner.clone(),
                    origin: WorkspaceOrigin::SandboxProfile {
                        index: u16::try_from(index).map_err(|_| SandboxStoreError::Conflict)?,
                    },
                    profile,
                    path: format!("/home/cma/{name}"),
                    name,
                    source,
                    resolved_commit: None,
                    status: WorkspaceStatus::Preparing,
                    work,
                    next_worktree_number: 1,
                    created_at: at.to_owned(),
                    ready_at: None,
                    failed: None,
                    removed_at: None,
                    revision: 1,
                };
                workspace.hydrate_operation_lease(Some(lease));
                Ok(workspace)
            })
            .collect()
    }
}

#[async_trait::async_trait]
impl ScopedSandboxOperations for NumberedCreateFixture {
    fn use_fixture_worker_member(&self) -> bool {
        true
    }

    async fn next_due_page(
        &self,
        routing: &DispatchRouting,
        revision: u64,
        now_ms: i64,
    ) -> Result<Option<DuePage<SandboxId, (i64, SandboxId)>>, SandboxStoreError> {
        let Some(view) = routing.snapshot(tokio::time::Instant::now()) else {
            return Ok(None);
        };
        let Some(scope) = view
            .work_scope()
            .filter(|scope| scope.placement_revision == revision)
        else {
            return Ok(None);
        };
        let mut cursors = self.cursors.lock().unwrap();
        let after = cursors
            .get(scope.member_instance_id)
            .filter(|cursor| scope.accepts_cursor(cursor));
        let page =
            self.store
                .due_numbered_sandbox_operations(&scope, now_ms, after, 50, |kind| {
                    self.supports(kind)
                })?;
        if let Some(next) = &page.next {
            cursors.insert(
                scope.member_instance_id.into(),
                ScopedCursor {
                    placement_revision: next.placement_revision,
                    after: next.after.clone(),
                },
            );
        } else {
            cursors.remove(scope.member_instance_id);
        }
        Ok(Some(page))
    }

    async fn claim_in(
        &self,
        _: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        now: SystemTime,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if candidate.id != candidate.sandbox_id || !scope.accepts(candidate) {
            return Ok(None);
        }
        let Some(parent) = self.store.claim_numbered_sandbox_operation_for(
            &candidate.id,
            scope.member_instance_id,
            milliseconds(now)?,
            |kind| self.supports(kind),
        )?
        else {
            return Ok(None);
        };
        let Some(lease) = parent.in_flight_operation().cloned() else {
            return Ok(None);
        };
        let (runtime_generation, quiescence_target) =
            if let Some(effect) = self.effect(lease.op_kind) {
                effect.target(&parent)?
            } else {
                (
                    parent.lifecycle.runtime_generation_high_water.max(1),
                    QuiescenceTarget::Allocation {
                        allocation_id: DeterministicKeyTree::runtime_allocation_name(
                            parent.id.as_str(),
                        ),
                        claim: None,
                        controller: None,
                    },
                )
            };
        Ok(Some(OperationContext {
            sandbox_id: parent.id.clone(),
            resource: OperationResource::Sandbox,
            owner_epoch: lease.op_fence,
            attempt: parent.work.attempts,
            runtime_generation,
            quiescence_target,
            lease,
        }))
    }

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &OperationContext,
        now: SystemTime,
    ) -> Result<Outcome, SandboxStoreError> {
        if claim.lease.op_kind != MajorOpKind::ProvisionSandbox {
            let effect = self
                .effect(claim.lease.op_kind)
                .ok_or(SandboxStoreError::Conflict)?;
            return effect.execute(worker, &self.store, claim, now).await;
        }
        let admitted_now = milliseconds(now)?;
        let started = tokio::time::Instant::now();
        let clock = || {
            admitted_now
                .saturating_add(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
        };
        let Some(parent) = self.store.get_sandbox(&claim.sandbox_id).await? else {
            return Ok(Outcome::Superseded);
        };
        let profile = self
            .profiles
            .get(&parent, 0)
            .ok_or(SandboxStoreError::Conflict)?;
        let key = claim.keys().supervisor_operation_key("default-workspace");
        let workspace = ColdWorkspaceSeed {
            id: WorkspaceId(format!("wks_{key}")),
            profile,
        };
        let persistence = FixtureTimeout {
            fixture: self,
            clock: &clock,
        };
        let timeout = FencedTimeoutGuard::new(&persistence, &clock);
        timeout
            .run(
                claim,
                worker.execute_fixture_cold_create(&self.store, claim, workspace, now),
                async |rollback| {
                    let (compute, home) = self.store.numbered_cold_dispatch_for_rollback(
                        &rollback.sandbox_id,
                        &rollback.lease,
                        clock(),
                    )?;
                    if compute || home.is_some() {
                        return Ok(None);
                    }
                    let Some(parent) = self.store.get_sandbox(&rollback.sandbox_id).await? else {
                        return Ok(None);
                    };
                    if parent.runtime.is_some() || parent.lifecycle.home.is_some() {
                        return Ok(None);
                    }
                    Ok(allocation_proof(rollback, 0))
                },
                async |receipt| {
                    let at = rfc3339_at(now + started.elapsed());
                    let parent = receipt.active_parent(claim, &at)?;
                    let workspace = receipt.ready_workspace(&at)?;
                    let now_ms = clock();
                    let mut workspaces = vec![workspace];
                    workspaces.extend(self.pinned_workspaces(claim, &parent, &at, now_ms)?);
                    match self.store.publish_numbered_sandbox_success(
                        &receipt.parent,
                        parent,
                        workspaces,
                        now_ms,
                    ) {
                        Ok(()) => Ok(Confirmed::Applied(())),
                        Err(SandboxStoreError::Conflict) => persistence.refused(claim).await,
                        Err(error) => Err(error),
                    }
                },
                async |proof, cause| {
                    let mut rollback = claim.clone();
                    rollback.lease.phase =
                        layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback;
                    if !proof.matches(&rollback) {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let failure = TypedFailure {
                        class: match cause {
                            RollbackCause::Deadline => "sandbox_create_deadline",
                            RollbackCause::EffectRefused => "sandbox_create_refused",
                        }
                        .into(),
                        detail: "Sandbox creation did not complete".into(),
                    };
                    let applied = self.store.publish_undispatched_numbered_create_failure(
                        &rollback.sandbox_id,
                        &rollback.lease,
                        clock(),
                        rfc3339_at(now + started.elapsed()),
                        failure,
                    )?;
                    if applied {
                        Ok(Confirmed::Applied(()))
                    } else {
                        persistence.refused(&rollback).await
                    }
                },
            )
            .await
            .map_err(|error| match error {
                crate::sandbox::worker::fenced_timeout::ExecError::Store(error) => error,
                other => SandboxStoreError::Corrupt(other.to_string()),
            })
    }
}

struct FixtureTimeout<'a> {
    fixture: &'a NumberedCreateFixture,
    clock: &'a (dyn Fn() -> i64 + Send + Sync),
}

impl FixtureTimeout<'_> {
    async fn refused<T>(&self, ctx: &OperationContext) -> Result<Confirmed<T>, SandboxStoreError> {
        let current = self.fixture.store.get_sandbox(&ctx.sandbox_id).await?;
        Ok(
            if current
                .as_ref()
                .and_then(|sandbox| sandbox.operation_lease())
                .is_some_and(|lease| lease.op_fence > ctx.lease.op_fence)
            {
                Confirmed::StaleFence
            } else {
                Confirmed::Superseded
            },
        )
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for FixtureTimeout<'_> {
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let key = (
            ctx.sandbox_id.clone(),
            ctx.lease.op_id.clone(),
            ctx.lease.originating_fence(),
        );
        let result = {
            let mut causes = self.fixture.rollback_causes.lock().unwrap();
            match cause {
                Some(cause)
                    if self.fixture.store.mark_numbered_sandbox_rollback(
                        &ctx.sandbox_id,
                        &ctx.lease,
                        ctx.attempt,
                        (self.clock)(),
                    )? =>
                {
                    Some(Confirmed::Applied(*causes.entry(key).or_insert(cause)))
                }
                None if self
                    .fixture
                    .store
                    .numbered_cold_dispatch_for_rollback(
                        &ctx.sandbox_id,
                        &ctx.lease,
                        (self.clock)(),
                    )
                    .is_ok() =>
                {
                    causes.get(&key).copied().map(Confirmed::Replayed)
                }
                _ => None,
            }
        };
        match result {
            Some(result) => Ok(result),
            None => self.refused(ctx).await,
        }
    }

    async fn schedule_retry(
        &self,
        ctx: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if self.fixture.store.schedule_numbered_sandbox_retry(
            &ctx.sandbox_id,
            &ctx.lease,
            ctx.attempt,
            (self.clock)(),
            ready_at_ms,
        )? {
            Ok(Confirmed::Applied(()))
        } else {
            self.refused(ctx).await
        }
    }
}

fn milliseconds(now: SystemTime) -> Result<i64, SandboxStoreError> {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .ok_or_else(invalid_clock)
}

fn invalid_clock() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("fixture Sandbox time is out of range")
}
