use super::*;
use crate::auth::persistence::ApiBearerCustody;
use crate::command_credential_rules::{command_actor_plan, CommandActorRoute};

pub(super) enum CommandCustody {
    Personal(SubjectAuthState),
    Api(ApiBearerCustody),
    Delegated(Box<super::delegated::DelegatedCommandCustody>),
    Proxy(Box<crate::auth::nyxid_proxy::commands::ProxyCustody>),
}

impl AuthState {
    pub(super) async fn command_actor_custody(
        &self,
        actor: &AgentActor,
        authority: &AgentAuthorizationRevision,
    ) -> Result<CommandCustody, CommandAuthorizationError> {
        self.command_actor_custody_inner(actor, authority, true)
            .await
    }

    // formal: core — Keep the requested standing check before loading the exact retained custody route. | command_credential_rules::command_actor_plan
    pub(super) async fn command_actor_custody_inner(
        &self,
        actor: &AgentActor,
        authority: &AgentAuthorizationRevision,
        check_account: bool,
    ) -> Result<CommandCustody, CommandAuthorizationError> {
        let plan = command_actor_plan(actor, authority.authority_id.as_bytes(), check_account);
        if let Some(subject) = plan.standing_subject {
            self.require_command_account(subject).await?;
        }
        match plan.custody {
            CommandActorRoute::Delegated(subject, grant_id) => self
                .retained_delegated_custody(subject, grant_id, authority)
                .await
                .map(|custody| CommandCustody::Delegated(Box::new(custody))),
            CommandActorRoute::Proxy(subject) => self
                .retained_proxy_custody(subject, authority)
                .await
                .map(|custody| CommandCustody::Proxy(Box::new(custody))),
            CommandActorRoute::Api(subject) => self
                .retained_api_custody(subject, authority)
                .await
                .map(CommandCustody::Api),
            CommandActorRoute::Personal(subject) => self
                .retained_actor_state(subject, authority)
                .await
                .map(CommandCustody::Personal),
            CommandActorRoute::Refuse => Err(CommandAuthorizationError::Revoked),
        }
    }

    pub(super) async fn verify_command_custody(
        &self,
        custody: &mut CommandCustody,
    ) -> Result<RequestAuth, CommandAuthorizationError> {
        match custody {
            CommandCustody::Personal(state) => self.verify_human_state(state).await,
            CommandCustody::Api(record) => self.verify_api_custody_loaded(record).await,
            CommandCustody::Delegated(custody) => self.verify_delegated_custody(custody).await,
            CommandCustody::Proxy(custody) => self.verify_proxy_custody(custody).await,
        }
    }

    pub(super) async fn require_command_custody(
        &self,
        custody: &CommandCustody,
    ) -> Result<(), CommandAuthorizationError> {
        match custody {
            CommandCustody::Personal(state) => {
                cookie_authorization::require_current_custody(self, state)
                    .await
                    .map_err(|_| CommandAuthorizationError::Unavailable)
            }
            CommandCustody::Api(record) => self.require_api_custody(record).await,
            CommandCustody::Delegated(custody) => self.require_delegated_custody(custody).await,
            CommandCustody::Proxy(custody) => self.require_proxy_custody(custody).await,
        }
    }
}
