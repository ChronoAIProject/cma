//! Loopback model boundary for dedicated deterministic test Agents.

use std::fmt::Write;
use std::net::SocketAddr;
use std::time::Duration;

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;

const PREFIX: &str = "CMA-CHECK-journey-";
const LONG_PREFIX: &str = "CMA-FIXTURE-LONG-V1 ";
const TOOL_PREFIX: &str = "CMA-FIXTURE-TOOL-V1 ";
const LONG_CHUNKS: usize = 96;
const CHUNK_INTERVAL: Duration = Duration::from_millis(100);

pub async fn serve(address: SocketAddr) -> Result<(), &'static str> {
    if !address.ip().is_loopback() {
        return Err("scripted provider requires a loopback address");
    }
    let listener = TcpListener::bind(address)
        .await
        .map_err(|_| "cannot bind scripted provider")?;
    axum::serve(listener, router())
        .await
        .map_err(|_| "scripted provider failed")
}

fn router() -> Router {
    Router::new()
        .route("/v1/responses", post(respond))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

async fn respond(Json(request): Json<Value>) -> Response {
    let Some(text) = current_text(&request) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let Some(marker) = marker(text) else {
        tracing::warn!("scripted provider refused a request without a current slot marker");
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let digest = crate::protocol::digest(marker);
    tracing::info!(slot_marker_digest = %digest, "scripted model invocation");
    if long_stimulus_prompt(marker).as_deref() == Some(text) {
        let reference = long_stimulus_reference(marker).expect("validated slot marker");
        return paced(long_frames(&digest, &reference), CHUNK_INTERVAL);
    }
    if text.strip_prefix(TOOL_PREFIX) == Some(marker) {
        return tool_response(&request, marker, &digest);
    }
    short_response(marker, &digest)
}

fn short_response(marker: &str, digest: &str) -> Response {
    let id = format!("resp_{}", &digest[..24]);
    let item = json!({"type":"message","id":format!("msg_{}", &digest[..24]),"role":"assistant","status":"completed",
        "content":[{"type":"output_text","text":marker,"annotations":[]}]});
    let frames = [
        json!({"type":"response.created","response":{"id":id,"status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":item}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":id,"status":"completed","output":[item],
            "usage":{"input_tokens":0,"output_tokens":0,"total_tokens":0}}}),
    ];
    let mut wire = String::new();
    for (sequence, frame) in frames.into_iter().enumerate() {
        wire.push_str(&wire_frame(sequence, frame));
    }
    ([("content-type", "text/event-stream")], wire).into_response()
}

fn current_text(request: &Value) -> Option<&str> {
    match &request["input"] {
        Value::String(text) => Some(text),
        Value::Array(items) => {
            let current = items.iter().rev().find(|item| item["role"] == "user")?;
            match &current["content"] {
                Value::String(text) => Some(text),
                Value::Array(parts) => parts
                    .iter()
                    .filter(|part| part["type"] == "input_text")
                    .filter_map(|part| part["text"].as_str())
                    .find(|text| text.contains(PREFIX)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn marker(text: &str) -> Option<&str> {
    let offset = text.find(PREFIX)?;
    let length = PREFIX.len() + 64;
    let answer = text.get(offset..offset + length)?;
    let tail = text.get(offset + length..)?;
    let digest = &answer[PREFIX.len()..];
    if !digest
        .bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || tail
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || tail.contains(PREFIX)
    {
        return None;
    }
    Some(answer)
}

pub(crate) fn long_stimulus_prompt(slot_marker: &str) -> Option<String> {
    (marker(slot_marker) == Some(slot_marker)).then(|| format!("{LONG_PREFIX}{slot_marker}"))
}

pub(crate) fn long_stimulus_reference(slot_marker: &str) -> Option<String> {
    if marker(slot_marker) != Some(slot_marker) {
        return None;
    }
    let mut output = String::new();
    for index in 0..LONG_CHUNKS {
        write!(output, "unit {index:03} {slot_marker}\n").expect("String writes cannot fail");
    }
    Some(output)
}

fn wire_frame(sequence: usize, mut frame: Value) -> String {
    frame["sequence_number"] = json!(sequence);
    format!("data: {frame}\n\n")
}

fn paced(frames: Vec<Value>, interval: Duration) -> Response {
    let frames = futures_util::stream::unfold(
        frames.into_iter().enumerate(),
        move |mut frames| async move {
            let (sequence, frame) = frames.next()?;
            if frame["type"] == "response.output_text.delta" {
                tokio::time::sleep(interval).await;
            }
            Some((
                Ok::<_, std::convert::Infallible>(wire_frame(sequence, frame)),
                frames,
            ))
        },
    );
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(frames),
    )
        .into_response()
}

fn text_part(text: &str) -> Value {
    json!({"type":"output_text","text":text,"annotations":[]})
}

fn long_frames(digest: &str, reference: &str) -> Vec<Value> {
    let id = format!("resp_{}", &digest[..24]);
    let item = format!("msg_{}", &digest[..24]);
    let pending =
        json!({"type":"message","id":item,"role":"assistant","status":"in_progress","content":[]});
    let done = json!({"type":"message","id":item,"role":"assistant","status":"completed","content":[text_part(reference)]});
    let mut frames = vec![
        json!({"type":"response.created","response":{"id":id,"status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":pending}),
        json!({"type":"response.content_part.added","item_id":item,"output_index":0,"content_index":0,"part":text_part("")}),
    ];
    for delta in reference.split_inclusive('\n') {
        frames.push(json!({"type":"response.output_text.delta","item_id":item,
            "output_index":0,"content_index":0,"delta":delta}));
    }
    frames.extend([
        json!({"type":"response.output_text.done","item_id":item,"output_index":0,"content_index":0,"text":reference}),
        json!({"type":"response.content_part.done","item_id":item,"output_index":0,"content_index":0,"part":text_part(reference)}),
        json!({"type":"response.output_item.done","output_index":0,"item":done}),
    ]);
    frames.push(complete(&id, vec![done]));
    frames
}

fn complete(response_id: &str, output: Vec<Value>) -> Value {
    json!({"type":"response.completed","response":{"id":response_id,"status":"completed","output":output,
        "usage":{"input_tokens":0,"output_tokens":0,"total_tokens":0}}})
}

fn tool_response(request: &Value, marker: &str, digest: &str) -> Response {
    let call_id = format!("call_cma_{}", &digest[..24]);
    if request["input"].as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item["type"] == "function_call_output" && item["call_id"] == call_id)
    }) {
        return short_response(
            marker,
            &crate::protocol::digest(&format!("tool-complete:{marker}")),
        );
    }
    let Some(tools) = request["tools"].as_array() else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let Some((name, arguments)) = [
        ("shell_command", json!({"command":"sleep 10"})),
        (
            "exec_command",
            json!({"cmd":"sleep 10","yield_time_ms":10_000}),
        ),
    ]
    .into_iter()
    .find(|(name, _)| {
        tools
            .iter()
            .any(|tool| tool["type"] == "function" && tool["name"] == *name)
    }) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let reference = format!("Starting fixture tool for {marker}\n");
    let mut frames = long_frames(digest, &reference);
    let mut output = frames.pop().expect("response completion")["response"]["output"]
        .as_array()
        .expect("generated output")
        .clone();
    let id = format!("fc_{}", &digest[..24]);
    let args = arguments.to_string();
    let pending = json!({"type":"function_call","id":id,"call_id":call_id,"name":name,
        "status":"in_progress","arguments":""});
    let done = json!({"type":"function_call","id":id,"call_id":call_id,"name":name,
        "status":"completed","arguments":args});
    frames.extend([
        json!({"type":"response.output_item.added","output_index":1,"item":pending}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"item_id":id,"delta":args}),
        json!({"type":"response.function_call_arguments.done","output_index":1,"item_id":id,"arguments":args}),
        json!({"type":"response.output_item.done","output_index":1,"item":done}),
    ]);
    output.push(done);
    frames.push(complete(&format!("resp_{}", &digest[..24]), output));
    paced(frames, CHUNK_INTERVAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;

    fn frames(bytes: &[u8]) -> Vec<Value> {
        std::str::from_utf8(bytes)
            .unwrap()
            .split_terminator("\n\n")
            .map(|frame| serde_json::from_str(frame.strip_prefix("data: ").unwrap()).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn serves_only_current_slot_with_zero_synthetic_usage() {
        let marker_text = format!("{PREFIX}{}", "f".repeat(64));
        let request = |text: &str| json!({"input":[{"role":"user","content":[{"type":"input_text","text":text}] }]});
        let response = respond(Json(request(&marker_text))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body = std::str::from_utf8(&body).unwrap();
        assert!(body.contains(&marker_text) && body.contains("\"total_tokens\":0"));
        let mut stale = request(&marker_text);
        stale["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"user","content":"ordinary input"}));
        assert_eq!(
            respond(Json(stale)).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            serve("0.0.0.0:0".parse().unwrap()).await,
            Err("scripted provider requires a loopback address")
        );
    }

    #[tokio::test]
    async fn deterministic_long_stimulus_and_reference_content() {
        let marker = format!("{PREFIX}{}", "a".repeat(64));
        let prompt = long_stimulus_prompt(&marker).unwrap();
        let reference = long_stimulus_reference(&marker).unwrap();
        assert_eq!(reference.lines().count(), LONG_CHUNKS);
        assert_eq!(
            reference.lines().next().unwrap(),
            format!("unit 000 {marker}")
        );
        assert_eq!(
            reference.lines().last().unwrap(),
            format!("unit 095 {marker}")
        );
        assert!(long_stimulus_reference(&format!("{marker}z")).is_none());
        let response = respond(Json(json!({"input":prompt}))).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let mut stream = response.into_body().into_data_stream();
        let first = stream.next().await.unwrap().unwrap();
        assert_eq!(frames(&first)[0]["type"], "response.created");
        for _ in 0..2 {
            stream.next().await.unwrap().unwrap();
        }
        let start = tokio::time::Instant::now();
        let mut output = String::new();
        for index in 0..LONG_CHUNKS {
            let next = stream.next().await.unwrap().unwrap();
            let frame = frames(&next).pop().unwrap();
            assert_eq!(frame["sequence_number"], (index + 3) as u64);
            assert_eq!(frame["type"], "response.output_text.delta");
            output.push_str(frame["delta"].as_str().unwrap());
        }
        assert!(start.elapsed() >= CHUNK_INTERVAL * LONG_CHUNKS as u32);
        assert_eq!(output.as_bytes(), reference.as_bytes());
        for kind in [
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
        ] {
            let next = stream.next().await.unwrap().unwrap();
            assert_eq!(frames(&next)[0]["type"], kind);
        }
        let next = stream.next().await.unwrap().unwrap();
        let terminal = frames(&next).pop().unwrap();
        assert_eq!(terminal["type"], "response.completed");
        assert_eq!(
            terminal["response"]["output"][0]["content"][0]["text"],
            reference
        );
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn tool_stimulus_uses_only_advertised_fixed_tool_and_does_not_repeat_after_receipt() {
        let marker = format!("{PREFIX}{}", "b".repeat(64));
        let user = json!({"role":"user","content":format!("{TOOL_PREFIX}{marker}")});
        let request = |items| {
            json!({
                "input":items,
                "tools":[{"type":"function","name":"shell_command"}],
            })
        };
        let body = respond(Json(request(vec![user.clone()]))).await.into_body();
        let wire = axum::body::to_bytes(body, 16 * 1024).await.unwrap();
        let frames = frames(&wire);
        let output = frames.last().unwrap()["response"]["output"]
            .as_array()
            .unwrap();
        assert_eq!(output[0]["type"], "message");
        assert_eq!(output[1]["name"], "shell_command");
        assert_eq!(output[1]["arguments"], r#"{"command":"sleep 10"}"#);
        let receipt =
            json!({"type":"function_call_output","call_id":output[1]["call_id"],"output":""});
        let done = respond(Json(request(vec![user.clone(), receipt])))
            .await
            .into_body();
        let wire = axum::body::to_bytes(done, 16 * 1024).await.unwrap();
        let answer = std::str::from_utf8(&wire).unwrap();
        assert!(answer.contains(&marker));
        assert!(!answer.contains("function_call"));
        assert_eq!(
            respond(Json(
                json!({"input":[user],"tools":[{"type":"function","name":"unrelated"}]})
            ))
            .await
            .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}
