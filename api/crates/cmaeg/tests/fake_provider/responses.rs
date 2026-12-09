use super::*;

fn recovery_response(state: &StateData, id: &str, status: &str) -> Option<Value> {
    if id != "resp_fake" || state.config.recovery_status.is_none() {
        return None;
    }
    let requests = state.requests.lock().unwrap();
    let submission = requests
        .iter()
        .find(|request| request.method == "POST" && request.path == "/api/v2/responses")?;
    let request: Value = serde_json::from_str(&submission.body).unwrap();
    let metadata = if state.config.recovery_wrong_metadata {
        json!({"cmaeg.event":"unrelated"})
    } else {
        request["metadata"].clone()
    };
    let mut response = json!({
        "id":id, "object":"response", "status":status,
        "conversation":{"id":"agt_test"}, "metadata":metadata,
        "output":[{"type":"message","content":[{"type":"output_text","text":"recovered answer"}]}]
    });
    if status == "failed" {
        response["error"] =
            json!({"code":"provider_test_failed","message":"provider test failure"});
    }
    if status == "incomplete" {
        response["incomplete_details"] = json!({"reason":"test_incomplete"});
    }
    Some(response)
}

pub(super) async fn recovery_snapshot(
    State(state): State<Arc<StateData>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    record(
        &state,
        "GET",
        format!("/api/v2/responses/{id}"),
        headers.clone(),
        Bytes::new(),
    );
    if let Some(gate) = &state.config.snapshot_gate {
        gate.acquire().await.unwrap().forget();
    }
    if state.routed {
        return routed::snapshot(&state, &id, &headers);
    }
    state
        .config
        .recovery_status
        .and_then(|status| recovery_response(&state, &id, status))
        .map_or_else(
            || StatusCode::NOT_FOUND.into_response(),
            |value| Json(value).into_response(),
        )
}

pub(super) async fn recovery_events(
    State(state): State<Arc<StateData>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::BTreeMap<String, String>>,
) -> Response {
    record(
        &state,
        "GET",
        format!("/api/v2/responses/{id}/events"),
        headers.clone(),
        Bytes::new(),
    );
    if state.routed {
        return routed::replay(
            &state,
            &id,
            &headers,
            query
                .get("starting_after")
                .map(|cursor| cursor.parse().unwrap()),
        );
    }
    let status = state.config.recovery_replay_status.unwrap_or("completed");
    let Some(response) = recovery_response(&state, &id, status) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let event = format!("response.{status}");
    let frame = json!({
        "type":event,"sequence_number":0,"response_id":id,"response":response
    });
    (
        [
            ("content-type", "text/event-stream"),
            ("x-cma-response-id", &id),
        ],
        format!("event: {event}\nid: 0\ndata: {frame}\n\n"),
    )
        .into_response()
}

pub(super) async fn responses(
    State(state): State<Arc<StateData>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let attachments = String::from_utf8_lossy(&body).contains("[Attachments:");
    let candidate = received("POST", "/api/v2/responses".into(), &headers, &body);
    record(&state, "POST", "/api/v2/responses".into(), headers, body);
    if attachments {
        if let Some(gate) = &state.config.attachment_gate {
            gate.acquire().await.unwrap().forget();
        }
    }
    if let Some(gate) = &state.config.response_gate {
        gate.acquire().await.unwrap().forget();
    }
    if !state.config.header_delay.is_zero() {
        sleep(state.config.header_delay).await;
    }
    if attachments && !state.config.attachment_delay.is_zero() {
        sleep(state.config.attachment_delay).await;
    }
    if state.missing_turn_once.swap(false, Ordering::SeqCst) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"code":"conversation_missing"})),
        )
            .into_response();
    }
    if let Some((status, code)) = &state.config.response_refusal {
        if state.routed {
            return (StatusCode::from_u16(*status).unwrap(), Json(json!({"error":{
                "type":"invalid_request_error", "code":code, "param":"conversation", "message":"private provider diagnostic"
            }}))).into_response();
        }
        return (
            StatusCode::from_u16(*status).unwrap(),
            Json(json!({"error":{"code":code,"message":"private provider diagnostic"}})),
        )
            .into_response();
    }
    if state.config.busy_always || state.busy_once.swap(false, Ordering::SeqCst) {
        let mut response = if state.routed {
            (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error":{"type":"invalid_request_error","code":"conversation_not_ready"}}))).into_response()
        } else {
            (StatusCode::CONFLICT, Json(json!({"code":"session_busy"}))).into_response()
        };
        if let Some(seconds) = state.config.busy_retry_after {
            response
                .headers_mut()
                .insert("retry-after", seconds.to_string().parse().unwrap());
        }
        return response;
    }
    if let Some(barrier) = &state.config.admission_barrier {
        barrier.wait().await;
    }
    {
        let mut admitted = state.admitted.lock().unwrap();
        if state.config.exact_admission {
            if let Some(original) = admitted.iter().find(|original| {
                original.authorization == candidate.authorization
                    && original.idempotency_key == candidate.idempotency_key
            }) {
                let status = if original.body == candidate.body {
                    "exact_duplicate"
                } else {
                    "agent_command_key_conflict"
                };
                return (StatusCode::CONFLICT, Json(json!({"code":status}))).into_response();
            }
        }
        admitted.push(candidate.clone());
    }
    if state.routed {
        return routed::admit(&state, candidate);
    }
    let mut frames = vec![
        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_fake\"}}\n\n".to_owned(),
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"delta\":\"hello\"}\n\n".to_owned(),
    ];
    if state.config.in_progress_first {
        frames[0] = frames[0].replace("response.created", "response.in_progress");
    }
    frames[1] = format!(
        "data: {}\n\n",
        json!({"type":"response.output_text.delta", "item_id":"msg_1", "delta": state.config.text})
    );
    if state.config.unknown_event {
        frames.insert(1, "data: {\"type\":\"response.future\"}\n\n".into());
    }
    if state.config.malformed_frame {
        frames.push("data: {malformed}\n\n".to_owned());
    } else {
        frames.push("event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fake\"}}\n\n".to_owned());
    }
    if let Some(custom) = &state.config.frames {
        frames = custom
            .iter()
            .map(|frame| format!("data: {frame}\n\n"))
            .collect();
    }
    if let Some(count) = state.config.disconnect_after {
        frames.truncate(count);
    }
    let delay = state.config.response_delay;
    let terminal_delay = state.config.terminal_delay;
    let terminal_gate = state.config.terminal_gate.clone();
    let last = frames.len().saturating_sub(1);
    let stream = stream::iter(frames.into_iter().enumerate()).then(move |(index, frame)| {
        let terminal_gate = terminal_gate.clone();
        async move {
            if index == 0 && !delay.is_zero() {
                sleep(delay).await;
            }
            if index == last {
                if !terminal_delay.is_zero() {
                    sleep(terminal_delay).await;
                }
                if let Some(gate) = terminal_gate {
                    gate.acquire().await.unwrap().forget();
                }
            }
            Ok::<Bytes, Infallible>(Bytes::from(frame))
        }
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}
