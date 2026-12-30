use super::{
    beginning, make, message, output, parity::suffix, projection, tool, update, AgentLogKind,
};
use crate::responses::{
    v2::{stream::sse, ActivityItem},
    OutputMessage, ResponsesConnectionEvent,
};
use axum::{
    body::to_bytes,
    response::{IntoResponse, Sse},
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::Value;
use std::convert::Infallible;

// Both replay paths start with created and in_progress. Item indexes include
// tools, while the numeric suffix on a message ID counts only messages.
const OUTPUT: &[(&str, &str)] = &[
    (
        "response.output_item.added",
        r#"{"output_index":0,"item":{"id":"mcp_read","type":"mcp_call","server_label":"cma","name":"tool","arguments":"","output":null,"error":null,"status":"in_progress"},"type":"response.output_item.added","sequence_number":2}"#,
    ),
    (
        "response.mcp_call.in_progress",
        r#"{"output_index":0,"item_id":"mcp_read","type":"response.mcp_call.in_progress","sequence_number":3}"#,
    ),
    (
        "response.output_item.added",
        r#"{"output_index":1,"item":{"id":"msg_agt_indexed_3","type":"message","status":"in_progress","role":"assistant","content":[]},"type":"response.output_item.added","sequence_number":4}"#,
    ),
    (
        "response.content_part.added",
        r#"{"output_index":1,"item_id":"msg_agt_indexed_3","content_index":0,"part":{"type":"output_text","text":"","annotations":[],"logprobs":[]},"type":"response.content_part.added","sequence_number":5}"#,
    ),
    (
        "response.output_text.delta",
        r#"{"output_index":1,"item_id":"msg_agt_indexed_3","content_index":0,"delta":"é","logprobs":[],"type":"response.output_text.delta","sequence_number":6}"#,
    ),
    (
        "response.output_text.delta",
        r#"{"output_index":1,"item_id":"msg_agt_indexed_3","content_index":0,"delta":"clair","logprobs":[],"type":"response.output_text.delta","sequence_number":7}"#,
    ),
    (
        "response.output_text.done",
        r#"{"output_index":1,"item_id":"msg_agt_indexed_3","content_index":0,"text":"éclair","logprobs":[],"type":"response.output_text.done","sequence_number":8}"#,
    ),
    (
        "response.content_part.done",
        r#"{"output_index":1,"item_id":"msg_agt_indexed_3","content_index":0,"part":{"type":"output_text","text":"éclair","annotations":[],"logprobs":[]},"type":"response.content_part.done","sequence_number":9}"#,
    ),
    (
        "response.output_item.done",
        r#"{"output_index":1,"item":{"id":"msg_agt_indexed_3","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"éclair","annotations":[],"logprobs":[]}]},"type":"response.output_item.done","sequence_number":10}"#,
    ),
    (
        "response.mcp_call.completed",
        r#"{"output_index":0,"item_id":"mcp_read","type":"response.mcp_call.completed","sequence_number":11}"#,
    ),
    (
        "response.output_item.done",
        r#"{"output_index":0,"item":{"id":"mcp_read","type":"mcp_call","server_label":"cma","name":"tool","arguments":"","output":null,"cma:output":{"text":"found","truncated":false},"error":null,"status":"completed"},"type":"response.output_item.done","sequence_number":12}"#,
    ),
    (
        "response.output_item.added",
        r#"{"output_index":2,"item":{"id":"mcp_check","type":"mcp_call","server_label":"cma","name":"tool","arguments":"","output":null,"error":null,"status":"in_progress"},"type":"response.output_item.added","sequence_number":13}"#,
    ),
    (
        "response.mcp_call.in_progress",
        r#"{"output_index":2,"item_id":"mcp_check","type":"response.mcp_call.in_progress","sequence_number":14}"#,
    ),
    (
        "response.mcp_call.failed",
        r#"{"output_index":2,"item_id":"mcp_check","type":"response.mcp_call.failed","sequence_number":15}"#,
    ),
    (
        "response.output_item.done",
        r#"{"output_index":2,"item":{"id":"mcp_check","type":"mcp_call","server_label":"cma","name":"tool","arguments":"","output":null,"error":null,"status":"failed"},"type":"response.output_item.done","sequence_number":16}"#,
    ),
    (
        "response.output_item.added",
        r#"{"output_index":3,"item":{"id":"msg_agt_indexed_3_1","type":"message","status":"in_progress","role":"assistant","content":[]},"type":"response.output_item.added","sequence_number":17}"#,
    ),
    (
        "response.content_part.added",
        r#"{"output_index":3,"item_id":"msg_agt_indexed_3_1","content_index":0,"part":{"type":"output_text","text":"","annotations":[],"logprobs":[]},"type":"response.content_part.added","sequence_number":18}"#,
    ),
    (
        "response.output_text.delta",
        r#"{"output_index":3,"item_id":"msg_agt_indexed_3_1","content_index":0,"delta":"Done","logprobs":[],"type":"response.output_text.delta","sequence_number":19}"#,
    ),
    (
        "response.output_text.done",
        r#"{"output_index":3,"item_id":"msg_agt_indexed_3_1","content_index":0,"text":"Done","logprobs":[],"type":"response.output_text.done","sequence_number":20}"#,
    ),
    (
        "response.content_part.done",
        r#"{"output_index":3,"item_id":"msg_agt_indexed_3_1","content_index":0,"part":{"type":"output_text","text":"Done","annotations":[],"logprobs":[]},"type":"response.content_part.done","sequence_number":21}"#,
    ),
    (
        "response.output_item.done",
        r#"{"output_index":3,"item":{"id":"msg_agt_indexed_3_1","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"Done","annotations":[],"logprobs":[]}]},"type":"response.output_item.done","sequence_number":22}"#,
    ),
];

#[derive(Deserialize)]
struct WithItem<T> {
    item: T,
}

#[test]
fn output_literals_decode_as_connection_events_and_typed_items() {
    for (offset, &(name, data)) in OUTPUT.iter().enumerate() {
        let event: ResponsesConnectionEvent = serde_json::from_str(data).unwrap();
        assert_eq!(event.event_type, name);
        assert_eq!(event.sequence_number, offset as u64 + 2);
        if let Some(item) = event.data.get("item") {
            let decoded = match item["type"].as_str().unwrap() {
                "message" => {
                    let frame: WithItem<OutputMessage> = serde_json::from_str(data).unwrap();
                    serde_json::to_value(frame.item).unwrap()
                }
                "mcp_call" => {
                    let frame: WithItem<ActivityItem> = serde_json::from_str(data).unwrap();
                    serde_json::to_value(frame.item).unwrap()
                }
                kind => panic!("missing output item reader for {kind}"),
            };
            assert_eq!(&decoded, item);
        }
        let literal: Value = serde_json::from_str(data).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), literal);
    }
}

