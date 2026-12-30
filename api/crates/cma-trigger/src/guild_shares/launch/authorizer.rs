//! Queued commands are judged again before they run. One admitted under a
//! launch grant is judged by the grant's records; every other command goes
//! to the authorizer it always went to, unchanged.
use super::GuildLaunchService;
use crate::rules::{guild_authorization_route, GuildAuthorizationRequest, GuildAuthorizationRoute};
use layer2_core::{
    resource_access::ResourceAccessService,
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommandAuthorizer, AgentCommandEnvelope,
        CommandAuthorizationError, CommandExecutionAuthorization, CommandRevivalAuthorization,
        QueuedCommandAuthorization, ResourceCommandAuthorizationError,
    },
    Caller,
};
use std::sync::Arc;

pub struct GuildLaunchCommandAuthorizer {
    launches: Arc<GuildLaunchService>,
    others: Arc<dyn AgentCommandAuthorizer>,
}

impl GuildLaunchCommandAuthorizer {
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(launches: Arc<GuildLaunchService>, others: Arc<dyn AgentCommandAuthorizer>) -> Self {
        Self { launches, others }
    }
}

#[async_trait::async_trait]
impl AgentCommandAuthorizer for GuildLaunchCommandAuthorizer {
    /// A grant never yields the owner as a caller: that would lend the
    /// owner's whole authority to whatever asked.
    async fn authorize_command(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<Caller, CommandAuthorizationError> {
        if guild_authorization_route(
            envelope.has_guild_launch_authority(),
            GuildAuthorizationRequest::Caller,
        ) == GuildAuthorizationRoute::Revoked
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        self.others.authorize_command(envelope).await
    }

    async fn authorize_resource_command(
        &self,
        access: &ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceCommandAuthorizationError> {
        if guild_authorization_route(
            envelope.has_guild_launch_authority(),
            GuildAuthorizationRequest::Resource,
        ) == GuildAuthorizationRoute::GrantAuthorizer
        {
            return self.launches.authorize(access, envelope).await;
        }
        self.others
            .authorize_resource_command(access, envelope)
            .await
    }

    async fn authorize_queued_command(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<QueuedCommandAuthorization, ResourceCommandAuthorizationError> {
        if guild_authorization_route(
            command.receipt.envelope.has_guild_launch_authority(),
            GuildAuthorizationRequest::Queued,
        ) == GuildAuthorizationRoute::GrantAuthorizer
        {
            return self.launches.authorize_queued(access, command).await;
        }
        self.others.authorize_queued_command(access, command).await
    }

    async fn authorize_command_revival(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<Arc<CommandRevivalAuthorization>, ResourceCommandAuthorizationError> {
        if guild_authorization_route(
            command.receipt.envelope.has_guild_launch_authority(),
            GuildAuthorizationRequest::Revival,
        ) == GuildAuthorizationRoute::GrantAuthorizer
        {
            return self.launches.authorize_revival(access, command).await;
        }
        self.others.authorize_command_revival(access, command).await
    }
}
