//! Transfer an exact installation proof while adopting the initial runtime.
use std::time::SystemTime;

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStatus, SandboxStoreError};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, BootstrapRuntimeResponse, CommandPlan,
    CredentialPlan, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, ReleasedRuntimeImage, RuntimeCredential, RuntimeStatusRequest, WorkspaceSource,
};

use super::fenced_timeout::{OperationContext, OperationResource, PhaseBError};
use super::{
    native_create::{provider_failure, retry},
    with_confirmed_sandbox_receiver, SandboxWorker,
};
use crate::sandbox::credential::CredentialMaterial;
use crate::store::MongoSandboxStore;

// A lease handoff can cancel the future at any await. Report the last stage
// once, without logging the request, provider error or credential material.
struct ColdBootstrapAttempt {
    attempt: u32,
    op_fence: u64,
    stage: &'static str,
}

impl ColdBootstrapAttempt {
    async fn authorized<F: std::future::Future>(&mut self, effect: F) -> F::Output {
        // The receiver only polls this future after confirming authority.
        self.stage = "bootstrap_call";
        effect.await
    }

    fn lost_receiver(&mut self) -> PhaseBError {
        self.stage = if self.stage == "bootstrap_call" {
            "receiver_lost_during_call"
        } else {
            "receiver_not_confirmed"
        };
        PhaseBError::CustodyLost
    }
}

impl Drop for ColdBootstrapAttempt {
    fn drop(&mut self) {
        if self.stage != "confirmed" {
            tracing::warn!(
                event = "cold_bootstrap_unconfirmed",
                stage = self.stage,
                attempt = self.attempt,
                op_fence = self.op_fence,
                "Cold bootstrap ended without a confirmed receipt"
            );
        }
    }
}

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
    layer3_adapter::runtime_bootstrap::validate_bootstrap_receipt(request, response)?;
    let plan = &request.request.default_workspace;
    let workspace = &response.receipt.default_workspace;
    let source_matches = match &plan.source {
        WorkspaceSource::RepositorySnapshot { reference, .. } => {
            workspace.source_commit.as_deref().is_some_and(|commit| {
                reference
                    .as_deref()
                    .filter(|reference| valid_commit(reference))
                    .is_none_or(|pinned| commit.eq_ignore_ascii_case(pinned))
            })
        }
        WorkspaceSource::PublicRepositorySnapshot { .. } => true,
        WorkspaceSource::Init | WorkspaceSource::Clone { .. } => workspace.source_commit.is_none(),
    };
    if workspace.path != format!("/home/cma/{}", plan.name) || !source_matches {
        return Err(AdapterError::Rejected(
            "Bootstrap receipt does not prove the admitted Sandbox startup".into(),
        ));
    }
    Ok(())
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn bootstrap_credential(
    sandbox: &Sandbox,
    material: CredentialMaterial,
) -> Result<CredentialPlan, PhaseBError> {
    if material.sandbox_id != sandbox.id
        || material.owner != sandbox.owner
        || material.source != sandbox.credential.source
        || material.authority.generation != 1
        || !material.matches_source()
        || !material.matches_connection(sandbox)
    {
        return Err(PhaseBError::Fatal);
    }
    if material.source.is_managed() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let expiry = layer2_core::seconds_from_rfc3339(&material.authority.expires_at)
            .ok_or(PhaseBError::Fatal)?;
        let expected =
            layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
                .map_err(|_| PhaseBError::Fatal)?;
        if material.authority.grant_fingerprint != expected {
            return Err(PhaseBError::Fatal);
        }
        if expiry
            <= now
                .as_secs()
                .saturating_add(super::CREDENTIAL_EXPIRY_MARGIN.as_secs())
        {
            return Err(PhaseBError::CreateCredentialExpiry);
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
    let image = sandbox
        .trigger_machine_image()
        .or(sandbox.profile.content.runtime_image.as_deref())?
        .to_owned();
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

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) fn check_cold_bootstrap_credential_for_test(
        sandbox: &Sandbox,
        material: CredentialMaterial,
    ) -> Result<(), PhaseBError> {
        bootstrap_credential(sandbox, material).map(|_| ())
    }
}

