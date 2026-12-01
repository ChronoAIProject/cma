use std::collections::BTreeSet;
use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentStopRequest, PageRequest,
};
use layer2_core::sandbox::{
    AgentStatus, AgentStopReason, AgentWorkStep, Sandbox, SandboxStatus, Workspace, WorkspaceStatus,
};

use super::support::WorkerFailure;
use super::WorkspaceWorker;

pub(super) fn removal_parent_blocker(
    parent: &Sandbox,
    workspace: &Workspace,
) -> Option<WorkerFailure> {
    let Ok(authorities) = layer2_core::sandbox::store::WorkAuthority::current() else {
        return Some(WorkerFailure::retryable("Workspace work authority expired"));
    };
    if authorities
        .iter()
        .filter_map(|authority| authority.parent())
        .any(|original| {
            original.id == parent.id
                && (original.owner != parent.owner
                    || original.status != parent.status
                    || original.runtime != parent.runtime
                    || original.credential.key_generation != parent.credential.key_generation
                    || original.lifecycle.runtime_generation_high_water
                        != parent.lifecycle.runtime_generation_high_water
                    || original.lifecycle.operation != parent.lifecycle.operation)
        })
    {
        return Some(WorkerFailure::retryable(
            "Workspace parent runtime authority changed",
        ));
    }
    if parent.owner == workspace.owner
        && parent.lifecycle.checkpoint_capture.is_none()
        && !parent.retirement_archive_pending()
    {
        if parent.status == SandboxStatus::Paused {
            return Some(WorkerFailure::terminal(
                Workspace::REMOVAL_SANDBOX_PAUSED_CLASS,
                Workspace::PAUSED_REMOVAL_RECOVERY,
            ));
        }
        if parent.status == SandboxStatus::Pausing {
            return Some(WorkerFailure::retryable("sandbox runtime is not ready"));
        }
    }
    None
}

impl WorkspaceWorker {
    pub(super) async fn remove_child_agents(
        &self,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, WorkerFailure> {
        let current = self
            .dependencies
            .store
            .get_workspace(&workspace.id)
            .await
            .map_err(|_| WorkerFailure::retryable("workspace removal authority is unavailable"))?;
        if !layer2_core::sandbox::store::workspace_content_matches(current.as_ref(), workspace)
            || workspace.status != WorkspaceStatus::Removing
        {
            return Err(WorkerFailure::retryable(
                "workspace removal authority changed",
            ));
        }
        let mut cursor = None;
        let mut seen = BTreeSet::new();
        let mut complete = true;
        loop {
            let page = self
                .dependencies
                .store
                .list_agents(&workspace.owner, &PageRequest { limit: 200, cursor })
                .await
                .map_err(|_| WorkerFailure::retryable("workspace agents could not be loaded"))?;
            for agent in page
                .items
                .iter()
                .filter(|agent| agent.workspace_id == workspace.id)
            {
                if agent.owner != workspace.owner || agent.sandbox_id != workspace.sandbox_id {
                    return Err(WorkerFailure::terminal(
                        "workspace_child_lineage_invalid",
                        "workspace agents do not belong to the same environment",
                    ));
                }
                if agent.status == AgentStatus::Deleted && agent.work.step == AgentWorkStep::None {
                    continue;
                }
                complete = false;
                if agent.status.is_live() {
                    // Preserve earlier owner or operator stop intent while its worker finishes.
                    if agent.requested_stop_reason.is_none() {
                        self.dependencies
                            .store
                            .schedule_agent_stop(AgentStopRequest {
                                target: AgentControlTarget::from(agent),
                                reason: AgentStopReason::Owner,
                                requested_at: rfc3339_at(now),
                            })
                            .await
                            .map_err(control_failure)?;
                    }
                } else if matches!(agent.status, AgentStatus::Stopped | AgentStatus::Failed)
                    && agent.work.step == AgentWorkStep::None
                {
                    self.dependencies
                        .store
                        .schedule_agent_delete(AgentDeleteRequest {
                            target: AgentControlTarget::from(agent),
                            requested_at: rfc3339_at(now),
                        })
                        .await
                        .map_err(control_failure)?;
                }
            }
            cursor = page.next;
            match cursor.as_ref() {
                None => return Ok(complete),
                Some(next) if seen.insert(next.clone()) => {}
                Some(_) => {
                    return Err(WorkerFailure::terminal(
                        "workspace_agent_pagination_invalid",
                        "workspace agent inventory did not advance",
                    ))
                }
            }
        }
    }
}

fn control_failure(error: AgentControlStoreError) -> WorkerFailure {
    match error {
        AgentControlStoreError::Corrupt(_) => WorkerFailure::terminal(
            "workspace_child_invalid",
            "a workspace agent has inconsistent cleanup records",
        ),
        _ => {
            WorkerFailure::retryable("workspace agent cleanup is waiting for its current operation")
        }
    }
}
