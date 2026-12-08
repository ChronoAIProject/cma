//! Per-event/consumer delivery steps, shared by every scheduler that delivers an event.
use super::{
    event::EventState,
    gate::Ungated,
    intents::{DeliveryOutcome, IntentReceipt},
    send::{SendContext, Sender},
};
use crate::{
    turns::{observer::DeliveryStep, outcomes::TurnOutcome},
    DeliveryConfig,
};
use cmaeg_core::message::OutboundMessage;
use std::time::Duration;
use tokio::time::Instant;
pub(super) async fn outcome_event(
    state: &mut EventState,
    outcome: TurnOutcome,
    answer_response_id: Option<&str>,
    sender: &Sender,
    config: &DeliveryConfig,
) {
    match outcome {
        TurnOutcome::Accepted { thread_reply, .. } => {
            state.thread_reply = thread_reply;
            state.terminal_at = None;
            if state.ack_due.is_none()
                && !state.first_send_done
                && state.channel.definition.reply.ack_after_ms > 0
            {
                state.ack_due = Some(
                    Instant::now()
                        + Duration::from_millis(state.channel.definition.reply.ack_after_ms.into()),
                );
            }
        }
        TurnOutcome::TextDelta { .. } => {
            state.last_output_at = Instant::now();
        }
        TurnOutcome::MessageCommitted { text } => {
            state.last_output_at = Instant::now();
            if state.channel.definition.reply.auto_final && !state.tool_replied {
                state.answer_attempted = true;
                send_text(
                    sender,
                    state,
                    text,
                    DeliveryStep::Answer,
                    answer_response_id,
                )
                .await;
            }
        }
        TurnOutcome::Completed { final_text } => {
            if state.channel.definition.reply.auto_final
                && !state.answer_attempted
                && !state.tool_replied
            {
                if let Some(text) = final_text {
                    state.answer_attempted = true;
                    send_text(
                        sender,
                        state,
                        text,
                        DeliveryStep::Answer,
                        answer_response_id,
                    )
                    .await;
                }
            }
            if !state.terminal
                && !state.first_send_done
                && !state.answer_attempted
                && !state.tool_replied
            {
                crate::telemetry::turn_trace::milestone(
                    &state.trace,
                    crate::telemetry::turn_trace::Stage::Channel,
                    crate::telemetry::turn_trace::Outcome::Silent,
                );
            }
            finish(state);
        }
        TurnOutcome::Failed { .. } | TurnOutcome::Incomplete { .. } => {
            if !state.tool_replied {
                send_text(
                    sender,
                    state,
                    config.failure_text.clone(),
                    DeliveryStep::Failure,
                    None,
                )
                .await;
            }
            finish(state);
        }
        TurnOutcome::ToolStarted { .. } | TurnOutcome::ToolFinished { .. } => {}
    }
}
const MAX_HEARTBEATS: u8 = 5;

pub(super) fn finish(state: &mut EventState) {
    state.terminal = true;
    state.terminal_at = Some(Instant::now());
    state.ack_due = None;
}
/// Next deadline at which `timer_step` has work for `state`, or `None` when
/// the event needs no future timer wakeups.
pub(super) fn next_timer_at(state: &EventState, config: &DeliveryConfig) -> Option<Instant> {
    if state.terminal_at.is_some() {
        return None;
    }
    let ack = (!state.first_send_done).then_some(state.ack_due).flatten();
    let heartbeat = (state.ack_sent
        && !state.tool_replied
        && !state.answer_attempted
        && state.heartbeats < MAX_HEARTBEATS)
        .then(|| {
            state
                .last_output_at
                .max(state.last_progress_at)
                .checked_add(config.heartbeat)
        })
        .flatten();
    match (ack, heartbeat) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}
/// One event's timers: its due ack, or its next heartbeat. Returns `true`
/// when it sent, which ends the current tick's pass over every event.
pub(super) async fn timer_step(
    state: &mut EventState,
    sender: &Sender,
    config: &DeliveryConfig,
) -> bool {
    if state.terminal_at.is_some() {
        return false;
    }
    if state.ack_due.is_some_and(|at| at <= Instant::now()) {
        state.ack_due = None;
        if !state.first_send_done {
            state.ack_sent = send_text(
                sender,
                state,
                config.ack_text.clone(),
                DeliveryStep::Ack,
                None,
            )
            .await;
            state.last_progress_at = Instant::now();
            return true;
        }
    }
    if state.ack_sent
        && !state.tool_replied
        && !state.answer_attempted
        && state.heartbeats < MAX_HEARTBEATS
        && state.last_output_at.max(state.last_progress_at).elapsed() >= config.heartbeat
    {
        state.heartbeats += 1;
        send_text(
            sender,
            state,
            "Still working…".into(),
            DeliveryStep::Heartbeat,
            None,
        )
        .await;
        state.last_progress_at = Instant::now();
        return true;
    }
    false
}
async fn send_text(
    sender: &Sender,
    state: &mut EventState,
    text: String,
    step: DeliveryStep,
    answer_response_id: Option<&str>,
) -> bool {
    let answer_response_id = answer_response_id.filter(|_| !text.trim().is_empty());
    let message = OutboundMessage {
        whatsapp_template: None,
        structured_content: None,
        reply_with_received_sticker: false,
        clear_native_attachments: false,
        native_media_update: None,
        native_attachments: Vec::new(),
        thread_reply: state.thread_reply,
        text: Some(text),
        blocks: vec![],
        reply_to: None,
    };
    let result = reply(sender, state, &message, step, answer_response_id).await;
    matches!(result.delivery, DeliveryOutcome::Confirmed { .. })
}
/// Send `message` for `state`'s event through the legacy lane's `Ungated`
/// gate and apply the send's effects as soon as it returns. The serial
/// worker reads no event state while a send awaits, so reads and writes keep
/// the order they had when the send mutated the state. The outcome is
/// reported as `step` of the consumer bound to the event reference.
pub(super) async fn reply(
    sender: &Sender,
    state: &mut EventState,
    message: &OutboundMessage,
    step: DeliveryStep,
    answer_response_id: Option<&str>,
) -> IntentReceipt {
    let context = SendContext {
        trace: &state.trace,
        channel: &state.channel,
        first_send_done: state.first_send_done,
        gate: &Ungated,
        wire: None,
    };
    let (result, effects) = sender.reply(&context, &state.event, message).await;
    state.first_send_done |= effects.first_send_done;
    if state.first_send_done {
        state.ack_due = None;
    }
    sender
        .observe_at(
            &state.event,
            step,
            &result.delivery,
            crate::turns::observer::Destination::Origin,
            None,
            super::activity_observation::Observation {
                answer_response_id,
                confirmed_part_ids: effects.confirmed_part_ids,
                ..Default::default()
            },
        )
        .await;
    result
}
