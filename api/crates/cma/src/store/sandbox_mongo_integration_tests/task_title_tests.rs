use super::agent_title_tests::{append_title_opening, title_opening};
use super::*;
use layer2_core::sandbox::{
    AgentDescriptionSource, AgentMessageAssembly, AgentOperationService, AgentPreferencesUpdate,
    AgentReadService, AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeInputSender,
    AgentRuntimeRegistry, AgentRuntimeTarget, AgentRuntimeUpdate, AgentTitleOutcome,
    AgentTitleService, AgentTitleSource, AgentUpdateRecorder, DurableAgentUpdateRecorder,
    FirstMessagePurpose, FirstMessageRecord, SandboxResourceReadError, SandboxResourceReader,
    SandboxResourceReading,
};

struct TitlePorts;

#[async_trait::async_trait]
impl AgentRuntimeRegistry for TitlePorts {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: layer2_core::RuntimeCapabilities::new([
                layer2_core::RuntimeCapability::Conversation,
            ]),
            input: AgentRuntimeInputSender::spawn(4, |_| async { Ok(()) }),
        })
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxResourceReader for TitlePorts {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        Err(SandboxResourceReadError::Unsupported(
            "No resource measurements in title proof".into(),
        ))
    }
}

fn title_generation_agent(id: &str) -> Agent {
    let mut agent = agent_for_worker(id, NOW);
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.conversation.conversation_id = Some("task-title-thread".into());
    agent.conversation.runtime_generation = Some(1);
    agent
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn task_titles_generation_skips_setup_and_recovers_first_real_task_after_store_reopen() {
    let (client, name) = database("task_titles").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut agent = title_generation_agent("agt_task_titles");
    let setup_turn = agent.conversation.last_seq + title_opening(&agent).len() as u64 + 1;
    let mut first = FirstMessageRecord::new("setup", "Prepare the workspace", NOW).unwrap();
    first.purpose = Some(FirstMessagePurpose::Setup);
    first
        .fence_dispatch_for(setup_turn, 1, 1, NOW.into())
        .unwrap();
    first.complete(NOW.into()).unwrap();
    agent.conversation.first_message = Some(first);
    seed_title_parent(&store, &agent).await;
    store.create_agent(agent.clone()).await.unwrap();
    append_title_opening(&store, &agent).await;
    for kind in [
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: setup_turn,
            origin_key: Some("setup".into()),
        },
        AgentLogKind::OwnerMessage {
            content: "Prepare the workspace".into(),
        },
        AgentLogKind::AgentMessage {
            content: "Ready".into(),
        },
        AgentLogKind::TurnCompleted {
            turn_sequence: setup_turn,
        },
    ] {
        store
            .append_agent_log(&agent.id, NOW.into(), kind)
            .await
            .unwrap();
    }
    let service = AgentTitleService::new(store.clone(), "title-worker").unwrap();
    assert_eq!(
        service
            .generate_agent_title(&agent.id, None, None)
            .await
            .unwrap(),
        AgentTitleOutcome::Skipped
    );
    assert!(service.title(&agent.id).await.unwrap().is_none());
    let task_turn = store
        .get_agent(&agent.id)
        .await
        .unwrap()
        .unwrap()
        .conversation
        .last_seq
        + 1;
    for kind in [
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: task_turn,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "比较 Rust 和 Go 的部署工具".into(),
        },
        AgentLogKind::AgentMessage {
            content: "Here is the comparison".into(),
        },
        AgentLogKind::TurnCompleted {
            turn_sequence: task_turn,
        },
    ] {
        store
            .append_agent_log(&agent.id, NOW.into(), kind)
            .await
            .unwrap();
    }
    assert_eq!(
        service
            .generate_agent_title(&agent.id, None, None)
            .await
            .unwrap(),
        AgentTitleOutcome::Fallback
    );
    drop(service);
    drop(store);
    let reopened = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let service = AgentTitleService::new(reopened, "restarted-worker").unwrap();
    let title = service.title(&agent.id).await.unwrap().unwrap();
    assert_eq!(title.title.as_str(), "比较 Rust 和 Go 的部署工具");
    assert_eq!(title.source, AgentTitleSource::Fallback);
    assert_eq!(
        service
            .generate_agent_title(&agent.id, None, None)
            .await
            .unwrap(),
        AgentTitleOutcome::Skipped
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn task_titles_authorized_reads_restore_task_source_and_manual_name_after_mongo_reopen() {
    let (client, name) = database("task_title_reads").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let parent = sandbox("sbx_task_title");
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .create_workspace(ready_workspace(&parent, "wks_atomic", "task-title"))
        .await
        .unwrap();
    let (worktree, mut agent) = worktree_and_agent(&parent.id);
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.work = AgentWorkState::settled(NOW.into());
    agent.conversation.conversation_id = Some("task-title-thread".into());
    agent.conversation.runtime_generation = Some(1);
    store.create_worktree(worktree).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    let owner = Caller::new(
        agent.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(store.clone(), Arc::new(TitlePorts));
    operations
        .send_message(&owner, &agent.id, "比较 Rust 和 Go 的部署工具".into())
        .await
        .unwrap();
    drop(operations);
    drop(store);
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let reads = AgentReadService::new(store.clone(), Arc::new(TitlePorts));
    let restored = reads.read(&owner, &agent.id).await.unwrap();
    assert_eq!(
        restored
            .conversation
            .observations
            .metadata
            .description
            .as_deref(),
        Some("比较 Rust 和 Go 的部署工具")
    );
    assert_eq!(
        restored
            .conversation
            .observations
            .metadata
            .description_source,
        Some(AgentDescriptionSource::PromptPreview)
    );
    assert!(
        !restored
            .conversation
            .observations
            .metadata
            .description_is_setup_preview
    );
    let operations = AgentOperationService::new(store.clone(), Arc::new(TitlePorts));
    operations
        .update_preferences(
            &owner,
            &agent.id,
            AgentPreferencesUpdate::Title {
                title: "工具选型".into(),
                expected_revision: 0,
            },
        )
        .await
        .unwrap();
    let mut update = AgentRuntimeUpdate::Metadata(Default::default());
    if let AgentRuntimeUpdate::Metadata(metadata) = &mut update {
        metadata.description = Some("Old provider name".into());
        metadata.description_source = Some(AgentDescriptionSource::ProviderTitle);
    }
    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &update,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    drop(operations);
    drop(reads);
    drop(store);
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let reads = AgentReadService::new(store, Arc::new(TitlePorts));
    let restored = reads.read(&owner, &agent.id).await.unwrap();
    assert_eq!(
        restored.conversation.preferences.title.as_deref(),
        Some("工具选型")
    );
    assert_eq!(
        restored
            .conversation
            .observations
            .metadata
            .description
            .as_deref(),
        Some("Old provider name")
    );
    let other = Caller::new(
        SubjectId::new("other-owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    assert!(matches!(
        reads.read(&other, &agent.id).await,
        Err(layer2_core::sandbox::AgentReadError::NotFound)
    ));
    client.database(&name).drop().await.unwrap();
}

struct TitleReply(Option<&'static str>);

#[async_trait::async_trait]
impl layer2_core::sandbox::AgentTitleGenerator for TitleReply {
    async fn generate(
        &self,
        _: layer2_core::sandbox::AgentTitleGenerationRequest,
    ) -> Result<
        layer2_core::sandbox::AgentTitleGenerationResponse,
        layer2_core::sandbox::AgentTitleGenerationError,
    > {
        match self.0 {
            Some(title) => Ok(layer2_core::sandbox::AgentTitleGenerationResponse::new(
                title,
            )),
            None => Err(layer2_core::sandbox::AgentTitleGenerationError::unavailable()),
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn task_titles_persist_generated_titles_and_bounded_fallback_after_provider_failures() {
    use layer2_core::sandbox::{AgentTitleGenerationContext, AgentTitleServiceError};
    use std::time::{Duration, SystemTime};
    let (client, name) = database("task_title_provider").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    for (index, reply) in [Some("Tool comparison"), Some(""), Some("***"), None]
        .into_iter()
        .enumerate()
    {
        let agent = title_generation_agent(&format!("agt_title_provider_{index}"));
        if index == 0 {
            seed_title_parent(&store, &agent).await;
        }
        store.create_agent(agent.clone()).await.unwrap();
        append_title_opening(&store, &agent).await;
        let task_turn = store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .last_seq
            + 1;
        for kind in [
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: task_turn,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Compare tools".into(),
            },
            AgentLogKind::AgentMessage {
                content: "Here is the comparison".into(),
            },
            AgentLogKind::TurnCompleted {
                turn_sequence: task_turn,
            },
        ] {
            store
                .append_agent_log(&agent.id, NOW.into(), kind)
                .await
                .unwrap();
        }
        let context =
            AgentTitleGenerationContext::new("synthetic-model", "synthetic-authorization").unwrap();
        let now = SystemTime::now();
        for attempt in 0..3 {
            let reopened = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
            let service = AgentTitleService::new(reopened, "restarted-title-worker").unwrap();
            let result = service
                .generate_agent_title_at(
                    &agent.id,
                    Some(&context),
                    Some(&TitleReply(reply)),
                    now + Duration::from_secs(attempt * 3600),
                )
                .await;
            if index == 0 {
                assert_eq!(result.unwrap(), AgentTitleOutcome::Generated);
                break;
            } else if attempt < 2 {
                assert!(matches!(
                    result,
                    Err(AgentTitleServiceError::GenerationUnavailable)
                ));
            } else {
                assert_eq!(result.unwrap(), AgentTitleOutcome::Fallback);
            }
        }
        let reopened = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let service = AgentTitleService::new(reopened, "reader").unwrap();
        let title = service.title(&agent.id).await.unwrap().unwrap();
        assert_eq!(
            title.title.as_str(),
            if index == 0 {
                "Tool comparison"
            } else {
                "Compare tools"
            }
        );
        assert_eq!(
            title.source,
            if index == 0 {
                AgentTitleSource::Generated
            } else {
                AgentTitleSource::Fallback
            }
        );
        assert_eq!(
            service
                .generate_agent_title_at(
                    &agent.id,
                    Some(&context),
                    Some(&TitleReply(reply)),
                    now + Duration::from_secs(10_800)
                )
                .await
                .unwrap(),
            AgentTitleOutcome::Skipped
        );
    }
    client.database(&name).drop().await.unwrap();
}
