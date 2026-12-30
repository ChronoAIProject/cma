//! Exact cold Bootstrap receipt and recorded initial image qualification.
use super::bootstrap_rules;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::{BootstrapRuntimeRequest, BootstrapRuntimeResponse};
use layer3_adapter::{AdapterError, WorkspaceSource};

// formal: blocked — Validate the wire receipt with the existing codec and qualify the exact initial source and Home path | bootstrap::bootstrap_source_rule
pub fn require_cold_bootstrap_receipt(
    request: &BootstrapRuntimeRequest,
    response: &BootstrapRuntimeResponse,
) -> layer3_adapter::Result<()> {
    layer3_adapter::runtime_bootstrap::validate_bootstrap_receipt(request, response)?;
    let plan = &request.request.default_workspace;
    let workspace = &response.receipt.default_workspace;
    let source = match &plan.source {
        WorkspaceSource::RepositorySnapshot { reference, .. } => {
            bootstrap_rules::BootstrapSource::Repository(reference.as_deref().map(str::as_bytes))
        }
        WorkspaceSource::PublicRepositorySnapshot { .. } => {
            bootstrap_rules::BootstrapSource::PublicRepository
        }
        WorkspaceSource::Init | WorkspaceSource::Clone { .. } => {
            bootstrap_rules::BootstrapSource::NoSource
        }
    };
    if !bootstrap_rules::bootstrap_source(
        source,
        workspace.source_commit.as_deref().map(str::as_bytes),
    ) || !bootstrap_rules::bootstrap_path(&workspace.path, &format!("/home/cma/{}", plan.name))
    {
        return Err(AdapterError::Rejected(
            "Bootstrap receipt does not prove the admitted Sandbox startup".into(),
        ));
    }
    Ok(())
}

// formal: core — Project Git commit bytes unchanged | worker::bootstrap_rules::commit_valid
pub fn valid_commit(commit: &str) -> bool {
    bootstrap_rules::commit_valid(commit.as_bytes())
}

/// The immutable profile keeps the qualified image selected by this creation
/// operation even after the released runtime advances.
// formal: blocked — Legacy recorded runtime image, release allocation and origin projection | bootstrap::bootstrap_image_rule
pub fn managed_desktop_creation_release(
    sandbox: &Sandbox,
) -> Option<layer3_adapter::ReleasedRuntime> {
    let selected = bootstrap_rules::bootstrap_image(
        sandbox.trigger_machine_image(),
        sandbox.profile.content.runtime_image.as_deref(),
        matches!(
            sandbox.lifecycle.runtime_image_origin,
            Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedDesktop)
        ),
        matches!(
            sandbox.lifecycle.runtime_image_origin,
            Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine)
        ),
    )?;
    let (agent, machine) = match selected {
        bootstrap_rules::BootstrapImage::Desktop(image) => (image.to_owned(), None),
        bootstrap_rules::BootstrapImage::Machine(image) => (String::new(), Some(image.to_owned())),
    };
    Some(layer3_adapter::ReleasedRuntime {
        revision: 0,
        agent,
        machine,
        lane_revisions: None,
    })
}
