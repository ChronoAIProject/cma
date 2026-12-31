//! Credential-free native preparation. Persist every returned state before its next effect.

use cma_pools::prepared_completion::{
    PreparedCompletion, PreparedCompletionState, PreparedFailureKind,
};
use cma_pools::prepared_plan_set::PreparedPlans as PoolsPreparedPlans;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{AgentProvider, ModelAccess, WorkspaceLocation};
use layer2_core::sandbox::WarmSandbox;
use layer2_core::sandbox::WarmSandboxState;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
use layer3_adapter::wire::v4::{
    BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeRequest, CommandPlan,
    MutationProvenance, RuntimeIdentity,
};
use layer3_adapter::AdapterError;
use layer3_adapter::{
    HomeVolumePolicy, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatusRequest, SandboxAdapter, SandboxSpec,
};

mod hierarchy;
mod ready;
mod retirement;
mod worker;
pub(crate) mod worker_v2;
mod worker_v2_port;
use crate::store::native_prepared::{NativePreparedPlan, NativePreparedWorkspaceProof};

pub(crate) type PreparedPlans = PoolsPreparedPlans<NativePreparedPlan>;
pub(crate) use hierarchy::prepared_worktree_branch;
pub(super) use hierarchy::{prepared_create_request, verify_prepared_create_receipt};
pub(super) use retirement::release_idle_transport;
pub(crate) use retirement::retire_step;
pub(crate) use worker::PreparedReservationRunner;

pub(super) fn complete_step(
    original: &WarmSandbox,
    original_proof: Option<&NativePreparedWorkspaceProof>,
    result: layer3_adapter::Result<(WarmSandbox, Option<NativePreparedWorkspaceProof>)>,
) -> (WarmSandbox, Option<NativePreparedWorkspaceProof>, u64) {
    let failed = result.is_err();
    let outcome = result
        .map(|(next, proof)| (completion_state(next.state), (next, proof)))
        .map_err(|error| match error {
            AdapterError::RuntimeStartupHold(_) => PreparedFailureKind::RuntimeStartupHold,
            AdapterError::Unavailable(_) => PreparedFailureKind::Unavailable,
            AdapterError::NativeClaimNotReady(_) => PreparedFailureKind::NativeClaimNotReady,
            _ => PreparedFailureKind::Other,
        });
    let plan =
        cma_pools::prepared_completion::complete_step(completion_state(original.state), outcome);
    if failed {
        let retry = matches!(&plan, PreparedCompletion::Retry { .. });
        // Runtime error details can contain output. Log only safe identity and disposition.
        tracing::warn!(sandbox_id = %original.id, retry, "native preparation effect deferred");
    }
    match plan {
        PreparedCompletion::Publish {
            value: (next, proof),
            after_seconds,
        } => (next, proof, after_seconds),
        PreparedCompletion::Retry { after_seconds } => {
            (original.clone(), original_proof.cloned(), after_seconds)
        }
        PreparedCompletion::Retire { after_seconds } => {
            let mut next = original.clone();
            next.state = WarmSandboxState::Retiring;
            (next, None, after_seconds)
        }
    }
}

fn completion_state(state: WarmSandboxState) -> PreparedCompletionState {
    match state {
        WarmSandboxState::Preparing => PreparedCompletionState::Preparing,
        WarmSandboxState::Bootstrapping => PreparedCompletionState::Bootstrapping,
        WarmSandboxState::Ready => PreparedCompletionState::Ready,
        WarmSandboxState::Claimed => PreparedCompletionState::Claimed,
        WarmSandboxState::Retiring => PreparedCompletionState::Retiring,
        WarmSandboxState::Retired => PreparedCompletionState::Retired,
    }
}

/// The durable caller owns target bounds, leases, retries, and publication.
/// This engine never allocates an owner credential or dispatches a prompt.
#[cfg(test)]
pub(crate) async fn prepare_step(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: &HomeVolumePolicy,
) -> layer3_adapter::Result<WarmSandbox> {
    prepare_step_at_fence(adapter, deployment_id, record, home_policy, 1).await
}

#[cfg(test)]
pub(crate) async fn prepare_step_at_fence(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: &HomeVolumePolicy,
    write_fence: u64,
) -> layer3_adapter::Result<WarmSandbox> {
    let op = format!("native-preparation:{}", record.id);
    let authority = PreparationAuthority {
        operation_id: &op,
        originating_fence: 1,
        write_fence,
    };
    prepare_claim(adapter, deployment_id, record, home_policy, authority, None)
        .await
        .map(|(next, _)| next)
}

