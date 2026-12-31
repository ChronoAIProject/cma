use super::*;
use layer2_core::profiles::store::{AgentProfileStore, SandboxProfileStore, WorkspaceProfileStore};

impl SetupDependencies {
    pub(super) async fn default_configuration(&self) -> Result<SetupConfiguration, BotError> {
        let defaults = self
            .settings
            .current()
            .await
            .map_err(|_| BotError::Unavailable)?
            .settings
            .defaults;
        let store = &self.stores.sandbox_profiles;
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
        self.validate(&configuration).await?;
        Ok(configuration)
    }
    pub(super) async fn validate(
        &self,
        configuration: &SetupConfiguration,
    ) -> Result<(), BotError> {
        cma_gateway::bot_setup::validate_configuration(
            configuration,
            crate::profile_policy::profile_route_policy().capacity_bounds,
        )
    }
}
