use crate::replay_rules::{
    indexed_kind, legacy_delta, legacy_feed, legacy_live_slot, legacy_next, legacy_opening,
    legacy_poll, legacy_stream_row, IndexedStatus, LegacyFeed, LegacyNext, LegacyPoll,
    LegacyStreamRow,
};
use crate::stream_telemetry::{self, CloseReason, Contract, ContractKind, Kind, Poll};
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    time::Duration,
};

use axum::response::{
    sse::{Event, KeepAlive},
    IntoResponse, Response, Sse,
};
use futures_util::{stream, Stream};
use layer2_core::{
    sandbox::{Agent, AgentEventStreamAuthorization, AgentLogKind},
    Caller,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{retrieve, ResponseObject, ResponseStatus};
use crate::AgentConversationState;

#[path = "stream_live.rs"]
mod live;

#[path = "stream_authorized.rs"]
mod authorized;
#[path = "stream_indexed.rs"]
mod indexed;
pub(super) use authorized::open as open_authorized;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponsesConnectionEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub sequence_number: u64,
    #[serde(flatten)]
    pub data: Map<String, Value>,
}

#[cfg(test)]
pub(super) fn open(
    state: AgentConversationState,
    caller: Caller,
    agent: Agent,
    turn: u64,
    watching: Option<layer2_core::sandbox::AgentLiveSubscription>,
) -> Response {
    open_inner(state, caller, agent, turn, watching, None, false)
}

