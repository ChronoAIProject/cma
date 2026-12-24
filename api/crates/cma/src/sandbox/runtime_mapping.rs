use std::collections::BTreeMap;

use layer2_core::profiles::{ModelAccess, PermissionLevel, SandboxProfileSnapshot, ThinkingEffort};
use layer2_core::sandbox::{Agent, Sandbox, Worktree};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{
    AdapterCapabilities, AgentSlot, RuntimeOptions, SandboxCapacity, SandboxSpec,
};

mod to_cma_pools;
pub(super) use to_cma_pools::environment_spec;
pub(super) use to_cma_pools::profile_runtime_options;
pub(crate) use to_cma_pools::runtime_capabilities;

pub(crate) fn runtime_options(
    agent: &Agent,
    sandbox: &Sandbox,
    worktree: &Worktree,
) -> RuntimeOptions {
    profile_runtime_options(
        &agent.profile.content,
        &sandbox.profile.content,
        &agent.id,
        &worktree.path,
    )
}

pub(crate) fn sandbox_spec(
    sandbox: &Sandbox,
    deployment_id: &str,
) -> layer3_adapter::Result<SandboxSpec> {
    let custom_image = sandbox
        .custom_runtime_image_for_binding()
        .map_err(|error| layer3_adapter::AdapterError::Rejected(error.to_string()))?;
    let mut spec = environment_spec(
        &sandbox.id,
        &sandbox.profile,
        &sandbox.runtime.as_ref().map_or_else(
            || sandbox.credential.effective_reaches(),
            |runtime| sandbox.credential.runtime_reaches(runtime),
        ),
        deployment_id,
    );
    if let layer2_core::sandbox::SandboxCredentialSource::Binding { tool_endpoint, .. } =
        &sandbox.credential.source
    {
        spec.tool_proxy_url = tool_endpoint.clone();
    }
    // The saved profile remains immutable. A queued migration retains the old
    // image; only its validated successor binding can select the admitted target.
    spec.runtime_image = custom_image.map(str::to_owned);
    if sandbox.trigger_machine_image().is_some() {
        spec.environment
            .insert("CMA_MACHINE_INCLUDED".into(), "1".into());
    }
    spec.home_volume = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .map(Box::new);
    if let Some(evidence) = &sandbox.lifecycle.retained_startup_policy {
        if spec
            .home_volume
            .as_ref()
            .and_then(|home| home.identity().ok())
            .as_deref()
            == Some(evidence.observation.runtime.home_identity.as_str())
        {
            spec.retained_journal_recovery =
                Some(evidence.observation.legacy_journal_recovery_enabled);
        }
    }
    if spec.runtime_image.is_none() {
        spec.runtime_image = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| {
                home.native_pool
                    .as_ref()
                    .map(|pool| &pool.request)
                    .or_else(|| home.retained_native_claim().map(|claim| &claim.request))
            })
            .map(|request| {
                // Original pool authority stays immutable; the current binding
                // records the actual image after an admitted software update.
                sandbox
                    .retained_runtime_binding()
                    .map(|binding| binding.runtime_version.clone())
                    .unwrap_or_else(|| request.pool.spec.image.uri.clone())
            });
    }
    Ok(spec)
}
