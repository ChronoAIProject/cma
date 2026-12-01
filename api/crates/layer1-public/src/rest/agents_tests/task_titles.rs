use super::*;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandExecution, AgentCommandStore, AgentCommandWorker,
    AgentCommandWorkerStore, CommandAttempt, CommandClaimRequest, CommandPreparationError,
    CommandReadiness,
};
use layer2_core::sandbox::{
    AgentMessageAssembly, AgentRuntimeInputSender, AgentRuntimeUpdate, AgentUpdateRecorder,
    DurableAgentUpdateRecorder,
};
use layer2_core::Caller;

struct TitleRuntime;

struct InitialTitleCommand(Arc<AgentOperationService>);

#[async_trait]
impl AgentCommandExecution for InitialTitleCommand {
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness {
        self.0.trigger_ready_for_claim(command).await.unwrap();
        CommandReadiness::Ready
    }

    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        Ok(())
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        self.0.execute_trigger_claim(command).await.unwrap();
        CommandAttempt::Finished
    }
}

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
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::profiles::AgentProfileRef;
    use layer2_core::resource_access::ResourceActor;
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentStartupReady, AgentWorkerStore,
    };
    use layer2_core::sandbox::{CreateAgent, FirstMessagePurpose};
    use std::time::{Duration, SystemTime};

    const PROMPT: &str = "Prepare the release report";
    for purpose in [FirstMessagePurpose::Task, FirstMessagePurpose::Setup] {
        let fixture = fixture_with_registry(Arc::new(TitleRuntime)).await;
        let actor = ResourceActor::Human {
            subject: SubjectId::new(OWNER),
        };
        let agent = fixture
            .state
            .agents
            .create_for_lifecycle_with_purpose(
                &owner(),
                Some(&actor),
                &fixture.workspace_id,
                CreateAgent {
                    profile: AgentProfileRef {
                        id: AgentProfileId("agp_route".into()),
                        revision: 1,
                    },
                    title: None,
                    first_message: Some(PROMPT.into()),
                    origin: AgentOrigin::Lifecycle {
                        operation_id: "initial-title".into(),
                    },
                },
                purpose,
            )
            .await
            .unwrap();

        let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: "title-startup-worker",
            protocol: PROTOCOL_VERSION,
            buckets: &[shard],
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id: shard,
            placement_revision: scope.placement_revision,
        };
        let now = SystemTime::now();
        let claim = fixture
            .store
            .claim_in(&scope, &candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .expect("Agent startup must be claimable");
        let receipt = claim
            .first_command
            .as_ref()
            .expect("original first command");
        let command_id = &receipt.envelope.command_id;
        let observed_at = layer2_core::rfc3339_at(now);
        let command_holder = "title-command-worker";
        assert!(
            fixture
                .store
                .claim_next_command(CommandClaimRequest {
                    agent_id: agent.id.clone(),
                    holder: command_holder.into(),
                    now: observed_at.clone(),
                    expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(5)),
                })
                .await
                .unwrap()
                .is_none(),
            "the first command must wait for Ready"
        );
        let effect_key = claim
            .lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let ready = AgentStartupReady {
            agent_id: agent.id.clone(),
            effect_key: effect_key.to_string(),
            open_request_sha256: "a".repeat(64),
            authority_fence: claim.lease.op_fence,
            runtime_generation: 1,
            conversation_id: "initial-title-conversation".into(),
            worktree_path: claim.worktree.path.clone(),
            worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
            worktree_base_commit: claim.worktree.base_commit.clone(),
        };
        assert_eq!(
            fixture
                .store
                .publish_startup_ready(&claim, &ready, &observed_at)
                .await
                .unwrap(),
            AgentStartupPublication::Committed
        );
        let released = fixture
            .store
            .get_command(command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&released.receipt, receipt);
        let worker = AgentCommandWorker::new(
            fixture.store.clone(),
            Arc::new(InitialTitleCommand(fixture.state.agent_operations.clone())),
            command_holder.into(),
        )
        .unwrap();
        worker.run_one(command_id).await.unwrap();
        let driven = fixture
            .store
            .get_command(command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&driven.receipt, receipt);
        assert!(
            driven.work.dispatch.is_some(),
            "the first command must reach dispatch"
        );

        let detail = read_title(&fixture, &format!("/api/v1/agents/{}", agent.id)).await;
        if purpose == FirstMessagePurpose::Task {
            assert_eq!(detail["runtime_metadata"]["description"], PROMPT);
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
