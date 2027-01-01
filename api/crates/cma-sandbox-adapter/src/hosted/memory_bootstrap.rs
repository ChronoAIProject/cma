
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_bootstrap_binding {
    () => {
use std::path::Path;

use super::state::{runtime_home, runtime_identity, safe_identity, successful_commands};
use super::{process, workspace, MemoryRuntime};
use crate::wire::v4::{
    AgentFault, AgentReopenOutcome, BootstrapRuntimePayload, BootstrapRuntimeReceipt, CommandPlan,
    CredentialPlan, RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt,
    RetainedDirectoryTombstone,
};
use crate::AdapterError;

// formal: core — Check the actual command deadlines and output capacity together. | hosted::memory_authority_policy::memory_command_bounds_valid
pub(super) fn validate_commands(plan: &CommandPlan) -> crate::Result<()> {
    if !cma_sandbox_adapter::memory_authority_policy::memory_command_bounds_valid(
        plan.timeout_seconds, plan.total_timeout_seconds, plan.output_limit_bytes,
    ) {
        return Err(AdapterError::Rejected("invalid runtime command bounds".into()));
    }
    Ok(())
}

// formal: core — Validate the actual bytes and generation before checking the unsupported bound route. | hosted::memory_authority_policy::memory_credential_plan_admission
fn validate_credential(plan: &CredentialPlan) -> crate::Result<()> {
    use cma_sandbox_adapter::memory_authority_policy::{memory_credential_plan_admission, MemoryCredentialPlanAdmission::*};
    match memory_credential_plan_admission(plan.value.expose().as_bytes(), plan.custody_generation, plan.github_route.is_some()) {
        Invalid => Err(AdapterError::Rejected("invalid runtime credential".into())),
        UnsupportedRoute => Err(AdapterError::Unsupported("bound GitHub credential route".into())),
        Accepted => Ok(()),
    }
}

// formal: open — Join original plan admission with the exact retained credential replacement before publication. | hosted::memory_authority_policy::memory_credential_replacement_admission
pub(super) fn validate_replacement(
    runtime: &MemoryRuntime,
    candidate: &CredentialPlan,
) -> crate::Result<()> {
    use cma_sandbox_adapter::memory_authority_policy::{memory_credential_replacement, MemoryCredentialReplacement::*};
    validate_credential(candidate)?;
    // A simulated supervisor replacement keeps the filesystem but loses its credential.
    let installed = runtime.credential.as_ref().filter(|_| runtime.credential_delivered);
    let previous = installed.and_then(|installed| installed.custody_generation);
    match memory_credential_replacement(previous, candidate.custody_generation, || installed == Some(candidate)) {
        Backwards => Err(AdapterError::Rejected("credential custody generation moved backwards".into())),
        Reused => Err(AdapterError::Rejected("credential custody generation was reused with another value or route".into())),
        MissingGeneration => Err(AdapterError::Rejected("credential generation is required for replacement".into())),
        Accepted => Ok(()),
    }
}

// formal: no decision — Store the original credential and set the existing delivery flag.
pub(super) fn publish_credential(runtime: &mut MemoryRuntime, credential: &CredentialPlan) {
    runtime.credential = Some(credential.clone());
    runtime.credential_delivered = true;
}

pub(super) fn bootstrap(
    runtime: &mut MemoryRuntime,
    request: &BootstrapRuntimePayload,
    refuse_source: impl FnOnce() -> crate::Result<()>,
) -> crate::Result<BootstrapRuntimeReceipt> {
    validate_replacement(runtime, &request.credential)?;
    validate_commands(&request.install)?;
    let default_workspace = if runtime.installation_ready {
        if runtime.bootstrap_operation.as_deref() != Some(request.rt_op_id.as_str()) {
            return Err(AdapterError::OperationIdentityConflict(
                "runtime bootstrap already completed".into(),
            ));
        }
        runtime
            .workspaces
            .get(&request.default_workspace.name)
            .filter(|workspace| workspace.workspace_id == request.default_workspace.workspace_id)
            .cloned()
            .ok_or_else(|| {
                AdapterError::OperationIdentityConflict("bootstrap workspace was superseded".into())
            })?
    } else {
        let workspace = workspace::plan(runtime, &request.default_workspace)?;
        refuse_source()?;
        workspace
    };
    let install_commands = successful_commands(&request.install.commands);
    // Publish both readiness and the directory only after all stages succeed.
    runtime
        .workspaces
        .insert(default_workspace.name.clone(), default_workspace.clone());
    runtime.installation_ready = true;
    runtime.bootstrap_operation = Some(request.rt_op_id.clone());
    publish_credential(runtime, &request.credential);
    Ok(BootstrapRuntimeReceipt {
        rt_op_id: request.rt_op_id.clone(),
        default_workspace,
        install_commands,
    })
}

pub(super) fn restore_and_reopen(
    runtime: &mut MemoryRuntime,
    request: &RestoreAndReopenBatchPayload,
    fence: u64,
) -> crate::Result<RestoreAndReopenBatchReceipt> {
    if !runtime.installation_ready {
        return Err(AdapterError::Rejected(
            "invalid retained reopen batch".into(),
        ));
    }
    super::state::validate_reopen_batch(runtime, &request.agents)?;
    validate_replacement(runtime, &request.credential)?;

    // Validate every tombstone before making any changes.
    let identity = runtime_identity(runtime)?;
    let protected_paths: Vec<_> = request
        .agents
        .iter()
        .flat_map(|agent| [&agent.cwd, &agent.home])
        .chain(
            runtime
                .worktrees
                .values()
                .filter(|resource| {
                    runtime
                        .agents
                        .get(&resource.agent_id)
                        .is_some_and(|agent| agent.running)
                })
                .flat_map(|resource| [&resource.worktree_path, &resource.home]),
        )
        .collect();
    let mut tombstones = Vec::new();
    for entry in &request.pending_dir_tombstones {
        if let Some(target) = tombstone(runtime, &identity.home_identity, entry)? {
            if protected_paths
                .iter()
                .any(|protected| Path::new(protected).starts_with(&entry.path))
            {
                return Err(AdapterError::Rejected(
                    "tombstone overlaps a retained or live slot".into(),
                ));
            }
            tombstones.push(target);
        }
    }
    for target in tombstones {
        match target {
            Tombstone::Workspace(name) => {
                runtime
                    .worktrees
                    .retain(|(workspace, _), _| workspace != name);
                workspace::retire(runtime, name);
            }
            Tombstone::Worktree(workspace, name) => {
                runtime.worktrees.remove(&(workspace.into(), name.into()));
            }
            Tombstone::Agent(slot) => {
                runtime.homes.remove(&crate::AgentSlot::new(slot));
            }
        }
    }
    publish_credential(runtime, &request.credential);
    Ok(RestoreAndReopenBatchReceipt {
        rt_op_id: request.rt_op_id.clone(),
        agents: request
            .agents
            .iter()
            .map(
                |agent| match process::reopen(runtime, &request.rt_op_id, agent, fence) {
                    Ok(reopened) => AgentReopenOutcome::Reopened(reopened),
                    Err(error) => AgentReopenOutcome::AgentFault(AgentFault {
                        agent_id: agent.agent_id.clone(),
                        code: "agent_reopen_failed".into(),
                        detail: error.to_string(),
                    }),
                },
            )
            .collect(),
    })
}

enum Tombstone<'a> {
    Workspace(&'a str),
    Worktree(&'a str, &'a str),
    Agent(&'a str),
}

fn tombstone<'a>(
    runtime: &MemoryRuntime,
    home_identity: &str,
    entry: &'a RetainedDirectoryTombstone,
) -> crate::Result<Option<Tombstone<'a>>> {
    if entry.home_identity != home_identity {
        return Err(AdapterError::Rejected(
            "tombstone names another retained home".into(),
        ));
    }
    let incarnation = &entry.incarnation_id;
    if !safe_identity(incarnation) {
        return Err(AdapterError::Rejected(
            "invalid retained directory incarnation".into(),
        ));
    }
    let parts = entry
        .path
        .strip_prefix(runtime_home(runtime))
        .and_then(|suffix| suffix.strip_prefix('/'))
        .map(|relative| relative.split('/').collect::<Vec<_>>());
    match parts.as_deref() {
        Some([name]) if safe_identity(name) => Ok(runtime
            .workspaces
            .get(*name)
            .filter(|workspace| workspace.workspace_id == *incarnation)
            .map(|_| Tombstone::Workspace(name))),
        Some([workspace, ".worktrees", name])
            if safe_identity(workspace) && safe_identity(name) =>
        {
            let Some(resource) = runtime
                .worktrees
                .get(&((*workspace).into(), (*name).into()))
            else {
                return Ok(None);
            };
            if !super::state::valid_sha256(incarnation) {
                return Err(AdapterError::Rejected(
                    "worktree tombstone lacks its materialization key".into(),
                ));
            }
            let current =
                super::super::agent_resources::worktree_branch_operation(name, &resource.branch)
                    .ok_or_else(|| {
                        AdapterError::Rejected("worktree incarnation is unconfirmed".into())
                    })?;
            Ok((current == incarnation).then_some(Tombstone::Worktree(workspace, name)))
        }
        Some([".cma", "agents", slot, "home"]) if *slot == incarnation => Ok(runtime
            .homes
            .contains_key(&crate::AgentSlot::new(*slot))
            .then_some(Tombstone::Agent(slot))),
        _ => Err(AdapterError::Rejected(
            "invalid retained directory tombstone".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{lifecycle_tests, state};
    use crate::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
    use crate::wire::{v4, FencedRequest};
    use crate::{AdapterError, RuntimeCredential, SandboxAdapter};

    #[tokio::test]
    async fn rotation_replays_only_for_the_bound_receiver_and_credential_revision() {
        let (adapter, backend, handle, receiver) = lifecycle_tests::fixture().await;
        backend.record_credential_requests();
        let bootstrap = lifecycle_tests::bootstrap_request(&receiver, "fixture-initial-credential");
        let first = adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        assert_eq!(
            backend.bootstrap_requests(),
            vec![(handle.clone(), bootstrap.clone())]
        );
        assert_eq!(
            backend
                .exchange_mutation(&handle, &HostedMutation::Bootstrap(bootstrap))
                .await
                .unwrap(),
            HostedMutationReceipt::Bootstrap(first)
        );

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
        assert_eq!(
            backend.rotate_credential_requests(),
            vec![(handle.clone(), rotation.clone())]
        );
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
        let mut changed_replay = rotation.clone();
        changed_replay.request.credential.custody_generation = Some(3);
        assert!(matches!(
            adapter.rotate_credential(&handle, &changed_replay).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));

        let installed = &rotation.request.credential;
        for (fence, generation, value, refusal) in [
            (
                6_u64,
                Some(1),
                installed.value.clone(),
                "credential custody generation moved backwards",
            ),
            (
                7,
                Some(2),
                RuntimeCredential::new("fixture-other-value"),
                "credential custody generation was reused with another value or route",
            ),
            (
                8,
                None,
                installed.value.clone(),
                "credential generation is required for replacement",
            ),
        ] {
            let mut changed = rotation.clone();
            changed.authority_fence = fence;
            changed.provenance.as_mut().unwrap().originating_fence = fence;
            changed.request.rt_op_id = state::digest(&fence.to_be_bytes());
            changed.request.credential.custody_generation = generation;
            changed.request.credential.value = value;
            assert_eq!(
                adapter.rotate_credential(&handle, &changed).await,
                Err(AdapterError::Rejected(refusal.into()))
            );
            let runtimes = backend.runtimes.lock().await;
            let runtime = &runtimes[&handle];
            assert!(runtime.credential_delivered);
            assert_eq!(runtime.credential.as_ref(), Some(installed));
        }
    }
}

#[cfg(test)]
mod takeover_tests {
    use super::super::{
        lifecycle_tests::{bootstrap_request, credential, envelope, fixture, open},
        state,
    };
    use crate::wire::v4::{AgentReopenOutcome, RestoreAndReopenBatchPayload};
    use crate::{AdapterError, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_successor_boot_reestablishes_bootstrap_and_batch_once() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let mut bootstrap = bootstrap_request(&receiver, "fixture-successor-bootstrap");
        let original = adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let reboot = |boot: char| {
            let backend = &backend;
            let handle = &handle;
            async move {
                let mut runtimes = backend.runtimes.lock().await;
                let runtime = runtimes.get_mut(handle).unwrap();
                runtime.boot_id = boot.to_string().repeat(32);
                runtime.credential = None;
                runtime.credential_delivered = false;
                runtime.agents.clear();
                state::runtime_identity(runtime).unwrap()
            }
        };
        let next = reboot('b').await;
        bootstrap.provenance.as_mut().unwrap().runtime = next.clone();
        assert!(matches!(
            adapter.bootstrap_runtime(&handle, &bootstrap).await,
            Err(AdapterError::Rejected(_))
        ));
        assert!(
            !backend
                .snapshot(&handle)
                .await
                .unwrap()
                .credential_delivered
        );
        bootstrap.authority_fence += 1;
        backend.lose_next_lifecycle_response(&handle, &bootstrap.request.rt_op_id);
        assert!(matches!(
            adapter.bootstrap_runtime(&handle, &bootstrap).await,
            Err(AdapterError::Unavailable(_))
        ));
        assert!(
            backend
                .snapshot(&handle)
                .await
                .unwrap()
                .credential_delivered
        );
        let replay = adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        assert_eq!(replay.receipt, original.receipt);
        assert_eq!(backend.snapshot(&handle).await.unwrap().workspaces.len(), 1);

        let (agent, _) = open(&adapter, &handle, &next, "restore").await;
        backend
            .runtimes
            .lock()
            .await
            .get_mut(&handle)
            .unwrap()
            .agents
            .clear();
        let mut batch = envelope(
            &next,
            None,
            5,
            RestoreAndReopenBatchPayload {
                rt_op_id: state::digest(b"fixture-successor-batch"),
                credential: credential(),
                pending_dir_tombstones: vec![],
                agents: vec![agent],
            },
        );
        let first = adapter
            .restore_and_reopen_batch(&handle, &batch)
            .await
            .unwrap();
        assert!(matches!(
            first.receipt.agents.as_slice(),
            [AgentReopenOutcome::Reopened(_)]
        ));
        batch.provenance.as_mut().unwrap().runtime = reboot('c').await;
        assert!(matches!(
            adapter.restore_and_reopen_batch(&handle, &batch).await,
            Err(AdapterError::Rejected(_))
        ));
        assert!(backend.snapshot(&handle).await.unwrap().agents.is_empty());
        batch.authority_fence += 1;
        let restored = adapter
            .restore_and_reopen_batch(&handle, &batch)
            .await
            .unwrap();
        assert_eq!(restored.receipt, first.receipt);
        let snapshot = backend.snapshot(&handle).await.unwrap();
        assert!(snapshot.credential_delivered);
        assert_eq!(snapshot.agents.len(), 1);
        assert_eq!(
            adapter
                .restore_and_reopen_batch(&handle, &batch)
                .await
                .unwrap(),
            restored
        );
        assert_eq!(backend.snapshot(&handle).await.unwrap(), snapshot);
    }
}
    };
}
