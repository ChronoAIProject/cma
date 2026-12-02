use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod authority;
mod config;
mod execute;

use layer2_core::agent_ownership::ScopedCursor;
use layer2_core::sandbox::store::{SandboxStoreError, WorkspaceLifecycleStore};
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStatus, Workspace, WorkspaceSource, WorkspaceStatus,
};
use layer2_core::{rfc3339_at, WorkspaceId};
use layer3_adapter::{
    RuntimeHandle, SandboxAdapter, WorkspaceRequest, WorkspaceSetupRequest,
    WorkspaceSource as RuntimeWorkspaceSource,
};

use self::support::{
    claimed_fence, failure, valid_prepare_receipt, valid_setup_receipt, WorkerFailure,
};

mod execution;
mod failure_settlement;
mod observations;
mod prepared;
mod profile;
mod removal;
mod setup;
mod support;

pub(crate) use profile::DurableProfileWorkspaceProvisioner;

const WORK_BATCH_SIZE: u16 = 50;
type WorkspaceDueKey = (String, WorkspaceId);

fn same_parent_operation(original: &Sandbox, current: &Sandbox) -> bool {
    match (original.operation_lease(), current.operation_lease()) {
        (None, None) => true,
        (Some(original), Some(current)) => {
            original.op_id == current.op_id
                && original.op_kind == current.op_kind
                && original.op_fence == current.op_fence
                && original.owner_member == current.owner_member
                && original.phase == current.phase
                && original.deadline_at_ms == current.deadline_at_ms
        }
        _ => false,
    }
}

pub(crate) struct WorkspaceWorkerDependencies {
    pub store: Arc<dyn WorkspaceLifecycleStore>,
    pub adapter: Arc<dyn SandboxAdapter>,
}

pub(crate) use config::WorkspaceWorkerConfig;

pub(crate) struct WorkspaceWorker {
    dependencies: WorkspaceWorkerDependencies,
    config: WorkspaceWorkerConfig,
    due_after: tokio::sync::Mutex<Option<WorkspaceDueKey>>,
    scoped_due_after: tokio::sync::Mutex<Option<ScopedCursor<WorkspaceDueKey>>>,
}

pub(crate) struct WorkspaceDrain {
    pub workspace: Workspace,
    pub executed_work: bool,
}

impl WorkspaceWorker {
    pub fn new(
        dependencies: WorkspaceWorkerDependencies,
        config: WorkspaceWorkerConfig,
    ) -> Arc<Self> {
        Arc::new(Self {
            dependencies,
            config,
            due_after: tokio::sync::Mutex::new(None),
            scoped_due_after: tokio::sync::Mutex::new(None),
        })
    }