#[cfg(test)]
pub(crate) async fn prepare_step_with_proof(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: &HomeVolumePolicy,
    workspace_proof: Option<NativePreparedWorkspaceProof>,
) -> layer3_adapter::Result<(WarmSandbox, Option<NativePreparedWorkspaceProof>)> {
    let op = format!("native-preparation:{}", record.id);
    let authority = PreparationAuthority {
        operation_id: &op,
        originating_fence: 1,
        write_fence: 1,
    };
    prepare_claim(
        adapter,
        deployment_id,
        record,
        home_policy,
        authority,
        workspace_proof,
    )
    .await
}

#[derive(Clone, Copy)]
struct PreparationAuthority<'a> {
    operation_id: &'a str,
    originating_fence: u64,
    write_fence: u64,
}

async fn prepare_claim(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: &HomeVolumePolicy,
    authority: PreparationAuthority<'_>,
    mut workspace_proof: Option<NativePreparedWorkspaceProof>,
) -> layer3_adapter::Result<(WarmSandbox, Option<NativePreparedWorkspaceProof>)> {
    if let Some(proof) = &workspace_proof {
        proof
            .validate(record)
            .map_err(|e| rejected(&e.to_string()))?;
    }
    let next = prepare_step_inner(
        adapter,
        deployment_id,
        record,
        home_policy,
        authority,
        &mut workspace_proof,
    )
    .await?;
    if next.state == WarmSandboxState::Retiring {
        workspace_proof = None;
    }
    if matches!(
        next.state,
        WarmSandboxState::Ready | WarmSandboxState::Retiring
    ) && record.state != WarmSandboxState::Ready
    {
        release_idle_transport(adapter, &next).await;
    }
    if let Some(proof) = &workspace_proof {
        proof
            .validate(&next)
            .map_err(|e| rejected(&e.to_string()))?;
    }
    Ok((next, workspace_proof))
}

async fn prepare_step_inner(
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    record: &WarmSandbox,
    home_policy: &HomeVolumePolicy,
    authority: PreparationAuthority<'_>,
    workspace_proof: &mut Option<NativePreparedWorkspaceProof>,
) -> layer3_adapter::Result<WarmSandbox> {
    validate_plan(record)?;
    if record
        .home
        .as_ref()
        .is_some_and(|home| &home.request.policy != home_policy)
    {
        return Err(rejected("prepared Home policy changed"));
    }
    if !matches!(
        record.state,
        WarmSandboxState::Preparing | WarmSandboxState::Bootstrapping | WarmSandboxState::Ready
    ) {
        return Err(rejected(
            "native preparation no longer owns this reservation",
        ));
    }
    let mut next = record.clone();
    let mut spec = spec(record, deployment_id);
    if record.state == WarmSandboxState::Preparing {
        let home = match record.home.as_deref() {
            #[cfg(test)]
            None => {
                let home = SandboxHome::reserve(&record.id, home_policy.clone())
                    .map_err(|e| rejected(&e.to_string()))?;
                // Prepared work was admitted against its durable plan's release.
                let request = RuntimeProvisionRequest::new(1, spec).with_released(
                    layer3_adapter::ReleasedRuntime {
                        revision: 0,
                        agent: record.plan.runtime_version.clone(),
                        machine: None,
                        lane_revisions: None,
                    },
                );
                let home = super::home_native::reserve(adapter, &request, home).await?;
                if home.native_pool.is_none() {
                    return Err(rejected(
                        "prepared capacity requires a native pool reservation",
                    ));
                }
                next.home = Some(Box::new(home));
                return Ok(next);
            }
            #[cfg(not(test))]
            None => return Err(rejected("prepared v2 reservation has no detached Home")),
            Some(home) => home,
        };
        if home.native_pool.is_none() {
            return Err(rejected("prepared native home authority changed"));
        }
        if let Some(home) =
            super::home::next_home(adapter, &record.id, Some(home), Some(home_policy)).await?
        {
            next.home = Some(Box::new(home));
            return Ok(next);
        }
        spec.home_volume = record
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .map(Box::new);
        let request = RuntimeProvisionRequest::new(1, spec.clone()).with_native_allocation_key(
            DeterministicKeyTree::runtime_allocation_name(record.id.as_str()),
        );
        let handle = adapter.provision_runtime(&request).await?;
        let status =
            super::runtime_attachment::provisioned_runtime_status(adapter, &spec, &handle, 1)
                .await?
                .ok_or_else(|| rejected("prepared native process identity is missing"))?;
        if status.credential_ready || status.restore_pending || status.agent_processes != 0 {
            return Err(rejected(
                "new prepared native runtime already contains owner state",
            ));
        }
        next.runtime = Some(RuntimeBinding {
            boot_id: Some(status.boot_id),
            runtime_id: handle.0,
            runtime_version: record.plan.runtime_version.clone(),
            provision_generation: Some(1),
            bound_at: layer2_core::now_rfc3339(),
        });
        next.state = WarmSandboxState::Bootstrapping;
        return Ok(next);
    }

    if record.state == WarmSandboxState::Ready {
        if !ready::verify(adapter, record, &spec, authority).await? {
            next.state = WarmSandboxState::Retiring;
        }
        return Ok(next);
    }
    let Some(handle) = verify_runtime(adapter, record, &spec).await? else {
        next.state = WarmSandboxState::Retiring;
        return Ok(next);
    };
    if record.installed_request_sha256.is_none() {
        next.installed_request_sha256 =
            Some(bootstrap_prepared(adapter, &handle, record, authority).await?);
        return Ok(next);
    }
    hierarchy::prepare_step(adapter, &mut next, &handle, authority, workspace_proof).await?;
    Ok(next)
}

