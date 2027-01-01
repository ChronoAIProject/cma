use super::*;
use crate::sandbox::worker::{ProfileWorkspaceProvisioner, SandboxDependencyError};
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::WorkspaceService;

pub(crate) struct DurableProfileWorkspaceProvisioner {
    service: Arc<WorkspaceService>,
    worker: Arc<WorkspaceWorker>,
}

impl DurableProfileWorkspaceProvisioner {
    pub fn new(service: Arc<WorkspaceService>, worker: Arc<WorkspaceWorker>) -> Self {
        Self { service, worker }
    }
}

#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for DurableProfileWorkspaceProvisioner {
    fn requires_runtime_adoption(&self) -> bool {
        false
    }

    async fn create_profile_workspace(
        &self,
        sandbox: &Sandbox,
        _runtime: &RuntimeHandle,
        profile: &WorkspaceProfileRef,
        index: u16,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        let workspace = self
            .service
            .create_profile_workspace(sandbox, profile, index)
            .await
            .map_err(|error| match error {
                layer2_core::sandbox::WorkspaceServiceError::Unavailable(detail) => {
                    SandboxDependencyError::Transient(detail)
                }
                error @ layer2_core::sandbox::WorkspaceServiceError::LimitReached { .. } => {
                    SandboxDependencyError::ResourceQuota(error.to_string())
                }
                error => SandboxDependencyError::Validation(error.to_string()),
            })?;
        let drained = self
            .worker
            .run_until_ready_observing_bootstrap(&workspace.id, sandbox, SystemTime::now())
            .await
            .map_err(|error| SandboxDependencyError::Transient(error.to_string()))?;
        let workspace = drained.workspace;
        if !drained.executed_work {
            // A retry can find a completed or currently unclaimable child.
            // Retain the runtime proof previously supplied by the outer worker.
            self.worker.runtime(&workspace).await.map_err(|failure| {
                if failure.retryable {
                    SandboxDependencyError::Transient(failure.detail.into())
                } else {
                    runtime_failure(failure.class, failure.detail.into())
                }
            })?;
        }
        match workspace.status {
            WorkspaceStatus::Ready => Ok(()),
            WorkspaceStatus::Failed => Err(workspace.failed.map_or_else(
                || SandboxDependencyError::Validation("workspace preparation failed".into()),
                |failure| runtime_failure(&failure.class, failure.detail),
            )),
            _ => Err(SandboxDependencyError::Transient(
                "workspace lifecycle has not reached ready".into(),
            )),
        }
    }
}

fn runtime_failure(class: &str, detail: String) -> SandboxDependencyError {
    match class {
        "workspace_resource_quota" => SandboxDependencyError::ResourceQuota(detail),
        "workspace_runtime_contract_mismatch" => SandboxDependencyError::Security(detail),
        _ => SandboxDependencyError::Validation(detail),
    }
}

impl WorkspaceWorker {
    #[cfg(test)]
    pub(in crate::sandbox) async fn run_until_ready_observing_bootstrap(
        &self,
        id: &WorkspaceId,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<WorkspaceDrain, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let mut executed_work = false;
        loop {
            let at = now + started.elapsed();
            let mut drained = self.run_until_ready(id, at).await?;
            executed_work |= drained.executed_work;
            drained.executed_work = executed_work;
            let child = &drained.workspace;
            let observing_bootstrap = matches!(
                sandbox.origin,
                layer2_core::sandbox::SandboxOrigin::Lifecycle { .. }
            ) && child.id == *id
                && child.owner == sandbox.owner
                && child.sandbox_id == sandbox.id
                && matches!(
                    child.origin,
                    layer2_core::sandbox::WorkspaceOrigin::SandboxProfile { .. }
                )
                && child.origin_matches_sandbox_profile(sandbox)
                && child.status == WorkspaceStatus::Preparing
                && child.work.attempts == 0
                && child.work.ready_at <= rfc3339_at(at);
            let remaining = Duration::from_secs(10).saturating_sub(started.elapsed());
            if !observing_bootstrap || remaining.is_zero() {
                tracing::debug!(
                    workspace_id = %id,
                    sandbox_id = %sandbox.id,
                    child_status = ?child.status,
                    parent_wait_ms = started.elapsed().as_millis() as u64,
                    "Sandbox finished observing its Workspace bootstrap"
                );
                return Ok(drained);
            }
            // An independent scheduler may own this exact child's Prepare or
            // Setup claim. Observe its durable publication without a competing
            // effect; the normal claim transaction still decides each attempt.
            tokio::time::sleep(Duration::from_millis(250).min(remaining)).await;
        }
    }

    #[cfg(test)]
    pub async fn run_until_ready(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Result<WorkspaceDrain, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let mut executed_work = false;
        for _ in 0..4 {
            let current = self
                .dependencies
                .store
                .get_workspace(id)
                .await?
                .ok_or(SandboxStoreError::NotFound)?;
            match current.status {
                WorkspaceStatus::Ready
                | WorkspaceStatus::Failed
                | WorkspaceStatus::Removing
                | WorkspaceStatus::Removed => {
                    return Ok(WorkspaceDrain {
                        workspace: current,
                        executed_work,
                    });
                }
                WorkspaceStatus::Preparing => {
                    let at = if self.config.renewable_work
                        || current.work.authority_protocol.is_some()
                    {
                        now + started.elapsed()
                    } else {
                        now
                    };
                    if !self.run_one(id, at).await? {
                        return Ok(WorkspaceDrain {
                            workspace: current,
                            executed_work,
                        });
                    }
                    executed_work = true;
                }
            }
        }
        let workspace = self
            .dependencies
            .store
            .get_workspace(id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        Ok(WorkspaceDrain {
            workspace,
            executed_work,
        })
    }
}
