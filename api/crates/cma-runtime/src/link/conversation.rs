use std::sync::Arc;

use axum::extract::{
    ws::{Message, WebSocket},
    Path, Query, State, WebSocketUpgrade,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use cma_runtime::conversation_admission::{
    conversation_entry, conversation_gap_count, conversation_initial_cursor,
    conversation_input_lane, conversation_output_mode, conversation_owner_header,
    conversation_requests_ack, conversation_send_mode, conversation_stream_anchor,
    dormant_conversation_matches, ConversationAttachment, ConversationEntry, ConversationInput,
    ConversationOutputMode, ConversationSendMode, DormantConversation,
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
    let bridge = match supervisor.bridge(&agent_id).await {
        Some(bridge) => bridge,
        None => match supervisor.dormant_slot_identity(&agent_id).await {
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
                match supervisor.ensure_bridge(&agent_id).await {
                    Ok(Some(bridge)) => bridge,
                    Ok(None) => return agent_not_found(),
                    Err(error) => return super::runtime_failure(error),
                }
            }
        },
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
            let Some(launch_operation) = supervisor
                .slot_attachment_launch_key(&slot, operation)
                .await
            else {
                return reattachment_failure("operation has no confirmed attachment for this slot");
            };
            match bridge
                .reattach_output(
                    &launch_operation,
                    &slot,
                    conversation,
                    query.stream_id,
                    &authority,
                )
                .await
            {
                Ok(evidence)
                    if !conversation_stream_anchor(
                        query.stream_id.is_some(),
                        evidence.boundary.acknowledged_through,
                    ) =>
                {
                    return reattachment_failure(
                        "reattachment after an acknowledgement requires the retained stream ID",
                    );
                }
                Ok(evidence) => Some(ReattachedOutput {
                    boundary: evidence.boundary,
                    acknowledged_payload_sha256: evidence
                        .acknowledged_payload_sha256
                        .map(|digest| crate::command::hex(&digest)),
                }),
                Err(error) => return reattachment_failure(error.to_string()),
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
        if !bridge.consume_capacity_recovery(challenge).await {
            return protocol_failure(
                StatusCode::CONFLICT,
                "capacity_recovery_lease",
                "capacity recovery lease is missing or already consumed",
                false,
            );
        }
    }
    let acknowledge_output = match bridge.select_output_acknowledgement(requests_ack) {
        Ok(acknowledge_output) => acknowledge_output,
        Err(()) => {
            return protocol_failure(
                StatusCode::CONFLICT,
                "output_acknowledgement_required",
                "this agent conversation requires durable output acknowledgement",
                false,
            );
        }
    };
    ws.max_message_size(MAX_FRAME_BYTES + 1 + lanes::OUTPUT_IDENTITY_BYTES)
        .max_frame_size(MAX_FRAME_BYTES + 1 + lanes::OUTPUT_IDENTITY_BYTES)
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

// formal: blocked — Project the parsed query and actual owner coordinates into dormant_conversation_matches. | UUID and ACP types | The rule binds the exact owned Agent, boot, operation and conversation. | conversation_admission::dormant_conversation_contract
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
    let ready = match serde_json::to_string(&ConversationReady {
        ready,
        reattached_output,
    }) {
        Ok(ready) => ready,
        Err(error) => {
            tracing::error!(%error, %agent_id, "conversation ready frame could not be encoded");
            return;
        }
    };
    if !send_owned(&mut socket, Message::Text(ready.into()), &authority).await {
        return;
    }
    if !acknowledge_output {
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
        if let Some(live) = reliable_live {
            pump_reliable_output(
                sink,
                live,
                output_bridge,
                &agent_id,
                output_authority,
                acknowledged_through,
            )
            .await;
        } else if let Some(mut live) = legacy_live {
            pump_output(sink, &mut live, output_bridge, &agent_id, output_authority).await;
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
            incoming = source.next() => match incoming {
                Some(Ok(Message::Binary(bytes))) => match lanes::unframe(&bytes) {
                    Some((lane, payload)) => match conversation_input_lane(
                        lane, acknowledge_output, lanes::OUTPUT_ACKNOWLEDGEMENT, lanes::CONVERSATION,
                    ) {
                        ConversationInput::Acknowledge => {
                            let Ok(_permit) = authority.permit().await else {
                                output.abort();
                                return;
                            };
                            let accepted = match lanes::output_acknowledgement(payload) {
                                Some((stream_id, cursor)) => {
                                    bridge.retained_output.acknowledge(stream_id, cursor).await
                                }
                                None => false,
                            };
                            if !accepted {
                                tracing::warn!("invalid conversation output acknowledgement");
                                output.abort();
                                return;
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
                    },
                    None => {}
                },
                Some(Ok(Message::Close(_))) | None => {
                    output.abort();
                    return;
                }
                Some(Ok(Message::Text(_))) => {
                    tracing::warn!("text frame ignored after the conversation ready frame");
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    tracing::warn!(%error, "conversation WebSocket input failed");
                    output.abort();
                    return;
                }
            }
        }
    }
}

async fn pump_reliable_output(
    mut sink: futures_util::stream::SplitSink<WebSocket, Message>,
    mut live: tokio::sync::watch::Receiver<()>,
    bridge: Arc<Bridge>,
    agent_id: &str,
    authority: OwnerSession,
    mut sent_cursor: u64,
) {
    loop {
        let snapshot = match bridge.retained_output.snapshot(sent_cursor).await {
            Ok(snapshot) => snapshot,
            Err(frames) => {
                tracing::error!(%agent_id, frames, "conversation output retention exhausted");
                let _ = send_owned(&mut sink, gap(frames), &authority).await;
                break;
            }
        };
        for frame in snapshot.frames {
            let bytes = lanes::acknowledged_frame(
                bridge.retained_output.stream_id(),
                frame.cursor,
                &frame.bytes,
            );
            if !send_owned(&mut sink, Message::Binary(bytes.into()), &authority).await {
                return;
            }
            sent_cursor = frame.cursor;
        }
        // Wait for stdout to drain and its final frame to be acknowledged before
        // closing. Process exit alone can race the stdout reader's final bytes.
        if snapshot.finished_and_acknowledged || live.changed().await.is_err() {
            break;
        }
    }
    let _ = send_owned(&mut sink, Message::Close(None), &authority).await;
}

// formal: blocked — Apply the retained broadcast and WebSocket outcomes, using conversation_gap_count for the wire count. | tokio broadcast and WebSocket sink | Preserve the original close and error order. | conversation_admission::conversation_gap_contract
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
        let message = match said {
            Ok(said) => outbound(said),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                tracing::error!(%agent_id, skipped, "conversation consumer lagged");
                gap(conversation_gap_count(skipped))
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        };
        if !send_owned(&mut sink, message, &authority).await {
            return;
        }
    }
    let _ = send_owned(&mut sink, Message::Close(None), &authority).await;
}

// formal: blocked — Await the original authority permit, select conversation_send_mode, and limit an owned frame to its deadline and two seconds. | tokio time and async sink | Clock and send effects remain outside the mode rule. | conversation_admission::conversation_send_contract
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
    let bounded = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let until = permit
        .deadline()
        .map_or(bounded, |deadline| deadline.min(bounded));
    tokio::time::timeout_at(until, sink.send(message))
        .await
        .is_ok_and(|result| result.is_ok())
}

// formal: blocked — Read at most the first two original HeaderMap occurrences and decode the single selected value. | HeaderMap and TransportOwner decoder | The conversation_owner_header rule refuses duplicates before decoding. | conversation_admission::conversation_owner_header_contract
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

fn outbound(said: Outbound) -> Message {
    match said {
        Outbound::Frame(bytes) => Message::Binary(lanes::frame(lanes::CONVERSATION, &bytes).into()),
        Outbound::Gap { frames } => gap(frames),
    }
}

fn gap(frames: usize) -> Message {
    let payload = serde_json::json!({ "frames": frames }).to_string();
    Message::Binary(lanes::frame(lanes::CONVERSATION_GAP, payload.as_bytes()).into())
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
pub(super) mod tests;
