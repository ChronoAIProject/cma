//! Retained snapshot/replay transport for the routed integration fixtures.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Responses(pub BTreeMap<String, Retained>);
pub(super) struct Retained {
    request: ReceivedRequest,
    frames: Vec<Value>,
}

pub(super) fn admit(state: &StateData, request: ReceivedRequest) -> Response {
    let mut retained = state.routed_responses.lock().unwrap();
    let id = state
        .config
        .frames
        .as_ref()
        .and_then(|frames| {
            frames
                .iter()
                .find_map(|frame| frame["response"]["id"].as_str())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if retained.0.is_empty() {
                "resp_fake".to_owned()
            } else {
                format!("resp_fake_{}", retained.0.len() + 1)
            }
        });
    let mut frames = state.config.frames.clone().unwrap_or_else(|| vec![
        json!({"type":"response.created","response":{"id":id}}),
        json!({"type":"response.output_text.delta","item_id":"msg_1","delta":state.config.text}),
        json!({"type":"response.completed","response":{"id":id,"output":[{"type":"message","content":[{"type":"output_text","text":state.config.text}]}]}}),
    ]);
    // The start response supplies an acceptance even for a terminal-only script.
    // Every scripted frame is retained; identity conflicts remain on the wire.
    if !frames.first().is_some_and(|frame| {
        matches!(
            frame["type"].as_str(),
            Some("response.created" | "response.in_progress")
        )
    }) {
        frames.insert(0, json!({"type":"response.created","response":{"id":id}}));
    }
    let body: Value = serde_json::from_str(&request.body).unwrap();
    let native = frames
        .iter()
        .find_map(|frame| frame["response"]["conversation"]["id"].as_str())
        .unwrap_or("agt_test")
        .to_owned();
    for (sequence, frame) in frames.iter_mut().enumerate() {
        frame["sequence_number"] = sequence.into();
        if frame.get("response_id").is_none() {
            frame["response_id"] = id.clone().into();
        }
        let event_type = frame["type"].as_str().unwrap_or("").to_owned();
        if matches!(
            event_type.as_str(),
            "response.failed" | "response.incomplete"
        ) && frame.get("response").is_none()
        {
            frame["response"] = json!({});
        }
        let error = frame.get("error").cloned();
        let incomplete = frame.get("incomplete_details").cloned();
        if let Some(response) = frame.get_mut("response") {
            if response.get("id").is_none() {
                response["id"] = id.clone().into();
            }
            if response.get("conversation").is_none() {
                response["conversation"] = json!({"id":native});
            }
            response["metadata"] = body["metadata"].clone();
            response["object"] = "response".into();
            response["status"] = match event_type.as_str() {
                "response.created" => "queued",
                "response.in_progress" => "in_progress",
                "response.failed" => "failed",
                "response.incomplete" => "incomplete",
                _ => "completed",
            }
            .into();
            if let Some(error) = error {
                response["error"] = error;
            }
            if let Some(incomplete) = incomplete {
                response["incomplete_details"] = incomplete;
            }
            if response.get("output").is_none() {
                response["output"] = json!([]);
            }
        }
    }
    if let Some(status) = state
        .config
        .recovery_replay_status
        .or(state.config.recovery_status)
    {
        let status = if status == "in_progress" {
            "completed"
        } else {
            status
        };
        let mut terminal = frames.last().unwrap().clone();
        terminal["type"] = format!("response.{status}").into();
        terminal["response"] = json!({"id":id,"object":"response","status":status,
            "conversation":{"id":native},"metadata":body["metadata"],
            "output":[{"type":"message","content":[{"type":"output_text","text":"recovered answer"}]}]});
        if status == "failed" {
            terminal["response"]["error"] =
                json!({"code":"provider_test_failed","message":"provider test failure"});
        }
        if status == "incomplete" {
            terminal["response"]["incomplete_details"] = json!({"reason":"test_incomplete"});
        }
        *frames.last_mut().unwrap() = terminal;
    }
    let mut acceptance = frames[0].clone();
    acceptance["type"] = "response.created".into();
    acceptance["response"]["status"] = "queued".into();
    let wire = std::iter::once(&acceptance)
        .chain(frames.iter().skip(1))
        .take(state.config.disconnect_after.unwrap_or(frames.len()))
        .map(|frame| format!("id: {}\ndata: {frame}\n\n", frame["sequence_number"]))
        .collect::<String>();
    retained.0.insert(id.clone(), Retained { request, frames });
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("x-cma-response-id", id)
        .body(Body::from(wire))
        .unwrap()
}