impl SandboxWorker {
    /// Complete Phase B after the allocation and the issuer return their durable results.
    #[cfg(test)]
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
        self.execute_cold_bootstrap_with_bound(store, ctx, workspace, material, None)
            .await
    }

    pub(in crate::sandbox) async fn execute_cold_bootstrap_with_bound(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
        freshly_bound: Option<Sandbox>,
    ) -> Result<
        (
            Sandbox,
            SandboxCredentialAuthority,
            BootstrapRuntimeResponse,
        ),
        PhaseBError,
    > {
        let mut progress = ColdBootstrapAttempt {
            attempt: ctx.attempt,
            op_fence: ctx.lease.op_fence,
            stage: "operation_claim",
        };
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        progress.stage = "read_executing_create";
        let (current, freshly_bound) = match freshly_bound {
            Some(bound) => (bound, true),
            None => (
                store
                    .read_executing_create(ctx)
                    .await
                    .map_err(|_| retry(ctx))?
                    .ok_or(PhaseBError::CustodyLost)?,
                false,
            ),
        };
        if current.runtime.is_none() {
            progress.stage = "runtime_missing";
            return Err(retry(ctx));
        }
        let authority = material.authority.clone();
        let response = self
            .bootstrap_initial_runtime(
                &current,
                ctx,
                workspace,
                material,
                freshly_bound,
                &mut progress,
            )
            .await?;
        progress.stage = "confirmed";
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
        freshly_bound: bool,
        progress: &mut ColdBootstrapAttempt,
    ) -> Result<BootstrapRuntimeResponse, PhaseBError> {
        progress.stage = "credential";
        let credential = bootstrap_credential(sandbox, material)?;
        progress.stage = "request";
        let request = cold_bootstrap_request(sandbox, ctx, credential, workspace)
            .map_err(|error| provider_failure(ctx, error))?;
        let adapter = self.dependencies.adapter.as_ref();
        let handle = if freshly_bound {
            // `bind_cold_runtime` just provisioned, checked status, and saved
            // this binding on the same adapter; `with_confirmed_sandbox_receiver`
            // and Layer 4 provenance still verify the live receiver before Bootstrap.
            let binding = sandbox.runtime.as_ref().ok_or(PhaseBError::Fatal)?;
            layer3_adapter::RuntimeHandle(binding.runtime_id.clone())
        } else {
            progress.stage = "adopt_runtime";
            crate::sandbox::runtime_attachment::adopt_bound_runtime(
                adapter,
                sandbox,
                &self.config.deployment_id,
            )
            .await
            .map_err(|error| provider_failure(ctx, error))?
        };
        let identity = &request
            .provenance
            .as_ref()
            .ok_or(PhaseBError::Fatal)?
            .runtime;
        progress.stage = "confirm_receiver";
        let response = with_confirmed_sandbox_receiver(
            ctx,
            &handle,
            identity,
            progress.authorized(adapter.bootstrap_runtime(&handle, &request)),
        )
        .await
        .map_err(|_| {
            progress.stage = "receiver_store";
            retry(ctx)
        })?
        .ok_or_else(|| progress.lost_receiver())?
        .map_err(|error| {
            progress.stage = match &error {
                AdapterError::StaleFence { .. } => "bootstrap_stale_fence",
                AdapterError::Unavailable(_) => "bootstrap_unavailable",
                AdapterError::Rejected(_) => "bootstrap_refused",
                _ => "bootstrap_error",
            };
            provider_failure(ctx, error)
        })?;
        progress.stage = "receipt";
        require_cold_bootstrap_receipt(&request, &response)
            .map_err(|error| provider_failure(ctx, error))?;
        Ok(response)
    }

    pub(super) async fn initial_runtime_release(
        &self,
        sandbox: &Sandbox,
        spec: &layer3_adapter::SandboxSpec,
        generation: u64,
        purpose: InitialRuntimePurpose,
    ) -> Result<InitialRuntimeSelection, SandboxStoreError> {
        let (released, version) = self.config.release_for(spec);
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
            if let Some(image) = spec
                .runtime_image
                .as_deref()
                .filter(|image| !image.is_empty())
            {
                if admitted.image(image).is_some() {
                    return Ok(InitialRuntimeSelection::pinned(Some(admitted), version));
                }
            } else if !admitted.agent.is_empty() {
                let version = admitted.agent.clone();
                return Ok(InitialRuntimeSelection::pinned(Some(admitted), version));
            }
        }
        if spec.runtime_image.is_some() {
            return Ok(InitialRuntimeSelection::pinned(released, version));
        }
        if purpose == InitialRuntimePurpose::HomeReservation {
            return Ok(InitialRuntimeSelection {
                requires_current_release: released.is_some(),
                released,
                version,
            });
        }
        if released
            .as_ref()
            .is_some_and(|release| release.lane_revisions.is_some())
        {
            // A legacy dispatch keeps its bootstrap image across restarts.
            let version = self
                .dependencies
                .store
                .reserve_initial_runtime_image(sandbox, generation, &self.config.runtime_version)
                .await?;
            let release = layer3_adapter::ReleasedRuntime {
                revision: 0,
                agent: version.clone(),
                machine: None,
                lane_revisions: None,
            };
            return Ok(InitialRuntimeSelection::pinned(Some(release), version));
        }
        Ok(InitialRuntimeSelection::pinned(released, version))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InitialRuntimePurpose {
    HomeReservation,
    Provision,
}

