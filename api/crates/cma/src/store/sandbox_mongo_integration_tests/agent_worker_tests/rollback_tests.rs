use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_invalid_worktree_rolls_back_every_artifact() {
    let (client, name) = database("agent_work_worktree_rollback").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, worktree, claimed) = claimed_agent_work_fixture(&store, "worktree_rollback").await;
    let mut next = advance_claimed_agent(&claimed);
    next.conversation.last_seq += 1;
    let mut invalid_worktree = worktree.clone();
    invalid_worktree.status = WorktreeStatus::Ready;
    invalid_worktree.revision += 2;

    assert_eq!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "worker".into(),
                fence: claimed.operation_fence(),
                agent: next,
                worktree: Some(VersionedWorktree {
                    expected_revision: worktree.revision,
                    worktree: invalid_worktree,
                }),
                appended_at: NOW.into(),
                sandbox_event: Some(SandboxEventKind::Created),
                agent_logs: vec![AgentLogKind::Deleted],
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));
    assert_eq!(
        store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    assert_eq!(store.agent_log.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(
        store.sandbox_events.count_documents(doc! {}).await.unwrap(),
        0
    );
    let sandbox_row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox_row.get_i64("last_seq").unwrap(), 0);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_late_log_conflict_rolls_back_agent_worktree_and_earlier_log() {
    let (client, name) = database("agent_work_log_rollback").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, mut worktree, claimed) = claimed_agent_work_fixture(&store, "log_rollback").await;
    let conflicting = AgentLogEntry {
        agent_id: claimed.id.clone(),
        seq: 2,
        appended_at: NOW.into(),
        kind: AgentLogKind::Stopped {
            reason: "conflict".into(),
        },
    };
    store
        .agent_log
        .insert_one(log_document(&conflicting).unwrap())
        .await
        .unwrap();
    let mut next = advance_claimed_agent(&claimed);
    next.conversation.last_seq += 2;
    let expected_worktree_revision = worktree.revision;
    worktree.transition(WorktreeStatus::Ready).unwrap();

    assert!(matches!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "worker".into(),
                fence: claimed.operation_fence(),
                agent: next,
                worktree: Some(VersionedWorktree {
                    expected_revision: expected_worktree_revision,
                    worktree: worktree.clone(),
                }),
                appended_at: NOW.into(),
                sandbox_event: Some(SandboxEventKind::Created),
                agent_logs: vec![AgentLogKind::Deleted, AgentLogKind::Deleted],
            })
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));
    let mut original_worktree = worktree;
    original_worktree.status = WorktreeStatus::Creating;
    original_worktree.revision = expected_worktree_revision;
    assert_eq!(
        store.get_worktree(&original_worktree.id).await.unwrap(),
        Some(original_worktree)
    );
    assert_eq!(store.agent_log.count_documents(doc! {}).await.unwrap(), 1);
    assert!(store
        .agent_log
        .find_one(doc! { "agent_id": conflicting.agent_id.as_str(), "seq": 1_i64 })
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.sandbox_events.count_documents(doc! {}).await.unwrap(),
        0
    );
    let sandbox_row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox_row.get_i64("last_seq").unwrap(), 0);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_rejects_noncolliding_orphan_log_before_publication() {
    let (client, name) = database("agent_work_orphan_log").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, mut worktree, claimed) = claimed_agent_work_fixture(&store, "orphan_log").await;
    let orphan = AgentLogEntry {
        agent_id: claimed.id.clone(),
        seq: 3,
        appended_at: NOW.into(),
        kind: AgentLogKind::Deleted,
    };
    store
        .agent_log
        .insert_one(log_document(&orphan).unwrap())
        .await
        .unwrap();
    let mut next = advance_claimed_agent(&claimed);
    next.conversation.last_seq += 1;
    let expected_worktree_revision = worktree.revision;
    worktree.transition(WorktreeStatus::Ready).unwrap();

    assert!(matches!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "worker".into(),
                fence: claimed.operation_fence(),
                agent: next,
                worktree: Some(VersionedWorktree {
                    expected_revision: expected_worktree_revision,
                    worktree: worktree.clone(),
                }),
                appended_at: NOW.into(),
                sandbox_event: Some(SandboxEventKind::Created),
                agent_logs: vec![AgentLogKind::Deleted],
            })
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));
    let mut original_worktree = worktree;
    original_worktree.status = WorktreeStatus::Creating;
    original_worktree.revision = expected_worktree_revision;
    assert_eq!(
        store.get_worktree(&original_worktree.id).await.unwrap(),
        Some(original_worktree)
    );
    assert_eq!(store.agent_log.count_documents(doc! {}).await.unwrap(), 1);
    assert!(store
        .agent_log
        .find_one(doc! { "agent_id": orphan.agent_id.as_str(), "seq": 1_i64 })
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.sandbox_events.count_documents(doc! {}).await.unwrap(),
        0
    );
    let sandbox_row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox_row.get_i64("last_seq").unwrap(), 0);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_late_event_conflict_rolls_back_agent_worktree_and_logs() {
    use super::publication_tests::startup_ready_case;

    let (client, name, store, claim, proof, at) =
        startup_ready_case("event_rollback", "conversation-event-rollback").await;
    let agent = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let logs = store.agent_log(&claim.agent.id, 0, 100).await.unwrap();
    let events = store
        .sandbox_events(&claim.sandbox.id, 0, 100)
        .await
        .unwrap();
    let event_head = events.last().map_or(0, |event| event.seq);
    let conflicting = SandboxEvent {
        sandbox_id: claim.sandbox.id.clone(),
        seq: event_head + 1,
        appended_at: at.clone(),
        kind: SandboxEventKind::Created,
    };
    let conflicting_row = event_document(&conflicting).unwrap();
    let conflicting_id = conflicting_row.get_str("_id").unwrap();
    store
        .sandbox_events
        .insert_one(&conflicting_row)
        .await
        .unwrap();

    let error = store
        .publish_startup_ready(&claim, &proof, &at)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, SandboxStoreError::SequenceConflict)
            || matches!(&error, SandboxStoreError::Corrupt(reason) if reason.contains("sequence")),
        "{error:?}"
    );
    assert_eq!(store.get_agent(&claim.agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store.get_worktree(&claim.worktree.id).await.unwrap(),
        Some(claim.worktree.clone())
    );
    assert_eq!(
        store.agent_log(&claim.agent.id, 0, 100).await.unwrap(),
        logs
    );
    assert_eq!(
        store
            .sandbox_events(&claim.sandbox.id, 0, 100)
            .await
            .unwrap(),
        events
    );
    assert_eq!(
        store
            .sandbox_events
            .find_one(doc! {"_id": conflicting_id})
            .await
            .unwrap()
            .as_ref(),
        Some(&conflicting_row)
    );
    let sandbox_row = store
        .sandboxes
        .find_one(doc! {"_id": claim.sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        sandbox_row.get_i64("last_seq").unwrap(),
        i64::try_from(event_head).unwrap()
    );

    client.database(&name).drop().await.unwrap();
}
