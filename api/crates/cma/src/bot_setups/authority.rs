//! Injectable authority ports shared by setup, delegated calls and continuations.
use super::*;
use crate::sandbox::SandboxCredentialCustody;
pub(super) use cma_gateway::bot_setup::ContextStore;
use cma_gateway::bot_setup::{
    events::{RetainedEventSource, SetupEvents},
    EventVerifier,
};
use layer2_core::{
    sandbox::{
        agent_io::{AgentCommandStore, ExternalEventContext},
        binding::{BindingConversation, BindingStore, ProviderBinding},
    },
    ActivityStore,
};
use serde_json::Value;

pub(super) trait EventStore: BindingStore + AgentCommandStore {}
impl<T: BindingStore + AgentCommandStore> EventStore for T {}

pub(crate) struct SetupAuthority {
    pub(super) auth: Arc<AuthState>,
    pub(super) store: Arc<dyn EventStore>,
    pub(super) custody: Arc<dyn SandboxCredentialCustody>,
    pub(super) activity: Arc<dyn ActivityStore>,
    pub(super) contexts: Arc<dyn ContextStore>,
    pub(super) http: reqwest::Client,
    pub(super) gateway: String,
    pub(super) binding: String,
}

#[async_trait::async_trait]
impl RetainedEventSource for SetupAuthority {
    async fn origin_for_event(
        &self,
        event: &SetupEvent,
        reference: &str,
        credential: &str,
    ) -> Result<crate::auth::actor_links::ActorLinkOrigin, BotError> {
        SetupAuthority::origin_for_event(self, event, reference, credential).await
    }

    async fn admitted_event(
        &self,
        actor: &ExternalActor,
        event: &str,
        reference: &str,
        credential: &str,
    ) -> Result<(ProviderBinding, BindingConversation, ExternalEventContext), BotError> {
        SetupAuthority::admitted_event(self, actor, event, reference, credential).await
    }
}

impl SetupAuthority {
    pub(super) fn setup_events(&self) -> SetupEvents<'_> {
        SetupEvents {
            auth: &self.auth,
            verifier: EventVerifier {
                http: &self.http,
                gateway: &self.gateway,
                binding: &self.binding,
                contexts: self.contexts.as_ref(),
            },
            evidence: self,
        }
    }

    pub(super) async fn json(&self, request: reqwest::RequestBuilder) -> Result<Value, BotError> {
        cma_gateway::bot_setup::request_json(request).await
    }
    pub(super) async fn link_identity(
        &self,
        value: &ExternalActor,
    ) -> Result<SetupIdentity, BotError> {
        let status = self
            .auth
            .ensure_actor_link(&super::authorization::actor(value))
            .await?;
        Ok(SetupIdentity {
            grant_id: status.grant_id,
            login_url: status.login_url,
            subject: status.candidate.as_ref().map(|c| c.subject.to_string()),
            display_name: status.candidate.and_then(|c| c.profile.display_name),
        })
    }
}
