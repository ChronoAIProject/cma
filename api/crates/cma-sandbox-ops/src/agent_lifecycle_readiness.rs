//! Observe an admitted Workspace without rediscovering its siblings.
use crate::lifecycle_readiness_rules::{
    first_ready_workspace, lifecycle_parent_readiness, sandbox_observation, workspace_observation,
    ParentReadiness, SandboxObservation, WorkspaceObservation,
};
use layer2_core::sandbox::{
    Sandbox, SandboxService, SandboxServiceError, SandboxStatus, Workspace, WorkspaceService,
    WorkspaceServiceError, WorkspaceStatus,
};
use layer2_core::{Caller, SandboxId, WorkspaceId};

pub struct Observation {
    pub sandbox: Sandbox,
    workspace: Option<Workspace>,
}

#[derive(Debug)]
pub enum ObservationError {
    Workspace(WorkspaceServiceError),
    Sandbox(SandboxServiceError),
    Conflict(String),
}

// formal: blocked — Authenticated async calls return Workspace and Sandbox service results. The workspace_observation and sandbox_observation rules select the exact refusals from the returned records. | lifecycle_readiness::workspace_and_sandbox_observation_rules
pub async fn observe(
    sandboxes: &SandboxService,
    workspaces: &WorkspaceService,
    caller: &Caller,
    sandbox_id: &SandboxId,
    expected_workspace: Option<&WorkspaceId>,
) -> Result<Observation, ObservationError> {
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
    let workspace = workspace.map_err(ObservationError::Workspace)?;
    if let Some(workspace) = &workspace {
        let failure = workspace.failed.as_ref();
        let disposition = workspace_observation(
            workspace.status == WorkspaceStatus::Failed,
            failure.map(|failure| failure.class.as_bytes()),
        );
        let detail = match disposition {
            WorkspaceObservation::ObserveParent => None,
            WorkspaceObservation::ColdSandboxTimeout => Some(
                "The sandbox took too long to start. Your task did not run. Please try again."
                    .into(),
            ),
            WorkspaceObservation::RepositoryFailure => {
                let failure = failure.expect("repository classification requires failure evidence");
                Some(format!("{}: {}", failure.class, failure.detail))
            }
            WorkspaceObservation::WorkspaceFailure => {
                Some("Workspace preparation failed. The task has not run.".into())
            }
        };
        if let Some(detail) = detail {
            return Err(ObservationError::Conflict(detail));
        }
    }
    let sandbox = sandbox.map_err(ObservationError::Sandbox)?;
    let disposition = sandbox_observation(
        workspace
            .as_ref()
            .map(|workspace| workspace.sandbox_id.as_str()),
        sandbox_id.as_str(),
        matches!(
            sandbox.status,
            SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
        ),
    );
    match disposition {
        SandboxObservation::Accepted => {}
        SandboxObservation::WorkspaceBelongsToAnotherSandbox => {
            return Err(ObservationError::Conflict(
                "the recorded workspace belongs to another Sandbox".into(),
            ));
        }
        SandboxObservation::SandboxFailed => {
            return Err(ObservationError::Conflict(
                "Sandbox provisioning failed".into(),
            ));
        }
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
    // formal: blocked — The async Workspace list follows lifecycle_parent_readiness and first_ready_workspace selects the original first ready row. | lifecycle_readiness::workspace_and_sandbox_observation_rules
    pub async fn ready_workspace(
        self,
        workspaces: &WorkspaceService,
        caller: &Caller,
    ) -> Result<Option<WorkspaceId>, WorkspaceServiceError> {
        match lifecycle_parent_readiness(
            self.sandbox.status == SandboxStatus::Active,
            self.workspace
                .as_ref()
                .map(|workspace| workspace.status == WorkspaceStatus::Ready),
        ) {
            ParentReadiness::Pending => return Ok(None),
            // An exact authenticated read is sufficient. Listing can omit this
            // Workspace behind the first page of siblings.
            ParentReadiness::Ready => return Ok(self.workspace.map(|workspace| workspace.id)),
            ParentReadiness::List => {}
        }
        let page = workspaces
            .list(caller, &self.sandbox.id, &Default::default())
            .await?;
        let ready: Vec<_> = page
            .items
            .iter()
            .map(|workspace| workspace.status == WorkspaceStatus::Ready)
            .collect();
        Ok(first_ready_workspace(&ready)
            .and_then(|index| page.items.into_iter().nth(index))
            .map(|workspace| workspace.id))
    }
}
