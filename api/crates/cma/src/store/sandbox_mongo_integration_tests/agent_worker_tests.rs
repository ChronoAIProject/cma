use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Authority, Member, OwnershipCoordinator, PROTOCOL_VERSION,
};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{
    agent_live_skills::AgentSkillAdmissionOrigin, lifecycle::ActiveOpLease,
    store::AgentConnectionRecoveryCandidate, AgentSkillInstallation,
};
use layer2_core::SkillId;
use std::time::{Duration, UNIX_EPOCH};

mod empty_discovery_tests;
mod reconciliation_context_tests;
mod retirement_stop_wake_tests;
mod work_retry_policy_tests;

async fn manager(
    store: &MongoSandboxStore,
    id: &str,
) -> (Arc<MongoSandboxStore>, Arc<OwnershipCoordinator>) {
    let store = Arc::new(
        store
            .clone()
            .enable_agent_ownership(id.into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 32,
        },
    )
    .await
    .unwrap();
    (store, coordinator)
}

async fn acquire_retry_authority(
    coordinator: &OwnershipCoordinator,
    agent: &Agent,
) -> Arc<Authority> {
    coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .expect("fixture must have current Mongo ownership")
}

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

fn recovery_time() -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(layer2_core::seconds_from_rfc3339(MINUTE).unwrap())
}