// formal: core — Preserve pending frames, authorize every delivery and stop at the first later turn. | replay_rules::legacy_feed
fn open_inner(
    state: AgentConversationState,
    caller: Caller,
    agent: Agent,
    turn: u64,
    watching: Option<layer2_core::sandbox::AgentLiveSubscription>,
    authorization: Option<AgentEventStreamAuthorization>,
    indexed: bool,
) -> Response {
    let open = Open {
        state,
        caller,
        agent,
        turn,
        cursor: turn.saturating_sub(1),
        sequence: 0,
        pending: VecDeque::new(),
        tools: HashMap::new(),
        announced: false,
        output_count: 0,
        next_output_index: 0,
        ended: false,
        live: live::LiveState::new(watching),
        authorization,
        indexed,
        pagination_required: false,
    };
    let contract = Contract::new(ContractKind::Responses);
    let evidence = contract.clone();
    let body = stream::unfold(open, move |mut open| {
        let evidence = evidence.clone();
        async move {
            let mut quiet_pages = 0;
            loop {
                let step = legacy_feed(open.pending.len(), open.pagination_required, open.ended);
                if step == LegacyFeed::Deliver {
                    let value = open.pending.pop_front().expect("pending frame");
                    if let Some(authorization) = &open.authorization {
                        if let Err(error) =
                            open.state.reads.validate_event_stream(authorization).await
                        {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    }
                    return Some((Ok::<_, Infallible>(sse_event(value)), open));
                }
                if step == LegacyFeed::Pagination {
                    if let Some(held) = &open.authorization {
                        if let Err(error) = open.state.reads.validate_event_stream(held).await {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    }
                    evidence.record(CloseReason::PaginationRequired);
                    open.pagination_required = false;
                    open.ended = true;
                    let value = envelope(
                        "error",
                        open.sequence,
                        json!({"code":"response_pagination_required","message":"Read the response with output_page=true and its returned cursor; output was not truncated."}),
                    );
                    return Some((Ok(sse_event(value)), open));
                }
                if step == LegacyFeed::Close {
                    evidence.record(CloseReason::NormalTerminal);
                    return None;
                }
                let poll = Poll::new(Kind::Responses);
                let (agent, response, history, more) = if open.indexed {
                    match open.read_indexed().await {
                        Ok(value) => value,
                        Err(error) => {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    }
                } else {
                    let (agent, history) = match open.read().await {
                        Ok(value) => value,
                        Err(error) => {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    };
                    let Some(response) = retrieve::project(
                        &open.state.agent_page_origin,
                        &agent,
                        &history,
                        open.turn,
                    ) else {
                        poll.complete(false);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    (agent, response, history, false)
                };
                open.announce(&response);
                let mut message_count = 0;
                let turn = open.turn;
                for entry in &history {
                    let started = match &entry.kind {
                        AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
                        _ => None,
                    };
                    match legacy_stream_row(
                        turn,
                        open.cursor,
                        entry.seq,
                        started,
                        matches!(entry.kind, AgentLogKind::AgentMessage { .. }),
                    ) {
                        LegacyStreamRow::Stop => break,
                        LegacyStreamRow::Ignore => continue,
                        LegacyStreamRow::Count => {
                            message_count += 1;
                            continue;
                        }
                        LegacyStreamRow::Message => message_count += 1,
                        LegacyStreamRow::Deliver => {}
                    }
                    open.cursor = entry.seq;
                    match &entry.kind {
                        AgentLogKind::AgentMessage { content } => {
                            if open.indexed {
                                let message = retrieve::output_message(
                                    &agent,
                                    turn,
                                    open.output_count,
                                    content,
                                );
                                open.append_message(&message, open.output_count);
                                open.output_count += 1;
                            } else {
                                open.append_output(&response, message_count);
                            }
                        }
                        AgentLogKind::ToolCallStarted {
                            call_id,
                            title,
                            kind,
                            status,
                        } => {
                            let item = json!({"id": format!("tool_{}_{}", agent.id, entry.seq), "type": "cma_chat.tool_activity",
                            "call_id": call_id, "kind": kind, "target": title, "status": status, "duration_ms": null});
                            open.tools.insert(call_id.clone(), item.clone());
                            open.push_tool(&response.id, item);
                        }
                        AgentLogKind::ToolOutputReported { call_id, output } => {
                            if let Some(item) = open.tools.get_mut(call_id) {
                                item["output"] = json!(output);
                                let item = item.clone();
                                open.push_tool(&response.id, item);
                            }
                        }
                        AgentLogKind::ToolCallUpdated {
                            call_id,
                            title,
                            status,
                            output,
                        } => {
                            let item = open.tools.entry(call_id.clone()).or_insert_with(|| json!({
                            "id": format!("tool_{}_{}", agent.id, entry.seq), "type": "cma_chat.tool_activity",
                            "call_id": call_id, "kind": "unknown", "target": null, "duration_ms": null
                        }));
                            item["status"] = json!(status);
                            if let Some(title) = title {
                                item["target"] = json!(title);
                            }
                            if let Some(output) = output {
                                item["output"] = json!(output);
                            }
                            let item = item.clone();
                            open.push_tool(&response.id, item);
                        }
                        _ => {}
                    }
                }
                let (tools, frames) = if open.indexed {
                    (
                        serde_json::to_vec(&open.tools)
                            .ok()
                            .map(|bytes| bytes.len()),
                        serde_json::to_vec(&open.pending)
                            .ok()
                            .map(|bytes| bytes.len()),
                    )
                } else {
                    (None, None)
                };
                let status = match response.status {
                    ResponseStatus::Completed => IndexedStatus::Completed,
                    ResponseStatus::Failed => IndexedStatus::Failed,
                    ResponseStatus::Incomplete => IndexedStatus::Incomplete,
                    ResponseStatus::InProgress => IndexedStatus::InProgress,
                };
                let action = legacy_next(
                    open.indexed,
                    tools,
                    frames,
                    open.pagination_required,
                    more,
                    status,
                );
                if action == LegacyNext::Overflow {
                    open.pending.clear();
                    open.pagination_required = true;
                }
                if action == LegacyNext::Terminal {
                    open.finish_reasoning();
                    let kind = indexed_kind(status);
                    open.push(kind, json!({"response": response}));
                    open.ended = true;
                } else if action == LegacyNext::Live {
                    let committed = history
                        .iter()
                        .rev()
                        .find(|entry| matches!(entry.kind, AgentLogKind::AgentMessage { .. }))
                        .map_or(0, |entry| entry.seq);
                    open.drain_live(&agent, committed);
                }
                poll.complete(!open.pending.is_empty());
                match legacy_poll(open.indexed, open.pending.len(), more, quiet_pages) {
                    LegacyPoll::Yield => {
                        return Some((Ok(Event::default().comment("keep-alive")), open));
                    }
                    LegacyPoll::Continue(count) => quiet_pages = count,
                    LegacyPoll::Pause => tokio::time::sleep(Duration::from_millis(100)).await,
                    LegacyPoll::Immediate => {}
                }
            }
        }
    });
    let mut response = sse_response(body);
    response.extensions_mut().insert(contract);
    response
}

struct Open {
    state: AgentConversationState,
    caller: Caller,
    agent: Agent,
    turn: u64,
    cursor: u64,
    sequence: u64,
    pending: VecDeque<Value>,
    tools: HashMap<String, Value>,
    announced: bool,
    output_count: usize,
    next_output_index: usize,
    ended: bool,
    live: live::LiveState,
    authorization: Option<AgentEventStreamAuthorization>,
    indexed: bool,
    pagination_required: bool,
}

impl Open {
    // formal: no decision — Forward the original tool item and response ID.
    fn push_tool(&mut self, response_id: &str, item: Value) {
        self.push(
            "response.cma_chat.tool_activity",
            json!({"response_id": response_id, "item": item}),
        );
    }

    // formal: core — Emit the initial response pair only once. | replay_rules::legacy_opening
    fn announce(&mut self, response: &ResponseObject) {
        let Some((created, progress)) = legacy_opening(self.announced) else {
            return;
        };
        let mut opening = response.clone();
        opening.status = ResponseStatus::InProgress;
        opening.error = None;
        opening.incomplete_details = None;
        opening.output.clear();
        opening.usage = None;
        self.push(created, json!({"response": opening}));
        self.push(progress, json!({"response": opening}));
        self.announced = true;
    }

    // formal: no decision — Append the original payload and advance its saturated sequence.
    fn push(&mut self, kind: &str, body: Value) {
        self.pending.push_back(envelope(kind, self.sequence, body));
        self.sequence = self.sequence.saturating_add(1);
    }

    // formal: no decision — Forward the new durable output range in order.
    fn append_output(&mut self, response: &ResponseObject, count: usize) {
        for (ordinal, message) in response
            .output
            .iter()
            .enumerate()
            .take(count)
            .skip(self.output_count)
        {
            self.append_message(message, ordinal);
        }
        self.output_count = count;
    }

    // formal: core — Reuse an exact live slot and emit only the missing durable suffix. | replay_rules::legacy_live_slot
    fn append_message(&mut self, message: &super::OutputMessage, ordinal: usize) {
        let (announced, index) = legacy_live_slot(
            self.live.message_announced,
            ordinal,
            self.output_count,
            self.live.message_index,
            self.next_output_index,
        );
        if !announced {
            self.next_output_index += 1;
            let mut opening = message.clone();
            opening.status = "in_progress";
            opening.content.clear();
            self.push(
                "response.output_item.added",
                json!({"output_index": index, "item": opening}),
            );
        }
        for (content_index, content) in message.content.iter().enumerate() {
            let mut empty = content.clone();
            empty.text.clear();
            if !announced {
                self.push(
                    "response.content_part.added",
                    json!({"output_index": index, "item_id": message.id,
                        "content_index": content_index, "part": empty}),
                );
            }
            let prior = if announced {
                self.live.message_text.as_bytes()
            } else {
                &[]
            };
            if let Some(offset) = legacy_delta(content.text.as_bytes(), prior) {
                let delta = &content.text[offset..];
                self.push(
                    "response.output_text.delta",
                    json!({"output_index": index, "item_id": message.id,
                        "content_index": content_index, "delta": delta, "logprobs": []}),
                );
            }
            self.push(
                "response.output_text.done",
                json!({"output_index": index, "item_id": message.id,
                    "content_index": content_index, "text": content.text, "logprobs": []}),
            );
            self.push(
                "response.content_part.done",
                json!({"output_index": index, "item_id": message.id,
                    "content_index": content_index, "part": content}),
            );
        }
        self.push(
            "response.output_item.done",
            json!({"output_index": index, "item": message}),
        );
        self.live.message_announced = false;
        self.live.message_text.clear();
    }
}

// formal: no decision — Attach the original kind and sequence number.
fn envelope(kind: &str, sequence: u64, mut body: Value) -> Value {
    body["type"] = kind.into();
    body["sequence_number"] = sequence.into();
    body
}

// formal: no decision — Render the event name and JSON value.
fn sse_event(value: Value) -> Event {
    Event::default()
        .event(value["type"].as_str().unwrap_or("response.failed"))
        .json_data(value)
        .expect("Responses events are serializable")
}

// formal: no decision — Attach the fixed stream telemetry and headers.
fn sse_response<S: Stream<Item = Result<Event, Infallible>> + Send + 'static>(
    stream: S,
) -> Response {
    let mut response = Sse::new(stream_telemetry::observe(stream, Kind::Responses))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response
        .headers_mut()
        .insert("cache-control", "no-cache, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    response
}
