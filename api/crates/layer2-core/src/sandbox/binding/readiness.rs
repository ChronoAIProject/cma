//! Read-only validation of the resources retained by a ready profile binding.
use super::{
    readiness_rules::{
        needs_readiness, retained_readiness, Readiness, ReadinessScope, SandboxEvidence,
        WorkspaceEvidence,
    },
    BindingError, BindingState, ProviderBinding,
};
use crate::sandbox::store::{SandboxStore, WorkspaceStore};
use crate::sandbox::{SandboxStatus, WorkspaceStatus};

// formal: blocked — Read both backing resources before deciding readiness. | tokio::try_join and async SandboxStore and WorkspaceStore reads | readiness_rules::{needs_readiness, retained_readiness} prove the lookup gate, identity precedence and removal outcomes. | sandbox::binding::service_tests::readiness::backing_resource_owner_mismatch_is_not_absence_or_usable_readiness
pub(super) async fn validate<S>(store: &S, binding: &ProviderBinding) -> Result<(), BindingError>
where
    S: SandboxStore + WorkspaceStore + ?Sized,
{
    if !needs_readiness(
        binding.state == BindingState::Ready,
        binding.existing_agent.is_some(),
        binding.profile.environment.is_some(),
    ) {
        return Ok(());
    }
    // Both reads must succeed before absence is classified. A storage outage is
    // not evidence that an owner deleted a resource.
    let (sandbox, workspace) = tokio::try_join!(
        store.get_sandbox(&binding.sandbox_id),
        store.get_workspace(&binding.workspace_id),
    )?;
    let sandbox = sandbox.as_ref().map(|sandbox| SandboxEvidence {
        id: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        removing: matches!(
            sandbox.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ),
    });
    let workspace = workspace.as_ref().map(|workspace| WorkspaceEvidence {
        id: workspace.id.as_str(),
        owner: workspace.owner.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        removing: matches!(
            workspace.status,
            WorkspaceStatus::Removing | WorkspaceStatus::Removed
        ),
    });
    let scope = ReadinessScope {
        sandbox: binding.sandbox_id.as_str(),
        workspace: binding.workspace_id.as_str(),
        owner: binding.owner.as_str(),
    };
    match retained_readiness(scope, sandbox, workspace) {
        Readiness::Ready => Ok(()),
        Readiness::Unavailable => Err(BindingError::ResourcesUnavailable),
        Readiness::Corrupt(reason) => Err(BindingError::Corrupt(reason.into())),
    }
}