async fn assert_replay(path: &str, next: usize, events: Vec<Value>) {
    let terminal = OUTPUT.len() + 2;
    assert_eq!(events.len(), terminal + 1 - next, "{path} from {next}");
    let frames = events
        .into_iter()
        .map(|event| Ok::<_, Infallible>(sse(event)));
    let body = Sse::new(stream::iter(frames)).into_response().into_body();
    let bytes = to_bytes(body, 32 * 1024).await.unwrap();
    if next > terminal {
        assert!(bytes.is_empty());
        return;
    }
    let wire = std::str::from_utf8(&bytes).unwrap();
    let mut frames = wire.strip_suffix("\n\n").unwrap().split("\n\n");
    for seq in next..=terminal {
        let frame = frames.next().unwrap();
        let lifecycle = match seq {
            0 => "response.created",
            1 => "response.in_progress",
            _ if seq == terminal => "response.completed",
            _ => {
                let (name, data) = OUTPUT[seq - 2];
                assert_eq!(
                    frame,
                    format!("event: {name}\nid: {seq}\ndata: {data}"),
                    "{path} from {next}, frame {seq}"
                );
                continue;
            }
        };
        let (header, data) = frame.split_once("\ndata: ").unwrap();
        assert_eq!(header, format!("event: {lifecycle}\nid: {seq}"));
        let event: ResponsesConnectionEvent = serde_json::from_str(data).unwrap();
        assert_eq!(event.event_type, lifecycle);
        assert_eq!(event.sequence_number, seq as u64);
        assert_eq!(event.data["response"]["id"], "resp_indexed");
    }
    assert_eq!(frames.next(), None);
}

#[tokio::test]
async fn text_and_tool_frames_keep_their_ids_and_order_across_every_indexed_resume() {
    let mut history = beginning();
    history.extend([
        tool("read", "running"),
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: "é".into(),
        },
        AgentLogKind::AgentMessageDelta {
            offset: 2,
            content: "clair".into(),
        },
        message("éclair"),
        output("read", "found"),
        update("read", "completed"),
        tool("check", "failed"),
        message("Done"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
    ]);
    let fixture = make(history).await;
    // The fixture's golden() calls the non-indexed production projection.
    // Check it and each indexed suffix against the same independent literals.
    assert_replay("snapshot", 0, projection::events(&fixture.golden(), true)).await;
    for next in 0..=OUTPUT.len() + 3 {
        assert_replay("indexed", next, suffix(&fixture, next as u64).await).await;
    }
}
