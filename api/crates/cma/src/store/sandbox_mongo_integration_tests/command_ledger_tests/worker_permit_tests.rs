use super::work_tests::{claim_request, live_request};
use super::*;
use crate::store::agent_ownership::{
    admission::{store_deadline, MemberPermit},
    MongoAgentOwnership,
};
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use futures_util::{future::join_all, stream, StreamExt};
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
};

const MEMBER: &str = "command-worker";

pub(super) async fn register(
    store: MongoSandboxStore,
    db: &mongodb::Database,
) -> (MongoSandboxStore, Arc<OwnershipCoordinator>) {
    MongoAgentOwnership::prepare_schema(db).await.unwrap();
    let store = store
        .enable_agent_ownership_with_admission(MEMBER.into(), true)
        .await
        .unwrap();
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap();
    (store, coordinator)
}

pub(super) async fn hold_member(store: &MongoSandboxStore) -> MemberPermit {
    store
        .agent_ownership
        .as_ref()
        .unwrap()
        .admit_member_write(MEMBER, store_deadline(), "publish_connection")
        .await
        .unwrap()
        .unwrap()
}

async fn reserve(store: &MongoSandboxStore, i: usize) -> (Agent, AdmittedAgentCommand) {
    let mut parent = active_sandbox(&format!("sbx_worker_{i}"));
    parent.owner = SubjectId(format!("worker-{i}"));
    let agent = ready_agent(&parent, &format!("agt_worker_{i}"));
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(store, &agent, NOW).await;
    let request = live_request(&agent, &parent, "first");
    let command = record(store.reserve_command(request).await.unwrap());
    (agent, command)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn short_member_lease_leaves_the_prompt_undispatched_until_renewal() {
    use super::execution_tests::{composed_with_history, fixture_command_execution};
    use layer2_core::agent_ownership::{HEARTBEAT_INTERVAL_MS, MEMBER_LEASE_MS};
    use layer2_core::sandbox::FixedSandboxCredentialPrerequisite;
    use std::{sync::atomic::Ordering, time::Duration};

    let (client, name) = database("prompt_lease").await;
    let (store, agent, parent, ..) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        None,
    )
    .await;
    let request = live_request(&agent, &parent, "first");
    let command = record(store.reserve_command(request).await.unwrap());
    let id = &command.receipt.envelope.command_id;
    let (store, coordinator) = register(Arc::unwrap_or_clone(store), &client.database(&name)).await;
    let store = Arc::new(store);
    let owner = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let (execution, sends) = fixture_command_execution(&store, &agent);
    let worker = AgentCommandWorker::new(store.clone(), execution, "first".into())
        .unwrap()
        .with_ownership(Some(coordinator.clone()));
    let original = store.agent_log(&agent.id, 0, 20).await.unwrap();

    // The member has enough time at claim, then runs short while the worker
    // waits for write admission. Both independent database leases remain live.
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(
        MEMBER_LEASE_MS - 3 * HEARTBEAT_INTERVAL_MS / 2,
    ))
    .await;
    tokio::time::resume();
    let held = hold_member(&store).await;
    let mut first = Box::pin(worker.run_scheduled(id));
    let claimed = async {
        loop {
            let current = store.get_command(id).await.unwrap().unwrap();
            if current.work.lease.is_some() {
                break;
            }
        }
    };
    tokio::select! {
        outcome = &mut first => panic!("prompt did not wait for admission: {outcome:?}"),
        _ = claimed => {}
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
    tokio::time::resume();
    drop(held);
    assert!(coordinator.is_ready() && owner.is_current());
    first.await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    let pending = store.get_command(id).await.unwrap().unwrap();
    assert!(pending.work.dispatch.is_none() && pending.work.lease.is_none());
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(store.agent_log(&agent.id, 0, 20).await.unwrap(), original);

    // A second pass in the same short window must not take another claim.
    assert!(!worker.run_scheduled(id).await.unwrap().is_zero());
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), pending);
    coordinator.maintain().await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    let bound = store.get_command(id).await.unwrap().unwrap();
    assert!(bound.work.dispatch.is_some());
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn one_hundred_agents_can_claim_renew_and_release_under_a_busy_member() {
    let (client, name) = database("worker_many").await;
    let db = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let commands: Vec<_> = stream::iter(0..100)
        .map(|i| reserve(&store, i))
        .buffer_unordered(16)
        .collect()
        .await;
    let (store, coordinator) = register(store, &db).await;
    let mut jobs = Vec::new();
    for (agent, command) in commands {
        let owner = coordinator.acquire(&agent.id).await.unwrap().unwrap();
        jobs.push((owner, agent, command));
        if jobs.len().is_multiple_of(20) {
            coordinator.maintain().await.unwrap();
        }
    }
    let held = hold_member(&store).await;
    let now = layer2_core::now_rfc3339();
    let results = join_all(jobs.iter().map(|(owner, agent, command)| {
        let store = &store;
        let now = now.clone();
        owner.run(async move {
            assert!(store.admitted_current_owner_member().is_none());
            let request = claim_request(agent, "first", &now);
            let later = claim_request(agent, "first", &request.expires_at).expires_at;
            let claimed = store
                .claim_observed_command(
                    request,
                    &command.receipt.envelope.command_id,
                    command.revision,
                )
                .await
                .unwrap()
                .unwrap();
            assert_eq!(claimed.receipt, command.receipt);
            let claim = claimed.work.lease.unwrap().claim;
            store
                .renew_command_claim(&claim, now.clone(), later)
                .await
                .unwrap();
            store.release_command_claim(&claim, now).await.unwrap();
        })
    }))
    .await;
    assert_eq!(results.len(), 100);
    for result in results {
        result.unwrap();
    }
    drop(held);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn busy_member_preserves_lane_exclusion_expiry_and_terminal_admission() {
    let (client, name) = database("worker_lane").await;
    let db = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (agent, command) = reserve(&store, 0).await;
    let (store, coordinator) = register(store, &db).await;
    let owner = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let remote = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .enable_agent_ownership_with_admission("other-member".into(), true)
        .await
        .unwrap();
    owner
        .run(async {
            let held = hold_member(&store).await;
            let now = layer2_core::now_rfc3339();
            let (a, b) = tokio::join!(
                store.claim_next_command(claim_request(&agent, "one", &now)),
                store.claim_next_command(claim_request(&agent, "two", &now)),
            );
            let (a, b) = (a.unwrap(), b.unwrap());
            assert_ne!(a.is_some(), b.is_some());
            let old = a.or(b).unwrap().work.lease.unwrap();
            let takeover = claim_request(&agent, "replacement", &old.expires_at);
            let now = takeover.now.clone();
            let later = takeover.expires_at.clone();
            let new = store.claim_next_command(takeover).await.unwrap().unwrap();
            assert_eq!(new.receipt, command.receipt);
            let claim = new.work.lease.unwrap().claim;
            assert!(claim.fence > old.claim.fence);
            assert_eq!(
                store
                    .renew_command_claim(&old.claim, now.clone(), later)
                    .await,
                Err(CommandLedgerError::StaleClaim)
            );
            assert_eq!(
                store.release_command_claim(&old.claim, now.clone()).await,
                Err(CommandLedgerError::StaleClaim)
            );
            let code = CommandFailureCode::AuthorityRevoked;
            // A peer must serialize with the owner member even when the
            // current instance can fence this Agent independently.
            let remote_held = hold_member(&remote).await;
            assert_eq!(
                remote.admitted_current_owner_member().as_deref(),
                Some(MEMBER)
            );
            let (reject, reconcile) = tokio::join!(
                remote.reject_command(&claim, code, now.clone()),
                remote.reconcile_command(&claim.command_id),
            );
            assert_eq!(reject, Err(CommandLedgerError::Unavailable));
            assert_eq!(reconcile, Err(CommandLedgerError::Unavailable));
            drop(remote_held);
            let rejected = store.reject_command(&claim, code, now).await.unwrap();
            assert_eq!(rejected.status, AgentResponseStatus::Failed);
            assert_eq!(rejected.work.failure.as_ref().unwrap().code, code);
            assert!(rejected.work.lease.is_none());
            drop(held);
        })
        .await
        .unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelled_claim_ends_its_session_and_leaves_the_original_revision_claimable() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let name = format!("worker_cancel_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(event.command_name.as_str(), "killSessions" | "update") {
                seen.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let db = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (agent, command) = reserve(&store, 0).await;
    let (store, coordinator) = register(store, &db).await;
    let owner = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let held = hold_member(&store).await;
    events.lock().unwrap().clear();
    let target = store.agent_commands.namespace();
    let fault = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"appName": &name, "namespace": target.to_string(),
                "failCommands": ["update"], "blockConnection": true, "blockTimeMS": 1000},
        })
        .await
        .unwrap();
    let previous = fault
        .get_i64("count")
        .or_else(|_| fault.get_i32("count").map(i64::from))
        .unwrap();
    let reached = crate::store::transaction_terminal::join_cleanup(async {
        let request = claim_request(&agent, "cancelled", &layer2_core::now_rfc3339());
        tokio::select! {
            _ = owner.run(store.claim_next_command(request)) => false,
            hit = admin.run_command(doc! {
                "waitForFailPoint": "failCommand", "timesEntered": previous + 1, "maxTimeMS": 2000,
            }) => hit.is_ok(),
        }
    })
    .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(reached, "the claim must reach the command write");
    let writes = std::mem::take(&mut *events.lock().unwrap());
    let update = writes
        .iter()
        .find(|event| event.get_str("update").ok() == Some(target.coll.as_str()))
        .unwrap();
    let kills: Vec<_> = writes
        .iter()
        .filter_map(|event| event.get_array("killSessions").ok())
        .collect();
    assert_eq!(kills.len(), 1);
    assert_eq!(
        kills[0],
        &[Bson::Document(update.get_document("lsid").unwrap().clone())]
    );
    let retried = owner
        .run(store.claim_observed_command(
            claim_request(&agent, "replacement", &layer2_core::now_rfc3339()),
            &command.receipt.envelope.command_id,
            command.revision,
        ))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(retried.receipt, command.receipt);
    drop(held);
    db.drop().await.unwrap();
}
