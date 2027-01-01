use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn original_post_recaptures_first_text_completion_and_cancellation() {
    for reason in [TurnStopReason::EndTurn, TurnStopReason::Cancelled] {
        tokio::time::timeout(Duration::from_secs(25), exercise(reason, false, false))
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn indexed_original_post_recaptures_normal_writer_commits() {
    tokio::time::timeout(
        Duration::from_secs(25),
        exercise(TurnStopReason::EndTurn, true, false),
    )
    .await
    .unwrap();
}

async fn capture_json(
    response: axum::response::Response,
) -> (axum::http::StatusCode, serde_json::Value) {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn legacy_responses_certify_the_source_selected_after_authorization() {
    use axum::http::{Method, StatusCode};
    use serde_json::json;

    let (client, name) = database("response_command_capture").await;
    let (store, agent, _, execution, authority, _) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((100, true)),
    )
    .await;
    let reader = Arc::new((*store).clone().with_bounded_response_reads(true));
    let source = Arc::new(CaptureBarrier {
        store: reader.clone(),
        indexed: false,
        gate: Mutex::new(None),
    });
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let reads = AgentReadService::new(reader, Arc::new(NoResources))
        .with_resource_access(access.clone())
        .with_response_logs(Some(source.clone()));
    let app = layer1_public::responses::v2::router(
        layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            AgentCommandService::new(store.clone(), access, authority),
            reads,
        )
        .with_paged_events(true),
    );
    let post = app
        .clone()
        .oneshot(request(
            &agent,
            Method::POST,
            "/api/v2/responses",
            Some(json!({"conversation":agent.id, "input":"question", "stream":true})),
        ))
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::OK);
    let path = format!(
        "/api/v2/responses/{}",
        post.headers()["x-cma-response-id"].to_str().unwrap()
    );
    let id = AgentCommandId(post.headers()["x-cma-command-id"].to_str().unwrap().into());
    drop(post);
    AgentCommandWorker::new(store.clone(), execution, "command-capture".into())
        .unwrap()
        .run_one(&id)
        .await
        .unwrap();
    let (command, parked) = store.get_command_for_read(&id).await.unwrap().unwrap();
    assert!(!parked);

    let healthy = app
        .clone()
        .oneshot(request(&agent, Method::GET, &path, None))
        .await
        .unwrap();
    assert_eq!(healthy.status(), StatusCode::OK);
    let (_, healthy) = capture_json(healthy).await;
    assert_eq!(healthy["status"], "in_progress");

    let (captured, resume) = source.arm().await;
    let pending = tokio::spawn(
        app.clone()
            .oneshot(request(&agent, Method::GET, &path, None)),
    );
    let captured = tokio::time::timeout(Duration::from_secs(5), captured)
        .await
        .unwrap()
        .unwrap();
    let turn = command.work.dispatch.as_ref().unwrap().turn_sequence;
    let filter = doc! {"agent_id":agent.id.as_str(), "seq":turn as i64};
    let original = store
        .agent_log
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let mut row = crate::store::agent_log::read_entry(&original).unwrap();
    row.kind = AgentLogKind::TurnStarted {
        turn_sequence: turn,
        origin_key: Some("unrelated-fixture".into()),
        model: Some("unrelated-fixture-model".into()),
    };
    store
        .agent_log
        .replace_one(
            filter.clone(),
            crate::store::agent_log::log_document(&row).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(captured));
    assert_eq!(
        store.get_command_for_read(&id).await.unwrap(),
        Some((command, false))
    );
    resume.send(()).unwrap();
    let (status, value) = capture_json(pending.await.unwrap().unwrap()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(value["error"]["code"], "response_review_required");
    assert!(!value.to_string().contains("unrelated-fixture-model"));

    for suffix in ["/output", "/retained-output", "/events?starting_after=0"] {
        let (status, value) = capture_json(
            app.clone()
                .oneshot(request(
                    &agent,
                    Method::GET,
                    &format!("{path}{suffix}"),
                    None,
                ))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{suffix}: {value}");
        assert_eq!(value["error"]["code"], "response_review_required");
    }
    store.agent_log.replace_one(filter, original).await.unwrap();
    let (status, restored) = capture_json(
        app.oneshot(request(&agent, Method::GET, &path, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(healthy, restored);
    client.database(&name).drop().await.unwrap();
}
