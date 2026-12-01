use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_reopen_reconciliation_requires_every_exact_artifact() {
    use super::publication_tests::startup_ready_case;
    use layer2_core::sandbox::store::AgentStartupPublication;

    let (client, name, store, claim, proof, at) =
        startup_ready_case("agent_work_reconcile", "conversation-reconcile").await;
    let before_events = store
        .sandbox_events(&claim.sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let agent = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let logs = store
        .agent_log(&agent.id, claim.agent.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(logs.len(), 2);
    let events = store
        .sandbox_events(&claim.sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(events.len(), before_events.len() + 1);
    let receipt = PublicationReceipt {
        segmented: None,
        retirement_woken: false,
        agent,
        worktree: Some(
            store
                .get_worktree(&claim.worktree.id)
                .await
                .unwrap()
                .unwrap(),
        ),
        sign_in_sandbox: None,
        logs,
        event: events.last().cloned(),
    };
    drop(store);
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();

    assert_eq!(
        reopened
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    assert!(reconcile_publication(&reopened, &receipt).await.unwrap());
    let mut wrong_agent = receipt.clone();
    wrong_agent.agent.title = Some("wrong".into());
    assert!(!reconcile_publication(&reopened, &wrong_agent)
        .await
        .unwrap());
    let mut wrong_worktree = receipt.clone();
    wrong_worktree.worktree.as_mut().unwrap().branch = "wrong".into();
    assert!(!reconcile_publication(&reopened, &wrong_worktree)
        .await
        .unwrap());
    let mut wrong_log = receipt.clone();
    wrong_log.logs[1].kind = AgentLogKind::Deleted;
    wrong_log.logs[1].appended_at = MINUTE.into();
    assert_eq!(
        reconcile_publication(&reopened, &wrong_log).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    let mut wrong_event = receipt.clone();
    wrong_event.event.as_mut().unwrap().kind = SandboxEventKind::Created;
    assert_eq!(
        reconcile_publication(&reopened, &wrong_event).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    reopened
        .agent_log
        .delete_one(doc! { "agent_id": receipt.agent.id.as_str(), "seq": i64::try_from(receipt.logs[1].seq).unwrap() })
        .await
        .unwrap();
    assert!(matches!(
        reconcile_publication(&reopened, &receipt).await,
        Err(SandboxStoreError::Corrupt(_))
    ));

    client.database(&name).drop().await.unwrap();
}
