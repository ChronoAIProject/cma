//! Load the pinned default profiles for a single linked Bot hierarchy.
use super::validate_configuration;
use crate::rules::bot_setup_rules::{default_profile_reads, discard_nested_defaults};
use layer2_core::{
    bot_setups::SetupConfiguration,
    bots::BotError,
    profiles::{
        store::{AgentProfileStore, SandboxProfileStore, WorkspaceProfileStore},
        ProfileCapacityBounds,
    },
    PlatformDefaults,
};

// formal: blocked — Read and validate the immutable defaults. | Async AgentProfileStore, WorkspaceProfileStore and SandboxProfileStore | rules::bot_setup_rules::{default_profile_reads, discard_nested_defaults, setup_configuration_policy} prove the pins, absence of nested defaults and one-hierarchy policy. | bot_setup::setup_defaults_read_the_pinned_revisions_and_clear_nested_profiles
pub async fn default_configuration(
    defaults: &PlatformDefaults,
    store: &(impl AgentProfileStore + WorkspaceProfileStore + SandboxProfileStore),
    bounds: ProfileCapacityBounds,
) -> Result<SetupConfiguration, BotError> {
    let reads = default_profile_reads(
        (&defaults.agent_profile.id, defaults.agent_profile.revision),
        (
            &defaults.workspace_profile.id,
            defaults.workspace_profile.revision,
        ),
        (
            &defaults.sandbox_profile.id,
            defaults.sandbox_profile.revision,
        ),
    );
    let agent = store
        .agent_profile_revision(reads.agent.0, reads.agent.1)
        .await
        .map_err(|_| BotError::Unavailable)?
        .ok_or(BotError::Unavailable)?;
    let workspace = store
        .workspace_profile_revision(reads.workspace.0, reads.workspace.1)
        .await
        .map_err(|_| BotError::Unavailable)?
        .ok_or(BotError::Unavailable)?;
    let sandbox = store
        .sandbox_profile_revision(reads.sandbox.0, reads.sandbox.1)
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
    discard_nested_defaults(
        &mut configuration.workspace.agent_profiles,
        &mut configuration.sandbox.workspace_profiles,
    );
    validate_configuration(&configuration, bounds)?;
    Ok(configuration)
}
