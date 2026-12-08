use super::{
    gate::{expired, SendGate, NO_CHAT_ROUTE},
    intents::{DeliveryOutcome, IntentReceipt},
    render::custom,
    sync::SyncRegistry,
    webhook_client::WebhookClient,
    wire_keys::{self, WireContext},
};
use crate::{channels::resolver::ResolvedChannel, turns::outcomes::TurnOutcome};
use cmaeg_core::{
    channel::Sink,
    message::OutboundMessage,
    problem::{Problem, ProblemCode},
    seal::{EventRefPayload, ReplyAddress},
};
use cmaeg_delivery::custom::{self as pure, Effect, EffectKind};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::sync::Arc;
#[derive(Clone)]
pub struct CustomDelivery {
    pub public_origin: String,
    pub waiters: Arc<SyncRegistry>,
    pub webhooks: WebhookClient,
    pub activity: Arc<dyn crate::turns::observer::ActivityObserver>,
}
impl CustomDelivery {
    pub fn new(public_origin: String, waiters: Arc<SyncRegistry>) -> Self {
        Self {
            public_origin,
            waiters,
            webhooks: WebhookClient::default(),
            activity: Arc::new(crate::turns::observer::NoopObserver),
        }
    }
    pub fn with_activity(
        mut self,
        activity: Arc<dyn crate::turns::observer::ActivityObserver>,
    ) -> Self {
        self.activity = activity;
        self
    }
    pub async fn reply(
        &self,
        gate: &dyn SendGate,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        message: &OutboundMessage,
    ) -> IntentReceipt {
        self.reply_with_wire(gate, channel, event, message, None)
            .await
    }
    pub(super) async fn reply_with_wire(
        &self,
        gate: &dyn SendGate,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        message: &OutboundMessage,
        wire: Option<WireContext<'_>>,
    ) -> IntentReceipt {
        if message.structured_content.is_some()
            || message.native_media_update.is_some()
            || message.clear_native_attachments
        {
            return super::send::unsupported();
        }
        let keyed = match wire.map(wire_keys::keyed_time).transpose() {
            Ok(keyed) => keyed,
            Err(reason) => {
                return super::send::refused(
                    custom::report(message),
                    DeliveryOutcome::Rejected {
                        reason: reason.into(),
                    },
                );
            }
        };
        let data = custom::data(event, message.text.as_deref(), Some(message), None);
        let _local_ticket = if matches!(event.reply, ReplyAddress::Sync { .. }) {
            match gate.enter_route(NO_CHAT_ROUTE).await {
                Ok(ticket) => Some(ticket),
                Err(refusal) => return super::durable::receipt_for(refusal.outcome()),
            }
        } else {
            None
        };
        // Commit point (Amendment R3 §R3.1): for a Sync-origin event the
        // emitted frame is the first side effect. Emitting to any other
        // address does nothing, so its first webhook attempt commits.
        if matches!(event.reply, ReplyAddress::Sync { .. }) && !gate.commit() {
            return super::send::refused(custom::report(message), expired());
        }
        let streamed = self.emit(event, "cmaeg.message", &data, false);
        self.observe_local(event, streamed).await;
        let delivery = self
            .webhook(
                gate,
                channel,
                event,
                ("cmaeg.response.message", data),
                streamed,
                None,
                keyed.as_ref().map(|(op, time)| (*op, time.as_str())),
            )
            .await;
        IntentReceipt {
            message_parts: vec![],
            message_ref: None,
            rendering: custom::report(message),
            delivery,
        }
    }
    pub fn stream(&self, event: &EventRefPayload, outcome: &TurnOutcome) -> bool {
        let Some(effect) = outcome_effect(outcome) else {
            return false;
        };
        let frame = pure::frame(custom::identity(event), effect);
        self.emit(event, frame.name, &frame.data, frame.terminal)
    }
    /// Deliver a terminal outcome to the result webhooks; `None` when the
    /// outcome is not terminal and nothing was sent.
    #[tracing::instrument(name="cmaeg.deliver", skip_all, fields(
        channel = %crate::telemetry::channel_hash(channel.id.as_str()), event_id = %event.event_id))]
    pub async fn outcome(
        &self,
        gate: &dyn SendGate,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        outcome: &TurnOutcome,
        answer_response_id: Option<&str>,
    ) -> Option<DeliveryOutcome> {
        let body = terminal(event, outcome)?;
        let answer_response_id = answer_response_id.filter(|_| {
            matches!(outcome, TurnOutcome::Completed { final_text: Some(text) } if !text.trim().is_empty())
        });
        let mut observation = crate::telemetry::operations::Operation::new(
            crate::telemetry::names::DELIVERY_DURATION,
            crate::telemetry::names::PLATFORM,
            "custom",
        );
        let delivered = self
            .webhook(gate, channel, event, body, false, answer_response_id, None)
            .await;
        observation.finish(delivered.kind());
        tracing::info!(
            outcome = delivered.kind(),
            "custom terminal delivery finished"
        );
        Some(delivered)
    }
    fn emit(
        &self,
        event: &EventRefPayload,
        name: &'static str,
        data: &Value,
        terminal: bool,
    ) -> bool {
        if let ReplyAddress::Sync { waiter } = &event.reply {
            self.waiters.emit(waiter, name, data, terminal)
        } else {
            false
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn webhook(
        &self,
        gate: &dyn SendGate,
        channel: &ResolvedChannel,
        event: &EventRefPayload,
        (kind, data): (&str, Value),
        streamed: bool,
        answer_response_id: Option<&str>,
        keyed: Option<(&str, &str)>,
    ) -> DeliveryOutcome {
        let legacy = keyed
            .is_none()
            .then(|| custom::result(&self.public_origin, event, kind, data.clone()));
        let mut result = if streamed {
            DeliveryOutcome::Confirmed {
                platform_message_id: None,
            }
        } else {
            DeliveryOutcome::Unsupported
        };
        let mut attempted = streamed;
        let mut ticket = None;
        for (ordinal, (url, hmac_key_id)) in channel
            .definition
            .reply
            .sinks
            .iter()
            .filter_map(|sink| match sink {
                Sink::ResultWebhook { url, hmac_key_id } => Some((url, hmac_key_id)),
                _ => None,
            })
            .enumerate()
        {
            if ticket.is_none() {
                match gate.enter_route(NO_CHAT_ROUTE).await {
                    Ok(admitted) => ticket = Some(admitted),
                    Err(refusal) => return refusal.outcome(),
                }
            }
            let outcome = match channel
                .definition
                .secrets
                .hmac_secrets
                .iter()
                .find(|(id, _)| id == hmac_key_id)
            {
                Some((_, key)) => {
                    let keyed_env = keyed.map(|(op, time)| {
                        custom::result_for(
                            &self.public_origin,
                            event,
                            kind,
                            data.clone(),
                            Some((op, url, ordinal as u32, time)),
                        )
                    });
                    let payload = keyed_env
                        .as_ref()
                        .unwrap_or_else(|| legacy.as_ref().unwrap());
                    self.webhooks
                        .send_gated_mode(url, key, payload, gate, keyed.is_some())
                        .await
                }
                None => DeliveryOutcome::Rejected {
                    reason: "webhook_key_missing".into(),
                },
            };
            let step = if kind == "cmaeg.response.failed" {
                crate::turns::observer::DeliveryStep::Failure
            } else {
                crate::turns::observer::DeliveryStep::Answer
            };
            crate::telemetry::delivery::webhook(step, &outcome);
            self.activity
                .checkpoint(
                    &event.record_id,
                    &event.event_id,
                    crate::activity::facts::delivery(
                        event.consumer.as_ref().map_or("default", |id| id.as_str()),
                        step,
                        &outcome,
                        crate::turns::observer::Destination::Origin,
                        &ReplyAddress::ResultWebhook {
                            url: url.to_owned(),
                            hmac_key_id: String::new(),
                        },
                        None,
                    )
                    .with_answer_response(answer_response_id),
                )
                .await;
            result = if attempted
                && (!matches!(result, DeliveryOutcome::Confirmed { .. })
                    || !matches!(outcome, DeliveryOutcome::Confirmed { .. }))
            {
                DeliveryOutcome::Unknown {
                    reason: "partial_sink_delivery".into(),
                }
            } else {
                outcome
            };
            attempted = true;
        }
        result
    }
    pub(crate) async fn observe_local(&self, event: &EventRefPayload, buffered: bool) {
        if !matches!(event.reply, ReplyAddress::Sync { .. }) {
            return;
        }
        crate::telemetry::delivery::local(buffered);
        let mut change = crate::activity::facts::delivery(
            event.consumer.as_ref().map_or("default", |id| id.as_str()),
            crate::turns::observer::DeliveryStep::Answer,
            &DeliveryOutcome::Unknown {
                reason: "local_stream".into(),
            },
            crate::turns::observer::Destination::Origin,
            &event.reply,
            None,
        );
        if let Some(delivery) = &mut change.delivery {
            delivery.outcome = if buffered { "buffered" } else { "unavailable" }.into();
        }
        self.activity
            .checkpoint(&event.record_id, &event.event_id, change)
            .await;
    }
}
fn outcome_effect(outcome: &TurnOutcome) -> Option<Effect<'_>> {
    match outcome {
        TurnOutcome::TextDelta { text } => Some(Effect::Delta(text)),
        TurnOutcome::MessageCommitted { text } => Some(Effect::Message {
            text,
            message: serde_json::to_value(OutboundMessage {
                whatsapp_template: None,
                structured_content: None,
                reply_with_received_sticker: false,
                clear_native_attachments: false,
                native_media_update: None,
                native_attachments: Vec::new(),
                thread_reply: false,
                text: Some(text.clone()),
                blocks: vec![],
                reply_to: None,
            })
            .expect("message serializes"),
        }),
        TurnOutcome::Completed { final_text } => Some(Effect::Completed(final_text.as_deref())),
        TurnOutcome::Failed { .. } | TurnOutcome::Incomplete { .. } => Some(Effect::Failed {
            problem: serde_json::to_value(Problem::new(
                ProblemCode::ProviderUnavailable,
                502,
                "provider turn did not complete",
            ))
            .expect("problem serializes"),
        }),
        _ => None,
    }
}
fn terminal(event: &EventRefPayload, outcome: &TurnOutcome) -> Option<(&'static str, Value)> {
    let kind = match outcome {
        TurnOutcome::Completed { .. } => EffectKind::Completed,
        TurnOutcome::Failed { .. } | TurnOutcome::Incomplete { .. } => EffectKind::Failed,
        _ => return None,
    };
    let frame = pure::frame(custom::identity(event), outcome_effect(outcome)?);
    Some((kind.webhook_name()?, frame.data))
}

#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "custom_activity_tests.rs"]
mod activity_tests;
