//! Load the pinned default profiles for a single linked Bot hierarchy.
use super::validate_configuration;
use layer2_core::{
    bot_setups::SetupConfiguration,
    bots::BotError,
    profiles::{
        store::{AgentProfileStore, SandboxProfileStore, WorkspaceProfileStore},
        ProfileCapacityBounds,
    },
    PlatformDefaults,
};

// formal: core — Read the exact immutable revisions in order and validate the one-hierarchy configuration. | rules::bot_setup_rules::setup_configuration_policy
pub async fn default_configuration(
    defaults: &PlatformDefaults,
    store: &(impl AgentProfileStore + WorkspaceProfileStore + SandboxProfileStore),
    bounds: ProfileCapacityBounds,
) -> Result<SetupConfiguration, BotError> {
    let agent = store
        .agent_profile_revision(&defaults.agent_profile.id, defaults.agent_profile.revision)
        .await
        .map_err(|_| BotError::Unavailable)?
        .ok_or(BotError::Unavailable)?;
    let workspace = store
        .workspace_profile_revision(
            &defaults.workspace_profile.id,
            defaults.workspace_profile.revision,
        )
        .await
        .map_err(|_| BotError::Unavailable)?
        .ok_or(BotError::Unavailable)?;
    let sandbox = store
        .sandbox_profile_revision(
            &defaults.sandbox_profile.id,
            defaults.sandbox_profile.revision,
        )
        .await
        .map_err(|_| BotError::Unavailable)?
        .ok_or(BotError::Unavailable)?;
    let mut configuration = SetupConfiguration {
        agent: agent.content,
        workspace: workspace.content,
        sandbox: sandbox.content,
        availability: Default::default(),
    };
    // This workflow creates one linked hierarchy. No reference from an
    // unrelated default hierarchy silently creates additional children.
    configuration.workspace.agent_profiles.clear();
    configuration.sandbox.workspace_profiles.clear();
    validate_configuration(&configuration, bounds)?;
    Ok(configuration)
}
