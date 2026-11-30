use super::{authorized::access_error, *};
use crate::resource_access::{AccessPurpose, AuthorizedResource, CallerContext};

impl AgentReadService {
    pub(super) async fn authorized(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, AgentReadError> {
        self.authorized_initial(context, credential, id, capability, None)
            .await
    }

    pub(super) async fn authorized_detail_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
        runtime: crate::RuntimeCapability,
    ) -> Result<AuthorizedResource, AgentReadError> {
        self.authorized_initial(context, credential, id, capability, Some(runtime))
            .await
    }

    async fn authorized_initial(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
        runtime: Option<crate::RuntimeCapability>,
    ) -> Result<AuthorizedResource, AgentReadError> {
        if ![
            Capability::UseOwnSandboxes,
            Capability::UseBindingConversations,
            Capability::ReadAllSandboxes,
            Capability::ControlAnySandbox,
        ]
        .into_iter()
        .any(|capability| context.caller.authorization.allows(capability))
        {
            return Err(AgentReadError::Forbidden);
        }
        let access = self.access.as_ref().ok_or_else(|| {
            AgentReadError::Unavailable("resource access service is not composed".into())
        })?;
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        match runtime {
            Some(runtime) => {
                access
                    .authorize_agent_projection(context, credential, &target, capability, runtime)
                    .await
            }
            None => {
                access
                    .authorize(
                        context,
                        credential,
                        &target,
                        capability,
                        AccessPurpose::Read,
                    )
                    .await
            }
        }
        .map_err(access_error)
    }
}