async fn bootstrap_prepared(
    adapter: &dyn SandboxAdapter,
    handle: &RuntimeHandle,
    record: &WarmSandbox,
    authority: PreparationAuthority<'_>,
) -> layer3_adapter::Result<String> {
    let invalid = || rejected("prepared Bootstrap requires exact admitted authority");
    if authority.operation_id.is_empty()
        || authority.originating_fence == 0
        || authority.write_fence < authority.originating_fence
    {
        return Err(invalid());
    }
    let keys = DeterministicKeyTree::new(
        record.id.as_str(),
        authority.operation_id,
        authority.originating_fence,
    );
    let execution = record.plan.execution;
    let request = BootstrapPreparedRuntimeRequest::new_v4(
        authority.write_fence,
        BootstrapPreparedRuntimePayload {
            rt_op_id: keys
                .supervisor_operation_key("bootstrap_prepared_runtime")
                .to_string(),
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
            originating_fence: authority.originating_fence,
            runtime: prepared_runtime_identity(record)?,
            workspace_id: None,
        },
    );
    let response = adapter.bootstrap_prepared_runtime(handle, &request).await?;
    let receipt = response.receipt;
    let valid_digest = |digest: &str| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    };
    if response.authority_fence != authority.write_fence
        || receipt.rt_op_id != request.request.rt_op_id
        || receipt.install_request_sha256 != installation_digest(&request.request.install)
        || receipt.install_commands.len() != request.request.install.commands.len()
        || receipt
            .install_commands
            .iter()
            .enumerate()
            .any(|(index, command)| {
                command.index as usize != index
                    || command.exit_code != 0
                    || !valid_digest(&command.stdout_sha256)
                    || !valid_digest(&command.stderr_sha256)
            })
    {
        return Err(rejected(
            "prepared Bootstrap receipt does not prove installation",
        ));
    }
    Ok(receipt.install_request_sha256)
}

