//! Observe an admitted Workspace without rediscovering its siblings.
use super::*;
use layer2_core::sandbox::{Sandbox, Workspace};
use layer2_core::WorkspaceId;

pub(super) const ACCESS_TIMEOUT: &str =
    layer2_core::sandbox::SandboxLifecycleResult::CREATE_ACCESS_TIMEOUT;

pub(super) struct Observation {
    pub sandbox: Sandbox,
    workspace: Option<Workspace>,
}

pub(super) async fn observe(
    sandboxes: &SandboxService,
    workspaces: &WorkspaceService,
    caller: &Caller,
    sandbox_id: &SandboxId,
    expected_workspace: Option<&WorkspaceId>,
) -> Result<Observation, AgentLifecycleProvisioningError> {
    let started = tokio::time::Instant::now();
    // Both services authenticate the caller independently. Finish both reads
    // before applying the established Workspace-first failure precedence.
    let (workspace, sandbox) = tokio::join!(
        async {
            match expected_workspace {
                Some(id) => workspaces.read(caller, id).await.map(Some),
                None => Ok(None),
            }
        },
        sandboxes.read(caller, sandbox_id),
    );
    let workspace = workspace.map_err(workspace_error)?;
    if let Some(workspace) = &workspace {
        if workspace.status == WorkspaceStatus::Failed {
            let detail = match workspace.failed.as_ref() {
                Some(failure) if failure.class == "sandbox_create_access_timeout" => {
                    ACCESS_TIMEOUT.into()
                }
                Some(failure) if failure.class == "sandbox_create_timeout" => {
                    "The sandbox took too long to start. Your task did not run. Please try again."
                        .into()
                }
                Some(failure) if failure.class.starts_with("repository_") => {
                    format!("{}: {}", failure.class, failure.detail)
                }
                _ => "Workspace preparation failed. The task has not run.".into(),
            };
            return Err(AgentLifecycleProvisioningError::Conflict(detail));
        }
    }
    let sandbox = sandbox.map_err(sandbox_error)?;
    if workspace
        .as_ref()
        .is_some_and(|workspace| workspace.sandbox_id != *sandbox_id)
    {
        return Err(AgentLifecycleProvisioningError::Conflict(
            "the recorded workspace belongs to another Sandbox".into(),
        ));
    }
    if matches!(
        sandbox.status,
        SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
    ) {
        return Err(AgentLifecycleProvisioningError::Conflict(
            parent_failure(&sandbox).into(),
        ));
    }
    tracing::debug!(
        %sandbox_id,
        workspace_id = expected_workspace.map(WorkspaceId::as_str),
        elapsed_ms = started.elapsed().as_millis(),
        "observed Agent lifecycle parent readiness"
    );
    Ok(Observation { sandbox, workspace })
}

impl Observation {
    pub(super) async fn ready_workspace(
        self,
        workspaces: &WorkspaceService,
        caller: &Caller,
    ) -> Result<Option<WorkspaceId>, AgentLifecycleProvisioningError> {
        if self.sandbox.status != SandboxStatus::Active {
            return Ok(None);
        }
        if let Some(workspace) = self.workspace {
            // The exact authenticated read is sufficient; a list adds a parent
            // read and can omit this Workspace behind the first page of siblings.
            return Ok((workspace.status == WorkspaceStatus::Ready).then_some(workspace.id));
        }
        let page = workspaces
            .list(caller, &self.sandbox.id, &Default::default())
            .await
            .map_err(workspace_error)?;
        Ok(page
            .items
            .into_iter()
            .find(|workspace| workspace.status == WorkspaceStatus::Ready)
            .map(|workspace| workspace.id))
    }
}

// formal: blocked — Select the message for a failed parent. | cross-crate call | cma-auth proves access_gap::key_access. CMA passes the persisted failure class. | agent_lifecycle::progress::readiness::tests::access_wait_timeout_has_the_same_public_text_with_or_without_a_workspace
pub(in crate::agent_lifecycle) fn parent_failure(sandbox: &Sandbox) -> &'static str {
    use cma_auth::access_gap::{key_access, KeyAction, KeyObservation};
    let class = sandbox
        .failure
        .as_ref()
        .map(|failure| failure.class.as_str());
    if key_access(KeyObservation::Parent { class })
        == KeyAction::End(cma_auth::access_gap::AccessEnd::TimedOut)
    {
        ACCESS_TIMEOUT
    } else {
        "Sandbox provisioning failed"
    }
}

#[cfg(test)]
#[path = "agent_lifecycle_readiness_tests.rs"]
mod tests;
