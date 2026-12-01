//! Transfer an exact installation proof while adopting the initial runtime.
use std::time::SystemTime;

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxStatus, SandboxStoreError, SandboxWorkStep,
};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, BootstrapRuntimeResponse, CommandPlan,
    CredentialPlan, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeCredential, RuntimeHandle, RuntimeStatusRequest,
};

use super::fenced_timeout::{OperationContext, OperationResource, PhaseBError};
use super::{support::adapter_failure, SandboxWorker};
use crate::sandbox::{
    credential::CredentialMaterial, runtime_attachment::validate_bound_inspection,
    runtime_mapping::sandbox_spec,
};
use crate::store::MongoSandboxStore;

fn cold_bootstrap_request(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    credential: CredentialPlan,
    workspace: WorkspacePlan,
) -> layer3_adapter::Result<BootstrapRuntimeRequest> {
    let invalid =
        || AdapterError::Rejected("cold bootstrap requires exact create authority".into());
    let lease = &ctx.lease;
    if sandbox.status != SandboxStatus::Provisioning
        || ctx.sandbox_id != sandbox.id
        || ctx.resource != OperationResource::Sandbox
        || lease.op_kind != MajorOpKind::ProvisionSandbox
        || lease.phase != OpExecPhase::Executing
        || lease.originating_fence() == 0
        || lease.originating_fence() > lease.op_fence
        || lease.op_id.is_empty()
        || credential.custody_generation != Some(1)
    {
        return Err(invalid());
    }

    let binding = sandbox.runtime.as_ref().ok_or_else(invalid)?;
    let boot_id = binding
        .boot_id
        .as_ref()
        .filter(|_| binding.valid_boot_id())
        .ok_or_else(invalid)?;
    let generation = ctx.runtime_generation;
    if binding.provision_generation != Some(generation) {
        return Err(invalid());
    }
    let home = sandbox.lifecycle.home.as_ref().ok_or_else(invalid)?;
    home.validate(&sandbox.id).map_err(|_| invalid())?;
    let target = RuntimeStatusRequest {
        sandbox_id: sandbox.id.to_string(),
        generation,
        home_identity: home.attachment().ok_or_else(invalid)?.identity()?,
    };
    target.validate()?;
    let receiver = RuntimeIdentity {
        sandbox_id: target.sandbox_id,
        generation: target.generation,
        home_identity: target.home_identity,
        boot_id: boot_id.clone(),
    };
    let execution = sandbox.work.execution.ok_or_else(invalid)?;
    execution.validate().map_err(|_| invalid())?;
    if workspace.clone_depth != execution.clone_depth {
        return Err(invalid());
    }
    Ok(BootstrapRuntimeRequest::new_v4(
        lease.op_fence,
        BootstrapRuntimePayload {
            rt_op_id: ctx.keys().supervisor_operation_key("bootstrap").to_string(),
            credential,
            install: CommandPlan {
                commands: sandbox.profile.content.software_install_commands.clone(),
                timeout_seconds: execution.command_timeout_seconds,
                total_timeout_seconds: execution.total_timeout_seconds,
                output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
            },
            default_workspace: workspace,
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: receiver,
            workspace_id: None,
        },
    ))
}

fn require_cold_bootstrap_receipt(
    request: &BootstrapRuntimeRequest,
    response: &BootstrapRuntimeResponse,
) -> layer3_adapter::Result<()> {
    let receipt = &response.receipt;
    let workspace = &request.request.default_workspace;
    if response.authority_fence != request.authority_fence
        || receipt.rt_op_id != request.request.rt_op_id
        || receipt.default_workspace.workspace_id != workspace.workspace_id
        || receipt.default_workspace.name != workspace.name
        || receipt.install_commands.len() != request.request.install.commands.len()
        || receipt
            .install_commands
            .iter()
            .enumerate()
            .any(|(index, command)| command.index as usize != index || command.exit_code != 0)
    {
        return Err(AdapterError::Rejected(
            "Bootstrap receipt does not prove the admitted Sandbox startup".into(),
        ));
    }
    Ok(())
}

