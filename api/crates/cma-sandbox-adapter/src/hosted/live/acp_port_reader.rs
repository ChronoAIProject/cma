//! Drive native reads and durable acknowledgements on one attachment lifetime.

use futures_util::StreamExt as _;
use tokio_tungstenite::tungstenite::{Error, Message};

use super::ingress::{Ack, AckReceiver, BridgeSource, IncomingFrame};
use super::{
    gap_count, unframe, Bridge, LANE_CONVERSATION, LANE_CONVERSATION_GAP, LANE_RETAINED_OUTPUT,
};
use crate::hosted::live::update_relay::UpdateRelay;
use crate::ConversationUpdate;

// formal: blocked — Keep exactly one reader and a bounded ACK owner per attachment. | Tokio stream, readiness, revocation and child cancellation | Transfer the queue once to the bounded writer. Cancel it before retiring the reader and preserve retry positions if the attachment closes. | hosted::live::acp::reader::progress_tests::cancelling_all_pending_readers_and_acks_preserves_retry_positions
pub(super) fn spawn(
    reader: impl std::ops::Deref<Target = Bridge> + Clone + Send + Sync + 'static,
    mut source: BridgeSource,
    reader_updates: UpdateRelay,
    acknowledged: AckReceiver,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ack_state = reader.output_ack_state().await;
        let mut output_activation = reader.output_activation().await;
        let mut output_drained = output_activation.is_none();
        // A rejected or lost native login must retire this connection so the
        // next receiver can replay uncommitted output and reauthenticate.
        let login_failed = async {
            if let Some(ready) = reader
                .subscription
                .as_ref()
                .and_then(|s| s.input_readiness())
            {
                if !matches!(
                    tokio::time::timeout(super::RETAINED_HISTORY_IDLE_DEADLINE, ready.check())
                        .await,
                    Ok(Ok(()))
                ) {
                    return;
                }
            }
            std::future::pending::<()>().await
        };
        tokio::pin!(login_failed);
        let mut acknowledged = Some(acknowledged);
        // JoinSet aborts its child if the reader is cancelled during delivery.
        // The ACK writer must progress independently even when dispatch owns the
        // shared sink while waiting for socket readiness.
        let mut ack_tasks = tokio::task::JoinSet::new();
        if reader_updates.bounded() {
            let reader = reader.clone();
            let state = ack_state.take();
            let mut acknowledgements = acknowledged.take().unwrap();
            ack_tasks.spawn(async move {
                while let Some(ack) = acknowledgements.recv().await {
                    if !acknowledge(&reader, ack, state.as_ref()).await {
                        return;
                    }
                }
            });
        }
        loop {
            let step = tokio::select! {
                biased;
                _ = reader.owner_revoked() => break,
                _ = &mut login_failed, if output_drained => break,
                _ = reader_updates.closed(), if reader_updates.bounded() => break,
                _ = ack_tasks.join_next(), if reader_updates.bounded() => break,
                activated = output_activated(&mut output_activation), if !output_drained => {
                    if !activated {
                        break;
                    }
                    ReaderStep::DrainOutput
                }
                frame = source.next() => match frame {
                    Some(frame) => ReaderStep::Frame(frame),
                    None => break,
                },
                Some(ack) = legacy_ack(&mut acknowledged) => ReaderStep::Ack(ack),
            };
            match step {
                ReaderStep::DrainOutput => {
                    if !run_bounded(
                        &reader_updates,
                        &mut ack_tasks,
                        drain_output(&reader, &reader_updates),
                    )
                    .await
                    {
                        break;
                    }
                    output_drained = true;
                }
                ReaderStep::Frame(frame) => {
                    if !run_bounded(
                        &reader_updates,
                        &mut ack_tasks,
                        dispatch(&reader, frame, &reader_updates),
                    )
                    .await
                    {
                        break;
                    }
                }
                ReaderStep::Ack(ack) => {
                    if !acknowledge(&reader, ack, ack_state.as_ref()).await {
                        break;
                    }
                }
            }
        }
        ack_tasks.shutdown().await;
        reader.finish().await;
    })
}

enum ReaderStep {
    DrainOutput,
    Frame(Result<IncomingFrame, Error>),
    Ack(Ack),
}

// formal: blocked — Race the real delivery with the relay close and ACK task exit. | Tokio JoinSet and update relay | Supply acp_reader::run_bounded the current relay mode, close future and same writer set. Preserve socket progress under data pressure. | hosted::live::acp::reader::progress_tests::all_attachment_readers_and_full_ack_queues_progress_under_data_pressure
async fn run_bounded(
    updates: &UpdateRelay,
    ack_tasks: &mut tokio::task::JoinSet<()>,
    operation: impl std::future::Future<Output = bool>,
) -> bool {
    crate::acp_reader::run_bounded(
        updates.bounded(),
        updates.closed(),
        ack_tasks,
        operation,
    )
    .await
}

// formal: blocked — Observe the output latch through its admitted receiver. | Tokio attachment watch | Forward the original optional receiver to acp_reader::activated without an additional subscription or early read. | hosted::live::acp::tests::output_tests::startup::retained_backlog_over_256_keeps_terminal_and_receipts_ordered_through_handshake
async fn output_activated(
    activation: &mut Option<crate::ingress_budget::observation::DeliveryWatchReceiver<bool>>,
) -> bool {
    crate::acp_reader::activated(activation).await
}

