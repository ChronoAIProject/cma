use super::*;

mod empty_discovery_tests;
mod reconciliation_context_tests;
mod retirement_stop_wake_tests;
mod work_retry_policy_tests;

async fn idle_connection_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
    status: AgentStatus,
) -> Agent {
    let mut agent = ready_conversation_fixture(store, suffix).await;
    let expected = agent.revision;
    agent.work.settle(NOW.into());
    agent.status = status;
    agent.conversation.active_turn =
        matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval)
            .then_some(agent.conversation.last_seq + 1);
    agent.revision += 1;
    agent.validate_conversation().unwrap();
    store.save_agent(expected, agent.clone()).await.unwrap();
    agent
}

fn connection_recovery_request(agent: &Agent) -> AgentConnectionRecoveryRequest {
    AgentConnectionRecoveryRequest {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        expected_revision: agent.revision,
        expected_work_step: agent.work.step,
        expected_authority_fence: Some(agent.work.next_fence - 1),
        requested_at: MINUTE.into(),
        cause: AgentConnectionRecoveryCause::UpdateStreamLost,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn live_connection_scan_and_recovery_cas_are_complete_and_idempotent() {
    use layer2_core::agent_ownership::{ScopedCursor, WorkScope, PROTOCOL_VERSION};

    let (client, name) = database("agent_connection_recovery").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = idle_connection_fixture(&store, "recovery_ready", AgentStatus::Ready).await;
    let working = idle_connection_fixture(&store, "recovery_working", AgentStatus::Working).await;
    let paused = idle_connection_fixture(&store, "recovery_paused", AgentStatus::Paused).await;
    let mut buckets = [&ready, &working, &paused]
        .map(|agent| layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()))
        .to_vec();
    buckets.sort_unstable();
    buckets.dedup();
    let scope = WorkScope {
        member_instance_id: "recovery-a",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };

    let first = store
        .live_agent_connections_in(&scope, None, 2)
        .await
        .unwrap();
    assert_eq!(first.candidates.len(), 2);
    let cursor = first.next.as_ref().unwrap();
    assert_eq!(cursor.placement_revision, scope.placement_revision);
    let stale_cursor = ScopedCursor {
        placement_revision: scope.placement_revision + 1,
        after: cursor.after.clone(),
    };
    assert!(matches!(
        store
            .live_agent_connections_in(&scope, Some(&stale_cursor), 2)
            .await,
        Err(SandboxStoreError::InvalidPage)
    ));
    let second = store
        .live_agent_connections_in(&scope, Some(cursor), 2)
        .await
        .unwrap();
    assert!(second.next.is_none());
    let scanned: Vec<_> = first
        .candidates
        .into_iter()
        .chain(second.candidates)
        .collect();
    assert_eq!(scanned.len(), 3);
    for (agent, eligible) in [(&ready, true), (&working, true), (&paused, false)] {
        let mut matching = scanned.iter().filter(|row| row.id.agent_id == agent.id);
        let candidate = matching.next().expect("live Agent appears in the scan");
        assert!(matching.next().is_none());
        assert!(scope.accepts(candidate));
        assert_eq!(candidate.sandbox_id, agent.sandbox_id);
        assert_eq!(candidate.id.sandbox_id, agent.sandbox_id);
        assert_eq!(candidate.id.revision, agent.revision);
        assert_eq!(
            Some(candidate.id.conversation_id.as_str()),
            agent.conversation.conversation_id.as_deref()
        );
        assert_eq!(
            Some(candidate.id.runtime_generation),
            agent.conversation.runtime_generation
        );
        assert_eq!(candidate.id.recovery_eligible, eligible);
    }
    let candidate = scanned
        .iter()
        .find(|row| row.id.agent_id == working.id)
        .unwrap();
    let request = connection_recovery_request(&working);
    let mut obsolete = candidate.clone();
    obsolete.placement_revision += 1;
    assert_eq!(
        store
            .schedule_agent_connection_recovery_in(&scope, &obsolete, request.clone())
            .await
            .unwrap(),
        AgentConnectionRecoveryOutcome::Superseded
    );
    let mut obsolete = request.clone();
    obsolete.runtime_generation += 1;
    assert_eq!(
        store
            .schedule_agent_connection_recovery_in(&scope, candidate, obsolete)
            .await
            .unwrap(),
        AgentConnectionRecoveryOutcome::Superseded
    );
    let mut obsolete = request.clone();
    obsolete.expected_authority_fence = request.expected_authority_fence.map(|fence| fence + 1);
    assert_eq!(
        store
            .schedule_agent_connection_recovery_in(&scope, candidate, obsolete)
            .await
            .unwrap(),
        AgentConnectionRecoveryOutcome::Superseded
    );
    assert_eq!(
        store.get_agent(&working.id).await.unwrap().as_ref(),
        Some(&working)
    );

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer_scope = WorkScope {
        member_instance_id: "recovery-b",
        ..scope
    };
    let (left, right) = tokio::join!(
        store.schedule_agent_connection_recovery_in(&scope, candidate, request.clone()),
        peer.schedule_agent_connection_recovery_in(&peer_scope, candidate, request.clone())
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == AgentConnectionRecoveryOutcome::Scheduled)
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == AgentConnectionRecoveryOutcome::AlreadyScheduled)
            .count(),
        1
    );
    let scheduled = peer.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(scheduled.status, AgentStatus::Working);
    assert_eq!(scheduled.conversation, working.conversation);
    assert_eq!(scheduled.work.step, AgentWorkStep::PublishConnection);
    assert_eq!(scheduled.work.next_fence, working.work.next_fence);
    assert_eq!(scheduled.revision, working.revision + 1);
    assert_eq!(
        peer.schedule_agent_connection_recovery_in(&peer_scope, candidate, request)
            .await
            .unwrap(),
        AgentConnectionRecoveryOutcome::AlreadyScheduled
    );
    assert_eq!(store.get_agent(&working.id).await.unwrap(), Some(scheduled));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn connection_recovery_retries_one_retryable_mongo_update_without_double_mutation() {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name a failpoint-enabled replica set");
    let sequence = DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let app_name = format!("cma-connection-recovery-{}-{sequence}", std::process::id());
    let name = format!(
        "cma_812_connection_recovery_{}_{sequence}",
        std::process::id()
    );
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    options.retry_writes = Some(true);
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "retryable_update", AgentStatus::Ready).await;
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "fixture-recovery-retry",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let page = store
        .live_agent_connections_in(&scope, None, 2)
        .await
        .unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("the scope must contain one recoverable Agent");
    };
    assert!(candidate.id.recovery_eligible);

    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "failCommands": ["update"],
                "appName": &app_name,
                "errorCode": 91_i32,
                "closeConnection": false,
            },
        })
        .await
        .unwrap();
    let result = store
        .schedule_agent_connection_recovery_in(
            &scope,
            candidate,
            connection_recovery_request(&agent),
        )
        .await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .expect("update failpoint must be disabled before assertions");

    assert_eq!(result.unwrap(), AgentConnectionRecoveryOutcome::Scheduled);
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let scheduled = peer.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(scheduled.revision, agent.revision + 1);
    assert_eq!(scheduled.conversation, agent.conversation);
    let persisted = peer
        .live_agent_connections_in(&scope, None, 2)
        .await
        .unwrap();
    let [pending] = persisted.candidates.as_slice() else {
        panic!("the original Agent must still be discovered");
    };
    assert_eq!(pending.id.agent_id, agent.id);
    assert_eq!(pending.id.revision, scheduled.revision);
    assert!(!pending.id.recovery_eligible);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_work_due_query_is_bounded_sorted_and_supports_lease_takeover() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
    use std::time::{Duration, SystemTime};

    let (client, name, store, admission, _) = c3b_startup_fixture("bounded_discovery").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let buckets = [shard];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 4,
    };
    let now = SystemTime::now();
    let expiry = mongodb::bson::DateTime::now().timestamp_millis() + 60_000;
    let result = store.agents.update_one(
        doc! {"_id": agent.id.as_str()},
        doc! {"$set": {"op_lease.owner_member": "fixture-previous", "op_lease.lease_until_ms": 0_i64}},
    ).await.unwrap();
    assert_eq!(result.modified_count, 1);
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let previous: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let due = row.get_str("work_ready_at").unwrap();
    let future = layer2_core::rfc3339_at(now + Duration::from_secs(60));
    // Discovery only reads these scalar fields and their real parent rows.
    for (id, ready_at, lease_until) in [
        ("fixture-a-older", NOW, 0),
        ("zz-fixture-due", due, 0),
        ("fixture-held", NOW, expiry),
        ("fixture-future", future.as_str(), 0),
    ] {
        store.agents.insert_one(doc! {
            "_id": id, "sandbox_id": agent.sandbox_id.as_str(), "workspace_id": agent.workspace_id.as_str(),
            "owner": agent.owner.as_str(), "shard_id": i32::from(shard), "status": "starting",
            "creation_key": id, "worktree_id": format!("worktree-{id}"),
            "work_ready_at": ready_at, "op_lease": {"op_kind": "start_agent", "lease_until_ms": lease_until},
        }).await.unwrap();
    }
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    for invalid in [0, MAX_PAGE_SIZE + 1] {
        assert!(matches!(
            store.due_in(&scope, now, None, invalid, filter).await,
            Err(SandboxStoreError::InvalidPage)
        ));
    }
    let first = store.due_in(&scope, now, None, 2, filter).await.unwrap();
    let [older, expired] = first.candidates.as_slice() else {
        panic!("expected the older and expired startup rows on the first page");
    };
    assert_eq!(older.id.as_str(), "fixture-a-older");
    assert_eq!(expired.id, agent.id);
    let cursor = first.next.as_ref().unwrap();
    assert_eq!(cursor.after, (due.to_owned(), agent.id.clone()));
    let second = store
        .due_in(&scope, now, Some(cursor), 2, filter)
        .await
        .unwrap();
    assert_eq!(second.candidates.len(), 1);
    assert_eq!(second.candidates[0].id.as_str(), "zz-fixture-due");
    assert!(second.next.is_none());
    for id in ["fixture-missing", "fixture-future", "fixture-held"] {
        let candidate = ScopedCandidate {
            id: AgentId(id.into()),
            ..expired.clone()
        };
        assert!(store
            .claim_in(&scope, &candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
    }
    let takeover = store
        .claim_in(&scope, expired, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(takeover.lease.op_id, previous.op_id);
    assert_eq!(takeover.lease.op_fence, previous.op_fence + 1);
    assert_eq!(takeover.lease.owner_member, scope.member_instance_id);
    assert_eq!(takeover.lease.deadline_at_ms, previous.deadline_at_ms);
    let after = store.due_in(&scope, now, None, 5, filter).await.unwrap();
    assert_eq!(
        after
            .candidates
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["fixture-a-older", "zz-fixture-due"]
    );
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"op_lease.op_fence": -1_i64}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.startup_custody(&takeover, None).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_work_stale_holder_is_rejected_after_lease_takeover() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, StartupWorkFilter,
    };
    use std::time::SystemTime;

    let (client, name, store, admission, command) =
        c3b_startup_fixture("stale_startup_holder").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let first = WorkScope {
        member_instance_id: "fixture-first",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let second = WorkScope {
        member_instance_id: "fixture-second",
        ..first
    };
    let now = SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&first, now, None, 1, filter).await.unwrap();
    let candidate = &page.candidates[0];
    let stale = store
        .claim_in(&first, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let result = store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"op_lease.lease_until_ms": 0_i64}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let current = peer
        .claim_in(&second, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(current.lease.op_id, stale.lease.op_id);
    assert_eq!(current.lease.op_fence, stale.lease.op_fence + 1);
    assert_eq!(current.lease.deadline_at_ms, stale.lease.deadline_at_ms);
    assert!(store.startup_custody(&stale, None).await.unwrap().is_none());
    assert_eq!(
        peer.startup_custody(&current, None).await.unwrap(),
        Some(current.lease.clone())
    );
    let history = peer.agent_log(&agent.id, 0, 20).await.unwrap();
    let effect = stale
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let proof = AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: effect.to_string(),
        open_request_sha256: "a".repeat(64),
        authority_fence: stale.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "fixture-stale-conversation".into(),
        worktree_path: stale.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect}", stale.worktree.name),
        worktree_base_commit: stale.workspace.resolved_commit.clone().unwrap(),
    };
    assert_eq!(
        store
            .publish_startup_ready(&stale, &proof, &layer2_core::rfc3339_at(now))
            .await
            .unwrap(),
        AgentStartupPublication::StaleFence,
    );
    assert_eq!(
        peer.get_agent(&agent.id).await.unwrap(),
        Some(current.agent)
    );
    assert_eq!(
        peer.get_worktree(&stale.worktree.id).await.unwrap(),
        Some(stale.worktree)
    );
    assert_eq!(peer.agent_log(&agent.id, 0, 20).await.unwrap(), history);
    let held = peer
        .agent_commands
        .find_one(doc! {"_id": command.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.get_str("status").unwrap(), "pending_startup");
    client.database(&name).drop().await.unwrap();
}

mod missing_runtime_stop_tests;
mod publication_tests;
mod receipt_tests;
mod retired_runtime_tests;
mod rollback_tests;
mod sign_in_tests;

mod bounded_close_retries;

mod typed_fence;
