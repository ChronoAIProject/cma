use super::*;

#[test]
fn optional_reading_shapes_distinguish_absent_context_from_unreported_resources() {
    let usage = serde_json::to_value(AgentUsageView {
        current_turn: None,
        agent_id: "agt_shape".into(),
        through_seq: 0,
        input_tokens: 0,
        cached_input_tokens: None,
        output_tokens: 0,
        context_used: 0,
        context_window: None,
    })
    .unwrap();
    assert!(usage.get("context_window").is_none());
    assert!(usage.get("cached_input_tokens").is_none());

    let resources = serde_json::to_value(AgentResourcesView {
        agent_id: "agt_shape".into(),
        sandbox_id: "sbx_shape".into(),
        uptime_ms: 0,
        cpu_usage_usec: None,
        cpu_millis_limit: None,
        memory_bytes_used: None,
        memory_bytes_limit: None,
        memory_bytes_peak: None,
        stall_permille: None,
        ceiling_hits: None,
        allocation_failures: None,
        kills: None,
        received_bytes: None,
        sent_bytes: None,
    })
    .unwrap();
    for optional in [
        "cpu_usage_usec",
        "cpu_millis_limit",
        "memory_bytes_used",
        "memory_bytes_limit",
        "memory_bytes_peak",
        "stall_permille",
        "ceiling_hits",
        "allocation_failures",
        "kills",
        "received_bytes",
        "sent_bytes",
    ] {
        assert_eq!(resources.get(optional), Some(&Value::Null));
    }
}

#[async_trait]
impl SandboxResourceReader for TestResources {
    async fn sandbox_resources(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        Ok(SandboxResourceReading {
            uptime_ms: 8_000,
            cpu_usage_usec: Some(3_200),
            cpu_millis_limit: Some(1_000),
            memory_bytes_used: Some(64 * 1_024 * 1_024),
            memory_bytes_limit: Some(2 * 1_024 * 1_024 * 1_024),
            memory_bytes_peak: Some(96 * 1_024 * 1_024),
            stall_permille: Some(2),
            ceiling_hits: Some(1),
            allocation_failures: Some(0),
            kills: Some(0),
            received_bytes: Some(42),
            sent_bytes: Some(84),
        })
    }
}

#[test]
fn openapi_contains_every_agent_route() {
    let document = super::super::openapi::document();
    let mut operation_ids = std::collections::HashSet::new();
    for path in [
        "/api/v1/workspaces/{id}/agents",
        "/api/v1/agent-lifecycle/{id}",
        "/api/v1/agents",
        "/api/v1/agents/{id}",
        "/api/v1/agents/{id}/settings",
        "/api/v1/agents/{id}/input",
        "/api/v1/agents/{id}/steer",
        "/api/v1/agents/{id}/interrupt",
        "/api/v1/agents/{id}/approvals/{request_id}",
        "/api/v1/agents/{id}/stop",
        "/api/v1/agents/{id}/recover-worktree",
        "/api/v1/agents/{id}/events",
        "/api/v1/agents/{id}/transcript",
        "/api/v1/agents/{id}/usage",
        "/api/v1/agents/{id}/resources",
    ] {
        let item = document
            .paths
            .paths
            .get(path)
            .unwrap_or_else(|| panic!("missing {path}"));
        for operation in [
            item.get.as_ref(),
            item.post.as_ref(),
            item.patch.as_ref(),
            item.delete.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(operation_ids.insert(operation.operation_id.as_deref().unwrap()));
            assert_eq!(operation.security.as_ref().map(Vec::len), Some(2));
        }
    }
    assert_eq!(operation_ids.len(), 18);

    let schemas = serde_json::to_value(document).unwrap();
    let item_ref =
        &schemas["components"]["schemas"]["AgentPageView"]["properties"]["items"]["items"]["$ref"];
    assert_eq!(item_ref, "#/components/schemas/AgentListItemView");
    assert!(
        schemas["components"]["schemas"]["AgentListItemView"]["properties"]
            .get("profile")
            .is_some()
    );
}

