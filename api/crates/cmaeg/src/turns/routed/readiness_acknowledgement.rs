//! One progress acknowledgement for a chat event held at conversation readiness.
use super::super::{
    delivery_gate::{CancelSend, DeliveryGate},
    model::delivery_event,
    storage, Lease,
};
use super::{Dispatcher, ExecutionError};
use crate::{
    channels::resolver::ResolvedChannel,
    delivery::{durable::DeliveryCoordinator, intents::ReplySource},
    ingress::routing_store::{AdmittedPlan, StoredTarget},
};
use cmaeg_core::{
    activity::ActivityKind, channel::Sink, message::OutboundMessage, seal::ReplyAddress,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

const KIND: &str = "routed_readiness_acknowledgement_v1";
const BUDGET: Duration = Duration::from_secs(2);

pub(super) struct Acknowledgement {
    delivery: DeliveryCoordinator,
    text: String,
    during_preparation: bool,
}

impl Dispatcher {
    pub(super) fn preparation_acknowledgement_enabled(&self) -> bool {
        self.acknowledgement
            .as_ref()
            .is_some_and(|notice| notice.during_preparation)
    }

    pub(in crate::turns::routed) fn with_readiness_acknowledgement(
        mut self,
        delivery: DeliveryCoordinator,
        text: &str,
        during_preparation: bool,
    ) -> Self {
        self.acknowledgement = Some(Acknowledgement {
            delivery,
            text: text.to_owned(),
            during_preparation,
        });
        self
    }

    pub(super) fn preparation_acknowledgement_at(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        channel: &ResolvedChannel,
    ) -> Option<Instant> {
        if !self.preparation_acknowledgement_enabled() || !eligible(plan, target, channel) {
            return None;
        }
        // Retained admissions carry a whole-second timestamp. Preserve the
        // elapsed wait across recovery without deriving it from sender time.
        let elapsed = (self.journal.clock)().saturating_sub(plan.admitted_at);
        let elapsed = Duration::from_secs(u64::try_from(elapsed).unwrap_or(0));
        let window = Duration::from_millis(channel.definition.reply.ack_after_ms.into());
        Some(Instant::now() + window.saturating_sub(elapsed))
    }

    pub(super) async fn wait_for_preparation<T>(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &Lease,
        channel: &Arc<ResolvedChannel>,
        due: Option<Instant>,
        work: impl Future<Output = Result<T, ExecutionError>> + Send,
    ) -> Result<T, ExecutionError> {
        let Some(due) = due else {
            return work.await;
        };
        let notice = async {
            tokio::time::sleep_until(due).await;
            self.acknowledge_readiness_wait(plan, target, lease, channel.clone())
                .await;
        };
        tokio::pin!(work, notice);
        tokio::select! {
            biased;
            ready = &mut work => {
                // Busy leaves the same message waiting. Once due, let the
                // bounded notice finish under this lease before retrying.
                if matches!(ready, Err(ExecutionError::Busy)) && Instant::now() >= due {
                    notice.await;
                }
                ready
            }
            () = &mut notice => work.await,
        }
    }

    pub(super) async fn acknowledge_readiness_wait(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &Lease,
        channel: Arc<ResolvedChannel>,
    ) {
        let Some(ack) = &self.acknowledgement else {
            return;
        };
        if !eligible(plan, target, &channel) {
            return;
        }
        let event = delivery_event(plan, target);
        let id = storage::identifier(&(KIND, &target.id));
        let result = tokio::time::timeout(BUDGET, async {
            if !matches!(self.journal.read::<serde_json::Value>(&id).await, Ok(None))
                || self.journal.guard(lease).await.is_err()
            {
                return;
            }
            if !ack.during_preparation
                && self
                    .journal
                    .write(
                        &id,
                        &plan.identity.owner,
                        plan.retained_until,
                        &(KIND, uuid::Uuid::new_v4()),
                        None,
                    )
                    .await
                    .is_err()
            {
                return;
            }
            let gate = DeliveryGate::new(
                self.journal.clone(),
                lease,
                self.authority.clone(),
                plan.clone(),
                target.clone(),
                channel.version,
                None,
            );
            let gate = if ack.during_preparation {
                gate.with_acknowledgement_attempt(id, KIND)
            } else {
                gate
            };
            let _cancel = CancelSend(gate.clone());
            let message = OutboundMessage {
                structured_content: None,
                reply_with_received_sticker: false,
                clear_native_attachments: false,
                native_media_update: None,
                whatsapp_template: None,
                native_attachments: vec![],
                thread_reply: matches!(
                    event.reply,
                    ReplyAddress::NyxidRelay {
                        thread_reply: true,
                        ..
                    }
                ),
                text: Some(ack.text.clone()),
                blocks: vec![],
                reply_to: None,
            };
            // A confirmed, rejected or uncertain acknowledgement leaves the
            // original provider body and its answer delivery state intact.
            let receipt = ack
                .delivery
                .reply_from(channel, event, message, gate, ReplySource::Acknowledgement)
                .await;
            tracing::debug!(
                outcome = receipt.delivery.kind(),
                "readiness acknowledgement delivery finished"
            );
        })
        .await;
        if result.is_err() {
            tracing::debug!("readiness acknowledgement delivery timed out");
        }
    }
}

fn eligible(plan: &AdmittedPlan, target: &StoredTarget, channel: &ResolvedChannel) -> bool {
    plan.targets
        .first()
        .is_some_and(|primary| primary.id == target.id)
        && matches!(
            plan.activity.kind,
            ActivityKind::Message { .. } | ActivityKind::Command { .. }
        )
        && !matches!(
            target.launch.event.reply,
            ReplyAddress::None | ReplyAddress::Sync { .. } | ReplyAddress::ResultWebhook { .. }
        )
        && channel
            .definition
            .consumer(Some(&target.launch.consumer))
            .is_some_and(|consumer| consumer.reply.destination.is_origin())
        && allows_acknowledgement(&channel.definition.reply)
}

pub(super) fn allows_acknowledgement(policy: &cmaeg_core::channel::ReplyPolicy) -> bool {
    policy.ack_after_ms != 0
        && policy
            .sinks
            .iter()
            .any(|sink| matches!(sink, Sink::Source {}))
}