// formal: blocked — Stop reading if verified queued output cannot be drained. | Bridge lock, relay and scoped diagnostic | Keep the diagnostic owner active while draining. A failed drain terminates the read loop. | hosted::live::acp::output::budget_tests::socket_refusal_does_not_synthesize_ack_receipt_or_legacy_terminal
async fn drain_output(reader: &Bridge, updates: &UpdateRelay) -> bool {
    with_diagnostics(reader, async {
        match reader.drain_queued_output(updates).await {
            Ok(()) => true,
            Err(error) => {
                tracing::error!(%error, "retained runtime output was rejected");
                false
            }
        }
    })
    .await
}

// formal: blocked — Enter the diagnostic scope before inspecting a received frame. | Message ownership and Tokio task-local budget | Pass the owned frame and its original relay to the same admitted operation, refusing before constructing an uncovered error. | hosted::live::acp::ingress::error_tests::reader_diagnostic_scope_refuses_before_unowned_error_construction
pub(super) async fn dispatch(
    reader: &Bridge,
    frame: Result<IncomingFrame, Error>,
    updates: &UpdateRelay,
) -> bool {
    with_diagnostics(reader, dispatch_inner(reader, frame, updates)).await
}

// formal: blocked — Acknowledge only under the original control work scope. | Socket owner, charged ACK and captured stream state | Preserve the exact acknowledgement and progress owner. Report false on refusal or write failure. | hosted::live::acp::ingress::error_tests::independent_ack_diagnostics_keep_control_progress_and_refuse_before_send
pub(super) async fn acknowledge(
    reader: &Bridge,
    ack: Ack,
    state: Option<&super::output::OutputAckState>,
) -> bool {
    with_diagnostics(reader, async {
        reader.acknowledge_output(ack, state).await.is_ok()
    })
    .await
}

// formal: blocked — Isolate reader error construction from exhausted data storage. | Ingress class admission and task-local diagnostic storage | Run legacy work without a guard. Under admission reserve the original control plan before polling. Refusal returns false without running the operation. | hosted::live::acp::reader::control_tests::reader_and_ack_diagnostics_fit_beside_declared_control_work
async fn with_diagnostics(
    reader: &Bridge,
    operation: impl std::future::Future<Output = bool>,
) -> bool {
    use crate::ingress_budget::{diagnostic, IngressClass, IngressWorkScope};
    let Some(policy) = &reader.ingress else {
        return operation.await;
    };
    // Reader and ACK tasks do not inherit the opening caller's task locals.
    // Keep refusal/close diagnostics independent of exhausted data capacity.
    let plan = diagnostic::scope_entry_plan().expect("fixed diagnostic scope layout");
    let Ok(storage) = policy.admit(IngressClass::Control, plan) else {
        return false;
    };
    IngressWorkScope::new(storage)
        .initialize_owned(|| operation)
        .resolve_diagnostic_bool(policy, IngressClass::Control)
        .await
        .unwrap_or(false)
}

// formal: blocked — Preserve the negotiated output path and fail closed at a gap. | WebSocket message, admitted JSON and asynchronous relay | Use legacy_lane for conversation and gap traffic. Deliver an observed loss once before closing retained transport. Close on frame refusal. | hosted::live::acp::reader::control_tests::gap_on_a_retained_stream_publishes_loss_then_stops_without_an_ack
async fn dispatch_inner(
    reader: &Bridge,
    frame: Result<IncomingFrame, Error>,
    updates: &UpdateRelay,
) -> bool {
    let frame = match frame {
        Ok(frame) => frame,
        Err(error) => {
            tracing::warn!(%error, "conversation link read failed");
            return false;
        }
    };
    match &*frame {
        Message::Binary(bytes) => match unframe(bytes) {
            Some((LANE_CONVERSATION, payload)) => {
                if !crate::acp_reader::legacy_lane(reader.output.is_some()) {
                    tracing::error!("negotiated runtime output arrived without a receipt");
                    return false;
                }
                if let Err(error) = reader.receive(payload, updates).await {
                    tracing::error!(%error, "runtime conversation was rejected");
                    return false;
                }
            }
            Some((LANE_RETAINED_OUTPUT, payload)) => {
                if let Err(error) = reader.receive_output(payload, updates).await {
                    tracing::error!(%error, "retained runtime output was rejected");
                    return false;
                }
            }
            Some((LANE_CONVERSATION_GAP, payload)) => {
                let frames = match &reader.json_pools {
                    Some(pools) => match pools.decode(payload) {
                        Ok(frame) => frame.get("frames").and_then(serde_json::Value::as_u64),
                        Err(_) => return false,
                    },
                    None => gap_count(payload),
                };
                if let Some(frames) = frames {
                    updates.send(ConversationUpdate::Lost { frames }).await;
                }
                if !crate::acp_reader::legacy_lane(reader.output.is_some()) {
                    return false;
                }
            }
            _ => {}
        },
        Message::Close(_) => return false,
        Message::Text(_) => {
            tracing::debug!("text frame ignored after Ready declaration");
        }
        _ => {}
    }
    true
}

// formal: blocked — Poll the original ACK receiver only while the reader owns it. | Tokio receiver and pending future | Once the receiver has moved to its writer the legacy branch must never be ready. | hosted::live::acp::reader::control_tests::transferred_ack_receiver_cannot_wake_the_legacy_reader
async fn legacy_ack(receiver: &mut Option<AckReceiver>) -> Option<Ack> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "acp_reader_control_tests.rs"]
mod control_tests;

#[cfg(test)]
#[path = "acp_reader_progress_tests.rs"]
mod progress_tests;
