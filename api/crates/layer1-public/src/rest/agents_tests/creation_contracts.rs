use super::*;

#[tokio::test]
async fn create_replays_exactly_and_exposes_only_public_state() {
    let fixture = fixture().await;
    let path = format!("/api/v1/workspaces/{}/agents", fixture.workspace_id);
    let body = json!({
        "agent_profile": { "id": "agp_route", "revision": 1 },
        "title": "Check theorem",
        "first_message": "Inspect theorem 4."
    });
    let first = response(
        &fixture.router,
        request(
            Method::POST,
            &path,
            OWNER,
            Some("create-one"),
            Some(body.clone()),
        ),
    )
    .await;
    let replay = response(
        &fixture.router,
        request(Method::POST, &path, OWNER, Some("create-one"), Some(body)),
    )
    .await;
    assert_eq!(first, replay);
    assert_eq!(first.0, StatusCode::CREATED);
    let value: Value = serde_json::from_slice(&first.1).unwrap();
    assert_eq!(value["title"], "Check theorem");
    assert_eq!(value["workspace"]["id"], fixture.workspace_id.as_str());
    assert_eq!(value["sandbox"]["id"], fixture.sandbox_id.as_str());
    assert_eq!(value["reach"], json!(["api-github"]));
    assert_eq!(value["first_message"]["state"], "queued");
    assert_eq!(
        value["conforms_to"],
        json!([
            "https://spec.chrono-ai.fun/cma/1.0/conf/core",
            "https://spec.chrono-ai.fun/cma/1.0/conf/approvals",
            "https://spec.chrono-ai.fun/cma/1.0/conf/events-replay",
            "https://spec.chrono-ai.fun/cma/1.0/conf/conversation",
            "https://spec.chrono-ai.fun/cma/1.0/conf/steering",
            "https://spec.chrono-ai.fun/cma/1.0/conf/interrupt",
            "https://spec.chrono-ai.fun/cma/1.0/conf/usage",
            "https://spec.chrono-ai.fun/cma/1.0/conf/resources"
        ])
    );
    for absent in [
        "paused_notice",
        "failure",
        "stop_reason",
        "ready_at",
        "stopped_at",
        "deleted_at",
    ] {
        assert!(value.get(absent).is_none(), "unexpected field {absent}");
    }
    let serialized = value.to_string();
    for private in [
        "creation_key",
        "creation_fingerprint",
        "requested_stop_reason",
        "provider_key_id",
        "runtime_id",
        "next_fence",
        "Inspect theorem 4.",
        "Never reveal this system prompt.",
    ] {
        assert!(!serialized.contains(private), "leaked {private}");
    }

    let (status, page) = json_response(
        &fixture.router,
        request(
            Method::GET,
            &format!(
                "/api/v1/agents?workspace={}&status=starting",
                fixture.workspace_id
            ),
            OWNER,
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert!(page.get("next").is_none());
}

#[tokio::test]
async fn paused_parent_creation_returns_201_and_replays_without_a_second_revival() {
    let fixture = fixture().await;
    let current = fixture
        .store
        .get_sandbox(&fixture.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut paused = current.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.lifecycle.checkpoints =
        super::super::instances_tests::paused_sandbox(fixture.sandbox_id.as_str(), OWNER)
            .lifecycle
            .checkpoints;
    paused.revision = current.revision + 1;
    fixture
        .store
        .save_sandbox(current.revision, paused)
        .await
        .unwrap();
    let path = format!("/api/v1/workspaces/{}/agents", fixture.workspace_id);
    let body = json!({ "agent_profile": { "id": "agp_route", "revision": 1 }, "first_message": "Inspect after revival" });
    let admitted = response(
        &fixture.router,
        request(
            Method::POST,
            &path,
            OWNER,
            Some("paused-create"),
            Some(body.clone()),
        ),
    )
    .await;
    assert_eq!(admitted.0, StatusCode::CREATED);
    let parent = fixture
        .store
        .get_sandbox(&fixture.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        parent.lifecycle.operation,
        Some(layer2_core::sandbox::SandboxLifecycleOperation::Revive {
            cause: layer2_core::sandbox::SandboxReviveCause::AgentCreation,
            ..
        })
    ));
    let replay = response(
        &fixture.router,
        request(
            Method::POST,
            &path,
            OWNER,
            Some("paused-create"),
            Some(body),
        ),
    )
    .await;
    assert_eq!(admitted, replay);
    assert_eq!(
        fixture
            .store
            .get_sandbox(&fixture.sandbox_id)
            .await
            .unwrap(),
        Some(parent)
    );
    let value: Value = serde_json::from_slice(&admitted.1).unwrap();
    assert_eq!(value["status"], "starting");
    assert_eq!(value["first_message"]["state"], "queued");
}
