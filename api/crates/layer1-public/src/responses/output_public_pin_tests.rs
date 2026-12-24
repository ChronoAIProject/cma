use super::*;
use crate::responses::{
    stream::{sse_event, sse_response},
    OutputMessage, ResponsesConnectionEvent,
};
use axum::body::to_bytes;
use futures_util::stream;
use serde_json::Value;

async fn assert_queued_frames(open: Open, expected: &[(&str, &str)]) {
    let frames = open.pending.into_iter().map(|value| Ok(sse_event(value)));
    let response = sse_response(stream::iter(frames));
    assert_eq!(response.status(), 200);
    for (name, expected) in [
        ("content-type", "text/event-stream"),
        ("cache-control", "no-cache, no-store"),
        ("x-accel-buffering", "no"),
    ] {
        let values = response.headers().get_all(name).iter().collect::<Vec<_>>();
        assert_eq!(values, [expected], "{name}");
    }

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
async fn queued_live_reasoning_and_reconciled_text_keep_separate_items_and_one_sequence() {
    let (mut open, agent) = opening().await;
    open.thought_delta("Checking");
    open.message_delta("One");
    open.append_output(&response(&agent, "One more"), 1);
    open.finish_reasoning();

    assert_queued_frames(open, &[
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
    assert_queued_frames(open, &[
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

#[tokio::test(start_paused = true)]
async fn open_stream_finishes_live_reasoning_only_when_the_turn_completes() {
    use crate::rest::agents_tests::insert_agent;
    use futures_util::StreamExt;
    use layer2_core::sandbox::{
        AgentLogKind, AgentMessageAssembly, AgentRuntimePromptResponse, AgentRuntimeTurnStopReason,
        AgentRuntimeUpdate,
    };
    use std::time::Duration;

    let (state, store) = conversation_fixture().await;
    let agent = insert_agent(
        &store,
        seeded_agent("agt_live", AgentStatus::Working, 4, Some(3)),
        vec![
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                model: None,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Check".into(),
            },
        ],
    )
    .await;
    let caller = Caller::new(
        agent.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let recorder = DurableAgentUpdateRecorder::new(store);
    let watching = recorder.subscribe_live(&agent.id);
    let response = crate::responses::stream::open(state, caller, agent.clone(), 3, watching);
    let mut body = response.into_body().into_data_stream();
    let mut assembly = AgentMessageAssembly::default();
    let thought = serde_json::from_value(json!({
        "sessionUpdate":"agent_thought_chunk", "content":{"type":"text","text":"Checking"}
    }))
    .unwrap();
    recorder
        .record_update(
            &agent.id,
            1,
            &mut assembly,
            &AgentRuntimeUpdate::Said(thought),
            agent.updated_at.clone(),
        )
        .await
        .unwrap();

    for (sequence, name) in [
        "response.created",
        "response.in_progress",
        "response.output_item.added",
        "response.reasoning_summary_part.added",
        "response.reasoning_summary_text.delta",
        "response.reasoning_summary_text.done",
        "response.reasoning_summary_part.done",
        "response.output_item.done",
        "response.completed",
    ]
    .into_iter()
    .enumerate()
    {
        if sequence == 5 {
            // A quiet poll during the active turn must leave reasoning open.
            assert!(
                tokio::time::timeout(Duration::from_millis(150), body.next())
                    .await
                    .is_err()
            );
            let completed = AgentRuntimePromptResponse::new(AgentRuntimeTurnStopReason::EndTurn);
            recorder
                .record_update(
                    &agent.id,
                    1,
                    &mut assembly,
                    &AgentRuntimeUpdate::TurnEnded(completed),
                    agent.updated_at.clone(),
                )
                .await
                .unwrap();
        }
        let frame = body.next().await.unwrap().unwrap();
        let (event, data) = std::str::from_utf8(&frame)
            .unwrap()
            .split_once("\ndata: ")
            .unwrap();
        assert_eq!(event, format!("event: {name}"), "frame {sequence}");
        let decoded: ResponsesConnectionEvent = serde_json::from_str(data).unwrap();
        assert_eq!(decoded.event_type, name);
        assert_eq!(decoded.sequence_number, sequence as u64);
    }
    assert!(body.next().await.is_none());
}
