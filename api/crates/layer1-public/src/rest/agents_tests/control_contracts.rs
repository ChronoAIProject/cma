use super::*;

#[tokio::test]
async fn paused_input_is_queued_once_and_replayed_as_queued() {
    let fixture = fixture().await;
    let agent = seeded_agent("agt_paused", AgentStatus::Paused, 3, None);
    insert_agent(
        &fixture.store,
        agent.clone(),
        vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Paused,
        }],
    )
    .await;
    let path = format!("/api/v1/agents/{}/input", agent.id);
    let body = json!({ "text": "Continue." });
    for _ in 0..2 {
        let (status, value) = json_response(
            &fixture.router,
            request(
                Method::POST,
                &path,
                OWNER,
                Some("paused-input"),
                Some(body.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(value, json!({ "queued": true }));
    }
    let stored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored.conversation.queued_messages.len(), 1);
}

#[tokio::test]
async fn control_routes_require_operation_keys_before_runtime_resolution() {
    let fixture = fixture().await;
    let working = seeded_agent("agt_working", AgentStatus::Working, 4, Some(3));
    insert_agent(
        &fixture.store,
        working.clone(),
        vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: Some("private-origin".into()),
            },
            AgentLogKind::OwnerMessage {
                content: "Start work.".into(),
            },
        ],
    )
    .await;
    let operations = [
        (
            Method::POST,
            format!("/api/v1/agents/{}/steer", working.id),
            Some(json!({ "text": "Focus on lemma 2." })),
        ),
        (
            Method::POST,
            format!("/api/v1/agents/{}/interrupt", working.id),
            None,
        ),
    ];
    for (index, (method, path, body)) in operations.into_iter().enumerate() {
        let missing = response(
            &fixture.router,
            request(method.clone(), &path, OWNER, None, body.clone()),
        )
        .await;
        assert_eq!(missing.0, StatusCode::BAD_REQUEST);
        let unavailable = json_response(
            &fixture.router,
            request(
                method,
                &path,
                OWNER,
                Some(&format!("control-{index}")),
                body,
            ),
        )
        .await;
        assert_eq!(unavailable.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.1["code"], "instance_service_unavailable");
    }
}

#[tokio::test]
async fn stop_is_idempotent_and_delete_names_the_live_state_conflict() {
    let fixture = fixture().await;
    let ready = seeded_agent("agt_stop", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, ready.clone(), vec![]).await;
    let stop_path = format!("/api/v1/agents/{}/stop", ready.id);
    let body = json!({});
    let first = response(
        &fixture.router,
        request(
            Method::POST,
            &stop_path,
            OWNER,
            Some("stop-one"),
            Some(body.clone()),
        ),
    )
    .await;
    let replay = response(
        &fixture.router,
        request(
            Method::POST,
            &stop_path,
            OWNER,
            Some("stop-one"),
            Some(body),
        ),
    )
    .await;
    assert_eq!(first, replay);
    assert_eq!(first.0, StatusCode::ACCEPTED);

    let (status, problem) = json_response(
        &fixture.router,
        request(
            Method::DELETE,
            &format!("/api/v1/agents/{}", ready.id),
            OWNER,
            Some("delete-live"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "agent_not_stopped");
}

#[tokio::test]
async fn stopped_agents_can_be_deleted() {
    let fixture = fixture().await;
    let stopped = seeded_agent("agt_delete", AgentStatus::Stopped, 2, None);
    insert_agent(&fixture.store, stopped.clone(), vec![]).await;
    let status = response(
        &fixture.router,
        request(
            Method::DELETE,
            &format!("/api/v1/agents/{}", stopped.id),
            OWNER,
            Some("delete-stopped"),
            None,
        ),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::ACCEPTED);
}
