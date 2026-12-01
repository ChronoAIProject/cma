//! Historical profile Workspace fixture publication.

#![cfg(test)]

use std::time::SystemTime;

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    ProvisioningExecution, RuntimeBinding, Sandbox, SandboxEventKind, SandboxStatus,
    SandboxWorkStep,
};
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::{RuntimeCredential, RuntimeProvisionRequest, SandboxAdapter, WorkspaceSource};

use crate::sandbox::credential::CredentialMaterial;

use super::support::{adapter_failure, dependency_failure, runtime};
use super::SandboxWorker;

impl SandboxWorker {
    pub(in crate::sandbox) async fn create_fixture_profile_workspace(
        &self,
        sandbox: Sandbox,
        index: u16,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let Some(runtime) = runtime(&sandbox) else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let Some(profile) = sandbox
            .profile
            .content
            .workspace_profiles
            .get(usize::from(index))
        else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let lease = sandbox
            .operation_lease()
            .filter(|lease| {
                sandbox.status == SandboxStatus::Provisioning
                    && lease.op_kind == MajorOpKind::ProvisionSandbox
                    && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == self.config.holder
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let operation_id = lease
            .effect_keys(sandbox.id.as_str())
            .supervisor_operation_key(&format!("create-profile-workspace-{index}"));
        if self.dependencies.workspaces.requires_runtime_adoption() {
            if let Err(error) = crate::sandbox::runtime_attachment::adopt_bound_runtime(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
            )
            .await
            {
                return self
                    .handle_failure(sandbox, adapter_failure(error), now)
                    .await;
            }
        }
        if let Err(error) = self
            .dependencies
            .workspaces
            .create_profile_workspace(&sandbox, &runtime, profile, index, operation_id.as_str())
            .await
        {
            if matches!(
                sandbox.origin,
                layer2_core::sandbox::SandboxOrigin::Lifecycle { .. }
            ) && self
                .dependencies
                .store
                .get_sandbox(&sandbox.id)
                .await?
                .is_some_and(|current| {
                    current.owner == sandbox.owner
                        && current.origin == sandbox.origin
                        && matches!(
                            current.status,
                            SandboxStatus::Retiring | SandboxStatus::Retired
                        )
                })
            {
                // Workspace failure can atomically advance this same parent to retirement.
                return Ok(());
            }
            return self
                .handle_failure(sandbox, dependency_failure(error), now)
                .await;
        }
        let following = usize::from(index) + 1;
        let next = if following < sandbox.profile.content.workspace_profiles.len() {
            SandboxWorkStep::CreateProfileWorkspace(
                u16::try_from(following).expect("profile workspace count is bounded by 16"),
            )
        } else {
            SandboxWorkStep::Activate
        };
        self.advance(
            sandbox,
            next,
            now,
            SandboxEventKind::WorkStepCompleted {
                step: SandboxWorkStep::CreateProfileWorkspace(index),
            },
        )
        .await
    }

    pub(in crate::sandbox) async fn bootstrap_fixture_runtime(
        adapter: &dyn SandboxAdapter,
        parent: &Sandbox,
        material: CredentialMaterial,
        execution: ProvisioningExecution,
        at: String,
    ) -> RuntimeBinding {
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
        let rt_op_id =
            layer2_core::DeterministicKeyTree::new(parent.id.as_str(), "fixture-bootstrap", 1)
                .supervisor_operation_key("bootstrap-runtime")
                .to_string();
        let request = BootstrapRuntimeRequest::new_v4(
            1,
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
                originating_fence: 1,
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
        RuntimeBinding {
            boot_id: Some(boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(1),
            bound_at: at,
        }
    }
}
