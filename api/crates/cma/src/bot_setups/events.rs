use super::*;
use cma_gateway::bot_setup::{setup_input, EventVerifier};

impl SetupAuthority {
    pub(super) async fn verified_event(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
        activity: Option<&serde_json::Value>,
    ) -> Result<SetupEvent, BotError> {
        if reference.starts_with("cma1.cont.") {
            return self
                .continuation_event(binding, credential, reference)
                .await;
        }
        self.require_binding(binding, credential).await.map_err(|error| {
            tracing::warn!(stage = "binding_before_gateway", error = ?error, "Bot Father binding authorization failed");
            error
        })?;
        let event = EventVerifier {
            http: &self.http,
            gateway: &self.gateway,
            binding: &self.binding,
            contexts: self.contexts.as_ref(),
        }
        .verify(binding, credential, reference, activity)
        .await?;
        self.require_binding(binding, credential).await.map_err(|error| {
            tracing::warn!(stage = "binding_after_gateway", error = ?error, "Bot Father binding authorization failed after gateway verification");
            error
        })?;
        let origin = self.origin_for_event(&event, reference, credential).await?;
        self.auth
            .ensure_actor_link_with_origin(&super::authorization::actor(&event.actor), origin)
            .await?;
        Ok(event)
    }

    async fn continuation_event(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
    ) -> Result<SetupEvent, BotError> {
        self.require_binding(binding, credential).await?;
        let (linked_actor, origin) = self.auth.authorized_actor_continuation(reference).await?;
        if linked_actor.binding_id != binding || binding != self.binding {
            return Err(BotError::Forbidden);
        }
        let actor = ExternalActor {
            binding_id: linked_actor.binding_id,
            channel_id: linked_actor.channel_id,
            conversation_id: linked_actor.conversation_id,
            actor_id: linked_actor.actor_id,
            platform: linked_actor.platform,
        };
        let (current, conversation, source) = self
            .admitted_event(
                &actor,
                &origin.source_event.event_id,
                &origin.source_event.reference,
                credential,
            )
            .await?;
        if current.generation != origin.binding_generation
            || conversation.agent_id != origin.agent_id
            || conversation.worktree_id != origin.worktree_id
            || conversation.conversation_id != origin.provider_conversation_id
            || source != origin.source_event
        {
            return Err(BotError::Forbidden);
        }
        // Preserve the original signed input and timestamp. Login completion
        // must never be mistaken for fresh human creation consent.
        let activity = &source.payload["activity"];
        Ok(SetupEvent {
            actor,
            event_id: source.event_id.clone(),
            reference: source.reference.clone(),
            occurred_at: activity["occurred_at"]
                .as_str()
                .ok_or(BotError::Forbidden)?
                .into(),
            input: setup_input(&activity["kind"])?,
        })
    }

    pub(super) async fn source_reference(&self, reference: &str) -> Result<String, BotError> {
        if reference.starts_with("cma1.cont.") {
            Ok(self
                .auth
                .authorized_actor_continuation(reference)
                .await?
                .1
                .source_event
                .reference)
        } else {
            Ok(reference.into())
        }
    }
    pub(super) async fn retained_context(
        &self,
        binding: &str,
        credential: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<serde_json::Value>, BotError> {
        if binding != self.binding {
            return Ok(None);
        }
        // Compatibility contexts predate provider admission. Authenticate the
        // exact current binding before and after reading those retained events.
        self.require_binding(binding, credential).await?;
        let context = self.contexts.get(binding, conversation, event).await?;
        self.require_binding(binding, credential).await?;
        Ok(context)
    }

    async fn require_binding(&self, binding: &str, credential: &str) -> Result<(), BotError> {
        let auth = self
            .auth
            .binding_request(credential.into())
            .await
            .map_err(|_| BotError::Unavailable)?
            .ok_or(BotError::Forbidden)?;
        if auth
            .binding
            .as_ref()
            .is_some_and(|principal| principal.binding_id() == binding)
        {
            Ok(())
        } else {
            Err(BotError::Forbidden)
        }
    }
}

#[cfg(test)]
#[path = "events/tests.rs"]
mod tests;