pub(super) fn bootstrap_credential(
    sandbox: &Sandbox,
    material: CredentialMaterial,
) -> layer3_adapter::Result<CredentialPlan> {
    if material.sandbox_id != sandbox.id
        || material.owner != sandbox.owner
        || material.source != sandbox.credential.source
        || material.authority.generation != 1
        || !material.matches_source()
        || !material.matches_connection(sandbox)
    {
        return Err(AdapterError::Rejected(
            "bootstrap credential custody does not match the admitted Sandbox".into(),
        ));
    }
    if material.source.is_managed() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let expiry = layer2_core::seconds_from_rfc3339(&material.authority.expires_at);
        let expected =
            layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
                .map_err(|_| AdapterError::Rejected("invalid admitted credential scope".into()))?;
        if material.authority.grant_fingerprint != expected
            || expiry.is_none_or(|expiry| {
                expiry
                    <= now
                        .as_secs()
                        .saturating_add(super::CREDENTIAL_EXPIRY_MARGIN.as_secs())
            })
        {
            return Err(AdapterError::Rejected(
                "bootstrap requires a current credential for the admitted scope".into(),
            ));
        }
    }
    Ok(CredentialPlan {
        value: RuntimeCredential::new(material.value.expose()),
        custody_generation: Some(material.authority.generation),
        github_route: material.github_route,
    })
}

/// The immutable profile keeps the qualified image selected by this creation
/// operation even after the released runtime advances.
pub(super) fn managed_desktop_creation_release(
    sandbox: &Sandbox,
) -> Option<layer3_adapter::ReleasedRuntime> {
    let image = sandbox.profile.content.runtime_image.clone()?;
    let (agent, machine) = match sandbox.lifecycle.runtime_image_origin {
        Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedDesktop) => (image, None),
        Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine) => {
            (String::new(), Some(image))
        }
        _ => return None,
    };
    Some(layer3_adapter::ReleasedRuntime {
        revision: 0,
        agent,
        machine,
        lane_revisions: None,
    })
}

impl SandboxWorker {
    /// Complete Phase B after the allocation and the issuer return their durable results.
    pub(in crate::sandbox) async fn execute_cold_bootstrap(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
    ) -> Result<
        (
            Sandbox,
            SandboxCredentialAuthority,
            BootstrapRuntimeResponse,
        ),
        PhaseBError,
    > {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        let retry = || PhaseBError::RetryAfter(std::time::Duration::from_millis(250));
        let current = store
            .read_executing_create(ctx)
            .await
            .map_err(|_| retry())?
            .ok_or(PhaseBError::CustodyLost)?;
        if current.runtime.is_none() {
            return Err(retry());
        }
        let authority = material.authority.clone();
        let response = self
            .bootstrap_initial_runtime(&current, ctx, workspace, material)
            .await
            .map_err(|error| match error {
                AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
                error => {
                    if adapter_failure(error).is_retryable() {
                        retry()
                    } else {
                        PhaseBError::Fatal
                    }
                }
            })?;
        Ok((current, authority, response))
    }