    pub async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let due = {
            let mut after = self.due_after.lock().await;
            let (ids, next) = self
                .dependencies
                .store
                .due_workspace_work_after(&rfc3339_at(now), after.as_ref(), WORK_BATCH_SIZE)
                .await?;
            *after = next;
            ids
        };
        let mut completed = 0;
        let mut first_error = None;
        for id in due {
            let at = if self.config.renewable_work {
                now + started.elapsed()
            } else {
                now
            };
            match self.run_one(&id, at).await {
                Ok(true) => completed += 1,
                Ok(false) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    /// Run one claimed workspace behind a boxed boundary so the scheduler and
    /// test callers do not inherit the full execution/renewal state machine.
    pub fn run_one(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move { self.run_one_inner(&id, now).await })
    }

    async fn run_one_inner(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let claiming = tokio::time::Instant::now();
        let claiming_work = self.dependencies.store.claim_workspace_work(
            id,
            &self.config.holder,
            rfc3339_at(now),
            rfc3339_at(now + self.config.lease_duration),
        );
        let Some(workspace) = self.await_claim(claiming_work).await? else {
            return Ok(false);
        };
        if self.config.renewable_work || workspace.work.authority_protocol.is_some() {
            return self.run_renewable(workspace, now, claiming, &|| true).await;
        }
        self.execute(workspace, now).await?;
        Ok(true)
    }

    async fn await_claim(
        &self,
        claim: impl Future<Output = Result<Option<Workspace>, SandboxStoreError>>,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if self.config.renewable_work {
            tokio::time::timeout(
                Duration::from_secs(layer2_core::sandbox::store::WORK_RENEW_SECONDS),
                claim,
            )
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("work acquisition acknowledgement timed out".into())
            })?
        } else {
            claim.await
        }
    }

    async fn runtime(
        &self,
        workspace: &Workspace,
    ) -> Result<(Sandbox, RuntimeHandle), WorkerFailure> {
        self.runtime_with_profile_replay(workspace, None).await
    }

    async fn runtime_with_profile_replay(
        &self,
        workspace: &Workspace,
        replay_parent: Option<&Sandbox>,
    ) -> Result<(Sandbox, RuntimeHandle), WorkerFailure> {
        let sandbox = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await
            .map_err(|_| WorkerFailure::retryable("sandbox store unavailable"))?
            .ok_or_else(|| WorkerFailure::retryable("sandbox runtime is not ready"))?;
        let authorities = layer2_core::sandbox::store::WorkAuthority::current()
            .map_err(|_| WorkerFailure::retryable("Workspace work authority expired"))?;
        if authorities
            .iter()
            .filter_map(|authority| authority.parent())
            .any(|original| {
                original.id == sandbox.id
                    && (original.owner != sandbox.owner
                        || original.status != sandbox.status
                        || original.runtime != sandbox.runtime
                        || original.credential.key_generation != sandbox.credential.key_generation
                        || original.lifecycle.runtime_generation_high_water
                            != sandbox.lifecycle.runtime_generation_high_water
                        || !same_parent_operation(original, &sandbox))
            })
        {
            return Err(WorkerFailure::retryable(
                "Workspace parent runtime authority changed",
            ));
        }
        if sandbox.owner == workspace.owner
            && workspace.status == WorkspaceStatus::Preparing
            && sandbox.lifecycle.checkpoint_capture.is_none()
            && !sandbox.retirement_archive_pending()
            && matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            )
        {
            return Err(WorkerFailure::terminal(
                "workspace_parent_retired",
                "parent sandbox is retiring or retired",
            ));
        }
        let ready_profile_replay = replay_parent.is_some_and(|original| {
            workspace.profile_bootstrap_can_replay_ready(&sandbox)
                && original.id == sandbox.id
                && original.owner == sandbox.owner
                && original.status == sandbox.status
                && original.runtime == sandbox.runtime
                && original.lifecycle.home == sandbox.lifecycle.home
                && original.credential.key_generation == sandbox.credential.key_generation
                && same_parent_operation(original, &sandbox)
        });
        if sandbox.owner != workspace.owner
            || sandbox.lifecycle.checkpoint_capture.is_some()
            || (sandbox.status != SandboxStatus::Active
                && !workspace.profile_bootstrap_is_ready(&sandbox)
                && !ready_profile_replay)
            || !sandbox.credential.delivered
        {
            return Err(WorkerFailure::retryable("sandbox runtime is not ready"));
        }
        let inspection_started = std::time::Instant::now();
        let attached = super::runtime_attachment::adopt_bound_runtime(
            self.dependencies.adapter.as_ref(),
            &sandbox,
            &self.config.deployment_id,
        )
        .await;
        tracing::info!(
            workspace_id = %workspace.id,
            sandbox_id = %sandbox.id,
            workspace_status = ?workspace.status,
            elapsed_ms = inspection_started.elapsed().as_millis() as u64,
            succeeded = attached.is_ok(),
            "Workspace runtime inspection completed"
        );
        let attached = attached.map_err(failure)?;
        Ok((sandbox, attached))
    }
}
