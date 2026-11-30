use std::collections::BTreeSet;

use super::state::{runtime_home, safe_identity, successful_commands};
use super::{process, workspace, MemoryRuntime};
use crate::wire::v4::{
    AgentFault, AgentReopenOutcome, BootstrapRuntimePayload, BootstrapRuntimeReceipt, CommandPlan,
    CredentialPlan, RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt,
};
use crate::AdapterError;

pub(super) fn validate_commands(plan: &CommandPlan) -> crate::Result<()> {
    if plan.timeout_seconds == 0
        || plan.timeout_seconds > 600
        || plan.total_timeout_seconds < plan.timeout_seconds
        || plan.total_timeout_seconds > 1_800
        || plan.output_limit_bytes == 0
    {
        return Err(AdapterError::Rejected(
            "invalid runtime command bounds".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_credential(plan: &CredentialPlan) -> crate::Result<()> {
    if plan.value.expose().is_empty() || plan.custody_generation == Some(0) {
        return Err(AdapterError::Rejected("invalid runtime credential".into()));
    }
    // The in-memory backend has no credential-bearing proxy that can enforce a route.
    if plan.github_route.is_some() {
        return Err(AdapterError::Unsupported(
            "bound GitHub credential route".into(),
        ));
    }
    Ok(())
}

pub(super) fn bootstrap(
    runtime: &mut MemoryRuntime,
    request: &BootstrapRuntimePayload,
) -> crate::Result<BootstrapRuntimeReceipt> {
    validate_credential(&request.credential)?;
    validate_commands(&request.install)?;
    if runtime.installation_ready {
        return Err(AdapterError::OperationIdentityConflict(
            "runtime bootstrap already completed".into(),
        ));
    }
    let default_workspace = workspace::plan(runtime, &request.default_workspace)?;
    let install_commands = successful_commands(&request.install.commands);
    // Publish both readiness and the directory only after all stages succeed.
    runtime
        .workspaces
        .insert(default_workspace.name.clone(), default_workspace.clone());
    runtime.installation_ready = true;
    runtime.credential_delivered = true;
    Ok(BootstrapRuntimeReceipt {
        rt_op_id: request.rt_op_id.clone(),
        default_workspace,
        install_commands,
    })
}

pub(super) fn restore_and_reopen(
    runtime: &mut MemoryRuntime,
    request: &RestoreAndReopenBatchPayload,
) -> crate::Result<RestoreAndReopenBatchReceipt> {
    validate_credential(&request.credential)?;
    let mut agents = BTreeSet::new();
    if !runtime.installation_ready
        || request
            .agents
            .iter()
            .any(|agent| !agents.insert(&agent.agent_id))
    {
        return Err(AdapterError::Rejected(
            "invalid retained reopen batch".into(),
        ));
    }

    // Validate every tombstone before making any changes.
    let tombstones = request
        .pending_dir_tombstones
        .iter()
        .map(|path| tombstone(runtime_home(runtime), path))
        .collect::<crate::Result<Vec<_>>>()?;
    for target in tombstones {
        match target {
            Tombstone::Workspace(name) => {
                let slots: Vec<_> = runtime
                    .worktrees
                    .iter()
                    .filter(|((workspace, _), _)| workspace == name)
                    .map(|(_, resource)| resource.agent_id.clone())
                    .collect();
                for slot in slots {
                    process::purge(runtime, &slot);
                }
                workspace::retire(runtime, name);
            }
            Tombstone::Worktree(workspace, name) => {
                if let Some(resource) = runtime.worktrees.get(&(workspace.into(), name.into())) {
                    let slot = resource.agent_id.clone();
                    process::purge(runtime, &slot);
                }
            }
            Tombstone::Agent(slot) => process::purge(runtime, &crate::AgentSlot(slot.into())),
        }
    }
    runtime.credential_delivered = true;
    Ok(RestoreAndReopenBatchReceipt {
        rt_op_id: request.rt_op_id.clone(),
        agents: request
            .agents
            .iter()
            .map(|agent| match process::reopen(runtime, agent) {
                Ok(reopened) => AgentReopenOutcome::Reopened(reopened),
                Err(error) => AgentReopenOutcome::AgentFault(AgentFault {
                    agent_id: agent.agent_id.clone(),
                    code: "agent_reopen_failed".into(),
                    detail: error.to_string(),
                }),
            })
            .collect(),
    })
}

enum Tombstone<'a> {
    Workspace(&'a str),
    Worktree(&'a str, &'a str),
    Agent(&'a str),
}

fn tombstone<'a>(home: &str, path: &'a str) -> crate::Result<Tombstone<'a>> {
    let parts = path
        .strip_prefix(home)
        .and_then(|suffix| suffix.strip_prefix('/'))
        .map(|relative| relative.split('/').collect::<Vec<_>>());
    match parts.as_deref() {
        Some([name]) if safe_identity(name) => Ok(Tombstone::Workspace(name)),
        Some([workspace, ".worktrees", name])
            if safe_identity(workspace) && safe_identity(name) =>
        {
            Ok(Tombstone::Worktree(workspace, name))
        }
        Some([".cma", "agents", slot, "home"]) if safe_identity(slot) => Ok(Tombstone::Agent(slot)),
        _ => Err(AdapterError::Rejected(
            "invalid retained directory tombstone".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{lifecycle_tests, state};
    use crate::wire::{v4, FencedRequest};
    use crate::{AdapterError, RuntimeCredential, SandboxAdapter};

    #[tokio::test]
    async fn rotation_replays_only_for_the_bound_receiver_and_credential_revision() {
        let (adapter, backend, handle, receiver) = lifecycle_tests::fixture().await;
        let bootstrap = lifecycle_tests::bootstrap_request(&receiver, "fixture-initial-credential");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();

        let mut rotation = FencedRequest::new_v4(
            4,
            v4::RotateCredentialPayload {
                rt_op_id: state::digest(b"fixture-rotation"),
                credential: v4::CredentialPlan {
                    value: RuntimeCredential::new("fixture-rotated-credential"),
                    custody_generation: Some(2),
                    github_route: None,
                },
            },
            v4::MutationProvenance {
                originating_fence: 4,
                runtime: receiver,
                workspace_id: None,
            },
        );
        let applied = adapter.rotate_credential(&handle, &rotation).await.unwrap();
        rotation.authority_fence = 5;
        let replay = adapter.rotate_credential(&handle, &rotation).await.unwrap();
        assert_eq!(replay.authority_fence, 5);
        assert_eq!(replay.receipt, applied.receipt);
        assert!(replay.receipt.installed);

        let mut wrong_boot = rotation.clone();
        wrong_boot.provenance.as_mut().unwrap().runtime.boot_id = "b".repeat(32);
        assert_eq!(
            adapter.rotate_credential(&handle, &wrong_boot).await,
            Err(AdapterError::AccessRevoked)
        );
        rotation.request.credential.custody_generation = Some(3);
        assert!(matches!(
            adapter.rotate_credential(&handle, &rotation).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        assert!(
            backend
                .snapshot(&handle)
                .await
                .unwrap()
                .credential_delivered
        );
    }
}