pub(super) fn snapshot(state: &StateData, id: &str, headers: &HeaderMap) -> Response {
    let retained = state.routed_responses.lock().unwrap();
    let Some(retained) = retained.0.get(id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !authorized(retained, headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: Value = serde_json::from_str(&retained.request.body).unwrap();
    let native = retained.frames[0]["response"]["conversation"].clone();
    let metadata = if state.config.recovery_wrong_metadata {
        json!({"cmaeg.event":"unrelated"})
    } else {
        request["metadata"].clone()
    };
    Json(json!({"id":id,"object":"response","status":"in_progress","conversation":native,"metadata":metadata,"output":[]})).into_response()
}

pub(super) fn replay(
    state: &StateData,
    id: &str,
    headers: &HeaderMap,
    after: Option<u64>,
) -> Response {
    let retained = state.routed_responses.lock().unwrap();
    let Some(retained) = retained.0.get(id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !authorized(retained, headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let frames: Vec<_> = retained
        .frames
        .iter()
        .filter(|frame| {
            after.is_none_or(|cursor| frame["sequence_number"].as_u64().unwrap() > cursor)
        })
        .cloned()
        .collect();
    let delay = state.config.response_delay;
    let terminal_delay = state.config.terminal_delay;
    let terminal_gate = state.config.terminal_gate.clone();
    let stream = stream::iter(frames).then(move |frame| {
        let terminal_gate = terminal_gate.clone();
        async move {
            if frame["sequence_number"] == 0 && !delay.is_zero() {
                sleep(delay).await;
            }
            if matches!(
                frame["type"].as_str(),
                Some("response.completed" | "response.failed" | "response.incomplete")
            ) {
                if !terminal_delay.is_zero() {
                    sleep(terminal_delay).await;
                }
                if let Some(gate) = terminal_gate {
                    gate.acquire().await.unwrap().forget();
                }
            }
            Ok::<Bytes, Infallible>(Bytes::from(format!(
                "id: {}\ndata: {frame}\n\n",
                frame["sequence_number"]
            )))
        }
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("x-cma-response-id", id)
        .body(Body::from_stream(stream))
        .unwrap()
}

fn authorized(retained: &Retained, headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok())
        == retained.request.authorization.as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ReceivedRequest {
        ReceivedRequest {
            received_at: Instant::now(),
            method: "POST".into(),
            path: "/api/v2/responses".into(),
            authorization: Some("Bearer synthetic-provider".into()),
            idempotency_key: Some("evt_fixture".into()),
            content_type: Some("application/json".into()),
            body: json!({"metadata":{"cmaeg.event":"fixture"}}).to_string(),
        }
    }

    #[tokio::test]
    async fn terminal_only_scripts_keep_acceptance_and_the_complete_terminal_frame() {
        for terminal in [
            json!({"type":"response.completed","response":{"output":[]}}),
            json!({"type":"response.failed","error":{"code":"synthetic_failure"}}),
            json!({"type":"response.incomplete","incomplete_details":{"reason":"max_output_tokens"}}),
        ] {
            let state = StateData::new(
                FakeProviderConfig {
                    frames: Some(vec![terminal.clone()]),
                    ..Default::default()
                },
                true,
            );
            let response = admit(&state, request());
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let frames: Vec<Value> = String::from_utf8(bytes.to_vec())
                .unwrap()
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[0]["type"], "response.created");
            assert_eq!(frames[0]["response"]["status"], "queued");
            assert_eq!(frames[1]["type"], terminal["type"]);
            assert_eq!(frames[1]["sequence_number"], 1);
            assert_eq!(frames[1]["response"]["id"], "resp_fake");
            assert_eq!(frames[1]["response"]["metadata"]["cmaeg.event"], "fixture");
            if terminal.get("error").is_some() {
                assert_eq!(frames[1]["response"]["error"], terminal["error"]);
            }
            if terminal.get("incomplete_details").is_some() {
                assert_eq!(
                    frames[1]["response"]["incomplete_details"],
                    terminal["incomplete_details"]
                );
            }
        }
    }

    #[tokio::test]
    async fn an_in_progress_replay_keeps_its_status_while_submission_starts_queued() {
        let state = StateData::new(
            FakeProviderConfig {
                frames: Some(vec![
                    json!({"type":"response.in_progress","response":{"id":"original"}}),
                    json!({"type":"response.completed","response":{"output":[]}}),
                ]),
                ..Default::default()
            },
            true,
        );
        let response = admit(&state, request());
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let wire = String::from_utf8(bytes.to_vec()).unwrap();
        let first: Value = serde_json::from_str(
            wire.lines()
                .find_map(|line| line.strip_prefix("data: "))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(first["type"], "response.created");
        assert_eq!(first["response"]["status"], "queued");
        let retained = state.routed_responses.lock().unwrap();
        assert_eq!(
            retained.0["original"].frames[0]["type"],
            "response.in_progress"
        );
        assert_eq!(
            retained.0["original"].frames[0]["response"]["status"],
            "in_progress"
        );
    }

    #[test]
    fn replay_preserves_conflicting_provider_ids_for_authority_checks() {
        let state = StateData::new(
            FakeProviderConfig {
                frames: Some(vec![
                    json!({"type":"response.created","response":{"id":"original"}}),
                    json!({"type":"response.output_text.done","response_id":"foreign","text":"untrusted"}),
                    json!({"type":"response.completed","response":{"id":"other","output":[]}}),
                ]),
                ..Default::default()
            },
            true,
        );
        let _response = admit(&state, request());
        let retained = state.routed_responses.lock().unwrap();
        let frames = &retained.0["original"].frames;
        assert_eq!(frames[1]["response_id"], "foreign");
        assert_eq!(frames[2]["response"]["id"], "other");
    }

    #[tokio::test]
    async fn losing_the_acceptance_stream_does_not_erase_retained_provider_work() {
        let state = StateData::new(
            FakeProviderConfig {
                disconnect_after: Some(0),
                ..Default::default()
            },
            true,
        );
        let response = admit(&state, request());
        assert!(axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap()
            .is_empty());
        let retained = state.routed_responses.lock().unwrap();
        assert_eq!(retained.0["resp_fake"].frames.len(), 3);
        assert_eq!(
            retained.0["resp_fake"].frames[2]["type"],
            "response.completed"
        );
    }
}