#[tokio::test]
async fn detail_and_read_refusals_use_the_frozen_capability_grants() {
    let fixture = fixture().await;
    let mut agent = seeded_agent("agt_grants", AgentStatus::Ready, 2, None);
    agent.capabilities =
        RuntimeCapabilities::new([RuntimeCapability::Conversation, RuntimeCapability::Snapshot]);
    insert_agent(&fixture.store, agent.clone(), vec![]).await;
    let base = format!("/api/v1/agents/{}", agent.id);

    let (status, detail) = json_response(
        &fixture.router,
        request(Method::GET, &base, OWNER, None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        detail["callback_url"],
        "https://cma.example/agents/agt_grants"
    );
    assert_eq!(
        detail["conforms_to"],
        json!([
            "https://spec.chrono-ai.fun/cma/1.0/conf/core",
            "https://spec.chrono-ai.fun/cma/1.0/conf/approvals",
            "https://spec.chrono-ai.fun/cma/1.0/conf/events-replay",
            "https://spec.chrono-ai.fun/cma/1.0/conf/conversation"
        ])
    );

    for (operation, capability) in [("usage", "usage"), ("resources", "resources")] {
        let (status, problem) = json_response(
            &fixture.router,
            request(
                Method::GET,
                &format!("{base}/{operation}"),
                OWNER,
                None,
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem["code"], "agent_capability_unsupported");
        assert_eq!(problem["capability"], capability);
    }
}

#[tokio::test]
async fn owner_history_download_uses_runtime_jsonl_and_safe_headers() {
    let mut fixture = fixture().await;
    let agent = seeded_agent("agt_history", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, agent, Vec::new()).await;
    let state = fixture
        .state
        .clone()
        .with_history_exporter(Arc::new(TestHistoryExporter));
    fixture.router = agent_router(state);
    let response = fixture
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/v1/agents/agt_history/history",
            OWNER,
            None,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/x-ndjson"
    );
    assert_eq!(
        response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=agent-history.jsonl"
    );
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"{\"agent_id\":\"agt_history\"}\n");
}

#[tokio::test]
async fn approval_events_transcript_usage_and_resources_are_public_safe() {
    let fixture = fixture().await;
    let waiting = seeded_agent("agt_waiting", AgentStatus::WaitingApproval, 7, Some(3));
    insert_agent(
        &fixture.store,
        waiting.clone(),
        vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: Some("private-origin-key".into()),
            },
            AgentLogKind::OwnerMessage {
                content: "Prove it.".into(),
            },
            AgentLogKind::Usage {
                input_tokens: 10,
                output_tokens: 4,
                context_used: 30,
                context_window: Some(200_000),
            },
            AgentLogKind::ApprovalRequested {
                approval_id: "approval-a".into(),
                action: Some("write".into()),
                detail: Some("src/proof.rs".into()),
                runtime_locator: Some("secret/runtime/locator".into()),
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::WaitingApproval,
            },
        ],
    )
    .await;
    let base = format!("/api/v1/agents/{}", waiting.id);
    let (status, events) = json_response(
        &fixture.router,
        request(Method::GET, &format!("{base}/events"), OWNER, None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(events.get("next").is_none());
    assert!(!events.to_string().contains("secret/runtime/locator"));
    assert!(!events.to_string().contains("runtime_locator"));
    assert!(!events.to_string().contains("private-origin-key"));
    assert!(!events.to_string().contains("origin_key"));

    let (_, transcript) = json_response(
        &fixture.router,
        request(
            Method::GET,
            &format!("{base}/transcript"),
            OWNER,
            None,
            None,
        ),
    )
    .await;
    assert_eq!(transcript["turns"][0]["owner_message"], "Prove it.");
    assert!(transcript["turns"][0].get("origin_key").is_none());

    let (_, usage) = json_response(
        &fixture.router,
        request(Method::GET, &format!("{base}/usage"), OWNER, None, None),
    )
    .await;
    assert_eq!(usage["input_tokens"], 10);
    assert_eq!(usage["context_window"], 200_000);

    let (_, resources) = json_response(
        &fixture.router,
        request(Method::GET, &format!("{base}/resources"), OWNER, None, None),
    )
    .await;
    assert_eq!(resources["uptime_ms"], 8_000);
    assert_eq!(resources["sandbox_id"], fixture.sandbox_id.as_str());
    assert_eq!(resources["cpu_usage_usec"], 3_200);

    let unavailable = json_response(
        &fixture.router,
        request(
            Method::POST,
            &format!("{base}/approvals/approval-a"),
            OWNER,
            Some("approval-one"),
            Some(json!({ "decision": "allow" })),
        ),
    )
    .await;
    assert_eq!(unavailable.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.1["code"], "instance_service_unavailable");
}

#[tokio::test]
async fn foreign_and_missing_agent_reads_are_byte_identical() {
    let fixture = fixture().await;
    let ready = seeded_agent("agt_hidden", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, ready.clone(), vec![]).await;
    let foreign = response(
        &fixture.router,
        request(
            Method::GET,
            &format!("/api/v1/agents/{}", ready.id),
            OTHER,
            None,
            None,
        ),
    )
    .await;
    let missing = response(
        &fixture.router,
        request(Method::GET, "/api/v1/agents/agt_missing", OTHER, None, None),
    )
    .await;
    assert_eq!(foreign, missing);
    assert_eq!(foreign.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn hidden_agent_problem_bodies_are_canonical() {
    let missing = InstanceProblem::AgentNotFound.into_response();
    let foreign = InstanceProblem::AgentNotFound.into_response();
    assert_eq!(missing.status(), foreign.status());
    let missing = to_bytes(missing.into_body(), 16 * 1_024).await.unwrap();
    let foreign = to_bytes(foreign.into_body(), 16 * 1_024).await.unwrap();
    assert_eq!(missing, foreign);
}
