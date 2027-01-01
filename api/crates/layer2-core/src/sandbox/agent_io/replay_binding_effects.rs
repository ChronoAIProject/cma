//! The existing private Store and authorization for response correlation.
use super::{AdmittedAgentCommand, AgentCommandService};
use crate::{
    AgentId,
    ids::AgentCommandId,
    resource_access::AuthorizedResource,
    sandbox::{AgentEventStreamAuthorization, AgentReadError},
};

pub struct ReplayBindingEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the existing command service.
    pub fn replay_binding_effects(&self) -> ReplayBindingEffects<'_> {
        ReplayBindingEffects(self)
    }
}

impl ReplayBindingEffects<'_> {
    // formal: no decision — Borrow the exact held authorization and Agent.
    pub fn authority<'a>(
        &self,
        stream: &'a AgentEventStreamAuthorization,
    ) -> (&'a AuthorizedResource, &'a AgentId) {
        let (held, id, _) = stream.resource();
        (held, id)
    }

    // formal: no decision — Read the exact requested command and keep the original dependency error projection.
    pub async fn read(
        &self,
        command: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, AgentReadError> {
        self.0.store.get_command(command).await.map_err(|_| {
            AgentReadError::Unavailable("command binding read unavailable".into())
        })
    }
}