    /// Dispatch the owned Bootstrap only after admission, receiver binding and
    /// credential custody have been confirmed by the creation operation.
    async fn bootstrap_initial_runtime(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
    ) -> layer3_adapter::Result<BootstrapRuntimeResponse> {
        let credential = bootstrap_credential(sandbox, material)?;
        let request = cold_bootstrap_request(sandbox, ctx, credential, workspace)?;
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("bootstrap runtime binding is absent".into()))?;
        let response = self
            .dependencies
            .adapter
            .bootstrap_runtime(&RuntimeHandle::new(&binding.runtime_id), &request)
            .await?;
        require_cold_bootstrap_receipt(&request, &response)?;
        Ok(response)
    }

    pub(super) async fn initial_runtime_release(
        &self,
        sandbox: &Sandbox,
        spec: &layer3_adapter::SandboxSpec,
        generation: u64,
    ) -> Result<(Option<layer3_adapter::ReleasedRuntime>, String), SandboxStoreError> {
        let (mut released, mut runtime_version) = self.config.release_for(spec);
        let admitted = match managed_desktop_creation_release(sandbox) {
            Some(admitted) => Some(admitted),
            None => {
                self.dependencies
                    .store
                    .admitted_runtime_release(sandbox)
                    .await?
            }
        };
        if let Some(admitted) = admitted {
            match spec
                .runtime_image
                .as_deref()
                .filter(|image| !image.is_empty())
            {
                Some(image) if admitted.image(image).is_some() => {
                    return Ok((Some(admitted), runtime_version));
                }
                None if !admitted.agent.is_empty() => {
                    let version = admitted.agent.clone();
                    return Ok((Some(admitted), version));
                }
                _ => {}
            }
        }
        if spec.runtime_image.is_none()
            && released
                .as_ref()
                .is_some_and(|release| release.lane_revisions.is_some())
        {
            // Native pooled homes and explicit images already have a durable
            // pin. A legacy dispatch keeps the bootstrap image across restarts.
            runtime_version = self
                .dependencies
                .store
                .reserve_initial_runtime_image(sandbox, generation, &self.config.runtime_version)
                .await?;
            released = Some(layer3_adapter::ReleasedRuntime {
                revision: 0,
                agent: runtime_version.clone(),
                machine: None,
                lane_revisions: None,
            });
        }
        Ok((released, runtime_version))
    }

    /// None means publication/failure was handled. Some reserves a replacement
    /// generation durably, preserving the ordinary lost-warm-runtime path.
    pub(in crate::sandbox) async fn adopt_initial_runtime(
        &self,
        mut sandbox: Sandbox,
        completed_digest: Option<&str>,
        now: SystemTime,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let adoption = RuntimeAdoptionRequest::new(
            binding.provision_generation.unwrap_or(1),
            RuntimeHandle::new(&binding.runtime_id),
            sandbox_spec(&sandbox, &self.config.deployment_id)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        )
        .with_expected_image(&binding.runtime_version);
        let transfer = completed_digest.is_some_and(|digest| {
            sandbox.profile.content.software_install_commands.is_empty()
                && sandbox.work.prepared_installation_digest.as_deref() == Some(digest)
        });
        let inspection_started = std::time::Instant::now();
        let next = if transfer {
            self.inspect_initial_installation(&sandbox, &adoption).await
        } else {
            self.dependencies
                .adapter
                .adopt_runtime(&adoption)
                .await
                .map(|runtime| runtime.map(|_| SandboxWorkStep::RunInstall))
        };
        tracing::info!(
            sandbox_id = %sandbox.id,
            step = ?SandboxWorkStep::ProvisionRuntime,
            elapsed_ms = inspection_started.elapsed().as_millis() as u64,
            succeeded = next.is_ok(),
            installation_proof_matched = transfer,
            "Sandbox runtime inspection completed"
        );
        match next {
            Ok(Some(step)) => {
                let binding = binding.clone();
                self.publish_installing(sandbox, binding, step, now + inspection_started.elapsed())
                    .await?;
                Ok(None)
            }
            Ok(None) => {
                // No owner credential has been delivered. Persist the next
                // generation before replacing a lost, prebound runtime.
                let expected = sandbox.revision;
                sandbox.runtime = None;
                sandbox.work.prepared_installation_digest = None;
                sandbox.lifecycle.runtime_generation_high_water = sandbox
                    .lifecycle
                    .runtime_generation_high_water
                    .checked_add(1)
                    .ok_or(SandboxStoreError::Conflict)?;
                sandbox.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
                self.dependencies
                    .store
                    .save_sandbox(expected, sandbox.clone())
                    .await?;
                Ok(Some(sandbox))
            }
            Err(error) => {
                self.handle_failure(sandbox, adapter_failure(error), now)
                    .await?;
                Ok(None)
            }
        }
    }

    async fn inspect_initial_installation(
        &self,
        sandbox: &Sandbox,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<SandboxWorkStep>> {
        let Some(inspected) = self.dependencies.adapter.inspect_runtime(request).await? else {
            return Ok(None);
        };
        validate_bound_inspection(sandbox, request.generation, &inspected)?;
        let status = inspected.status.as_ref().ok_or_else(|| {
            AdapterError::Rejected("completed installation requires process status".into())
        })?;
        if sandbox.runtime.as_ref().is_none_or(|binding| {
            binding.boot_id.as_ref() != Some(&status.boot_id)
                || binding.provision_generation != Some(status.generation)
        }) || sandbox.lifecycle.home.is_none()
            || !status.installation_ready
            || status.restore_pending
            || status.credential_ready
            || sandbox.credential.key_generation != 0
            || sandbox.credential.delivered
            || sandbox.credential.current.is_some()
            || sandbox.credential.pending.is_some()
        {
            return Err(AdapterError::Rejected(
                "completed installation does not match the initial runtime state".into(),
            ));
        }
        Ok(Some(SandboxWorkStep::MintInitialCredential))
    }
}

#[cfg(test)]
#[path = "initial_runtime_tests.rs"]
mod tests;
