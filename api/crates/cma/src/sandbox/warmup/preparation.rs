//! Historical preparation fixtures; production only retires legacy warm records.
use crate::sandbox::runtime_mapping::environment_spec;
use layer2_core::now_rfc3339;
use layer2_core::sandbox::{RuntimeBinding, WarmSandbox, WarmSandboxState};
use layer2_core::{DeterministicKeyTree, SandboxId};
use layer3_adapter::wire::v4::{
    BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeRequest, CommandPlan,
    MutationProvenance, RuntimeIdentity,
};
use layer3_adapter::{AdapterError, RuntimeAdoptionRequest, RuntimeHandle, SandboxAdapter};

pub(super) fn effect_key(sandbox: &SandboxId, action: &str) -> String {
    DeterministicKeyTree::new(sandbox.as_str(), "legacy-warm-fixture", 1)
        .supervisor_operation_key(action)
        .to_string()
}

pub(super) fn runtime_identity(record: &WarmSandbox) -> layer3_adapter::Result<RuntimeIdentity> {
    let missing =
        || AdapterError::Rejected("warm fixture requires a verified runtime and Home".into());
    let runtime = record.runtime.as_ref().ok_or_else(missing)?;
    let home = record
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(missing)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|_| runtime.valid_boot_id())
        .ok_or_else(missing)?;
    Ok(RuntimeIdentity {
        sandbox_id: record.id.to_string(),
        generation: runtime.provision_generation.ok_or_else(missing)?,
        home_identity: home.identity()?,
        boot_id,
    })
}

pub(in crate::sandbox) async fn prepare_environment(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: Option<&layer3_adapter::HomeVolumePolicy>,
) -> Result<WarmSandbox, layer3_adapter::AdapterError> {
    let mut next = record.clone();
    let mut spec = environment_spec(
        &record.id,
        &record.plan.profile,
        &record.plan.reaches,
        deployment_id,
    );
    spec.home_volume = record
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .map(Box::new);
    match record.state {
        WarmSandboxState::Preparing => {
            if let Some(home) = crate::sandbox::home::next_home(
                adapter,
                &record.id,
                record.home.as_deref(),
                home_policy,
            )
            .await?
            {
                next.home = Some(Box::new(home));
                return Ok(next);
            }
            let handle = adapter.provision(&spec).await?;
            let boot_id = crate::sandbox::runtime_attachment::provisioned_runtime_status(
                adapter, &spec, &handle, 1,
            )
            .await?
            .map(|status| status.boot_id);
            next.runtime = Some(RuntimeBinding {
                boot_id,
                runtime_id: handle.0,
                runtime_version: record.plan.runtime_version.clone(),
                provision_generation: Some(1),
                bound_at: now_rfc3339(),
            });
            next.state = WarmSandboxState::Bootstrapping;
        }
        WarmSandboxState::Bootstrapping | WarmSandboxState::Ready => {
            let runtime = record.runtime.as_ref().ok_or_else(|| {
                layer3_adapter::AdapterError::Rejected("warm runtime binding missing".into())
            })?;
            let handle = RuntimeHandle::new(&runtime.runtime_id);
            let adoption = RuntimeAdoptionRequest::new(1, handle.clone(), spec.clone())
                .with_expected_image(&record.plan.runtime_version);
            if adapter.adopt_runtime(&adoption).await?.is_none() {
                next.state = WarmSandboxState::Retiring;
                return Ok(next);
            }
            if let Some(status) = crate::sandbox::runtime_attachment::provisioned_runtime_status(
                adapter, &spec, &handle, 1,
            )
            .await?
            {
                if runtime.boot_id.as_ref() != Some(&status.boot_id)
                    || status.credential_ready
                    || usize::from(status.agent_processes)
                        != record
                            .workspaces
                            .iter()
                            .flat_map(|workspace| &workspace.agents)
                            .filter(|agent| agent.conversation_id.is_some())
                            .count()
                    || status.restore_pending
                {
                    next.state = WarmSandboxState::Retiring;
                    return Ok(next);
                }
            }
            if record.installed_request_sha256.is_none() {
                let execution = record.plan.execution;
                let request = BootstrapPreparedRuntimeRequest::new_v4(
                    1,
                    BootstrapPreparedRuntimePayload {
                        rt_op_id: effect_key(&record.id, "bootstrap_prepared_runtime"),
                        install: CommandPlan {
                            commands: record
                                .plan
                                .profile
                                .content
                                .software_install_commands
                                .clone(),
                            timeout_seconds: execution.command_timeout_seconds,
                            total_timeout_seconds: execution.total_timeout_seconds,
                            output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                        },
                    },
                    MutationProvenance {
                        originating_fence: 1,
                        runtime: runtime_identity(record)?,
                        workspace_id: None,
                    },
                );
                let response = adapter
                    .bootstrap_prepared_runtime(&handle, &request)
                    .await?;
                let receipt = response.receipt;
                if response.authority_fence != request.authority_fence
                    || receipt.rt_op_id != request.request.rt_op_id
                    || receipt.install_request_sha256
                        != crate::sandbox::native_prepared::installation_digest(
                            &request.request.install,
                        )
                    || receipt.install_commands.len() != request.request.install.commands.len()
                    || receipt
                        .install_commands
                        .iter()
                        .enumerate()
                        .any(|(index, command)| {
                            command.index as usize != index || command.exit_code != 0
                        })
                {
                    return Err(AdapterError::Rejected(
                        "warm installation receipt does not prove completion".into(),
                    ));
                }
                next.installed_request_sha256 = Some(receipt.install_request_sha256);
            } else if record.state == WarmSandboxState::Ready {
                super::hierarchy::verify_sessions(adapter, record).await?;
            }
            if record.workspaces.is_empty() {
                next.state = WarmSandboxState::Ready;
            }
        }
        WarmSandboxState::Retiring => return super::retire_environment(adapter, record).await,
        WarmSandboxState::Claimed | WarmSandboxState::Retired => (),
    }
    Ok(next)
}
