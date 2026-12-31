//! Bot setup event transport, attestation evidence and retained context.
use crate::rules::bot_setup_rules::{
    admitted_setup_binding, admitted_setup_event, setup_actor, setup_configuration_policy,
    setup_context_allowed, setup_input_plan, setup_notification, setup_read_budget,
    setup_reference, setup_response, SetupActor, SetupEventEvidence, SetupInputPlan, SetupResponse,
};
use crate::rules::setup_attestation::{
    setup_context_request, setup_reply_target_request, setup_verified_event_fields,
    SetupContextRequest,
};
use layer2_core::{
    bot_setups::{ExternalActor, SetupConfiguration, SetupEvent, SetupInput},
    bots::BotError,
    profiles::{ModelAccess, ProfileCapacityBounds, ProfileError, ProfileVisibility},
    sandbox::agent_io::ExternalEventContext,
};
use serde::Deserialize;
use serde_json::Value;

mod configuration;
pub mod context_store;
mod continuation;
pub mod events;

pub use configuration::default_configuration;
pub use continuation::deliver_continuation_reply;

/// Store or retrieve a verified setup context under its binding, conversation and event.
#[async_trait::async_trait]
pub trait ContextStore: Send + Sync {
    async fn retain(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
        expires_at: i64,
        context: &Value,
    ) -> Result<(), BotError>;
    async fn get(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<Value>, BotError>;
}

#[derive(Deserialize)]
struct Context {
    channel_id: String,
    provider_binding_id: String,
    conversation_id: String,
    event_id: String,
    source: serde_json::Value,
    activity_verified: bool,
    expires_at: i64,
    activity: serde_json::Value,
}
pub struct EventVerifier<'a> {
    pub http: &'a reqwest::Client,
    pub gateway: &'a str,
    pub binding: &'a str,
    pub contexts: &'a dyn ContextStore,
}
impl EventVerifier<'_> {
    // formal: core — Apply admitted event reference, actor and input decisions, then return the original attested platform and time. | rules::setup_attestation::setup_verified_event_fields
    pub async fn verify(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
        supplied_activity: Option<&serde_json::Value>,
    ) -> Result<SetupEvent, BotError> {
        if !setup_reference(self.binding, binding, reference.as_bytes()) {
            tracing::warn!(stage = "reference", configured_binding = %self.binding, request_binding = %binding, "Bot Father event verification rejected the binding or event reference");
            return Err(BotError::Forbidden);
        }
        let url = format!("{}/v1/events/{reference}/context", self.gateway);
        let context_request = setup_context_request(supplied_activity);
        let request = match context_request {
            SetupContextRequest::Submit(activity) => self.http.post(url).json(activity),
            SetupContextRequest::Fetch => self.http.get(url),
        };
        let context: Context =
            serde_json::from_value(request_json(request.bearer_auth(credential)).await?)
                .map_err(|_| BotError::Unavailable)?;
        if !setup_context_allowed(
            binding,
            &context.provider_binding_id,
            context.activity_verified,
            context.source["platform"].as_str(),
        ) {
            tracing::warn!(
                stage = "context",
                binding_match = context.provider_binding_id == binding,
                activity_verified = context.activity_verified,
                source_type = ?context.source["type"].as_str(),
                source_platform = ?context.source["platform"].as_str(),
                "Bot Father event context was not admitted"
            );
            return Err(BotError::Forbidden);
        }
        let activity = &context.activity;
        let actor_id = match setup_actor(
            activity["actor"]["kind"].as_str(),
            activity["kind"]["type"].as_str(),
            activity["kind"]["ce"]["type"].as_str(),
            activity["actor"]["id"].as_str(),
            activity["conversation"]["kind"].as_str(),
        ) {
            SetupActor::Admitted(actor_id) => actor_id.to_owned(),
            SetupActor::ActorKind => {
                tracing::warn!(stage = "actor_kind", "Bot Father event actor was not human");
                return Err(BotError::Forbidden);
            }
            SetupActor::ActorId => {
                tracing::warn!(
                    stage = "actor_id",
                    "Bot Father event actor had no usable identity"
                );
                return Err(BotError::Forbidden);
            }
            SetupActor::Conversation => {
                tracing::warn!(
                    stage = "conversation",
                    "Bot Father event was not from a private conversation"
                );
                return Err(BotError::Invalid(
                    "Open a private conversation with Bot Father to create a Bot.".into(),
                ));
            }
        };
        // Preserve signed user input. The agent supplies structured workflow
        // actions separately; those actions cannot rewrite consent or identity.
        let input = setup_input(&activity["kind"])?;
        if let SetupContextRequest::Submit(activity) = context_request {
            let snapshot = serde_json::json!({
                "schema_version": 1,
                "channel_id": context.channel_id,
                "conversation_id": context.conversation_id,
                "activity": activity,
                "event_ref": reference,
            });
            self.contexts
                .retain(
                    binding,
                    &context.conversation_id,
                    &context.event_id,
                    context.expires_at,
                    &snapshot,
                )
                .await?;
        }
        let (platform, occurred_at) = setup_verified_event_fields(
            context.source["platform"].as_str(),
            activity["occurred_at"].as_str(),
        )
        .ok_or(BotError::Forbidden)?;
        Ok(SetupEvent {
            actor: ExternalActor {
                binding_id: binding.into(),
                channel_id: context.channel_id,
                conversation_id: context.conversation_id,
                actor_id,
                platform: platform.into(),
            },
            event_id: context.event_id,
            reference: reference.into(),
            occurred_at: occurred_at.into(),
            input,
        })
    }
}
// formal: core — Project the three wire tags to the exact connection notification rule. | rules::bot_setup_rules::setup_notification
pub fn is_connection_notification(activity: &serde_json::Value) -> bool {
    setup_notification(
        activity["actor"]["kind"].as_str(),
        activity["kind"]["type"].as_str(),
        activity["kind"]["ce"]["type"].as_str(),
    )
}

