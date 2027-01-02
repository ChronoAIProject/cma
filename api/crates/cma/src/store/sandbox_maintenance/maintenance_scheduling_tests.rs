use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn maintenance_rotation_captures_live_identity_and_replays_only_exact_target() {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{AgentStopReason, Worktree, WorktreeStatus};
    use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};

    let (client, name, mut store) = database().await;
    store.agent_manager_instance = Some("fixture-manager".into());
    let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let workspace = super::runtime_update_integration_tests::workspace(&sandbox);
    store.create_workspace(workspace.clone()).await.unwrap();
    let first = ready_agent(&sandbox, "agt_first");
    let second = ready_agent(&sandbox, "agt_second");
    let mut terminal = ready_agent(&sandbox, "agt_terminal");
    terminal
        .transition(
            AgentStatus::Stopped,
            LATER.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    for (index, agent) in [&first, &second, &terminal].into_iter().enumerate() {
        let tree_name = format!("wt-{}", index + 1);
        store
            .create_worktree(Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: sandbox.id.clone(),
                owner: sandbox.owner.clone(),
                path: format!("{}/.worktrees/{tree_name}", workspace.path),
                branch: format!("cma/{tree_name}"),
                name: tree_name,
                base_commit: "a".repeat(40),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            })
            .await
            .unwrap();
        insert_agent(&store, agent, IDLE_AT).await;
    }

    let image = |digest: &str| format!("registry.example/runtime@sha256:{}", digest.repeat(64));
    let release = PinnedReleasedRuntime::new(image("b"), None).snapshot();
    let accepted = store
        .admit_guarded_manual_runtime_update(&sandbox, &release.agent, &release)
        .await
        .unwrap();
    assert_eq!(accepted.status, SandboxStatus::Rotating);
    assert_eq!(accepted.revision, sandbox.revision + 1);
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .expect("manual update committed its numbered operation");
    assert_eq!(ctx.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(accepted.in_flight_operation(), Some(&ctx.lease));
    let cohort = store
        .core()
        .read_image_update_participants(&store, &ctx)
        .await
        .unwrap()
        .expect("manual update owns the retained cohort");
    let identity = |agent: &Agent| {
        (
            agent.id.clone(),
            agent.worktree_id.clone(),
            agent.conversation.conversation_id.clone(),
        )
    };
    assert_eq!(
        cohort
            .slots
            .iter()
            .map(|(agent, _)| identity(agent))
            .collect::<Vec<_>>(),
        [identity(&first), identity(&second)]
    );

    let newer = PinnedReleasedRuntime::new(image("c"), None).snapshot();
    assert_eq!(
        store
            .admit_guarded_manual_runtime_update(&sandbox, &release.agent, &newer)
            .await,
        Ok(accepted.clone())
    );
    assert_eq!(
        store
            .admit_guarded_manual_runtime_update(&sandbox, &newer.agent, &newer)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(accepted)
    );
    let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Rotating,
        }
    );
    let row = store
        .agents
        .find_one(doc! { "_id": terminal.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("sandbox_maintenance_fence").unwrap(), 1);
    assert_eq!(store.get_agent(&terminal.id).await.unwrap(), Some(terminal));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn maintenance_pages_globally_in_exclusive_id_order_and_rejects_corrupt_rows() {
    let (client, name, store) = database().await;
    for (id, owner, status) in [
        ("sbx_z", "owner-a", SandboxStatus::Active),
        ("sbx_a", "owner-b", SandboxStatus::Active),
        ("sbx_m", "owner-a", SandboxStatus::Active),
        ("sbx_b", "owner-c", SandboxStatus::Provisioning),
    ] {
        let mut value = active_sandbox(id);
        value.owner = SubjectId(owner.into());
        value.status = status;
        store.create_sandbox(value).await.unwrap();
    }
    let first = store
        .sandbox_maintenance_candidates(&PageRequest::new(2, None).unwrap())
        .await
        .unwrap();
    assert_eq!(
        first.items,
        [SandboxId("sbx_a".into()), SandboxId("sbx_m".into())]
    );
    assert_eq!(first.next.as_deref(), Some("sbx_m"));
    let second = store
        .sandbox_maintenance_candidates(&PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap();
    assert_eq!(second.items, [SandboxId("sbx_z".into())]);
    assert_eq!(second.next, None);
    for limit in [0, MAX_PAGE_SIZE + 1] {
        assert_eq!(
            store
                .sandbox_maintenance_candidates(&PageRequest {
                    limit,
                    cursor: None
                })
                .await,
            Err(SandboxStoreError::InvalidPage)
        );
    }
    store
        .sandboxes
        .update_one(
            doc! { "_id": "sbx_a" },
            doc! { "$set": { "record.id": "sbx_other" } },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .sandbox_maintenance_candidates(&PageRequest::default())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn maintenance_pause_reads_every_live_agent_and_preserves_model_rows() {
    let (client, name, store) = database().await;
    let (sandbox, first) = fixture(&store, "sbx_idle").await;
    let second = ready_agent(&sandbox, "agt_second");
    insert_agent(&store, &second, LATER).await;
    assert_eq!(
        store
            .schedule_inactivity_pause(pause(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    store
        .agent_log
        .update_one(
            doc! { "agent_id": second.id.as_str(), "seq": 1_i64 },
            doc! { "$set": { "record.appended_at": IDLE_AT } },
        )
        .await
        .unwrap();
    store
        .append_sandbox_event(&sandbox.id, IDLE_AT.into(), SandboxEventKind::Created)
        .await
        .unwrap();
    assert_eq!(
        store
            .schedule_inactivity_pause(pause(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let paused = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Pausing);
    assert_eq!(paused.revision, sandbox.revision + 1);
    assert_eq!(
        paused.lifecycle.paused_notice,
        Some(inactivity_pause_notice(900))
    );
    let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].seq, 2);
    assert_eq!(
        events[1].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
    for expected in [first, second] {
        assert_eq!(
            store.get_agent(&expected.id).await.unwrap(),
            Some(expected.clone())
        );
        let document = store
            .agents
            .find_one(doc! { "_id": expected.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(document.get_i64("sandbox_maintenance_fence").unwrap(), 1);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn maintenance_requests_concurrently_schedule_once() {
    let (client, name, store) = database().await;
    let (sandbox, _) = fixture(&store, "sbx_concurrent").await;
    let store = Arc::new(store);
    let results = futures_util::future::join_all((0..8).map(|_| {
        let store = store.clone();
        let request = pause(&sandbox.id);
        async move { store.schedule_inactivity_pause(request).await.unwrap() }
    }))
    .await;
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == SandboxMaintenanceOutcome::Scheduled)
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == SandboxMaintenanceOutcome::AlreadyScheduled)
            .count(),
        7
    );
    assert_eq!(
        store
            .sandbox_events(&sandbox.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    client.database(&name).drop().await.unwrap();
}
