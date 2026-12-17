//! Fenced delivery of one already authenticated provider replay frame.
//! Projection chooses the effect; observing a frame never implicitly sends.
use super::{
    answer_dispatch::AnswerDispatch,
    answer_identity::FrameOperation,
    custom_delivery::{effect_for, CustomFrame},
    delivery_gate::{CancelSend, DeliveryGate, SEND_WINDOW},
    delivery_receipts::answer_response_id,
    delivery_state::{DeliveryCheckpoint, DeliveryStatus},
    dispatcher::current_target,
    tool_reply_gate::{CancelReply, ReplyGate},
    tool_reply_store::{Admission, ReplyStore},
    Authority, CustomCheckpoint, ExecutionError, Journal, Lease, Phase, RoutedToolReplies,
    ToolReplyStatus,
};
use crate::{
    delivery::{
        durable::{receipt_for, DeliveryCoordinator},
        intents::{DeliveryOutcome, IntentReceipt},
        wire_keys::WireIdentity,
    },
    ingress::routing_store::{AdmittedPlan, EventIdentity, PlanStore, StoredTarget},
    providers::{RecoveryEvent, ResponsesEvent},
};
use cmaeg_core::{channel::ReplyChoice, message::OutboundMessage, seal::ReplyAddress};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[path = "delivery_batch.rs"]
mod batch;
#[path = "delivery_frame.rs"]
mod frame;
#[path = "delivery_input.rs"]
mod input;
#[path = "delivery_no_effect.rs"]
mod no_effect;
#[path = "delivery_state_ops.rs"]
mod state_ops;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "effect", content = "message")]
pub enum ReplayEffect {
    NoEffect,
    Reply(Box<OutboundMessage>),
    Custom(crate::delivery::local_stream::CustomStreamEffect),
}
pub enum FrameDelivery {
    Settled {
        cursor: u64,
        receipt: Option<IntentReceipt>,
    },
    /// No automatic resend or advance is safe; requires explicit reconciliation.
    Unknown,
}
pub struct RoutedDelivery {
    pub(super) stream_relay: Option<reqwest::Client>,
    pub(super) plans: PlanStore,
    pub(super) journal: Journal,
    pub(super) authority: Arc<dyn Authority>,
    pub(super) coordinator: DeliveryCoordinator,
}
impl RoutedDelivery {
    pub fn new(
        plans: PlanStore,
        journal: Journal,
        authority: Arc<dyn Authority>,
        coordinator: DeliveryCoordinator,
    ) -> Self {
        Self {
            stream_relay: None,
            plans,
            journal,
            authority,
            coordinator,
        }
    }

    pub fn tool_replies(&self) -> RoutedToolReplies {
        RoutedToolReplies::new(
            self.plans.clone(),
            self.journal.clone(),
            self.authority.clone(),
            self.coordinator.clone(),
        )
    }

