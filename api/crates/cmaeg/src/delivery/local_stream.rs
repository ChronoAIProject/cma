//! Local queue evidence is deliberately separate from platform delivery receipts.
use super::{
    custom::CustomDelivery,
    destination::WebhookDestination,
    gate::{SendGate, NO_CHAT_ROUTE},
    intents::DeliveryOutcome,
    render::custom,
};
use crate::{channels::resolver::ResolvedChannel, turns::outcomes::TurnOutcome};
use cmaeg_core::{
    channel::Sink,
    message::OutboundMessage,
    problem::{Problem, ProblemCode},
    seal::{EventRefPayload, ReplyAddress},
};
use cmaeg_delivery::custom::{self as pure, Effect, EffectKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[cfg(test)]
#[path = "local_stream_tests.rs"]
mod tests;

pub use cmaeg_engine::LocalStreamOutcome;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CustomStreamEffect {
    Delta { text: String },
    Message { text: String },
    Completed { final_text: Option<String> },
    Failed,
}
impl CustomStreamEffect {
    pub(crate) fn project(outcome: &TurnOutcome, answer: bool) -> Option<Self> {
        match outcome {
            TurnOutcome::TextDelta { text } if answer => Some(Self::Delta { text: text.clone() }),
            TurnOutcome::MessageCommitted { text } if answer => {
                Some(Self::Message { text: text.clone() })
            }
            TurnOutcome::Completed { final_text } => Some(Self::Completed {
                final_text: answer.then(|| final_text.clone()).flatten(),
            }),
            TurnOutcome::Failed { .. } | TurnOutcome::Incomplete { .. } => Some(Self::Failed),
            _ => None,
        }
    }
    fn effect_kind(&self) -> EffectKind {
        match self {
            Self::Delta { .. } => EffectKind::Delta,
            Self::Message { .. } => EffectKind::Message,
            Self::Completed { .. } => EffectKind::Completed,
            Self::Failed => EffectKind::Failed,
        }
    }
    pub(crate) fn terminal(&self) -> bool {
        self.effect_kind().terminal()
    }
    pub(crate) fn webhook(&self) -> bool {
        self.effect_kind().webhook_name().is_some()
    }
    pub(crate) fn frame(&self, event: &EventRefPayload) -> (&'static str, Value) {
        let effect = match self {
            Self::Delta { text } => Effect::Delta(text),
            Self::Message { text } => Effect::Message {
                text,
                message: serde_json::to_value(OutboundMessage {
                    text: Some(text.clone()),
                    blocks: vec![],
                    reply_to: None,
                    structured_content: None,
                    reply_with_received_sticker: false,
                    clear_native_attachments: false,
                    native_media_update: None,
                    native_attachments: vec![],
                    whatsapp_template: None,
                    thread_reply: false,
                })
                .expect("message serializes"),
            },
            Self::Completed { final_text } => Effect::Completed(final_text.as_deref()),
            Self::Failed => Effect::Failed {
                problem: serde_json::to_value(Problem::new(
                    ProblemCode::ProviderUnavailable,
                    502,
                    "provider turn did not complete",
                ))
                .expect("problem serializes"),
            },
        };
        let frame = pure::frame(custom::identity(event), effect);
        (frame.name, frame.data)
    }
}
impl CustomDelivery {
    /// A terminal refusal can close the original waiter without sending content
    /// under expired or revoked authority. This never invokes external sinks.
    pub(crate) fn refuse_local(
        &self,
        event: &EventRefPayload,
        refusal: Problem,
    ) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        let data = custom::data(event, None, None, Some(refusal));
        if self.waiters.emit(waiter, "cmaeg.failed", &data, true) {
            LocalStreamOutcome::Buffered
        } else {
            LocalStreamOutcome::Unavailable
        }
    }

    /// Only an explicitly negotiated waiter distinguishes response completion
    /// from final media completion. Existing clients keep their terminal frame.
    pub(crate) fn local_response(
        &self,
        event: &EventRefPayload,
        effect: &CustomStreamEffect,
        response_id: &str,
    ) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        if !self.waiters.media_responses(waiter) {
            return self.local(event, effect);
        }
        let (legacy, data) = effect.frame(event);
        if effect.terminal() && !self.waiters.retain_terminal(waiter, legacy, &data) {
            return LocalStreamOutcome::Unavailable;
        }
        let frame = pure::response_frame(
            pure::Frame {
                name: legacy,
                data,
                terminal: effect.terminal(),
            },
            response_id,
            &media_responses_url(event),
        );
        if effect.terminal() {
            self.waiters
                .bound(waiter, std::time::Duration::from_secs(120));
        }
        if self
            .waiters
            .emit(waiter, frame.name, &frame.data, frame.terminal)
        {
            LocalStreamOutcome::Buffered
        } else {
            LocalStreamOutcome::Unavailable
        }
    }
    pub(crate) fn local_media_response(
        &self,
        event: &EventRefPayload,
        data: &Value,
    ) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        if !self.waiters.media_responses(waiter) {
            return LocalStreamOutcome::Unavailable;
        }
        if self
            .waiters
            .emit(waiter, "cmaeg.media.response", data, false)
        {
            LocalStreamOutcome::Buffered
        } else {
            LocalStreamOutcome::Unavailable
        }
    }
    pub(crate) fn finish_media(&self, event: &EventRefPayload, failed: bool) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        if !self.waiters.media_responses(waiter) {
            return LocalStreamOutcome::Unavailable;
        }
        let (original, mut data) = self
            .waiters
            .original_terminal(waiter)
            .unwrap_or_else(|| ("cmaeg.completed", custom::data(event, None, None, None)));
        let failed = failed || original == "cmaeg.failed";
        self.close_media(event, &mut data, failed)
    }
    /// An authority refusal may close a waiter, but must not re-emit content
    /// that was retained under its formerly valid authorization.
    pub(crate) fn refuse_media(
        &self,
        event: &EventRefPayload,
        refusal: Problem,
    ) -> LocalStreamOutcome {
        let mut data = custom::data(event, None, None, Some(refusal));
        self.close_media(event, &mut data, true)
    }
    fn close_media(
        &self,
        event: &EventRefPayload,
        data: &mut Value,
        failed: bool,
    ) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        if !self.waiters.media_responses(waiter) {
            return LocalStreamOutcome::Unavailable;
        }
        let frame = pure::media_completion(data.clone(), failed);
        *data = frame.data;
        if self.waiters.emit(waiter, frame.name, data, frame.terminal) {
            LocalStreamOutcome::Buffered
        } else {
            LocalStreamOutcome::Unavailable
        }
    }
    pub(crate) async fn send_media_webhook(
        &self,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        data: Value,
        destination: &WebhookDestination,
        gate: &dyn SendGate,
        wire: (&str, i64, u32),
    ) -> DeliveryOutcome {
        self.send_frozen_webhook(
            channel,
            event,
            "cmaeg.media.response",
            data,
            destination,
            gate,
            wire,
        )
        .await
    }
    pub(crate) fn lost_local_stream(&self, event: &EventRefPayload) {
        if let ReplyAddress::Sync { waiter } = &event.reply {
            // The original frame is never replayed. A waiter surviving a worker
            // failure receives an explicit failure control; restart has no waiter.
            self.waiters.emit(
                waiter,
                "cmaeg.failed",
                &json!({
                    "event_id": event.event_id, "conversation_id": event.conversation_id,
                    "error": {"code":"internal", "detail":"sync_delivery_lost"},
                }),
                true,
            );
        }
    }
    pub(crate) fn local(
        &self,
        event: &EventRefPayload,
        effect: &CustomStreamEffect,
    ) -> LocalStreamOutcome {
        let ReplyAddress::Sync { waiter } = &event.reply else {
            return LocalStreamOutcome::Unavailable;
        };
        let (name, data) = effect.frame(event);
        if self.waiters.emit(waiter, name, &data, effect.terminal()) {
            LocalStreamOutcome::Buffered
        } else {
            LocalStreamOutcome::Unavailable
        }
    }
    /// One explicit frozen webhook leg. This method never emits a local frame.
    pub(crate) async fn send_webhook(
        &self,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        effect: &CustomStreamEffect,
        destination: &WebhookDestination,
        gate: &dyn SendGate,
        wire: (&str, i64, u32),
    ) -> DeliveryOutcome {
        if !effect.webhook() {
            return DeliveryOutcome::Rejected {
                reason: "webhook_destination_revoked".into(),
            };
        }
        let kind = effect
            .effect_kind()
            .webhook_name()
            .expect("delta refused before send");
        let (_, data) = effect.frame(event);
        self.send_frozen_webhook(channel, event, kind, data, destination, gate, wire)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn send_frozen_webhook(
        &self,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        kind: &str,
        data: Value,
        destination: &WebhookDestination,
        gate: &dyn SendGate,
        (operation, event_time, sink_ordinal): (&str, i64, u32),
    ) -> DeliveryOutcome {
        if !webhook_authorized(channel, destination) {
            return DeliveryOutcome::Rejected {
                reason: "webhook_destination_revoked".into(),
            };
        }
        let Some((_, key)) = channel
            .definition
            .secrets
            .hmac_secrets
            .iter()
            .find(|(id, _)| id == &destination.hmac_key_id)
        else {
            return DeliveryOutcome::Rejected {
                reason: "webhook_key_missing".into(),
            };
        };
        let Some(time) = super::wire_keys::format_rfc3339_utc(event_time) else {
            return DeliveryOutcome::Rejected {
                reason: "webhook_event_time_invalid".into(),
            };
        };
        let envelope = custom::result_for(
            &self.public_origin,
            event,
            kind,
            data,
            Some((operation, &destination.url, sink_ordinal, &time)),
        );
        let _ticket = match gate.enter_route(NO_CHAT_ROUTE).await {
            Ok(ticket) => ticket,
            Err(refusal) => return refusal.outcome(),
        };
        self.webhooks
            .send_gated_mode(&destination.url, key, &envelope, gate, true)
            .await
    }
}
fn media_responses_url(event: &EventRefPayload) -> String {
    pure::media_responses_path(event.channel_id.as_str(), event.event_id.as_str())
}

pub(crate) fn webhook_authorized(
    channel: &ResolvedChannel,
    destination: &WebhookDestination,
) -> bool {
    channel.definition.reply.sinks.iter().any(|sink| matches!(sink,
        Sink::ResultWebhook { url, hmac_key_id } if url == &destination.url && hmac_key_id == &destination.hmac_key_id))
}

pub(crate) fn webhook_secret_authorized(
    channel: &ResolvedChannel,
    url: &str,
    secret: &cmaeg_core::channel::Secret,
) -> bool {
    channel.definition.reply.sinks.iter().any(|sink| {
        matches!(sink, Sink::ResultWebhook { url: current_url, hmac_key_id }
            if current_url == url && channel.definition.secrets.hmac_secrets.iter()
                .any(|(id, key)| id == hmac_key_id && key == secret))
    })
}
