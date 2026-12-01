use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentStopRequest, PageRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentStopReason, AgentWorkStep, Sandbox, SandboxStatus, Workspace,
    WorkspaceStatus, WorkspaceWorkStep,
};
use layer3_adapter::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceRequest, RemoveWorkspaceResponse,
};
use layer3_adapter::{AgentSlot, WorkspaceRemoveRequest};

use super::support::{failure, WorkerFailure};
use super::WorkspaceWorker;

#[allow(dead_code, reason = "fenced removal adapter handoff")]
pub(super) fn removal_request(
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    originating_fence: u64,
    children: &[Agent],
) -> Result<RemoveWorkspaceRequest, SandboxStoreError> {
    if workspace.status != WorkspaceStatus::Removing
        || lease.op_kind != MajorOpKind::RemoveWorkspace
        || originating_fence == 0
        || originating_fence > lease.op_fence
    {
        return Err(SandboxStoreError::Conflict);
    }
    let provenance =
        super::support::workspace_mutation_provenance(workspace, parent, originating_fence)?;
    let mut owned = BTreeSet::new();
    for child in children {
        if child.sandbox_id != parent.id
            || child.owner != parent.owner
            || child.workspace_id != workspace.id
            || !owned.insert(child.id.as_str())
        {
            return Err(SandboxStoreError::Corrupt(
                "Workspace removal child inventory is inconsistent".into(),
            ));
        }
    }
    let request = RemoveWorkspacePayload {
        rt_op_id: lease
            .effect_keys(workspace.id.as_str())
            .supervisor_operation_key("remove-workspace")
            .to_string(),
        workspace_id: workspace.id.to_string(),
        name: workspace.name.clone(),
        agent_slots: owned
            .into_iter()
            .map(|id| AgentSlot(id.to_string()))
            .collect(),
    };
    Ok(RemoveWorkspaceRequest::new_v4(
        lease.op_fence,
        request,
        provenance,
    ))
}

#[allow(dead_code, reason = "fenced removal adapter handoff")]
pub(super) fn validate_removal_receipt(
    request: &RemoveWorkspaceRequest,
    response: &RemoveWorkspaceResponse,
) -> Result<(), SandboxStoreError> {
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != request.request.rt_op_id
        || response.receipt.workspace_id != request.request.workspace_id
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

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
    pub(super) async fn remove(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let parent = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if self.settle_paused_removal(&parent, &workspace, now).await? {
            return Ok(());
        }
        if let Some(failure) = removal_parent_blocker(&parent, &workspace) {
            return self.handle_failure(workspace, failure, now).await;
        }
        match self.remove_child_agents(&workspace, now).await {
            Ok(true) => {}
            Ok(false) => {
                return self
                    .advance(
                        workspace,
                        WorkspaceWorkStep::Remove,
                        now + Duration::from_secs(1),
                    )
                    .await
            }
            Err(failure) => return self.handle_failure(workspace, failure, now).await,
        }
        let parent = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if self.settle_paused_removal(&parent, &workspace, now).await? {
            return Ok(());
        }
        if let Some(failure) = removal_parent_blocker(&parent, &workspace) {
            return self.handle_failure(workspace, failure, now).await;
        }
        // Retirement already removed the entire home. Never revive it merely to delete a directory.
        if parent.owner == workspace.owner
            && parent.status == SandboxStatus::Retired
            && parent.retired_at.is_some()
            && parent.runtime.is_none()
            && parent.lifecycle.checkpoint_capture.is_none()
            && parent.lifecycle.operation.is_none()
            && parent.lifecycle.runtime_provision.is_none()
            && parent.validate().is_ok()
        {
            match self.dependencies.adapter.runtime_inventory().await {
                Ok(inventory)
                    if inventory
                        .iter()
                        .all(|runtime| runtime.sandbox_id != parent.id.as_str()) =>
                {
                    return self.mark_removed(workspace, now).await
                }
                Ok(_) => {
                    return self
                        .handle_failure(
                            workspace,
                            WorkerFailure::retryable("retired sandbox runtime is still present"),
                            now,
                        )
                        .await
                }
                Err(error) => return self.handle_failure(workspace, failure(error), now).await,
            }
        }
        let (_, runtime) = match self.runtime(&workspace).await {
            Ok(value) => value,
            Err(failure) => return self.handle_failure(workspace, failure, now).await,
        };
        let request = WorkspaceRemoveRequest::new(
            workspace.operation_id(WorkspaceWorkStep::Remove),
            workspace.id.to_string(),
            workspace.name.clone(),
        );
        layer2_core::sandbox::store::WorkAuthority::current()?;
        match self
            .dependencies
            .adapter
            .remove_workspace(&runtime, &request)
            .await
        {
            Ok(()) => self.mark_removed(workspace, now).await,
            Err(error) => {
                let observed = self
                    .dependencies
                    .store
                    .get_sandbox(&workspace.sandbox_id)
                    .await?;
                if let Some(parent) = observed {
                    if self.settle_paused_removal(&parent, &workspace, now).await? {
                        return Ok(());
                    }
                }
                self.handle_failure(workspace, failure(error), now).await
            }
        }
    }

    pub(super) async fn settle_paused_removal(
        &self,
        parent: &Sandbox,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if parent.status != SandboxStatus::Paused || parent.owner != workspace.owner {
            return Ok(false);
        }
        self.dependencies
            .store
            .settle_paused_workspace_work(workspace, rfc3339_at(now))
            .await
    }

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
        if current.as_ref() != Some(workspace) || workspace.status != WorkspaceStatus::Removing {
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
