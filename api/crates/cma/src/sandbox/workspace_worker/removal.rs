use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{PageRequest, SandboxStoreError, WorkAuthority};
use layer2_core::sandbox::{Agent, Sandbox, SandboxStatus, Workspace, WorkspaceStatus};
use layer3_adapter::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceRequest, RemoveWorkspaceResponse,
};
use layer3_adapter::{AdapterError, AgentSlot};

use super::support::WorkerFailure;
use super::WorkspaceWorker;

pub(super) fn removal_request(
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    originating_fence: u64,
    children: &[Agent],
) -> Result<RemoveWorkspaceRequest, SandboxStoreError> {
    if workspace.status != WorkspaceStatus::Removing
        || lease.op_kind != MajorOpKind::RemoveWorkspace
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

pub(super) fn validate_removal_receipt(
    request: &RemoveWorkspaceRequest,
    response: &RemoveWorkspaceResponse,
) -> Result<(), SandboxStoreError> {
    // The supervisor returns this typed receipt only after it proves child
    // process finality and isolates the exact Workspace incarnation.
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != request.request.rt_op_id
        || response.receipt.workspace_id != request.request.workspace_id
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::RemoveWorkspaceReceipt;

    #[test]
    fn removal_receipt_must_match_the_claimed_operation_and_incarnation() {
        let request = RemoveWorkspaceRequest::new(
            12,
            RemoveWorkspacePayload {
                rt_op_id: "workspace-op".into(),
                workspace_id: "wks_test".into(),
                name: "project".into(),
                agent_slots: vec![],
            },
        );
        let receipt = RemoveWorkspaceResponse::new(
            request.authority_fence,
            RemoveWorkspaceReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                workspace_id: request.request.workspace_id.clone(),
            },
        );
        assert_eq!(validate_removal_receipt(&request, &receipt), Ok(()));
        let mutations: [fn(&mut RemoveWorkspaceResponse); 3] = [
            |r| r.authority_fence -= 1,
            |r| r.receipt.rt_op_id = "other-op".into(),
            |r| r.receipt.workspace_id = "wks_other".into(),
        ];
        for mutate in mutations {
            let mut changed = receipt.clone();
            mutate(&mut changed);
            assert_eq!(
                validate_removal_receipt(&request, &changed),
                Err(SandboxStoreError::Conflict)
            );
        }
    }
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
            return Some(WorkerFailure::retryable(
                "paused Workspace child settlement is pending",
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
        if self
            .settle_offline_removal(&parent, &workspace, now)
            .await?
        {
            return Ok(());
        }
        if let Some(failure) = removal_parent_blocker(&parent, &workspace) {
            return self.handle_failure(workspace, failure, now).await;
        }
        if parent.retirement_archive_pending() {
            return Err(SandboxStoreError::Conflict);
        }
        if parent.status == SandboxStatus::Retired {
            return Err(SandboxStoreError::Conflict);
        }
        let (lease, originating_fence) = self
            .dependencies
            .store
            .workspace_operation(&workspace)
            .await?;
        let children = self.removal_children(&workspace).await?;
        if children
            .iter()
            .any(|child| child.status != layer2_core::sandbox::AgentStatus::Deleted)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let (observed, runtime) = match self.runtime(&workspace).await {
            Ok(value) => value,
            Err(error) => return self.handle_failure(workspace, error, now).await,
        };
        let request = removal_request(&workspace, &observed, &lease, originating_fence, &children)?;
        self.dependencies
            .store
            .pin_workspace_effect_target(&workspace, &lease, &observed, &children)
            .await?;
        WorkAuthority::current()?;
        let budget = if lease.phase == OpExecPhase::FencingRollback {
            // The saved target and original operation key still bind the
            // supervisor's process and directory finality checks.
            Duration::from_secs(5)
        } else if let Ok(budget) = super::support::workspace_effect_budget(&lease) {
            budget
        } else {
            self.dependencies
                .store
                .fence_expired_workspace_effect(&workspace, &lease)
                .await?;
            return self
                .handle_failure(
                    workspace,
                    WorkerFailure::retryable("Workspace removal requires finality confirmation"),
                    now,
                )
                .await;
        };
        let reply = tokio::time::timeout(
            budget,
            self.dependencies
                .adapter
                .remove_workspace(&runtime, &request),
        )
        .await;
        let reply = match reply {
            Ok(result) => result,
            Err(_) => Err(AdapterError::Unavailable(
                "Workspace removal deadline elapsed with process finality unconfirmed".into(),
            )),
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(AdapterError::StaleFence { .. }) => return Err(SandboxStoreError::Conflict),
            Err(error) => {
                let parent = self
                    .dependencies
                    .store
                    .get_sandbox(&workspace.sandbox_id)
                    .await?;
                if let Some(parent) = parent {
                    if self
                        .settle_offline_removal(&parent, &workspace, now)
                        .await?
                    {
                        return Ok(());
                    }
                }
                tracing::warn!(workspace_id = %workspace.id, %error, "Workspace removal receipt was unavailable");
                return self
                    .handle_failure(
                        workspace,
                        WorkerFailure::retryable("Workspace removal receipt is unavailable"),
                        now,
                    )
                    .await;
            }
        };
        validate_removal_receipt(&request, &reply)?;
        self.dependencies
            .store
            .publish_workspace_removal(
                &workspace,
                &observed,
                &lease,
                &rfc3339_at(SystemTime::now()),
            )
            .await?;
        Ok(())
    }

    async fn settle_offline_removal(
        &self,
        parent: &Sandbox,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if !matches!(
            parent.status,
            SandboxStatus::Paused | SandboxStatus::Retired
        ) || parent.owner != workspace.owner
        {
            return Ok(false);
        }
        self.dependencies
            .store
            .settle_offline_workspace_work(workspace, rfc3339_at(now))
            .await
    }

    async fn removal_children(
        &self,
        workspace: &Workspace,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let mut cursor = None;
        let mut seen = BTreeSet::new();
        let mut children = Vec::new();
        loop {
            let page = self
                .dependencies
                .store
                .list_agents(&workspace.owner, &PageRequest { limit: 200, cursor })
                .await?;
            children.extend(
                page.items
                    .into_iter()
                    .filter(|agent| agent.workspace_id == workspace.id),
            );
            cursor = page.next;
            match &cursor {
                None => return Ok(children),
                Some(next) if seen.insert(next.clone()) => {}
                Some(_) => {
                    return Err(SandboxStoreError::Corrupt(
                        "Workspace Agent pagination did not advance".into(),
                    ))
                }
            }
        }
    }
}
