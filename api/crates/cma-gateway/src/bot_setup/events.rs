//! Route Bot setup events through the existing binding and continuation authorities.
use super::{setup_input, EventVerifier};
use crate::rules::{
    audit::field_matches,
    setup_event_flow::{
        continuation_binding_matches, continuation_event_identity_matches,
        continuation_route_matches, continuation_timestamp, setup_continuation_reference,
        ContinuationEventIdentity, ContinuationRoute,
    },
};
use cma_auth::{
    actor_links::{ActorLinkOrigin, EventActor},
    auth::AuthState,
};
use layer2_core::{
    bot_setups::{ExternalActor, SetupEvent},
    bots::BotError,
    sandbox::{
        agent_io::ExternalEventContext,
        binding::{BindingConversation, ProviderBinding},
    },
};

/// The existing application evidence reads for Bot setup.
#[async_trait::async_trait]
pub trait RetainedEventSource: Sync {
    async fn origin_for_event(
        &self,
        event: &SetupEvent,
        reference: &str,
        credential: &str,
    ) -> Result<ActorLinkOrigin, BotError>;

    async fn admitted_event(
        &self,
        actor: &ExternalActor,
        event: &str,
        reference: &str,
        credential: &str,
    ) -> Result<(ProviderBinding, BindingConversation, ExternalEventContext), BotError>;
}

pub struct SetupEvents<'a> {
    pub auth: &'a AuthState,
    pub verifier: EventVerifier<'a>,
    pub evidence: &'a dyn RetainedEventSource,
}

