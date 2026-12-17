use super::*;

pub(super) async fn fenced_reopen_with_provider(
    database: &mongodb::Database,
    store: &Arc<crate::store::MongoSandboxStore>,
    inactivity: bool,
) -> (
    fixture::NativeFixture,
    Sandbox,
    crate::sandbox::worker::fenced_timeout::OperationContext,
    layer2_core::sandbox::Agent,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::{
        b3_mongo_contracts::retained_worker, retained_provider_fixture::retained_fixture_scope,
    };
    use layer2_core::sandbox::store::{
        InactivityPauseCause, SandboxInactivityPauseRequest, SandboxMaintenanceOutcome,
        SandboxMaintenanceStore, SandboxStore, WorktreeStore,
    };
    use layer2_core::sandbox::{
        AgentEffect, AgentWorkReceipt, SandboxCredentialSource, Worktree, WorktreeStatus,
    };

    let mut active = crate::store::MongoSandboxStore::retained_pause_fixture_sandbox();
    use crate::auth::persistence::SecretValue;
    use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::binding::ProvidedCredential;

    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let key_sha256 = key.sha256();
    let credential = active.credential.current.as_mut().unwrap();
    credential.provider_key_id = format!("provided-{key_sha256}");
    credential.provider_state_version = 1;
    credential.expires_at.clear();
    active.credential.source = SandboxCredentialSource::Provided { key_sha256 };
    active.profile.always_on = Some(false);
    let native = fixture::NativeFixture::new(&mut active).await;
    native.transport.allow_suspend_detach();
    let now = SystemTime::now();
    let opened_at = if inactivity {
        now - Duration::from_secs(901)
    } else {
        now
    };
    if inactivity {
        active.last_activity_at = rfc3339_at(opened_at);
    }
    store.install_sandbox_admission_routing_fixture().unwrap();
    store.create_sandbox(active.clone()).await.unwrap();
    let custody =
        MongoSandboxStore::retained_revive_fixture_custody(database.client(), database.name())
            .await;
    custody
        .insert(CredentialMaterial {
            source: active.credential.source.clone(),
            github_route: None,
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            authority: active.credential.current.clone().unwrap(),
            value: SecretValue::new(key.expose().into()),
        })
        .await
        .unwrap();
    let mut agent = lifecycle_queue_tests::ready_agent(&active, opened_at);
    agent.conversation.conversation_id = Some(uuid::Uuid::new_v4().to_string());
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::OpenConversation,
        operation_id: "fixture-original-agent".into(),
        request_sha256: "a".repeat(64),
        completed_at: rfc3339_at(opened_at),
    });
    let workspace = lifecycle_recovery_tests::workspace_for(&agent, opened_at);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: active.id.clone(),
        owner: active.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "fixture-branch".into(),
        base_commit: workspace.resolved_commit.clone().unwrap(),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    store.create_workspace(workspace).await.unwrap();
    store.create_worktree(worktree).await.unwrap();
    store
        .insert_retained_history_fixture(&mut agent, &rfc3339_at(opened_at))
        .await;
    let pause = if inactivity {
        use crate::store::settings::MongoPlatformSettingsStore;
        use layer2_core::PlatformSettingsStore;

        let policy = MongoPlatformSettingsStore::open(database.client(), database.name())
            .await
            .unwrap();
        let current = policy.read().await.unwrap();
        let mut enabled = current.settings;
        enabled.inactivity.auto_pause_enabled = true;
        enabled.inactivity.pause_after_seconds = 900;
        enabled.inactivity.grace_started_at = Some(rfc3339_at(opened_at));
        policy.replace(current.revision, &enabled).await.unwrap();

        let request = SandboxInactivityPauseRequest {
            sandbox_id: active.id.clone(),
            requested_at: rfc3339_at(now),
            pause_after_seconds: enabled.inactivity.pause_after_seconds,
            auto_pause_enabled: true,
            expected_policy_revision: None,
            cause: InactivityPauseCause::Inactivity,
        };
        let preview = store
            .preview_inactivity_pause_with_reason(request.clone())
            .await
            .unwrap();
        assert_eq!(
            preview.outcome,
            SandboxMaintenanceOutcome::Scheduled,
            "{preview:?}"
        );
        assert_eq!(
            store.schedule_inactivity_pause(request).await.unwrap(),
            SandboxMaintenanceOutcome::Scheduled,
        );
        let shard = layer2_core::sandbox_shard_id(active.id.as_str());
        store
            .read_admitted_sandbox_operation(&active.id, shard)
            .await
            .unwrap()
            .unwrap()
    } else {
        store.admit_updated_sandbox_pause_fixture(&active).await
    };
    let worker = retained_worker(store.clone(), native.adapter.clone()).await;
    let publication = retained_fixture_scope(
        store,
        &pause,
        "fixture-version",
        worker.execute_retained_pause(store, &pause),
    );
    tokio::pin!(publication);
    let receipt = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            () = async {
                loop {
                    if native.api.state.lock().unwrap().rows[api::MEMBER]["spec"]["operatingMode"]
                        == "Suspended"
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
            result = &mut publication => panic!("Pause finished before Pod disappearance: {:?}", result.err()),
        }
        assert!(native.api.state.lock().unwrap().rows.remove(api::POD).is_some());
        publication.await.unwrap()
    }).await.expect("the numbered Pause must settle");
    assert_eq!(
        worker
            .publish_admitted_pause(store, &pause, receipt, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    let ctx = store
        .admit_updated_sandbox_revive_fixture(&paused, "fixture-member", 1)
        .await;
    let reviving = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert!(revive_admitted(&reviving));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Paused);
    (native, reviving, ctx, agent)
}

pub(super) async fn mongo_hierarchy(store: Arc<crate::store::MongoSandboxStore>) -> Router {
    use layer1_public::rest::HierarchyState;
    use layer2_core::sandbox::{HierarchyReadService, WorkspaceService};

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let profiles = Arc::new(InMemoryProfileStore::default());
    layer1_public::rest::hierarchy_router(HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            harness.policy,
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store),
        Arc::new(Operations),
    ))
}