pub(super) fn installation_digest(plan: &CommandPlan) -> String {
    use sha2::{Digest, Sha256};

    // Match the runtime's durable installation intent.
    let mut digest = Sha256::new();
    digest.update(b"chrono.install.request.v2\0");
    digest.update(plan.timeout_seconds.to_be_bytes());
    digest.update(plan.total_timeout_seconds.to_be_bytes());
    digest.update(plan.output_limit_bytes.to_be_bytes());
    let length = |value: usize| u32::try_from(value).unwrap_or(u32::MAX).to_be_bytes();
    digest.update(length(plan.commands.len()));
    for command in &plan.commands {
        digest.update(length(command.len()));
        digest.update(command.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

fn prepared_runtime_identity(record: &WarmSandbox) -> layer3_adapter::Result<RuntimeIdentity> {
    let invalid = || rejected("prepared effect requires the bound runtime and home");
    let binding = record.runtime.as_ref().ok_or_else(invalid)?;
    let generation = binding
        .provision_generation
        .filter(|generation| *generation > 0)
        .ok_or_else(invalid)?;
    let boot_id = binding
        .boot_id
        .clone()
        .filter(|_| binding.valid_boot_id())
        .ok_or_else(invalid)?;
    let home = record
        .home
        .as_deref()
        .and_then(SandboxHome::attachment)
        .ok_or_else(invalid)?;
    Ok(RuntimeIdentity {
        sandbox_id: record.id.to_string(),
        generation,
        home_identity: home.identity()?,
        boot_id,
    })
}

fn spec(record: &WarmSandbox, deployment_id: &str) -> SandboxSpec {
    let mut spec = super::runtime_mapping::environment_spec(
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
    // Admission retains None in the default profile but pins the selected
    // native pool image into sandbox_spec. Preparation must render the same image.
    if spec.runtime_image.is_none() {
        spec.runtime_image = record
            .home
            .as_ref()
            .and_then(|home| home.native_pool.as_ref())
            .map(|native| native.request.pool.spec.image.uri.clone());
    }
    spec
}

async fn verify_runtime(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    spec: &SandboxSpec,
) -> layer3_adapter::Result<Option<RuntimeHandle>> {
    let runtime = record
        .runtime
        .as_ref()
        .ok_or_else(|| rejected("prepared runtime missing"))?;
    let handle = RuntimeHandle::new(&runtime.runtime_id);
    let request = RuntimeAdoptionRequest::new(1, handle.clone(), spec.clone())
        .with_expected_image(&record.plan.runtime_version);
    let Some(inspected) = adapter.inspect_runtime(&request).await? else {
        return Ok(None);
    };
    let observed = &inspected.observation;
    if observed.handle != handle
        || observed.sandbox_id != record.id.as_str()
        || observed.generation != 1
        || !observed.lifecycle.is_running()
    {
        return Err(rejected("prepared runtime observation changed"));
    }
    let status = inspected
        .status
        .ok_or_else(|| rejected("prepared runtime process identity missing"))?;
    let home = spec
        .home_volume
        .as_ref()
        .ok_or_else(|| rejected("prepared runtime process identity missing"))?;
    status.validate_for(&RuntimeStatusRequest {
        sandbox_id: record.id.to_string(),
        generation: 1,
        home_identity: home.identity()?,
    })?;
    let agents = record.workspaces[0]
        .agents
        .iter()
        .filter(|agent| agent.conversation_id.is_some())
        .count();
    if runtime.boot_id.as_ref() != Some(&status.boot_id)
        || status.credential_ready
        || status.restore_pending
        || (record.installed_request_sha256.is_some() && !status.installation_ready)
        || usize::from(status.agent_processes) != agents
    {
        return Ok(None);
    }
    if record.state == WarmSandboxState::Bootstrapping && record.workspaces[0].is_ready() {
        tracing::info!(
            sandbox_id = %record.id,
            boot_id = %status.boot_id,
            installation_ready = status.installation_ready,
            credential_ready = status.credential_ready,
            restore_pending = status.restore_pending,
            agent_processes = status.agent_processes,
            conversation_id = record.workspaces[0].agents[0].conversation_id.as_deref(),
            "native prepared hierarchy verified"
        );
    }
    Ok(Some(handle))
}

fn validate_plan(record: &WarmSandbox) -> layer3_adapter::Result<()> {
    record.validate().map_err(|e| rejected(&e.to_string()))?;
    let sandbox = &record.plan.profile.content;
    let [workspace] = record.plan.workspaces.as_slice() else {
        return Err(rejected("native prepared plan requires one workspace"));
    };
    let [agent] = workspace.agents.as_slice() else {
        return Err(rejected("native prepared plan requires one Agent"));
    };
    if sandbox.agent_provider != AgentProvider::Codex
        || sandbox.model_access != ModelAccess::ChronoaiManaged
        || !sandbox.software_install_commands.is_empty()
        || !valid_environment(sandbox)
        || !workspace.profile.content.setup_commands.is_empty()
        || !matches!(&workspace.profile.content.location, WorkspaceLocation::Directory { name } if name == "workspace")
        || workspace.profile.content.workspace_name().ok().as_deref() != Some("workspace")
        || !agent.content.skills.is_empty()
        || !crate::agent_lifecycle::guidance::is_prepared_prompt(&agent.content.system_prompt)
    {
        return Err(rejected(
            "native prepared plan is outside managed empty-workspace defaults",
        ));
    }
    Ok(())
}

pub(crate) fn valid_environment(profile: &layer2_core::profiles::SandboxProfileContent) -> bool {
    match profile.environment_variables.as_slice() {
        [] => true,
        [entry] => {
            entry.name == "CMA_MACHINE_INCLUDED"
                && entry.value == "1"
                && profile.runtime_image.is_some()
        }
        _ => false,
    }
}

fn rejected(message: &str) -> AdapterError {
    AdapterError::Rejected(message.into())
}