pub(super) struct InitialRuntimeSelection {
    pub(super) released: Option<layer3_adapter::ReleasedRuntime>,
    pub(super) version: String,
    pub(super) requires_current_release: bool,
}

impl InitialRuntimeSelection {
    fn pinned(released: Option<layer3_adapter::ReleasedRuntime>, version: String) -> Self {
        Self {
            released,
            version,
            requires_current_release: false,
        }
    }
}

#[cfg(test)]
#[path = "initial_runtime_tests.rs"]
mod tests;

#[cfg(test)]
use layer2_core::sandbox::{ProvisioningExecution, RuntimeBinding};
#[cfg(test)]
use layer3_adapter::SandboxAdapter;

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) async fn bootstrap_fixture_runtime(
        adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
        parent: &mut Sandbox,
        material: CredentialMaterial,
        execution: ProvisioningExecution,
        at: String,
    ) -> RuntimeBinding {
        use layer2_core::WorkspaceId;
        use layer3_adapter::{RuntimeProvisionRequest, WorkspaceSource};
        let admitted_at_ms = layer2_core::seconds_from_rfc3339(&at).unwrap() as i64 * 1_000;
        let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
            None,
            format!("create:{}", parent.id),
            MajorOpKind::ProvisionSandbox,
            "parent".into(),
            admitted_at_ms,
        )
        .unwrap();

        let spec = crate::sandbox::runtime_mapping::sandbox_spec(parent, "test").unwrap();
        let runtime_version = spec.runtime_image.clone().unwrap_or_else(|| {
            layer3_adapter::codex::CodexSandboxSpec::default()
                .deployment
                .image
                .uri
        });
        let home_identity = spec.home_volume.as_ref().unwrap().identity().unwrap();
        let handle = adapter
            .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
            .await
            .unwrap();
        let boot_id = adapter.runtime_status(&handle).await.unwrap().boot_id;
        let rt_op_id = lease
            .effect_keys(parent.id.as_str())
            .supervisor_operation_key("bootstrap-runtime")
            .to_string();
        let request = BootstrapRuntimeRequest::new_v4(
            lease.op_fence,
            BootstrapRuntimePayload {
                rt_op_id,
                credential: CredentialPlan {
                    value: RuntimeCredential::new(material.value.expose()),
                    custody_generation: Some(material.authority.generation),
                    github_route: material.github_route,
                },
                install: CommandPlan {
                    commands: parent.profile.content.software_install_commands.clone(),
                    timeout_seconds: execution.command_timeout_seconds,
                    total_timeout_seconds: execution.total_timeout_seconds,
                    output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                },
                default_workspace: WorkspacePlan {
                    workspace_id: WorkspaceId::generate().to_string(),
                    name: "bootstrap-seed".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: execution.clone_depth,
                    repository_connection_id: None,
                },
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: parent.id.to_string(),
                    generation: 1,
                    home_identity,
                    boot_id: boot_id.clone(),
                },
                workspace_id: None,
            },
        );
        adapter.bootstrap_runtime(&handle, &request).await.unwrap();
        parent.hydrate_operation_lease(Some(lease));
        RuntimeBinding {
            boot_id: Some(boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(1),
            bound_at: at,
        }
    }
}