    async fn deliver_frozen(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        body: &super::FrozenTurn,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        effect: ReplayEffect,
    ) -> Result<FrameDelivery, ExecutionError> {
        if lease.state.id != target.id
            || lease.state.root != plan.admission_id
            || lease.state.owner != plan.identity.owner
            || lease.state.request_hash != plan.request_hash
        {
            return Err(ExecutionError::Invalid);
        }
        self.journal.require_reply_open(plan, target).await?;
        self.journal.guard(lease).await?;
        let current = current_target(self.authority.as_ref(), plan, target).await?;
        let (checkpoint, custom_effect) =
            self.frame_checkpoint(plan, target, body, lease, frame, &effect)?;
        let Phase::Accepted { durable_cursor, .. } = &lease.state.phase else {
            return Err(ExecutionError::Invalid);
        };
        let answer_response_id = answer_response_id(frame, &effect);
        let frame_operation = FrameOperation::new(
            target,
            frame,
            &effect,
            &checkpoint,
            body.delivery.destination,
            self.journal.accepted_answer_receipts,
        )?;
        let operation = &frame_operation.id;
        if let Some(previous) = &lease.state.delivery {
            if previous.cursor == checkpoint.cursor {
                if previous.response_id != checkpoint.response_id
                    || previous.frame_hash != checkpoint.frame_hash
                    || previous.effect_hash != checkpoint.effect_hash
                    || previous.terminal != checkpoint.terminal
                {
                    return Err(ExecutionError::Invalid);
                }
                let mut status = previous.status.clone();
                if matches!(status, DeliveryStatus::Intent)
                    && matches!(effect, ReplayEffect::Reply(_))
                    && custom_effect.is_none()
                {
                    status = self
                        .reconcile_automatic_receipt(plan, target, lease, &frame_operation)
                        .await?;
                }
                match &status {
                    DeliveryStatus::Settled { receipt } if status.settled() => {
                        let receipt = match receipt {
                            Some(receipt) => Some(
                                self.journal
                                    .receipts(
                                        operation,
                                        &lease.state.owner,
                                        lease.state.retained_until,
                                    )
                                    .load(receipt)
                                    .await
                                    .map_err(|_| ExecutionError::Unavailable)?,
                            ),
                            None => None,
                        };
                        if checkpoint.terminal && !self.close(plan, target, lease).await? {
                            return Ok(FrameDelivery::Unknown);
                        }
                        self.journal
                            .acknowledge_frame(plan, target, lease, frame, body)
                            .await?;
                        if let (Some(id), Some(receipt)) = (answer_response_id, &receipt) {
                            self.observe_replayed_answer(plan, target, body, id, receipt)
                                .await;
                        }
                        return Ok(FrameDelivery::Settled {
                            cursor: frame.sequence_number,
                            receipt,
                        });
                    }
                    DeliveryStatus::Intent => {
                        if let Some(effect) = &custom_effect {
                            body.validate_settlement(
                                plan,
                                target,
                                &self.journal.keys,
                                (self.journal.clock)(),
                            )?;
                            return self
                                .deliver_custom(
                                    lease,
                                    CustomFrame {
                                        plan,
                                        target,
                                        frame,
                                        body,
                                        effect,
                                        operation_id: operation.as_str(),
                                    },
                                    true,
                                )
                                .await;
                        }
                        self.record(lease, DeliveryStatus::Unknown).await?;
                        return Ok(FrameDelivery::Unknown);
                    }
                    _ => return Ok(FrameDelivery::Unknown),
                }
            }
            if !previous.status.settled() {
                return Ok(FrameDelivery::Unknown);
            }
            if previous.terminal {
                return Err(ExecutionError::Invalid);
            }
            if Some(previous.cursor) != *durable_cursor {
                return Err(ExecutionError::Invalid);
            }
        }
        if durable_cursor.map_or(Some(0), |cursor| cursor.checked_add(1))
            != Some(frame.sequence_number)
        {
            return Err(ExecutionError::Invalid);
        }
        let event =
            body.settlement_event(plan, target, &self.journal.keys, (self.journal.clock)())?;
        self.observe_new_frame(plan, target, frame, &effect).await;
        if let Some(effect) = &custom_effect {
            let mut next = lease.state.clone();
            next.delivery = Some(checkpoint);
            self.journal.commit(lease, next).await?;
            return self
                .deliver_custom(
                    lease,
                    CustomFrame {
                        plan,
                        target,
                        frame,
                        body,
                        effect,
                        operation_id: operation.as_str(),
                    },
                    false,
                )
                .await;
        }
        if let ReplayEffect::Reply(message) = &effect {
            message.validate().map_err(|_| ExecutionError::Invalid)?;
            if body
                .delivery
                .default_destination
                .as_ref()
                .is_some_and(|destination| !destination.authorized(&current))
            {
                return Err(ExecutionError::AuthorityChanged);
            }
        }
        // This shared CAS reservation closes the race between projection's
        // suppression lookup and a concurrently admitted tool reply.
        let store = ReplyStore(self.journal.clone(), lease.partition.clone());
        let mut automatic = None;
        let mut suppressed = false;
        let mut replayed = None;
        if matches!(effect, ReplayEffect::Reply(_)) {
            match frame_operation.admit(&store, plan, target).await? {
                Admission::Claimed(claim) => automatic = Some(claim),
                Admission::Replay(receipt) => replayed = Some(receipt),
                Admission::Suppressed => suppressed = true,
                Admission::Pending => return Err(ExecutionError::Busy),
                Admission::Unknown => return Ok(FrameDelivery::Unknown),
                Admission::Closed => return Err(ExecutionError::Invalid),
            }
        }
        self.journal.guard(lease).await?;
        let mut next = lease.state.clone();
        next.delivery = Some(checkpoint);
        self.journal.commit(lease, next).await?;
        let mut dispatch = AnswerDispatch::NotDispatched;
        let mut receipt = match effect {
            ReplayEffect::Custom(_) => return Err(ExecutionError::Corrupt),
            ReplayEffect::NoEffect => None,
            ReplayEffect::Reply(_) if suppressed => None,
            ReplayEffect::Reply(_) if replayed.is_some() => replayed,
            ReplayEffect::Reply(_) if target.launch.event.expires_at <= (self.journal.clock)() => {
                Some(receipt_for(DeliveryOutcome::Rejected {
                    reason: "event_ref_expired".into(),
                }))
            }
            ReplayEffect::Reply(message) => {
                // Ephemeral Sync waiters have no durable completion receipt.
                if body.delivery.destination == ReplyChoice::Origin
                    && matches!(event.reply, ReplyAddress::Sync { .. })
                {
                    Some(receipt_for(DeliveryOutcome::Unsupported))
                } else {
                    self.journal.renew(lease).await?;
                    let scope = super::live_scope::Scope::new(
                        self.journal.clone(),
                        super::live_scope::Capture::execution(
                            lease.clone(),
                            automatic.as_deref().cloned(),
                        ),
                    );
                    let gate = DeliveryGate::new(
                        self.journal.clone(),
                        lease,
                        self.authority.clone(),
                        plan.clone(),
                        target.clone(),
                        current.version,
                        body.delivery.default_destination.clone(),
                    )
                    .with_scope(scope.clone());
                    let cancel = CancelSend(gate.clone());
                    let reply_gate = ReplyGate::automatic(
                        store.clone(),
                        automatic.as_ref().ok_or(ExecutionError::Corrupt)?,
                        gate,
                        event.expires_at,
                    )
                    .with_scope(scope.clone());
                    let cancel_reply = CancelReply(reply_gate.clone());
                    let destination = body
                        .delivery
                        .default_destination
                        .clone()
                        .map(|destination| (destination, operation.clone()));
                    let send = self.coordinator.reply_for_response(
                        current,
                        event,
                        *message,
                        reply_gate,
                        destination,
                        super::delivery_receipts::reply_source(frame, answer_response_id),
                        Some(WireIdentity::new(operation.clone(), Some(plan.admitted_at))),
                    );
                    #[cfg(not(test))]
                    let timed = tokio::time::timeout(SEND_WINDOW, send);
                    #[cfg(test)]
                    let timed = super::deferred_test_hooks::send_with_deadline(
                        operation,
                        SEND_WINDOW,
                        send,
                    );
                    let result = scope.run("automatic_reply", timed).await?;
                    *lease = scope.execution();
                    let reply = scope.reply();
                    let result = result.unwrap_or_else(|_| {
                        receipt_for(DeliveryOutcome::Unknown {
                            reason: "delivery_deadline".into(),
                        })
                    });
                    dispatch = if reply.is_accepted_answer() {
                        cancel.0.close_deferred()
                    } else {
                        cancel.0.close_dispatch()
                    };
                    automatic = Some(Box::new(reply));
                    drop(cancel_reply);
                    drop(cancel);
                    Some(result)
                }
            }
        };
        if !self
            .persist_frame_receipt(
                lease,
                &crate::telemetry::external_outcome::Scope {
                    stage: crate::telemetry::external_outcome::Stage::Delivery,
                    operation,
                    target: &target.id,
                    admitted_at: plan.admitted_at,
                },
                automatic.as_deref(),
                &mut receipt,
                dispatch,
            )
            .await?
        {
            return Ok(FrameDelivery::Unknown);
        }
        if lease
            .state
            .delivery
            .as_ref()
            .is_some_and(|value| value.terminal)
            && !self.close(plan, target, lease).await?
        {
            return Ok(FrameDelivery::Unknown);
        }
        self.journal
            .acknowledge_frame(plan, target, lease, frame, body)
            .await?;
        Ok(FrameDelivery::Settled {
            cursor: frame.sequence_number,
            receipt,
        })
    }
}