async fn seed_agent_with_due_skill(store: &MongoSandboxStore, id: &str, ready_at: &str) -> Agent {
    let mut agent = agent_for_worker(id, ready_at);
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.conversation.conversation_id = Some(format!("conversation-{id}"));
    agent.conversation.runtime_generation = Some(1);
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("fixture-skill"),
        version: Some("1.0".into()),
    });
    skill.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: agent.work.next_fence,
    });
    agent.work.live_skills.push(skill);
    agent.validate_conversation().unwrap();
    // Seed the persisted result of owner skill admission. Agent creation
    // refuses records that already have installation history.
    store
        .agents
        .insert_one(super::super::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    agent
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn live_connection_scan_and_recovery_cas_are_complete_and_idempotent() {
    let (client, name) = database("agent_connection_recovery").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let ready = idle_connection_fixture(&store, "recovery_ready", AgentStatus::Ready).await;
    let working = idle_connection_fixture(&store, "recovery_working", AgentStatus::Working).await;
    let paused = idle_connection_fixture(&store, "recovery_paused", AgentStatus::Paused).await;

    let first = store
        .live_agent_connections(&PageRequest::new(2, None).unwrap())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    let second = store
        .live_agent_connections(&PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap();
    let mut scanned: Vec<_> = first
        .items
        .into_iter()
        .chain(second.items)
        .map(|candidate| candidate.agent_id)
        .collect();
    scanned.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let mut expected = vec![ready.id.clone(), working.id.clone(), paused.id];
    expected.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    assert_eq!(scanned, expected);

    let (store, coordinator) = manager(&store, "connection-recovery").await;
    let authority = acquire_retry_authority(&coordinator, &working).await;
    let candidate = AgentConnectionRecoveryCandidate::from_agent(&working).unwrap();
    let now = recovery_time();
    let (left, right) = tokio::join!(
        authority.run(store.admit_connection_retry(&candidate, now)),
        authority.run(store.admit_connection_retry(&candidate, now)),
    );
    let (ConnectionRetryAdmission::Due(left), ConnectionRetryAdmission::Due(right)) =
        (left.unwrap().unwrap(), right.unwrap().unwrap())
    else {
        panic!("both readers must capture the same eligible connection");
    };
    let base = Duration::from_secs(30);
    let refusal = ConnectionRetryRefusal::RuntimeUnavailable;
    let (left, right) = tokio::join!(
        authority.run(store.record_connection_retry(&left, refusal, now, base)),
        authority.run(store.record_connection_retry(&right, refusal, now, base)),
    );
    assert_ne!(
        left.unwrap().unwrap(),
        right.unwrap().unwrap(),
        "exactly one marker write wins"
    );
    assert!(matches!(
        store.admit_connection_retry(&candidate, now).await.unwrap(),
        ConnectionRetryAdmission::Held
    ));
    assert_eq!(store.get_agent(&working.id).await.unwrap(), Some(working));

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn connection_recovery_retries_one_retryable_mongo_update_without_double_mutation() {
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

    let (store, coordinator) = manager(&store, "retryable-update").await;
    let authority = acquire_retry_authority(&coordinator, &agent).await;
    let candidate = AgentConnectionRecoveryCandidate::from_agent(&agent).unwrap();
    let now = recovery_time();
    let ConnectionRetryAdmission::Due(observed) = authority
        .run(store.admit_connection_retry(&candidate, now))
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("connection must be eligible before the failpoint");
    };
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "failCommands": ["update"],
                "appName": &app_name,
                "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"],
            },
        })
        .await
        .unwrap();
    let result = authority
        .run(store.record_connection_retry(
            &observed,
            ConnectionRetryRefusal::RuntimeUnavailable,
            now,
            Duration::from_secs(30),
        ))
        .await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .expect("update failpoint must be disabled before assertions");

    assert!(result.unwrap().unwrap());
    let stored = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let marker = stored.get_document("retained_connection_retry_v1").unwrap();
    assert_eq!(
        marker.get("attempts"),
        Some(&mongodb::bson::serialize_to_bson(&1_u32).unwrap())
    );
    assert!(matches!(
        store.admit_connection_retry(&candidate, now).await.unwrap(),
        ConnectionRetryAdmission::Held
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_due_query_is_bounded_sorted_and_supports_lease_takeover() {
    const BEFORE: &str = "2026-09-04T23:59:00Z";

    let (client, name) = database("agent_work_due").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store
        .create_sandbox(sandbox("sbx_agent_worker"))
        .await
        .unwrap();
    let last = seed_agent_with_due_skill(&store, "agt_z_due", BEFORE).await;
    let expired = seed_agent_with_due_skill(&store, "agt_m_expired", BEFORE).await;
    let future = seed_agent_with_due_skill(&store, "agt_c_future", MINUTE).await;
    let held = seed_agent_with_due_skill(&store, "agt_b_held", BEFORE).await;
    let first = seed_agent_with_due_skill(&store, "agt_a_due", NOW).await;
    let held_claim = store
        .claim_agent_work(&held.id, "worker-a", BEFORE.into(), MINUTE.into())
        .await
        .unwrap()
        .unwrap();
    let expired_claim = store
        .claim_agent_work(&expired.id, "worker-a", BEFORE.into(), NOW.into())
        .await
        .unwrap()
        .unwrap();
    assert!(held_claim.work.owns("worker-a", 1));
    assert!(expired_claim.work.owns("worker-a", 1));

    assert_eq!(
        store.due_agent_work(NOW, 0).await,
        Err(SandboxStoreError::InvalidPage)
    );
    assert_eq!(
        store.due_agent_work(NOW, MAX_PAGE_SIZE + 1).await,
        Err(SandboxStoreError::InvalidPage)
    );
    assert_eq!(
        store.due_agent_work(NOW, 2).await.unwrap(),
        vec![first.id.clone(), expired.id.clone()]
    );
    assert!(store
        .claim_agent_work(
            &AgentId("agt_missing".into()),
            "worker-b",
            NOW.into(),
            MINUTE.into(),
        )
        .await
        .unwrap()
        .is_none());
    assert!(store
        .claim_agent_work(&future.id, "worker-b", NOW.into(), MINUTE.into())
        .await
        .unwrap()
        .is_none());

    let takeover = store
        .claim_agent_work(&expired.id, "worker-b", NOW.into(), MINUTE.into())
        .await
        .unwrap()
        .unwrap();
    assert!(takeover.work.owns("worker-b", 2));
    assert_eq!(takeover.work.next_fence, 3);
    assert_eq!(takeover.revision, expired_claim.revision + 1);
    assert_eq!(takeover.work.pending_skill(), expired.work.pending_skill());
    assert_eq!(store.get_agent(&takeover.id).await.unwrap(), Some(takeover));
    assert_eq!(
        store.due_agent_work(NOW, 5).await.unwrap(),
        vec![first.id, last.id]
    );
    store
        .agents
        .update_one(
            doc! { "_id": held.id.as_str() },
            doc! { "$set": { "work_next_fence": 99_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        store.get_agent(&held.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_stale_holder_is_rejected_after_lease_takeover() {
    let (client, name) = database("agent_work_stale_holder").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store
        .create_sandbox(sandbox("sbx_agent_worker"))
        .await
        .unwrap();
    let agent = seed_agent_with_due_skill(&store, "agt_stale_holder", NOW).await;
    let (mut worktree, _) = worktree_and_agent(&agent.sandbox_id);
    worktree.id = agent.worktree_id.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_worktree(worktree).await.unwrap();
    let stale = store
        .claim_agent_work(&agent.id, "worker-a", NOW.into(), MINUTE.into())
        .await
        .unwrap()
        .unwrap();
    let current = store
        .claim_agent_work(&agent.id, "worker-b", MINUTE.into(), TWO_MINUTES.into())
        .await
        .unwrap()
        .unwrap();
    let stale_fence = stale.work.lease.as_ref().unwrap().fence;
    let current_fence = current.work.lease.as_ref().unwrap().fence;
    assert_eq!(current_fence, stale_fence + 1);
    assert_eq!(current.revision, stale.revision + 1);
    assert!(current.work.owns("worker-b", current_fence));
    assert_eq!(current.work.pending_skill(), stale.work.pending_skill());

    let mut next = current.clone();
    next.work
        .retry("worker-b", current_fence, TWO_MINUTES.into())
        .unwrap();
    next.updated_at = MINUTE.into();
    next.revision += 1;

    let publication = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker-b".into(),
        fence: current_fence,
        agent: next.clone(),
        worktree: None,
        appended_at: MINUTE.into(),
        sandbox_event: None,
        agent_logs: vec![],
    };
    assert_eq!(
        store
            .commit_agent_work(AgentWorkMutation {
                holder: "worker-a".into(),
                fence: stale_fence,
                ..publication.clone()
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(current));
    store.commit_agent_work(publication).await.unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(next));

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

async fn stored_operation(store: &MongoSandboxStore, id: &AgentId) -> Option<ActiveOpLease> {
    let row = store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    row.get_document("op_lease")
        .ok()
        .map(|lease| mongodb::bson::deserialize_from_document(lease.clone()).unwrap())
}

async fn assert_stop_finality(store: &MongoSandboxStore, id: &AgentId, admitted: &ActiveOpLease) {
    let agent = store.get_agent(id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Stopped);
    assert_eq!(agent.stop_reason, Some(AgentStopReason::Owner));
    let row = store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let settlement = row.get_document("agent_settled_operation").unwrap();
    assert_eq!(settlement.get_str("operation_id").unwrap(), admitted.op_id);
    let finality: crate::sandbox::agent_process_proof::DurableAgentControlReceipt =
        mongodb::bson::deserialize_from_document(
            row.get_document("agent_stop_finality").unwrap().clone(),
        )
        .unwrap();
    let crate::sandbox::agent_process_proof::DurableAgentControlReceipt::Stop { response, .. } =
        finality
    else {
        panic!("Stop must persist exactly one receiver acknowledgement")
    };
    assert_eq!(response.receipt.live_processes, 0);
    assert_eq!(response.receipt.slot.as_str(), id.as_str());
    assert_eq!(
        response.authority_fence,
        u64::try_from(settlement.get_i64("op_fence").unwrap()).unwrap()
    );
    assert_eq!(
        response.receipt.rt_op_id,
        admitted
            .effect_keys(id.as_str())
            .supervisor_operation_key("stop_agent")
            .as_str()
    );
}
