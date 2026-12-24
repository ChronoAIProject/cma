use super::*;
use crate::responses::{
    stream::{sse_event, sse_response},
    ResponsesConnectionEvent,
};
use axum::body::to_bytes;
use futures_util::stream;
use serde_json::Value;

async fn assert_stream(open: Open, expected: &[(&str, &str)]) {
    let frames = open.pending.into_iter().map(|value| Ok(sse_event(value)));
    let response = sse_response(stream::iter(frames));
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(response.headers()["cache-control"], "no-cache, no-store");
    assert_eq!(response.headers()["x-accel-buffering"], "no");

    let bytes = to_bytes(response.into_body(), 16 * 1024).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    let mut actual = wire.strip_suffix("\n\n").unwrap().split("\n\n");
    for (sequence, &(name, data)) in expected.iter().enumerate() {
        assert_eq!(
            actual.next().unwrap(),
            format!("event: {name}\ndata: {data}"),
            "frame {sequence}"
        );

        // The reader flattens payload fields alongside type and sequence_number.
        let event: ResponsesConnectionEvent = serde_json::from_str(data).unwrap();
        assert_eq!(event.event_type, name);
        assert_eq!(event.sequence_number, sequence as u64);
        let literal: Value = serde_json::from_str(data).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), literal);
    }
    assert_eq!(actual.next(), None);
}

#[tokio::test]
async fn live_reasoning_and_reconciled_text_keep_separate_items_and_one_sequence() {
    let (mut open, agent) = opening().await;
    open.thought_delta("Checking");
    open.message_delta("One");
    open.append_output(&response(&agent, "One more"), 1);
    open.finish_reasoning();

    assert_stream(open, &[
        (
            "response.output_item.added",
            r#"{"output_index":0,"item":{"id":"rs_agt_live_3","type":"reasoning","status":"in_progress","summary":[],"cma:live":true},"type":"response.output_item.added","sequence_number":0}"#,
        ),
        (
            "response.reasoning_summary_part.added",
            r#"{"item_id":"rs_agt_live_3","output_index":0,"summary_index":0,"part":{"type":"summary_text","text":""},"type":"response.reasoning_summary_part.added","sequence_number":1}"#,
        ),
        (
            "response.reasoning_summary_text.delta",
            r#"{"item_id":"rs_agt_live_3","output_index":0,"summary_index":0,"delta":"Checking","type":"response.reasoning_summary_text.delta","sequence_number":2}"#,
        ),
        (
            "response.output_item.added",
            r#"{"output_index":1,"item":{"id":"msg_agt_live_3","type":"message","status":"in_progress","role":"assistant","content":[]},"type":"response.output_item.added","sequence_number":3}"#,
        ),
        (
            "response.content_part.added",
            r#"{"output_index":1,"item_id":"msg_agt_live_3","content_index":0,"part":{"type":"output_text","text":"","annotations":[],"logprobs":[]},"type":"response.content_part.added","sequence_number":4}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"output_index":1,"item_id":"msg_agt_live_3","content_index":0,"delta":"One","logprobs":[],"type":"response.output_text.delta","sequence_number":5}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"output_index":1,"item_id":"msg_agt_live_3","content_index":0,"delta":" more","logprobs":[],"type":"response.output_text.delta","sequence_number":6}"#,
        ),
        (
            "response.output_text.done",
            r#"{"output_index":1,"item_id":"msg_agt_live_3","content_index":0,"text":"One more","logprobs":[],"type":"response.output_text.done","sequence_number":7}"#,
        ),
        (
            "response.content_part.done",
            r#"{"output_index":1,"item_id":"msg_agt_live_3","content_index":0,"part":{"type":"output_text","text":"One more","annotations":[],"logprobs":[]},"type":"response.content_part.done","sequence_number":8}"#,
        ),
        (
            "response.output_item.done",
            r#"{"output_index":1,"item":{"id":"msg_agt_live_3","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"One more","annotations":[],"logprobs":[]}]},"type":"response.output_item.done","sequence_number":9}"#,
        ),
        (
            "response.reasoning_summary_text.done",
            r#"{"item_id":"rs_agt_live_3","output_index":0,"summary_index":0,"text":"Checking","cma:truncated":false,"type":"response.reasoning_summary_text.done","sequence_number":10}"#,
        ),
        (
            "response.reasoning_summary_part.done",
            r#"{"item_id":"rs_agt_live_3","output_index":0,"summary_index":0,"part":{"type":"summary_text","text":"Checking"},"type":"response.reasoning_summary_part.done","sequence_number":11}"#,
        ),
        (
            "response.output_item.done",
            r#"{"output_index":0,"item":{"id":"rs_agt_live_3","type":"reasoning","status":"completed","summary":[{"type":"summary_text","text":"Checking"}],"cma:live":true},"type":"response.output_item.done","sequence_number":12}"#,
        ),
    ]).await;
}

#[tokio::test]
async fn durable_text_without_a_live_prefix_opens_and_closes_its_own_part() {
    let (mut open, agent) = opening().await;
    let projected = response(&agent, "Line\n二");
    let literal = r#"{"id":"msg_agt_live_3","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"Line\n二","annotations":[],"logprobs":[]}]}"#;
    let message: OutputMessage = serde_json::from_str(literal).unwrap();
    assert_eq!(projected.output[0], message);
    assert_eq!(serde_json::to_string(&message).unwrap(), literal);

    open.append_output(&projected, 1);
    assert_stream(open, &[
        (
            "response.output_item.added",
            r#"{"output_index":0,"item":{"id":"msg_agt_live_3","type":"message","status":"in_progress","role":"assistant","content":[]},"type":"response.output_item.added","sequence_number":0}"#,
        ),
        (
            "response.content_part.added",
            r#"{"output_index":0,"item_id":"msg_agt_live_3","content_index":0,"part":{"type":"output_text","text":"","annotations":[],"logprobs":[]},"type":"response.content_part.added","sequence_number":1}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"output_index":0,"item_id":"msg_agt_live_3","content_index":0,"delta":"Line\n二","logprobs":[],"type":"response.output_text.delta","sequence_number":2}"#,
        ),
        (
            "response.output_text.done",
            r#"{"output_index":0,"item_id":"msg_agt_live_3","content_index":0,"text":"Line\n二","logprobs":[],"type":"response.output_text.done","sequence_number":3}"#,
        ),
        (
            "response.content_part.done",
            r#"{"output_index":0,"item_id":"msg_agt_live_3","content_index":0,"part":{"type":"output_text","text":"Line\n二","annotations":[],"logprobs":[]},"type":"response.content_part.done","sequence_number":4}"#,
        ),
        (
            "response.output_item.done",
            r#"{"output_index":0,"item":{"id":"msg_agt_live_3","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"Line\n二","annotations":[],"logprobs":[]}]},"type":"response.output_item.done","sequence_number":5}"#,
        ),
    ]).await;
}
