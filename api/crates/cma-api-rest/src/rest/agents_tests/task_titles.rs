use super::*;
use layer2_core::sandbox::{
    AgentMessageAssembly, AgentRuntimeInputSender, AgentRuntimeUpdate, AgentUpdateRecorder,
    DurableAgentUpdateRecorder,
};
use layer2_core::Caller;

struct TitleRuntime;

#[async_trait]
impl AgentRuntimeRegistry for TitleRuntime {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: agent_capabilities(),
            input: AgentRuntimeInputSender::spawn(4, |_| async { Ok(()) }),
        })
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

fn owner() -> Caller {
    Caller::new(
        SubjectId::new(OWNER),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

async fn read_title(fixture: &Fixture, path: &str) -> Value {
    let router = agent_router(fixture.state.clone());
    let (status, body) =
        json_response(&router, request(Method::GET, path, OWNER, None, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn task_titles_persist_first_task_fallback_before_provider_output_and_reopen() {
    let fixture = fixture_with_registry(Arc::new(TitleRuntime)).await;
    let agent = seeded_agent("agt_task_title", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, agent.clone(), vec![]).await;
    fixture
        .state
        .agent_operations
        .send_message(&owner(), &agent.id, "比较 Rust 和 Go 的部署工具".into())
        .await
        .unwrap();
    let detail = read_title(&fixture, "/api/v1/agents/agt_task_title").await;
    assert_eq!(
        detail["runtime_metadata"]["description"],
        "比较 Rust 和 Go 的部署工具"
    );
    assert_eq!(
        detail["runtime_metadata"]["description_source"],
        "prompt_preview"
    );
    assert_eq!(
        detail["runtime_metadata"]["description_is_setup_preview"],
        false
    );
    let list = read_title(&fixture, "/api/v1/agents").await;
    assert_eq!(
        list["items"][0]["runtime_metadata"],
        detail["runtime_metadata"]
    );
    let events = read_title(&fixture, "/api/v1/agents/agt_task_title/events").await;
    assert!(
        events.to_string().contains("runtime_metadata_changed"),
        "{events}"
    );
    let (status, _) = json_response(
        &fixture.router,
        request(
            Method::GET,
            "/api/v1/agents/agt_task_title",
            OTHER,
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn observe(
    fixture: &Fixture,
    agent: &Agent,
    title: &str,
    source: Option<layer2_core::sandbox::AgentDescriptionSource>,
) {
    let mut update = AgentRuntimeUpdate::Metadata(Default::default());
    if let AgentRuntimeUpdate::Metadata(metadata) = &mut update {
        metadata.description = Some(title.into());
        metadata.description_source = source;
    }
    DurableAgentUpdateRecorder::new(fixture.store.clone())
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &update,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn task_titles_keep_real_task_on_reconnect_and_owner_override_after_late_provider_updates() {
    use layer2_core::sandbox::AgentDescriptionSource::{PromptPreview, ProviderTitle};
    let fixture = fixture_with_registry(Arc::new(TitleRuntime)).await;
    let agent = seeded_agent("agt_title_race", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, agent.clone(), vec![]).await;
    fixture
        .state
        .agent_operations
        .send_message(&owner(), &agent.id, "比较 Rust 和 Go 的部署工具".into())
        .await
        .unwrap();
    for source in [Some(PromptPreview), None] {
        observe(&fixture, &agent, "Prepare the workspace and wait", source).await;
        let detail = read_title(&fixture, "/api/v1/agents/agt_title_race").await;
        assert_eq!(
            detail["runtime_metadata"]["description"],
            "比较 Rust 和 Go 的部署工具"
        );
    }
    observe(&fixture, &agent, "Tooling comparison", Some(ProviderTitle)).await;
    let path = "/api/v1/agents/agt_title_race/preferences";
    let (status, result) = json_response(
        &fixture.router,
        request(
            Method::PATCH,
            path,
            OWNER,
            Some("rename-title"),
            Some(json!({"title":"工具选型", "expected_revision":0})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    observe(&fixture, &agent, "Old provider title", Some(ProviderTitle)).await;
    let detail = read_title(&fixture, "/api/v1/agents/agt_title_race").await;
    assert_eq!(detail["owner_title"], "工具选型");
    assert_eq!(
        read_title(&fixture, "/api/v1/agents").await["items"][0]["owner_title"],
        "工具选型"
    );
    let (status, result) = json_response(
        &fixture.router,
        request(
            Method::PATCH,
            path,
            OWNER,
            Some("rename-title-again"),
            Some(json!({"title":"工具选型定稿", "expected_revision":1})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        read_title(&fixture, "/api/v1/agents/agt_title_race").await["owner_title"],
        "工具选型定稿"
    );
}

#[tokio::test]
async fn task_titles_initial_task_uses_explicit_purpose_and_never_names_setup() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{AgentWorkAuthority, FirstMessagePurpose, FirstMessageRecord};
    for purpose in [FirstMessagePurpose::Task, FirstMessagePurpose::Setup] {
        let fixture = fixture_with_registry(Arc::new(TitleRuntime)).await;
        let mut agent = seeded_agent("agt_initial_title", AgentStatus::Ready, 2, None);
        let mut first =
            FirstMessageRecord::new("initial-task", "Prepare the release report", NOW).unwrap();
        first.purpose = Some(purpose);
        agent.conversation.first_message = Some(first);
        agent.hydrate_operation_lease(Some(
            ActiveOpLease::successor(
                None,
                "initial-task".into(),
                MajorOpKind::Turn,
                "title-worker".into(),
                i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000,
            )
            .unwrap(),
        ));
        insert_agent(&fixture.store, agent.clone(), vec![]).await;
        fixture
            .state
            .agent_operations
            .dispatch_queued_first_message(
                &agent.id,
                AgentWorkAuthority::new("title-worker".into(), 1).unwrap(),
            )
            .await
            .unwrap();
        let detail = read_title(&fixture, "/api/v1/agents/agt_initial_title").await;
        if purpose == FirstMessagePurpose::Task {
            assert_eq!(
                detail["runtime_metadata"]["description"],
                "Prepare the release report"
            );
            assert_eq!(
                detail["runtime_metadata"]["description_source"],
                "prompt_preview"
            );
        } else {
            assert!(detail.get("runtime_metadata").is_none(), "{detail}");
        }
    }
}

#[tokio::test]
async fn task_titles_queued_task_retains_a_bounded_preview_without_waiting_for_runtime() {
    let fixture = fixture_with_registry(Arc::new(TitleRuntime)).await;
    let agent = seeded_agent("agt_queued_title", AgentStatus::Paused, 2, None);
    insert_agent(&fixture.store, agent.clone(), vec![]).await;
    fixture.state.agent_operations.send_message(&owner(), &agent.id,
        "Review the release checklist for the deployment pipeline and produce a concise risk report for the team".into(),
    ).await.unwrap();
    let detail = read_title(&fixture, "/api/v1/agents/agt_queued_title").await;
    assert_eq!(
        detail["runtime_metadata"]["description"],
        "Review the release checklist for the deployment"
    );
    assert_eq!(
        detail["runtime_metadata"]["description_source"],
        "prompt_preview"
    );
}

#[tokio::test]
async fn create_and_rename_preserve_64_unicode_scalars_on_read() {
    for (initial, replacement) in [("测", "🦀"), ("🦀", "测")] {
        let fixture = fixture().await;
        let path = format!("/api/v1/workspaces/{}/agents", fixture.workspace_id);
        let title = initial.repeat(64);
        let (status, created) = json_response(
            &fixture.router,
            request(
                Method::POST,
                &path,
                OWNER,
                Some("create-unicode"),
                Some(json!({"agent_profile":{"id":"agp_route","revision":1},"title":title})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = AgentId(created["id"].as_str().unwrap().into());
        let detail = format!("/api/v1/agents/{id}");
        assert_eq!(created["title"], title);
        assert_eq!(read_title(&fixture, &detail).await["title"], title);

        // Rename requires a live runtime generation on the created Agent.
        let mut agent = fixture.store.get_agent(&id).await.unwrap().unwrap();
        let revision = agent.revision;
        agent.conversation.conversation_id = Some("unicode-conversation".into());
        agent.conversation.runtime_generation = Some(1);
        agent
            .transition(AgentStatus::Ready, layer2_core::now_rfc3339(), None)
            .unwrap();
        fixture.store.save_agent(revision, agent).await.unwrap();
        let name = replacement.repeat(64);
        let preferences = format!("{detail}/preferences");
        let (status, updated) = json_response(
            &fixture.router,
            request(
                Method::PATCH,
                &preferences,
                OWNER,
                Some("rename-unicode"),
                Some(json!({"expected_revision":0,"title":format!("  {name}\u{3000}")})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["title"], name);
        assert_eq!(read_title(&fixture, &preferences).await["title"], name);
        let detail = read_title(&fixture, &detail).await;
        assert_eq!(detail["title"], title);
        assert_eq!(detail["owner_title"], name);
    }
}

#[tokio::test]
async fn invalid_names_share_the_detail_and_keep_each_routes_problem_code_and_type() {
    let fixture = fixture().await;
    let agent = seeded_agent("agt_invalid_title", AgentStatus::Ready, 2, None);
    insert_agent(&fixture.store, agent, vec![]).await;
    let workspace = format!("/api/v1/workspaces/{}/agents", fixture.workspace_id);
    let preferences = "/api/v1/agents/agt_invalid_title/preferences";
    let lifecycle = crate::rest::AgentLifecycleProvisioningError::Invalid(
        layer2_core::INVALID_AGENT_NAME.into(),
    )
    .into_response();
    assert_eq!(lifecycle.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = to_bytes(lifecycle.into_body(), usize::MAX).await.unwrap();
    let lifecycle: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(lifecycle["code"], "invalid_request");
    assert_eq!(
        lifecycle["type"],
        format!(
            "{}/agent-manager-invalid-request",
            crate::rest::PROBLEM_BASE
        )
    );
    assert_eq!(lifecycle["detail"], layer2_core::INVALID_AGENT_NAME);

    let expected = crate::rest::problem_document(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid-agent-request",
        layer2_core::INVALID_AGENT_NAME,
        "invalid_agent_request",
    );

    for (index, title) in [
        "测".repeat(65),
        "🦀".repeat(65),
        "".into(),
        "   ".into(),
        "a\nb".into(),
        "a\u{85}b".into(),
    ]
    .into_iter()
    .enumerate()
    {
        let create = request(
            Method::POST,
            &workspace,
            OWNER,
            Some(&format!("invalid-create-{index}")),
            Some(json!({"agent_profile":{"id":"agp_route","revision":1},"title":title})),
        );
        let rename = request(
            Method::PATCH,
            preferences,
            OWNER,
            Some(&format!("invalid-rename-{index}")),
            Some(json!({"expected_revision":0,"title":title})),
        );
        for call in [create, rename] {
            let (status, problem) = json_response(&fixture.router, call).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
            assert_eq!(problem, expected, "{title:?}");
        }
    }
    for (index, title) in [" leading", "trailing "].into_iter().enumerate() {
        let create = request(
            Method::POST,
            &workspace,
            OWNER,
            Some(&format!("padded-create-{index}")),
            Some(json!({"agent_profile":{"id":"agp_route","revision":1},"title":title})),
        );
        let (status, problem) = json_response(&fixture.router, create).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem, expected);
    }
    assert_eq!(read_title(&fixture, preferences).await["revision"], 0);
}

#[tokio::test]
async fn decoration_survives_workspace_creation_replay_and_two_preference_updates() {
    let fixture = fixture().await;
    let path = format!("/api/v1/workspaces/{}/agents", fixture.workspace_id);
    let create = |title: &str| {
        request(
            Method::POST,
            &path,
            OWNER,
            Some("workspace-name"),
            Some(json!({"agent_profile":{"id":"agp_route","revision":1},"title":title})),
        )
    };
    let (status, problem) = json_response(&fixture.router, create("★")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        problem,
        crate::rest::problem_document(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid-agent-request",
            "The Agent name is empty after removing decorative symbols and formatting. Include some text.",
            "invalid_agent_request",
        )
    );

    // The failed input must leave this key free for the first real command.
    let original = "【测试】";
    let (status, created) = json_response(&fixture.router, create(original)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["title"], "测试");
    assert_eq!(created["owner_title"], original);
    let replay = json_response(&fixture.router, create(original)).await;
    assert_eq!(replay, (status, created.clone()));
    let id = AgentId(created["id"].as_str().unwrap().into());
    let path = format!("/api/v1/agents/{id}");
    let preferences = format!("{path}/preferences");
    let initial = read_title(&fixture, &preferences).await;
    assert_eq!(initial["title"], original);
    assert_eq!(initial["revision"], 0);

    let mut agent = fixture.store.get_agent(&id).await.unwrap().unwrap();
    let revision = agent.revision;
    agent.conversation.conversation_id = Some("decorated-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent
        .transition(AgentStatus::Ready, layer2_core::now_rfc3339(), None)
        .unwrap();
    fixture.store.save_agent(revision, agent).await.unwrap();
    for (expected, title, key) in [(0, "Another name", "rename"), (1, original, "rename-back")] {
        let (status, updated) = json_response(
            &fixture.router,
            request(
                Method::PATCH,
                &preferences,
                OWNER,
                Some(key),
                Some(json!({"expected_revision":expected,"title":title})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["revision"], expected + 1);
        assert_eq!(updated["title"], title);
        // Replaying creation returns its immutable response without overwriting this rename.
        assert_eq!(
            json_response(&fixture.router, create(original)).await,
            (StatusCode::CREATED, created.clone())
        );
        let read = read_title(&fixture, &preferences).await;
        assert_eq!(read["revision"], expected + 1);
        assert_eq!(read["title"], title);
        let detail = read_title(&fixture, &path).await;
        assert_eq!(detail["owner_title"], title);
        assert_eq!(detail["title"], "测试");
    }
}
