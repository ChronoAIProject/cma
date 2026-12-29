use layer2_core::sandbox::{Agent, AgentOrigin};
use layer2_core::{Caller, Capability, LaunchId};

use crate::rules::{
    agent_source_authority, agent_source_binding, AgentSourceAuthority, SourceLaunchIdentity,
};

use super::{AgentTriggerSource, TriggerAvailability, TriggerService, TriggerServiceError};

impl TriggerService {
    /// Original provenance remains fixed; explicit message shortcuts follow publication.
    pub async fn agent_source(
        &self,
        caller: &Caller,
        agent: &Agent,
    ) -> Result<Option<AgentTriggerSource>, TriggerServiceError> {
        match agent_source_authority(
            caller.authorization.allows(Capability::UseOwnSandboxes),
            caller.subject.as_str(),
            agent.owner.as_str(),
        ) {
            AgentSourceAuthority::Forbidden => return Err(TriggerServiceError::Forbidden),
            AgentSourceAuthority::NotFound => return Err(TriggerServiceError::NotFound),
            AgentSourceAuthority::Read => {}
        }
        let launch = match &agent.origin {
            AgentOrigin::Trigger {
                trigger_id,
                launch_id,
            } => {
                let Some(launch) = self
                    .launches
                    .launch(&LaunchId(launch_id.clone()), &caller.subject)
                    .await
                    .map_err(super::trigger_service::launch_store_error)?
                else {
                    return Ok(None);
                };
                if !agent_source_binding(
                    SourceLaunchIdentity {
                        launch_id,
                        owner: caller.subject.as_str(),
                        trigger_id,
                    },
                    SourceLaunchIdentity {
                        launch_id: launch.id.as_str(),
                        owner: launch.owner.as_str(),
                        trigger_id: launch.trigger_id.as_str(),
                    },
                    launch.resolution.agent.id().map(|id| id.as_str()),
                    agent.id.as_str(),
                ) {
                    return Err(TriggerServiceError::Corrupt(
                        "Agent source does not match its Launch".into(),
                    ));
                }
                launch
            }
            AgentOrigin::WorkspaceProfile { .. } if agent.work.warm_conversation_id.is_some() => {
                let Some(launch) = self
                    .launches
                    .source_launch(&caller.subject, &agent.id, None)
                    .await
                    .map_err(super::trigger_service::launch_store_error)?
                else {
                    return Ok(None);
                };
                if !launch.resolved_agent_matches(agent) {
                    return Err(TriggerServiceError::Corrupt(
                        "Prepared Agent source does not match its Launch".into(),
                    ));
                }
                launch
            }
            _ => return Ok(None),
        };
        let Some(public) = self
            .definitions
            .trigger_by_public_id(&launch.public_id)
            .await
            .map_err(TriggerServiceError::from)?
        else {
            return Ok(None);
        };
        if public.trigger_id != launch.trigger_id || public.public_id != launch.public_id {
            return Err(TriggerServiceError::Corrupt(
                "Agent source crossed its Trigger boundary".into(),
            ));
        }
        public
            .revision
            .validate()
            .map_err(|error| TriggerServiceError::Corrupt(error.to_string()))?;
        Ok(Some(AgentTriggerSource {
            public_id: public.public_id.to_string(),
            title: public.revision.content.presentation.title,
            revision: public.revision.revision,
            quick_messages: if public.availability == TriggerAvailability::Published {
                public.revision.content.quick_messages
            } else {
                Vec::new()
            },
        }))
    }
}

#[async_trait::async_trait]
impl super::AgentTriggerSourceReader for TriggerService {
    async fn agent_source(
        &self,
        caller: &Caller,
        agent: &Agent,
    ) -> Result<Option<AgentTriggerSource>, TriggerServiceError> {
        self.agent_source(caller, agent).await
    }
}
