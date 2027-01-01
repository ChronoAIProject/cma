use crate::resource_access::{AuthorizedResource, CallerContext, ResourceCapability};
use crate::AgentId;

use super::{AgentLineage, AgentReadError, AgentReadService};

/// A retained session refused one or both requested runtime choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedChoiceWarning {
    ModelAndEffort,
    Effort,
}

/// Internal lineage and current policy proof. REST exposes only the settings or
/// model projection, never a shared Agent's parent ownership or credentials.
pub struct AgentConfigurationRead {
    pub lineage: AgentLineage,
    authority: AuthorizedResource,
}

impl AgentReadService {
    /// Project restore evidence for a lineage already authorized to read settings.
    pub async fn retained_choice_warning(
        &self,
        lineage: &AgentLineage,
    ) -> Result<Option<RetainedChoiceWarning>, AgentReadError> {
        self.store
            .retained_choice_warning(&lineage.agent)
            .await
            .map_err(super::store_error)
    }

    pub async fn configuration_authorized(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
    ) -> Result<AgentConfigurationRead, AgentReadError> {
        let authority = self
            .authorized(context, credential, id, ResourceCapability::OperateAgent)
            .await?;
        let lineage = super::authorized::lineage(authority.snapshot.lineage.clone())?;
        Ok(AgentConfigurationRead { lineage, authority })
    }

    pub async fn validate_configuration_read(
        &self,
        read: &AgentConfigurationRead,
    ) -> Result<(), AgentReadError> {
        self.finish_read(
            &read.authority,
            &read.lineage.agent.id,
            ResourceCapability::OperateAgent,
        )
        .await
    }

    pub async fn current_configuration_read(
        &self,
        read: &AgentConfigurationRead,
    ) -> Result<AgentLineage, AgentReadError> {
        let access = self.access.as_ref().ok_or_else(|| {
            AgentReadError::Unavailable("resource access service is not composed".into())
        })?;
        let current = access
            .current_read_snapshot(
                &read.authority,
                &crate::resource_access::ResourceTarget::Agent {
                    agent_id: read.lineage.agent.id.clone(),
                },
                ResourceCapability::OperateAgent,
            )
            .await
            .map_err(super::authorized::access_error)?;
        super::authorized::lineage(current.lineage)
    }

    pub async fn authorize_settings_update(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        settings: &crate::sandbox::AgentSettings,
    ) -> Result<crate::sandbox::AgentSettingsAuthorization, AgentReadError> {
        self.access
            .as_ref()
            .ok_or_else(|| {
                AgentReadError::Unavailable("resource access service is not composed".into())
            })?
            .authorize_agent_settings(context, credential, id, settings)
            .await
            .map_err(super::authorized::access_error)
    }
    pub async fn authorize_preferences_update(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        update: &crate::sandbox::AgentPreferencesUpdate,
    ) -> Result<crate::sandbox::AgentSettingsAuthorization, AgentReadError> {
        self.access
            .as_ref()
            .ok_or_else(|| {
                AgentReadError::Unavailable("resource access service is not composed".into())
            })?
            .authorize_agent_preferences(context, credential, id, update)
            .await
            .map_err(super::authorized::access_error)
    }
}
