use std::future::Future;
#[cfg(test)]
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

use cma_operation_runner::fenced_timeout::create_workspace_readiness::{
    workspace_runtime_authority_read, workspace_runtime_parent_read, workspace_runtime_readiness,
    WorkspaceRuntimeAuthorityRead, WorkspaceRuntimeParentRead, WorkspaceRuntimeReadiness,
};
use cma_operation_runner::fenced_timeout::create_workspace_rules::{
    workspace_parent_authority_changed, WorkspaceParentAuthority,
};
use cma_operation_runner::workspace::parent::{WorkspaceParentWitness, WorkspaceRuntimeWitness};

use self::support::{claimed_fence, failure, WorkerFailure};

mod execution;
mod failure_settlement;
mod observations;
mod owner;
mod prepared;
#[cfg(test)]
mod profile;
mod removal;
mod setup;
mod support;

#[cfg(test)]
pub(crate) use profile::DurableProfileWorkspaceProvisioner;

const WORK_BATCH_SIZE: u16 = 50;
type WorkspaceDueKey = (String, WorkspaceId);

pub(crate) struct WorkspaceWorkerDependencies {
    pub store: Arc<dyn WorkspaceLifecycleStore>,
    pub adapter: Arc<dyn SandboxAdapter>,
}

pub(crate) use config::WorkspaceWorkerConfig;

// formal: no decision — Borrow the legacy parent fields for the Runner's snapshot rule.
fn parent_witness(parent: &Sandbox) -> WorkspaceParentWitness<'_> {
    WorkspaceParentWitness {
        sandbox_id: parent.id.as_str(),
        owner: parent.owner.as_str(),
        status: parent.status,
        runtime: parent
            .runtime
            .as_ref()
            .map(|runtime| WorkspaceRuntimeWitness {
                boot_id: runtime.boot_id.as_deref(),
                runtime_id: &runtime.runtime_id,
                runtime_version: &runtime.runtime_version,
                provision_generation: runtime.provision_generation,
                bound_at: &runtime.bound_at,
            }),
        credential_generation: parent.credential.key_generation,
        runtime_high_water: parent.lifecycle.runtime_generation_high_water,
    }
}

// formal: no decision — Borrow the parent snapshot and numbered custody from the same Sandbox.
fn parent_authority(parent: &Sandbox) -> WorkspaceParentAuthority<'_> {
    WorkspaceParentAuthority {
        witness: parent_witness(parent),
        lease: parent.operation_lease(),
    }
}

// formal: core — Apply the whole parent authority decision to both observed Sandbox records. | create_workspace::parent_authority_preserves_snapshot_and_numbered_custody
fn parent_authority_changed(original: &Sandbox, current: &Sandbox) -> bool {
    workspace_parent_authority_changed(parent_authority(original), parent_authority(current))
}

pub(crate) struct WorkspaceWorker {
    dependencies: WorkspaceWorkerDependencies,
    config: WorkspaceWorkerConfig,
    #[cfg(test)]
    due_after: tokio::sync::Mutex<Option<WorkspaceDueKey>>,
    scoped_due_after: tokio::sync::Mutex<Option<ScopedCursor<WorkspaceDueKey>>>,
    sandbox_receiver: std::sync::OnceLock<owner::WorkspaceSandboxReceiver>,
}

#[cfg(test)]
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
            #[cfg(test)]
            due_after: tokio::sync::Mutex::new(None),
            scoped_due_after: tokio::sync::Mutex::new(None),
            sandbox_receiver: std::sync::OnceLock::new(),
        })
    }

    #[cfg(test)]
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
    #[cfg(test)]
    pub fn run_one(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move { self.run_one_inner(&id, now).await })
    }

    #[cfg(test)]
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
        self.run_renewable(workspace, now, claiming, &|| true).await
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

    // formal: blocked — Read the parent and current authority, then execute the proved parent-readiness disposition through the retained-runtime inspection port. | Async parent store, WorkAuthority and retained runtime adapter | A failed current authority read refuses before the complete parent roster is checked; only eligible unchanged custody reaches inspection. | sandbox::worker_tests::workspace_retired_parent_tests::pre_retirement_claim_defers_and_fresh_post_retirement_claim_fails_terminally
    async fn runtime(
        &self,
        workspace: &Workspace,
    ) -> Result<(Sandbox, RuntimeHandle), WorkerFailure> {
        let sandbox = match workspace_runtime_parent_read(
            self.dependencies
                .store
                .get_sandbox(&workspace.sandbox_id)
                .await,
        ) {
            WorkspaceRuntimeParentRead::StoreUnavailable => {
                return Err(WorkerFailure::retryable("sandbox store unavailable"))
            }
            WorkspaceRuntimeParentRead::Missing => {
                return Err(WorkerFailure::retryable("sandbox runtime is not ready"))
            }
            WorkspaceRuntimeParentRead::Found(sandbox) => sandbox,
        };
        let authorities = match workspace_runtime_authority_read(
            layer2_core::sandbox::store::WorkAuthority::current(),
        ) {
            WorkspaceRuntimeAuthorityRead::Expired => {
                return Err(WorkerFailure::retryable("Workspace work authority expired"))
            }
            WorkspaceRuntimeAuthorityRead::Current(authorities) => authorities,
        };
        let parents: Vec<_> = authorities
            .iter()
            .map(|authority| authority.parent().map(parent_authority))
            .collect();
        match workspace_runtime_readiness(
            &parents,
            parent_authority(&sandbox),
            workspace.workspace_parent_policy(&sandbox),
        ) {
            WorkspaceRuntimeReadiness::ParentChanged => {
                return Err(WorkerFailure::retryable(
                    "Workspace parent runtime authority changed",
                ))
            }
            WorkspaceRuntimeReadiness::ParentRetired => {
                return Err(WorkerFailure::terminal(
                    "workspace_parent_retired",
                    "parent sandbox is retiring or retired",
                ));
            }
            WorkspaceRuntimeReadiness::NotReady => {
                return Err(WorkerFailure::retryable("sandbox runtime is not ready"));
            }
            WorkspaceRuntimeReadiness::Inspect => {}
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
