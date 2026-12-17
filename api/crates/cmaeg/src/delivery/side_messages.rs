//! Bounded side-message transport with independent route pacing.
use std::sync::Arc;

use cmaeg_core::{
    message::{Block, OutboundMessage, MAX_MESSAGE_TEXT_BYTES},
    seal::EventRefPayload,
};
use tokio::sync::Semaphore;

use super::{
    activity_observation::Observation,
    durable::receipt_for,
    gate::SendGate,
    intents::{DeliveryOutcome, IntentReceipt},
    send::{SendContext, Sender},
    wire_keys::WireContext,
};
use crate::{
    channels::resolver::ResolvedChannel,
    turns::observer::{DeliveryStep, Destination},
};

#[derive(Clone)]
pub(crate) struct SideMessageDelivery {
    sender: Arc<Sender>,
    capacity: Arc<Semaphore>,
}

impl SideMessageDelivery {
    pub(super) fn new(answer_sender: &Sender) -> Self {
        Self {
            sender: Arc::new(Sender {
                custom: answer_sender.custom.clone(),
                keys: answer_sender.keys.clone(),
                relay: answer_sender.relay.clone(),
                pacing: Default::default(),
                consumed: Default::default(),
                observer: answer_sender.observer.clone(),
            }),
            capacity: Arc::new(Semaphore::new(4)),
        }
    }

    pub(crate) async fn send(
        &self,
        channel: &Arc<ResolvedChannel>,
        event: &EventRefPayload,
        message: &OutboundMessage,
        gate: &dyn SendGate,
        effect_id: &str,
    ) -> IntentReceipt {
        let (receipt, mut confirmed_part_ids) = if let Ok(_permit) = self.capacity.try_acquire() {
            let trace = tracing::Span::current();
            let context = SendContext {
                trace: &trace,
                channel,
                first_send_done: true,
                gate,
                wire: Some(WireContext {
                    operation: effect_id,
                    event_time: None,
                }),
            };
            let mut notice = message.clone();
            if let Some(text) = notice.text.take() {
                const PREFIX: &str = "Progress: ";
                if text.len() + PREFIX.len() <= MAX_MESSAGE_TEXT_BYTES {
                    notice.text = Some(format!("{PREFIX}{text}"));
                } else {
                    // Preserve the full request text budget for existing callers.
                    notice.text = Some("Progress".into());
                    notice.blocks.insert(0, Block::Text { text });
                }
            }
            let (receipt, effects) = self.sender.reply(&context, event, &notice).await;
            (receipt, effects.confirmed_part_ids)
        } else {
            (
                receipt_for(DeliveryOutcome::Rejected {
                    reason: "side_message_capacity".into(),
                }),
                Vec::new(),
            )
        };
        for part in &receipt.message_parts {
            match part.message_ref.open(&self.sender.keys) {
                Ok(reference) => confirmed_part_ids.push(reference.payload.platform_message_id),
                Err(_) => tracing::warn!("could not read confirmed side-message part"),
            }
        }
        self.sender
            .observe_at(
                event,
                DeliveryStep::SideMessage,
                &receipt.delivery,
                Destination::Origin,
                None,
                Observation {
                    effect_id: Some(effect_id),
                    confirmed_part_ids,
                    ..Default::default()
                },
            )
            .await;
        receipt
    }
}