/// Require the binding read by the caller to belong to the configured setup and actor.
// formal: core — Project the actor binding and adapt the verified outcome to Layer 2 BotError. | rules::bot_setup_rules::admitted_setup_binding
pub fn require_admitted_binding(
    configured: &str,
    actor: &ExternalActor,
    stored: &str,
) -> Result<(), BotError> {
    if admitted_setup_binding(configured, &actor.binding_id, stored) {
        Ok(())
    } else {
        Err(BotError::Forbidden)
    }
}

/// Compare an already admitted command's event with the requested setup event and sender.
// formal: core — Project the Layer 2 event and Serde JSON fields into the verified comparison. | rules::bot_setup_rules::admitted_setup_event
pub fn require_admitted_event(
    actor: &ExternalActor,
    event: &str,
    reference: &str,
    source: &ExternalEventContext,
) -> Result<(), BotError> {
    let activity = &source.payload["activity"];
    let expected = SetupEventEvidence {
        reference,
        channel: &actor.channel_id,
        conversation: &actor.conversation_id,
        event,
        actor: Some(&actor.actor_id),
        platform: Some(&actor.platform),
    };
    let observed = SetupEventEvidence {
        reference: &source.reference,
        channel: &source.source_id,
        conversation: &source.conversation_id,
        event: &source.event_id,
        actor: activity["actor"]["id"].as_str(),
        platform: activity["source"]["platform"].as_str(),
    };
    if admitted_setup_event(
        expected,
        observed,
        activity["actor"]["kind"].as_str(),
        activity["kind"]["type"].as_str(),
        activity["kind"]["ce"]["type"].as_str(),
    ) {
        Ok(())
    } else {
        Err(BotError::Forbidden)
    }
}

// formal: core — Apply the verified input choice and format the retained command or interaction. | rules::bot_setup_rules::setup_input_plan
pub fn setup_input(kind: &serde_json::Value) -> Result<SetupInput, BotError> {
    match setup_input_plan(
        kind["type"].as_str(),
        kind["text"].as_str(),
        kind["name"].as_str(),
        kind["args"].as_str(),
        kind["block_id"].as_str(),
        kind["action_id"].as_str(),
    ) {
        SetupInputPlan::Message(message) => Ok(SetupInput::Text(message.into())),
        SetupInputPlan::Command(name, args) => Ok(SetupInput::Text(
            format!("/{name} {args}").trim_end().into(),
        )),
        SetupInputPlan::Notification => Ok(SetupInput::Notification),
        SetupInputPlan::Interaction(block_id, action_id) => Ok(SetupInput::Interaction {
            block_id: block_id.into(),
            action_id: action_id.into(),
        }),
        SetupInputPlan::Forbidden => Err(BotError::Forbidden),
        SetupInputPlan::Invalid => Err(BotError::Invalid(
            "This event cannot configure a Bot.".into(),
        )),
    }
}

/// Decode one bounded response from an authenticated setup request.
// formal: core — Apply the admitted status before bounded chunk reads and decode the retained bytes. | rules::bot_setup_rules::setup_response
pub async fn request_json(request: reqwest::RequestBuilder) -> Result<serde_json::Value, BotError> {
    let mut response = request.send().await.map_err(|_| BotError::Unavailable)?;
    match setup_response(response.status().as_u16()) {
        SetupResponse::Decode => {}
        SetupResponse::Forbidden => return Err(BotError::Forbidden),
        SetupResponse::Unavailable => return Err(BotError::Unavailable),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| BotError::Unavailable)? {
        if !setup_read_budget(bytes.len(), chunk.len()) {
            return Err(BotError::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| BotError::Unavailable)
}

/// The reply destination and expiry returned by the Gateway for one event.
#[derive(Deserialize)]
pub struct ReplyTarget {
    pub reply_target_ref: String,
    pub expires_at: u64,
}

/// Request a reply target for an already admitted event using the caller's client.
// formal: core — POST the verified event address, credential and empty request, then decode the bounded reply. | rules::setup_attestation::setup_reply_target_request
pub async fn request_reply_target(
    http: &reqwest::Client,
    gateway: &str,
    reference: &str,
    credential: &str,
) -> Result<ReplyTarget, BotError> {
    let plan = setup_reply_target_request(gateway, reference, credential);
    let request = http
        .post(format!(
            "{}{}{}{}",
            plan.gateway, plan.prefix, plan.reference, plan.suffix
        ))
        .bearer_auth(plan.credential)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(plan.body);
    serde_json::from_value(request_json(request).await?).map_err(|_| BotError::Unavailable)
}

/// Validate the one-hierarchy managed configuration with the caller's existing profile bounds.
// formal: core — Run the existing profile validators in their original order before applying the verified managed hierarchy requirement. | rules::bot_setup_rules::setup_configuration_policy
pub fn validate_configuration(
    configuration: &SetupConfiguration,
    bounds: ProfileCapacityBounds,
) -> Result<(), BotError> {
    let invalid = |error: ProfileError| BotError::Invalid(error.to_string());
    configuration.agent.validate().map_err(invalid)?;
    configuration.workspace.validate().map_err(invalid)?;
    configuration.sandbox.validate(bounds).map_err(invalid)?;
    configuration
        .availability
        .validate(ProfileVisibility::Private)
        .map_err(invalid)?;
    setup_configuration_policy(
        configuration.sandbox.model_access == ModelAccess::ChronoaiManaged,
        configuration.workspace.agent_profiles.len(),
        configuration.sandbox.workspace_profiles.len(),
    )
    .map_err(|reason| BotError::Invalid(reason.into()))
}
