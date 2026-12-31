use std::sync::Arc;

use axum::extract::{
    ws::{Message, WebSocket},
    Path, Query, State, WebSocketUpgrade,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use cma_runtime::conversation_admission::{
    conversation_broadcast, conversation_entry, conversation_initial_cursor,
    conversation_input_lane, conversation_output_mode, conversation_owner_header,
    conversation_reattachment, conversation_requests_ack, conversation_send_completed,
    conversation_send_deadline, conversation_send_mode, conversation_snapshot,
    dormant_conversation_matches, ConversationAttachment, ConversationBroadcast,
    ConversationBroadcastStep, ConversationDeadline, ConversationEntry, ConversationInput,
    ConversationOutputMode, ConversationReattachment, ConversationSendMode, ConversationSnapshot,
    DormantConversation,
};
use cma_runtime::conversation_relay_effects::{
    conversation_ack_payload, conversation_ack_status, conversation_attachment_key,
    conversation_bridge, conversation_bridge_origin, conversation_delivery_outcome,
    conversation_frame_limit, conversation_outbound_frame, conversation_output_worker,
    conversation_ready, conversation_recovery_outcome, conversation_sent_cursor,
    conversation_socket_input, conversation_wait_output, conversation_watch_output,
    ConversationAck, ConversationAckStatus, ConversationBridge, ConversationBridgeOrigin,
    ConversationFrame, ConversationMessage, ConversationOutbound, ConversationSocketInput,
    ConversationWorker,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::agent_capacity_recovery::RetainedOutputBoundary;
use cma_runtime_wire::ConversationId;
use futures_util::{SinkExt as _, StreamExt as _};
use serde::Serialize;
use uuid::Uuid;

use super::protocol_failure;
use crate::bridge::{Bridge, Outbound, MAX_FRAME_BYTES};
use crate::lanes::{self, Ready};
use crate::manager_ownership::OwnerSession;
use crate::supervisor::Supervisor;

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConversationQuery {
    output_ack: Option<String>,
    capacity_recovery_challenge: Option<String>,
    boot_id: Option<String>,
    rt_op_id: Option<String>,
    conversation_id: Option<ConversationId>,
    stream_id: Option<Uuid>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReattachedOutput {
    boundary: RetainedOutputBoundary,
    #[serde(skip_serializing_if = "Option::is_none")]
    acknowledged_payload_sha256: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConversationReady<'a> {
    #[serde(flatten)]
    ready: Ready<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reattached_output: Option<ReattachedOutput>,
}

// formal: core — Apply the checked bridge, attachment, recovery lease and acknowledgement outcomes. | conversation_relay_effects::conversation_bridge
pub(super) async fn conversation(
    ws: WebSocketUpgrade,
    Path(agent_id): Path<String>,
    Query(query): Query<ConversationQuery>,
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
) -> Response {
    let owner = match ownership_header(&headers) {
        Ok(owner) => owner,
        Err(error) => return super::runtime_failure(error),
    };
    let authority = match supervisor.manager_ownership.session(&agent_id, owner).await {
        Ok(authority) => authority,
        Err(error) => return super::runtime_failure(error),
    };
    let requests_ack = conversation_requests_ack(query.output_ack.as_deref());
    let bridge = match conversation_bridge_origin(supervisor.bridge(&agent_id).await) {
        ConversationBridgeOrigin::Active(bridge) => bridge,
        ConversationBridgeOrigin::LookUpDormant => {
            match supervisor.dormant_slot_identity(&agent_id).await {
                None => return agent_not_found(),
                Some((dormant_op, dormant_conversation)) => {
                    if !matches_dormant_attachment(
                        &query,
                        supervisor.boot_id(),
                        &agent_id,
                        &dormant_op,
                        &dormant_conversation,
                        &authority,
                    ) {
                        return reattachment_failure(
                        "attachment requires the selected boot, mutation receipt and acknowledged output",
                    );
                    }
                    if let Err(error) = authority.permit().await {
                        return super::runtime_failure(error);
                    }
                    match conversation_bridge(supervisor.ensure_bridge(&agent_id).await) {
                        ConversationBridge::Relay(bridge) => bridge,
                        ConversationBridge::Missing => return agent_not_found(),
                        ConversationBridge::Refuse(error) => return super::runtime_failure(error),
                    }
                }
            }
        }
    };
    let reattached_output = match conversation_entry(
        (
            query.boot_id.as_deref(),
            query.rt_op_id.as_deref(),
            query.conversation_id.as_ref(),
        ),
        supervisor.boot_id(),
        query.output_ack.as_deref(),
        query.capacity_recovery_challenge.is_some(),
        query.stream_id.is_some(),
        supervisor.has_retained_home(),
    ) {
        ConversationEntry::Reattach {
            operation,
            conversation,
        } => {
            let slot = AgentSlot::new(agent_id.clone());
            let launch_operation = match conversation_attachment_key(
                supervisor
                    .slot_attachment_launch_key(&slot, operation)
                    .await,
            ) {
                Ok(operation) => operation,
                Err(detail) => return reattachment_failure(detail),
            };
            let observed = bridge
                .reattach_output(
                    &launch_operation,
                    &slot,
                    conversation,
                    query.stream_id,
                    &authority,
                )
                .await
                .map(|evidence| {
                    let cursor = evidence.boundary.acknowledged_through;
                    (evidence, cursor)
                });
            match conversation_reattachment(observed, query.stream_id.is_some()) {
                ConversationReattachment::Attach(evidence) => Some(ReattachedOutput {
                    boundary: evidence.boundary,
                    acknowledged_payload_sha256: evidence
                        .acknowledged_payload_sha256
                        .map(|digest| crate::command::hex(&digest)),
                }),
                ConversationReattachment::StreamRequired => {
                    return reattachment_failure(
                        "reattachment after an acknowledgement requires the retained stream ID",
                    );
                }
                ConversationReattachment::Refuse(error) => {
                    return reattachment_failure(error.to_string())
                }
            }
        }
        // Capacity recovery has its own single-use proof bound to the live bridge.
        // An unindexed runtime cannot accept a v4 mutation or produce a v4 receipt.
        ConversationEntry::WithoutAttachment => None,
        ConversationEntry::Refuse => {
            return reattachment_failure(
                "attachment requires the selected boot, mutation receipt and acknowledged output",
            );
        }
    };
    if let Some(challenge) = query.capacity_recovery_challenge.as_deref() {
        let _permit = match authority.permit().await {
            Ok(permit) => permit,
            Err(error) => return super::runtime_failure(error),
        };
        if let Err(refusal) =
            conversation_recovery_outcome(bridge.consume_capacity_recovery(challenge).await)
        {
            return protocol_failure(
                StatusCode::CONFLICT,
                refusal.code,
                refusal.detail,
                refusal.retryable,
            );
        }
    }
    let acknowledge_output =
        match conversation_delivery_outcome(bridge.select_output_acknowledgement(requests_ack)) {
            Ok(acknowledge_output) => acknowledge_output,
            Err(refusal) => {
                return protocol_failure(
                    StatusCode::CONFLICT,
                    refusal.code,
                    refusal.detail,
                    refusal.retryable,
                );
            }
        };
    let frame_limit = conversation_frame_limit(MAX_FRAME_BYTES, lanes::OUTPUT_IDENTITY_BYTES)
        .expect("the fixed conversation frame limit fits usize");
    ws.max_message_size(frame_limit)
        .max_frame_size(frame_limit)
        .on_upgrade(move |socket| {
            relay_conversation(
                socket,
                bridge,
                agent_id,
                acknowledge_output,
                authority,
                reattached_output,
            )
        })
        .into_response()
}

fn agent_not_found() -> Response {
    protocol_failure(
        StatusCode::NOT_FOUND,
        "agent_not_found",
        "agent process was not found",
        false,
    )
}

// formal: core — Project query and owner coordinates and apply the checked dormant attachment match. | conversation_admission::dormant_conversation_matches
fn matches_dormant_attachment(
    query: &ConversationQuery,
    boot_id: &str,
    agent_id: &str,
    dormant_op: &str,
    dormant_conversation: &ConversationId,
    authority: &OwnerSession,
) -> bool {
    dormant_conversation_matches(
        ConversationAttachment {
            output_ack: query.output_ack.as_deref(),
            challenge: query.capacity_recovery_challenge.as_deref(),
            boot: query.boot_id.as_deref(),
            operation: query.rt_op_id.as_deref(),
            conversation: query.conversation_id.as_ref().map(|id| id.0.as_ref()),
            has_stream: query.stream_id.is_some(),
        },
        DormantConversation {
            boot: boot_id,
            operation: dormant_op,
            conversation: dormant_conversation.0.as_ref(),
            agent: agent_id,
        },
        authority
            .owner()
            .as_ref()
            .map(|owner| owner.agent_id.as_str()),
    )
}

fn reattachment_failure(detail: impl Into<String>) -> Response {
    protocol_failure(
        StatusCode::CONFLICT,
        "output_reattachment_refused",
        detail,
        false,
    )
}

// formal: core — Apply the checked ready, output worker and input actions under the existing biased transport selection. | conversation_relay_effects::conversation_socket_input
async fn relay_conversation(
    mut socket: WebSocket,
    bridge: Arc<Bridge>,
    agent_id: String,
    acknowledge_output: bool,
    authority: OwnerSession,
    reattached_output: Option<ReattachedOutput>,
) {
    // Subscribe before the first snapshot; cursor filtering makes notifications
    // observed on both sides of a snapshot harmless.
    let (reliable_live, legacy_live, ready) = match conversation_output_mode(acknowledge_output) {
        ConversationOutputMode::Acknowledged => (
            Some(bridge.retained_output.subscribe()),
            None,
            Ready::agent(&agent_id).with_acknowledgement(bridge.retained_output.stream_id()),
        ),
        ConversationOutputMode::Legacy => (None, Some(bridge.subscribe()), Ready::agent(&agent_id)),
    };
    let ready = ready.with_owner(authority.owner());
    let acknowledged_through = conversation_initial_cursor(
        reattached_output
            .as_ref()
            .map(|evidence| evidence.boundary.acknowledged_through),
    );
    let encoded = serde_json::to_string(&ConversationReady {
        ready,
        reattached_output,
    });
    let (ready, replay_backlog) = match conversation_ready(encoded, acknowledge_output) {
        Ok(ready) => ready,
        Err(error) => {
            tracing::error!(%error, %agent_id, "conversation ready frame could not be encoded");
            return;
        }
    };
    if !send_owned(&mut socket, Message::Text(ready.into()), &authority).await {
        return;
    }
    if replay_backlog {
        for held in bridge.backlog().await {
            if !send_owned(&mut socket, outbound(held), &authority).await {
                return;
            }
        }
    }

    let (sink, mut source) = socket.split();
    let output_bridge = Arc::clone(&bridge);
    let output_authority = authority.clone();
    let mut output = tokio::spawn(async move {
        match conversation_output_worker(reliable_live, legacy_live) {
            ConversationWorker::Reliable(live) => {
                pump_reliable_output(
                    sink,
                    live,
                    output_bridge,
                    &agent_id,
                    output_authority,
                    acknowledged_through,
                )
                .await;
            }
            ConversationWorker::Legacy(mut live) => {
                pump_output(sink, &mut live, output_bridge, &agent_id, output_authority).await;
            }
            ConversationWorker::Idle => {}
        }
    });
    loop {
        tokio::select! {
            biased;
            _ = authority.expired() => { output.abort(); return; }
            result = &mut output => {
                if let Err(error) = result {
                    tracing::warn!(%error, "conversation output task failed");
                }
                return;
            }
            incoming = source.next() => {
                let observed = incoming.map(|result| result.map(|message| match message {
                    Message::Binary(bytes) => ConversationMessage::Binary(bytes),
                    Message::Close(_) => ConversationMessage::Close,
                    Message::Text(_) => ConversationMessage::Text,
                    _ => ConversationMessage::Control,
                }));
                match conversation_socket_input(observed) {
                    ConversationSocketInput::Binary(bytes) => {
                        if let Some((lane, payload)) = lanes::unframe(&bytes) {
                            match conversation_input_lane(
                                lane, acknowledge_output, lanes::OUTPUT_ACKNOWLEDGEMENT, lanes::CONVERSATION,
                            ) {
                                ConversationInput::Acknowledge => {
                                    let Ok(_permit) = authority.permit().await else {
                                        output.abort();
                                        return;
                                    };
                                    let accepted = match conversation_ack_payload(lanes::output_acknowledgement(payload)) {
                                        ConversationAck::Send((stream_id, cursor)) => {
                                            bridge.retained_output.acknowledge(stream_id, cursor).await
                                        }
                                        ConversationAck::Close => false,
                                    };
                                    match conversation_ack_status(accepted) {
                                        ConversationAckStatus::Continue => {}
                                        ConversationAckStatus::WarnAndAbort => {
                                            tracing::warn!("invalid conversation output acknowledgement");
                                            output.abort();
                                            return;
                                        }
                                    }
                                }
                                ConversationInput::Agent => {
                                    if authority.permit().await.is_err()
                                        || !bridge.send_owned(payload.to_vec(), authority.clone()).await
                                    {
                                        output.abort();
                                        return;
                                    }
                                }
                                ConversationInput::Unsupported(lane) => {
                                    tracing::warn!(lane, "frame arrived on an unsupported conversation lane");
                                }
                            }
                        }
                    }
                    ConversationSocketInput::Close => {
                        output.abort();
                        return;
                    }
                    ConversationSocketInput::Text => {
                        tracing::warn!("text frame ignored after the conversation ready frame");
                    }
                    ConversationSocketInput::Ignore => {}
                    ConversationSocketInput::Failure(error) => {
                        tracing::warn!(%error, "conversation WebSocket input failed");
                        output.abort();
                        return;
                    }
                }
            }
        }
    }
}

// formal: core — Apply the checked retained snapshot, cursor and watch outcomes around frame writes. | conversation_relay_effects::conversation_sent_cursor
async fn pump_reliable_output(
    mut sink: futures_util::stream::SplitSink<WebSocket, Message>,
    mut live: tokio::sync::watch::Receiver<()>,
    bridge: Arc<Bridge>,
    agent_id: &str,
    authority: OwnerSession,
    mut sent_cursor: u64,
) {
    loop {
        let observed = bridge.retained_output.snapshot(sent_cursor).await;
        let snapshot = match conversation_snapshot(observed) {
            ConversationSnapshot::Replay(snapshot) => snapshot,
            ConversationSnapshot::SendGapAndClose(frames) => {
                tracing::error!(%agent_id, frames, "conversation output retention exhausted");
                let _ =
                    send_owned(&mut sink, gap(lanes::CONVERSATION_GAP, frames), &authority).await;
                break;
            }
        };
        for frame in snapshot.frames {
            let bytes = lanes::acknowledged_frame(
                bridge.retained_output.stream_id(),
                frame.cursor,
                &frame.bytes,
            );
            let sent = send_owned(&mut sink, Message::Binary(bytes.into()), &authority).await;
            let Some(cursor) = conversation_sent_cursor(frame.cursor, sent) else {
                return;
            };
            sent_cursor = cursor;
        }
        // Wait for stdout to drain and its final frame to be acknowledged before
        // closing. Process exit alone can race the stdout reader's final bytes.
        if !conversation_wait_output(snapshot.finished_and_acknowledged)
            || !conversation_watch_output(live.changed().await)
        {
            break;
        }
    }
    let _ = send_owned(&mut sink, Message::Close(None), &authority).await;
}

// formal: core — Observe the broadcast outcome and apply the checked frame, gap or close disposition. | conversation_admission::conversation_broadcast
async fn pump_output(
    mut sink: futures_util::stream::SplitSink<WebSocket, Message>,
    live: &mut tokio::sync::broadcast::Receiver<Outbound>,
    bridge: Arc<Bridge>,
    agent_id: &str,
    authority: OwnerSession,
) {
    loop {
        let said = tokio::select! {
            _ = bridge.ended() => break,
            said = live.recv() => said,
        };
        let observed = match said {
            Ok(said) => ConversationBroadcast::Received(said),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                tracing::error!(%agent_id, skipped, "conversation consumer lagged");
                ConversationBroadcast::Lagged(skipped)
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => ConversationBroadcast::Closed,
        };
        let message = match conversation_broadcast(observed) {
            ConversationBroadcastStep::Send(said) => outbound(said),
            ConversationBroadcastStep::SendGap(frames) => gap(lanes::CONVERSATION_GAP, frames),
            ConversationBroadcastStep::Close => break,
        };
        if !send_owned(&mut sink, message, &authority).await {
            return;
        }
    }
    let _ = send_owned(&mut sink, Message::Close(None), &authority).await;
}

// formal: core — Apply the checked send mode, deadline and nested write outcome after observing the permit. | conversation_admission::conversation_send_deadline
async fn send_owned<S>(sink: &mut S, message: Message, authority: &OwnerSession) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    let Ok(permit) = authority.permit().await else {
        return false;
    };
    if matches!(
        conversation_send_mode(authority.owner().is_some()),
        ConversationSendMode::Direct
    ) {
        return sink.send(message).await.is_ok();
    }
    let now = tokio::time::Instant::now();
    let cap = std::time::Duration::from_secs(2);
    let bounded = now + cap;
    let deadline = permit.deadline();
    let remaining = deadline.map(|deadline| {
        deadline
            .checked_duration_since(now)
            .map(|time| time.as_nanos())
    });
    let until = match conversation_send_deadline(remaining, cap.as_nanos()) {
        ConversationDeadline::Owner => deadline.unwrap_or(bounded),
        ConversationDeadline::SendLimit => bounded,
    };
    let observed = tokio::time::timeout_at(until, sink.send(message))
        .await
        .map(|result| result.map_err(|_| ()))
        .map_err(|_| ());
    conversation_send_completed(observed)
}

// formal: core — Select the sole owner header before decoding it and render the existing refusal. | conversation_admission::conversation_owner_header
pub(super) fn ownership_header(
    headers: &HeaderMap,
) -> crate::failure::Result<Option<cma_runtime_wire::owner_protocol::TransportOwner>> {
    let mut values = headers
        .get_all(cma_runtime_wire::owner_protocol::OWNER_HEADER)
        .iter();
    let first = values.next();
    let repeated = first.is_some() && values.next().is_some();
    let invalid = || {
        crate::failure::RuntimeError::rejected(
            "manager_ownership_invalid",
            "invalid ownership header",
        )
    };
    let Some(value) = conversation_owner_header(first, repeated).map_err(|_| invalid())? else {
        return Ok(None);
    };
    cma_runtime_wire::owner_protocol::TransportOwner::from_header(
        value.to_str().map_err(|_| invalid())?,
    )
    .map(Some)
    .map_err(|_| invalid())
}

// formal: core — Encode the exact lane and frame payload or gap count selected for the observed message. | conversation_relay_effects::conversation_outbound_frame
fn outbound(said: Outbound) -> Message {
    let observed = match said {
        Outbound::Frame(bytes) => ConversationOutbound::Frame(bytes),
        Outbound::Gap { frames } => ConversationOutbound::Gap(frames),
    };
    match conversation_outbound_frame(observed, lanes::CONVERSATION, lanes::CONVERSATION_GAP) {
        ConversationFrame::Binary { lane, bytes } => {
            Message::Binary(lanes::frame(lane, &bytes).into())
        }
        ConversationFrame::Gap { lane, frames } => gap(lane, frames),
    }
}

// formal: no decision — Encode the supplied frame count and use the supplied lane.
fn gap(lane: u8, frames: usize) -> Message {
    let payload = serde_json::json!({ "frames": frames }).to_string();
    Message::Binary(lanes::frame(lane, payload.as_bytes()).into())
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
pub(super) mod tests;