impl SetupEvents<'_> {
    // formal: blocked — Route fresh and retained Bot setup events. | cma-auth AuthState, reqwest and the retained event port | setup_event_flow::setup_continuation_reference proves the route selection. | bot_setup::bot_setup_continuation_prefix_is_exact
    pub async fn verified_event(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
        activity: Option<&serde_json::Value>,
    ) -> Result<SetupEvent, BotError> {
        if is_continuation_reference(reference) {
            return self
                .continuation_event(binding, credential, reference)
                .await;
        }
        self.require_binding(binding, credential).await.map_err(|error| {
            tracing::warn!(stage = "binding_before_gateway", error = ?error, "Bot Father binding authorization failed");
            error
        })?;
        let event = self
            .verifier
            .verify(binding, credential, reference, activity)
            .await?;
        self.require_binding(binding, credential).await.map_err(|error| {
            tracing::warn!(stage = "binding_after_gateway", error = ?error, "Bot Father binding authorization failed after gateway verification");
            error
        })?;
        let origin = self
            .evidence
            .origin_for_event(&event, reference, credential)
            .await?;
        self.auth
            .ensure_actor_link_with_origin(&event_actor(&event.actor), origin)
            .await?;
        Ok(event)
    }

    // formal: blocked — Check the recorded continuation and re-read its authority. | cma-auth AuthState and the retained event port | setup_event_flow::continuation_binding_matches and continuation_route_matches prove the exact binding and route comparisons. | bot_setup::bot_setup_continuation_preserves_original_event_and_route
    async fn continuation_event(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
    ) -> Result<SetupEvent, BotError> {
        self.require_binding(binding, credential).await?;
        let (linked_actor, origin) = self.auth.authorized_actor_continuation(reference).await?;
        if !continuation_matches_binding(&linked_actor.binding_id, binding, self.verifier.binding) {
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
            .evidence
            .admitted_event(
                &actor,
                &origin.source_event.event_id,
                &origin.source_event.reference,
                credential,
            )
            .await?;
        replay_continuation_event(actor, current.generation, &conversation, source, &origin)
    }

    // formal: blocked — Map only a continuation to its original reference. | cma-auth AuthState | setup_event_flow::setup_continuation_reference proves which submitted reference calls the continuation port. | bot_setup::bot_setup_continuation_prefix_is_exact
    pub async fn source_reference(&self, reference: &str) -> Result<String, BotError> {
        if is_continuation_reference(reference) {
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
    // formal: blocked — Read a setup context under the current binding. | cma-auth AuthState and ContextStore | rules::audit::field_matches proves that only the configured binding reaches the retained context read. | bot_setup::bot_setup_continuation_requires_exact_binding
    pub async fn retained_context(
        &self,
        binding: &str,
        credential: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<serde_json::Value>, BotError> {
        if !field_matches(Some(binding), Some(self.verifier.binding)) {
            return Ok(None);
        }
        // Compatibility contexts predate provider admission. Authenticate the
        // exact current binding before and after reading those retained events.
        self.require_binding(binding, credential).await?;
        let context = self
            .verifier
            .contexts
            .get(binding, conversation, event)
            .await?;
        self.require_binding(binding, credential).await?;
        Ok(context)
    }

    // formal: blocked — Authenticate the supplied binding through the existing auth state. | cma-auth AuthState | rules::audit::field_matches proves exact principal selection. | bot_setup::bot_setup_continuation_requires_exact_binding
    async fn require_binding(&self, binding: &str, credential: &str) -> Result<(), BotError> {
        let auth = self
            .auth
            .binding_request(credential.into())
            .await
            .map_err(|_| BotError::Unavailable)?
            .ok_or(BotError::Forbidden)?;
        if field_matches(
            auth.binding
                .as_ref()
                .map(|principal| principal.binding_id()),
            Some(binding),
        ) {
            Ok(())
        } else {
            Err(BotError::Forbidden)
        }
    }
}

/// Select the existing continuation workflow by its literal prefix.
// formal: core — Pass the complete reference bytes to the verified discriminator. | rules::setup_event_flow::setup_continuation_reference
pub fn is_continuation_reference(reference: &str) -> bool {
    setup_continuation_reference(reference.as_bytes())
}

/// Compare the linked, requested and configured binding identifiers.
// formal: core — Use the same exact comparison as the authenticated continuation. | rules::setup_event_flow::continuation_binding_matches
pub fn continuation_matches_binding(linked: &str, requested: &str, configured: &str) -> bool {
    continuation_binding_matches(linked, requested, configured)
}

/// Project the attested external event identity into the authentication port.
// formal: no decision — Preserve all five actor fields.
pub fn event_actor(value: &ExternalActor) -> EventActor {
    EventActor {
        binding_id: value.binding_id.clone(),
        channel_id: value.channel_id.clone(),
        conversation_id: value.conversation_id.clone(),
        actor_id: value.actor_id.clone(),
        platform: value.platform.clone(),
    }
}

/// Replay only the original admitted event under the same retained Agent route.
// formal: blocked — Replay the original admitted event. | serde_json::Value equality and field projection | setup_event_flow::{continuation_route_matches, continuation_event_identity_matches, continuation_timestamp} prove the retained route, event identity and timestamp selection. rules::bot_setup_rules::setup_input_plan proves the kind selection. | bot_setup::bot_setup_continuation_preserves_original_event_and_route
pub fn replay_continuation_event(
    actor: ExternalActor,
    binding_generation: u64,
    conversation: &BindingConversation,
    source: ExternalEventContext,
    origin: &ActorLinkOrigin,
) -> Result<SetupEvent, BotError> {
    let current = ContinuationRoute {
        generation: binding_generation,
        agent: conversation.agent_id.as_str(),
        worktree: conversation.worktree_id.as_str(),
        conversation: &conversation.conversation_id,
    };
    let retained = ContinuationRoute {
        generation: origin.binding_generation,
        agent: origin.agent_id.as_str(),
        worktree: origin.worktree_id.as_str(),
        conversation: &origin.provider_conversation_id,
    };
    if !continuation_route_matches(current, retained)
        || !continuation_event_identity_matches(
            event_identity(&source),
            event_identity(&origin.source_event),
        )
    {
        return Err(BotError::Forbidden);
    }

    // Login completion replays the signed input and timestamp.
    let activity = &source.payload["activity"];
    let occurred_at = continuation_timestamp(
        source.payload == origin.source_event.payload,
        activity["occurred_at"].as_str(),
    )
    .ok_or(BotError::Forbidden)?;
    Ok(SetupEvent {
        actor,
        event_id: source.event_id,
        reference: source.reference,
        occurred_at: occurred_at.into(),
        input: setup_input(&activity["kind"])?,
    })
}

// formal: no decision — Borrow all five text fields of the admitted event identity.
fn event_identity(event: &ExternalEventContext) -> ContinuationEventIdentity<'_> {
    ContinuationEventIdentity {
        provider_conversation: event.provider_conversation_id.as_deref(),
        source: &event.source_id,
        conversation: &event.conversation_id,
        event: &event.event_id,
        reference: &event.reference,
    }
}
