use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_wakes_on_each_parent_change_and_resets_before_base_due() {
    let (client, name) = database("failure_pacing_parent_wake").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for parent in ["sandbox", "workspace", "worktree"] {
        let agent = idle_connection_fixture(&store, parent, AgentStatus::Ready).await;
        fail(&store, &agent.id, 0, REFUSAL).await;
        fail(&store, &agent.id, 30, REFUSAL).await;
        assert!(matches!(
            connection_retry_admission(&store, &agent.id, 31).await,
            ConnectionRetryAdmission::PacedUntil(_)
        ));
        let (collection, id) = match parent {
            "sandbox" => (&store.sandboxes, agent.sandbox_id.as_str()),
            "workspace" => (&store.workspaces, agent.workspace_id.as_str()),
            _ => (&store.worktrees, agent.worktree_id.as_str()),
        };
        collection
            .update_one(
                doc! {"_id": id},
                doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
            )
            .await
            .unwrap();
        fail(&store, &agent.id, 31, REFUSAL).await;
        assert_eq!(until(&store, &agent.id).await, stamp(61));
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_wakes_changed_agent_and_never_delays_owner_stop() {
    let (client, name) = database("failure_pacing_work_wake").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "work_wake", AgentStatus::Ready).await;
    fail(&store, &agent.id, 0, REFUSAL).await;
    let prior = fail(&store, &agent.id, 30, REFUSAL).await;
    let mut changed = agent.clone();
    changed.conversation.managed_guidance_revision += 1;
    changed.revision += 1;
    changed.updated_at = stamp(31);
    store
        .save_agent(agent.revision, changed.clone())
        .await
        .unwrap();
    fail(&store, &agent.id, 31, REFUSAL).await;
    assert_eq!(until(&store, &agent.id).await, stamp(61));
    assert!(!record(&store, &prior, 31, REFUSAL).await);
    assert_eq!(until(&store, &agent.id).await, stamp(61));
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row
        .get_document("record")
        .unwrap()
        .contains_key(RETRY_FIELD));
    assert_eq!(crate::store::agents::read_agent(&row).unwrap(), changed);
    let stop = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&changed),
            reason: AgentStopReason::Owner,
            requested_at: stamp(32),
        })
        .await
        .unwrap();
    assert_eq!(stop.agent().status, AgentStatus::Stopping);
    assert_eq!(stop.agent().work.attempts, 0);
    assert_eq!(
        stop.agent().operation_lease().unwrap().op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_stale_observation_cannot_hold_new_authority() {
    let (client, name) = database("failure_pacing_race").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "race", AgentStatus::Ready).await;
    fail(&store, &agent.id, 0, REFUSAL).await;
    let observed = observation(&store, &agent.id, 30).await;
    store
        .sandboxes
        .update_one(
            doc! {"_id": agent.sandbox_id.as_str()},
            doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let _ = record(&store, &observed, 30, REFUSAL).await;
    let first = observation(&store, &agent.id, 31).await;
    let second = observation(&store, &agent.id, 31).await;
    assert!(record(&store, &first, 31, REFUSAL).await);
    assert!(!record(&store, &second, 31, REFUSAL).await);
    assert_eq!(until(&store, &agent.id).await, stamp(61));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_never_installs_a_hint_for_a_refused_publication() {
    let (client, name) = database("failure_pacing_refused").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "refused", AgentStatus::Ready).await;
    let stale = observation(&store, &agent.id, 0).await;
    let mut changed = agent.clone();
    changed.revision += 1;
    store
        .save_agent(agent.revision, changed.clone())
        .await
        .unwrap();
    assert!(!record(&store, &stale, 0, REFUSAL).await);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(changed));
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(RETRY_FIELD));
    fail(&store, &agent.id, 0, REFUSAL).await;
    assert_eq!(until(&store, &agent.id).await, stamp(30));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_concurrent_agent_change_wakes_after_failure_publication() {
    let (client, name) = database("failure_pacing_agent_race").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "agent_race", AgentStatus::Ready).await;
    let observed = observation(&store, &agent.id, 0).await;
    let mut changed = agent.clone();
    changed.conversation.first_message = Some(
        layer2_core::sandbox::FirstMessageRecord::new(
            &changed.creation_key,
            "pending work",
            stamp(0),
        )
        .unwrap(),
    );
    changed.revision += 1;
    store
        .save_agent(agent.revision, changed.clone())
        .await
        .unwrap();
    assert!(!record(&store, &observed, 0, REFUSAL).await);
    assert!(matches!(
        connection_retry_admission(&store, &agent.id, 1).await,
        ConnectionRetryAdmission::Due(_)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(changed));
    client.database(&name).drop().await.unwrap();
}
