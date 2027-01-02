use super::super::membership::{lifecycle_coll, lifecycle_renewal_sets};
use super::*;
use crate::agent_manager::shard_router::preferred_member;
use layer2_core::agent_ownership::RenewalBatch;
use mongodb::options::ClientOptions;

const INSTANCE: &str = "batch-member";

async fn seed_agent(store: &MongoAgentOwnership, id: &AgentId, parent: &SandboxId) {
    store
        .database
        .collection::<Document>(super::super::super::sandbox_mongo::AGENTS)
        .insert_one(doc! {
            "_id": id.as_str(),
            "owner": "batch-fixture-owner",
            "creation_key": id.as_str(),
            "sandbox_id": parent.as_str(),
            "shard_id": i32::from(sandbox_shard_id(parent.as_str())),
            "record": {"sandbox_id": parent.as_str()},
        })
        .await
        .unwrap();
}

fn parent_assigned_to(member: &str, membership: &Membership) -> SandboxId {
    (0..layer2_core::SHARD_BUCKET_COUNT)
        .map(|index| SandboxId(format!("batch-parent-{index}")))
        .find(|parent| {
            preferred_member(parent, membership)
                .unwrap()
                .is_some_and(|preferred| preferred.instance_id == member)
        })
        .expect("fixture member must receive a bucket")
}

async fn owners(store: &MongoAgentOwnership) -> [OwnershipToken; 2] {
    store.register(member(INSTANCE)).await.unwrap();
    // Choose lineage that will move to the peer when the ring grows. A fresh
    // singleton will own that same lineage during the initial acquisitions.
    let two_members = Membership {
        now_ms: 0,
        members: [INSTANCE, "batch-peer-0"]
            .into_iter()
            .map(|id| Member {
                expires_at_ms: 1,
                ..member(id)
            })
            .collect(),
    };
    let parent = parent_assigned_to("batch-peer-0", &two_members);
    let mut tokens = Vec::new();
    for id in [
        AgentId("batch-agent-a".into()),
        AgentId("batch-agent-b".into()),
    ] {
        seed_agent(store, &id, &parent).await;
        tokens.push(store.acquire(&id, INSTANCE).await.unwrap().unwrap().token);
    }
    tokens.try_into().unwrap()
}

async fn snapshots(
    store: &MongoAgentOwnership,
    tokens: &[OwnershipToken],
) -> (Document, Vec<Document>) {
    let member = store
        .members
        .find_one(doc! {"_id": INSTANCE})
        .await
        .unwrap()
        .unwrap();
    let mut records = Vec::new();
    for token in tokens {
        records.push(
            store
                .owners
                .find_one(doc! {"_id": token.agent_id.as_str()})
                .await
                .unwrap()
                .unwrap(),
        );
    }
    (member, records)
}

fn revision(member: &Document) -> i64 {
    member.get_i64("renewal_revision").unwrap()
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .or_else(|_| reply.get_i32("count").map(i64::from))
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn batch_renewal_opens_with_exact_owners_and_commits_the_reported_expiry() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use std::sync::{Arc, Mutex};

    let store = fixture().await;
    let mut tokens = owners(&store).await;
    tokens.reverse();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = commands.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_bool("autocommit").ok() == Some(false) {
                let collection = event
                    .command
                    .get_str(&event.command_name)
                    .unwrap_or_default()
                    .to_owned();
                observed
                    .lock()
                    .unwrap()
                    .push((event.command_name, collection));
            }
        }
    }));
    let measured = MongoAgentOwnership::open(
        &Client::with_options(options).unwrap(),
        store.database.name(),
    )
    .await
    .unwrap();
    commands.lock().unwrap().clear();
    let before = store.server_now().await.unwrap();
    let RenewalBatch::Committed(receipts) = measured.renew_batch(&tokens).await.unwrap() else {
        panic!("every exact owner should renew")
    };
    let after = store.server_now().await.unwrap();
    assert_eq!(
        commands
            .lock()
            .unwrap()
            .iter()
            .map(|(name, coll)| (name.as_str(), coll.as_str()))
            .collect::<Vec<_>>(),
        [
            ("find", OWNERS),
            ("update", MEMBERS),
            ("update", OWNERS),
            ("commitTransaction", "")
        ]
    );
    let (_, stored) = snapshots(&store, &tokens).await;
    assert_eq!(receipts.len(), tokens.len());
    for ((receipt, row), token) in receipts.iter().zip(&stored).zip(&tokens) {
        assert_eq!(&receipt.token, token);
        assert_eq!(receipt, &super::super::owner_from(row).unwrap());
        let sampled = receipt.expires_at_ms - layer2_core::agent_ownership::DEFAULT_LEASE_MS as i64;
        assert!((before..=after).contains(&sampled));
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn batch_renewal_partial_match_preserves_original_records_and_exact_epochs() {
    let store = fixture().await;
    let tokens = owners(&store).await;
    let original = snapshots(&store, &tokens).await;
    let mut mixed_epochs = tokens.clone();
    mixed_epochs[1].epoch += 1;
    assert_eq!(
        store.renew_batch(&mixed_epochs).await,
        Ok(RenewalBatch::PartialMatchAborted)
    );
    assert_eq!(snapshots(&store, &tokens).await, original);

    // Independent ID and epoch sets would renew both of these records.
    store
        .owners
        .update_one(
            doc! {"_id": tokens[1].agent_id.as_str()},
            doc! {"$inc": {"epoch": 1_i64}},
        )
        .await
        .unwrap();
    let revised = snapshots(&store, &tokens).await;
    mixed_epochs[0].epoch += 1;
    mixed_epochs[1].epoch -= 1;
    assert_eq!(
        store.renew_batch(&mixed_epochs).await,
        Ok(RenewalBatch::PartialMatchAborted)
    );
    assert_eq!(snapshots(&store, &tokens).await, revised);

    assert!(matches!(
        store
            .renew_batch(&[tokens[0].clone(), tokens[0].clone()])
            .await,
        Err(OwnershipError::Invalid(_))
    ));
    let exact = [
        tokens[0].clone(),
        OwnershipToken {
            epoch: tokens[1].epoch + 1,
            ..tokens[1].clone()
        },
    ];
    let RenewalBatch::Committed(committed) = store.renew_batch(&exact).await.unwrap() else {
        panic!("current tokens must renew")
    };
    assert_eq!(
        committed
            .iter()
            .map(|lease| lease.token.clone())
            .collect::<Vec<_>>(),
        exact
    );
    let renewed = snapshots(&store, &exact).await;
    assert_eq!(revision(&renewed.0), revision(&revised.0) + 1);
    assert_eq!(renewed.0.get("owned_agents"), revised.0.get("owned_agents"));
    assert_eq!(store.check(&tokens[1]).await, Err(OwnershipError::Stale));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn partial_bulk_match_never_renews_successor_epoch() {
    let store = fixture().await;
    let tokens = owners(&store).await;
    let peer = "batch-peer-0";
    store.register(member(peer)).await.unwrap();
    let target = store
        .placement_target(&tokens[0].agent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .preferred_member(&target.sandbox_id, &store.membership().await.unwrap())
            .unwrap()
            .unwrap()
            .instance_id,
        peer
    );
    expire(&store, &tokens[0]).await;

    let app = format!("batch-takeover-{}", uuid::Uuid::new_v4().simple());
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    let faulted = MongoAgentOwnership::open(
        &Client::with_options(options).unwrap(),
        store.database.name(),
    )
    .await
    .unwrap();
    let admin = store.client.database("admin");
    // Pause the member write after the batch has opened its snapshot.
    let configured = admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": {"times": 1_i32}, "data": {
        "appName": app, "failCommands": ["update"], "blockConnection": true, "blockTimeMS": 900_i32,
    }}).await.unwrap();
    let count = failpoint_count(&configured);
    let batch = tokio::spawn({
        let tokens = tokens.clone();
        async move { faulted.renew_batch(&tokens).await }
    });
    admin
        .run_command(doc! {"waitForFailPoint": "failCommand", "timesEntered": count + 1, "maxTimeMS": 1500_i32})
        .await
        .unwrap();
    let takeover = store
        .acquire(&tokens[0].agent_id, peer)
        .await
        .unwrap()
        .unwrap();
    assert!(!batch.is_finished());
    assert_eq!(takeover.token.epoch, tokens[0].epoch + 1);
    let after_takeover = snapshots(&store, &tokens).await;
    assert_eq!(batch.await.unwrap(), Ok(RenewalBatch::PartialMatchAborted));
    assert_eq!(snapshots(&store, &tokens).await, after_takeover);
    let surviving = store.observe_renewal_batch(&tokens).await.unwrap();
    assert_eq!(surviving.len(), 1);
    assert_eq!(surviving[0].token, tokens[1]);

    let mut effect = store.client.start_session().await.unwrap();
    start_transaction(&mut effect).await.unwrap();
    assert_eq!(
        store.fence_transaction(&tokens[0], &mut effect).await,
        Err(SandboxStoreError::Conflict)
    );
    effect.abort_transaction().await.unwrap();
    start_transaction(&mut effect).await.unwrap();
    store
        .fence_transaction(&takeover.token, &mut effect)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut effect).await,
        CommitOutcome::Committed
    ));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn batch_renewal_refuses_member_drain_while_a_peer_keeps_its_fence() {
    let store = fixture().await;
    let tokens = owners(&store).await;
    store.register(member("batch-peer")).await.unwrap();
    let membership = store.membership().await.unwrap();
    let peer_id = AgentId("peer-agent".into());
    seed_agent(
        &store,
        &peer_id,
        &parent_assigned_to("batch-peer", &membership),
    )
    .await;
    let peer = store
        .acquire(&peer_id, "batch-peer")
        .await
        .unwrap()
        .unwrap();

    let mut draining = store.client.start_session().await.unwrap();
    start_transaction(&mut draining).await.unwrap();
    store
        .members
        .update_one(doc! {"_id": INSTANCE}, doc! {"$set": {"draining": true}})
        .session(&mut draining)
        .await
        .unwrap();
    let (result, committed) = tokio::join!(store.renew_batch(&tokens), async {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert!(store.renew(&peer.token).await.is_ok());
        commit_transaction(&mut draining).await
    });
    assert!(matches!(committed, CommitOutcome::Committed));
    assert_eq!(result, Err(OwnershipError::Stale));
    let mut effect = store.client.start_session().await.unwrap();
    start_transaction(&mut effect).await.unwrap();
    assert!(matches!(
        store.fence_transaction_typed(&tokens[0], &mut effect).await,
        Err(FenceError::Domain(SandboxStoreError::Conflict)),
    ));
    effect.abort_transaction().await.unwrap();
    assert!(store.check(&peer.token).await.is_ok());
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn batch_renewal_retries_known_abort_and_reads_back_lost_commit() {
    let store = fixture().await;
    let tokens = owners(&store).await;
    let initial = snapshots(&store, &tokens).await;
    let app = format!("batch-renewal-{}", uuid::Uuid::new_v4().simple());
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    let faulted = MongoAgentOwnership::open(
        &Client::with_options(options).unwrap(),
        store.database.name(),
    )
    .await
    .unwrap();
    let admin = store.client.database("admin");
    admin
        .run_command(
            doc! {"configureFailPoint": "failCommand", "mode": {"times": 1}, "data": {
                "appName": &app, "failCommands": ["update"], "errorCode": 112,
                "errorLabels": ["TransientTransactionError"],
            }},
        )
        .await
        .unwrap();
    let recovered = faulted.renew_batch(&tokens).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(matches!(recovered, Ok(RenewalBatch::Committed(_))));
    let renewed = snapshots(&store, &tokens).await;
    assert_eq!(revision(&renewed.0), revision(&initial.0) + 1);

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": {"times": 5}, "data": {
        "appName": app, "failCommands": ["commitTransaction"],
        "writeConcernError": {"code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "synthetic ambiguous batch commit"},
    }}).await.unwrap();
    let ambiguous = faulted.renew_batch(&tokens).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let RenewalBatch::Committed(confirmed) = ambiguous.unwrap() else {
        panic!("majority-visible batch should reconcile");
    };
    crate::store::test_visibility::majority_barrier(&store.client, store.database.name()).await;
    let observed = snapshots(&store, &tokens).await;
    assert_eq!(revision(&observed.0), revision(&renewed.0) + 1);
    for (lease, (current, original)) in confirmed.iter().zip(observed.1.iter().zip(&renewed.1)) {
        assert_eq!(&owner_from(current).unwrap(), lease);
        assert!(lease.expires_at_ms > owner_from(original).unwrap().expires_at_ms);
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn ambiguous_commit_never_extends_unconfirmed_deadline() {
    use super::super::mongo_renewal_faults::{Fault, RoutedStore};
    use layer2_core::agent_ownership::{MaintenancePolicy, OwnershipCoordinator};
    use std::sync::{atomic::Ordering, Arc};

    let store = Arc::new(fixture().await);
    let agent = AgentId("withheld-batch-agent".into());
    seed_agent(&store, &agent, &SandboxId("withheld-batch-parent".into())).await;
    let routed = RoutedStore::new(store.clone(), agent.clone()).await;
    let coordinator = OwnershipCoordinator::prepare_with_policy_options(
        routed.clone(),
        member(INSTANCE),
        false,
        MaintenancePolicy::Legacy,
        true,
    );
    coordinator.activate().await.unwrap();
    let owner = coordinator.acquire(&agent).await.unwrap().unwrap();
    let before = store.owner(&agent).await.unwrap().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    routed.arm(Fault::WithheldReply).await;
    coordinator.maintain().await.unwrap();
    let after = store.owner(&agent).await.unwrap().unwrap();
    assert_eq!(after.token, owner.token);
    assert!(after.expires_at_ms > before.expires_at_ms);
    assert!(owner.receiver_cancelled());
    assert!(!owner.is_current());
    assert!(coordinator.is_ready());
    assert_eq!(routed.calls.load(Ordering::SeqCst), 1);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn batch_renewal_cancellation_releases_the_member_fence_without_writes() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use std::{sync::Arc, time::Duration};

    let store = fixture().await;
    let tokens = owners(&store).await;
    let original = snapshots(&store, &tokens).await;
    let app = format!("batch-cancellation-{}", uuid::Uuid::new_v4().simple());
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let owner_write = Arc::new(tokio::sync::Notify::new());
    let observed = owner_write.clone();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("update").ok() == Some(OWNERS) {
                observed.notify_one();
            }
        }
    }));
    let faulted = MongoAgentOwnership::open(
        &Client::with_options(options).unwrap(),
        store.database.name(),
    )
    .await
    .unwrap();
    let admin = store.client.database("admin");
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": {"skip": 1}, "data": {
        "appName": app, "failCommands": ["update"], "blockConnection": true, "blockTimeMS": 350,
    }}).await.unwrap();
    let attempt = tokio::spawn({
        let tokens = tokens.clone();
        async move { faulted.renew_batch(&tokens).await }
    });
    tokio::time::timeout(Duration::from_secs(1), owner_write.notified())
        .await
        .unwrap();
    attempt.abort();
    assert!(matches!(attempt.await, Err(error) if error.is_cancelled()));
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(snapshots(&store, &tokens).await, original);
    // A fresh transaction acquires the shared member write fence despite the
    // cancelled owner write. The cancelled batch did not commit its revisions.
    assert!(matches!(
        store.renew_batch(&tokens).await,
        Ok(RenewalBatch::Committed(_))
    ));
    let after = snapshots(&store, &tokens).await;
    assert_eq!(revision(&after.0), revision(&original.0) + 1);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn batch_commit_timeout_fences_all_owners_and_reacquires_each_exact_epoch() {
    use layer2_core::agent_ownership::{MaintenancePolicy, OwnershipCoordinator, Settlement};
    use std::sync::Arc;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let database = format!("cma_batch_timeout_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(database.clone());
    options.default_database = Some(database.clone());
    let client = Client::with_options(options).unwrap();
    let mut store = MongoAgentOwnership::open(&client, &database).await.unwrap();
    store.admission = Some(Arc::new(admission::MemberAdmission::new(INSTANCE.into())));
    let store = Arc::new(store);
    let coordinator = OwnershipCoordinator::prepare_with_policy_options(
        store.clone(),
        member(INSTANCE),
        false,
        MaintenancePolicy::ContainFailures,
        true,
    );
    coordinator.activate().await.unwrap();
    let mut originals = Vec::new();
    for index in 0..7 {
        let agent = AgentId(format!("batch-timeout-{index}"));
        seed_fixture_agent(&store, &agent).await;
        originals.push(coordinator.acquire(&agent).await.unwrap().unwrap());
    }
    let admin = client.database("admin");
    // Recovery must confirm every owner with a fenced write, even for fresh leases.
    let heartbeat_fault = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"appName": &database, "failCommands": ["findAndModify"], "errorCode": 50},
        })
        .await
        .unwrap();
    let layer2_core::agent_ownership::MaintenanceStep::RetryAt(retry_at) =
        coordinator.maintain_step().await.unwrap()
    else {
        panic!("the failed membership heartbeat must enter bounded retry");
    };
    let armed = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"appName": &database, "failCommands": ["commitTransaction"],
                     "blockConnection": true, "blockTimeMS": 2500},
        })
        .await
        .unwrap();
    assert_eq!(
        failpoint_count(&armed),
        failpoint_count(&heartbeat_fault) + 1
    );
    tokio::time::sleep_until(retry_at).await;
    let maintenance = coordinator.maintain_step().await;
    let disarmed = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(failpoint_count(&disarmed), failpoint_count(&armed) + 1);
    assert!(matches!(
        maintenance.unwrap(),
        layer2_core::agent_ownership::MaintenanceStep::Confirmed { .. }
    ));
    assert!(coordinator.is_ready());
    assert!(originals
        .iter()
        .all(|old| old.receiver_cancelled() && !old.is_current()));

    // Settle the old slot before requesting fresh custody for the same Agent.
    for old in &originals {
        assert_eq!(
            coordinator.retirement_background(old).await.unwrap(),
            Some(Settlement::Released)
        );
    }
    coordinator.maintain().await.unwrap();
    for old in &originals {
        let next = coordinator
            .acquire(&old.token.agent_id)
            .await
            .unwrap()
            .unwrap();
        assert!(next.is_current());
        assert_eq!(next.token.agent_id, old.token.agent_id);
        assert_eq!(next.token.instance_id, old.token.instance_id);
        assert_eq!(next.token.epoch, old.token.epoch + 1);
        assert_eq!(store.renew(&old.token).await, Err(OwnershipError::Stale));
        store.check(&next.token).await.unwrap();
        assert!(!old.is_current());
    }
    store.database.drop().await.unwrap();
}

type Commands = std::sync::Arc<std::sync::Mutex<Vec<(String, String, bool)>>>;

async fn monitored_fixture() -> (MongoAgentOwnership, Commands) {
    use mongodb::event::{command::CommandEvent, EventHandler};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo replica set");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let commands = Commands::default();
    let observed = commands.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            let collection = event.command.get_str(&event.command_name).unwrap_or("");
            let multi = event
                .command
                .get_array("updates")
                .ok()
                .and_then(|updates| {
                    let [update] = updates.as_slice() else {
                        return None;
                    };
                    update.as_document()?.get_bool("multi").ok()
                })
                .unwrap_or(false);
            observed
                .lock()
                .unwrap()
                .push((event.command_name, collection.into(), multi));
        }
    }));
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_owner_count_{}", uuid::Uuid::new_v4().simple());
    (
        MongoAgentOwnership::open(&client, &name).await.unwrap(),
        commands,
    )
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn captured_effects_share_one_member_fence_and_match_every_exact_owner() {
    let (store, commands) = monitored_fixture().await;
    let tokens = owners(&store).await;
    let mut expected = snapshots(&store, &tokens).await;
    for row in std::iter::once(&mut expected.0).chain(&mut expected.1) {
        row.insert(
            "effect_revision",
            row.get_i64("effect_revision").unwrap_or(0) + 1,
        );
    }
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    commands.lock().unwrap().clear();
    let mut reversed = tokens.to_vec();
    reversed.reverse();
    assert!(
        super::super::effects::fence_captured_tokens(&store, reversed, &mut session)
            .await
            .is_ok()
    );
    let trace = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(
        trace,
        [
            ("find".into(), MEMBERS.into(), false),
            ("update".into(), MEMBERS.into(), false),
            ("update".into(), OWNERS.into(), true),
        ]
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(snapshots(&store, &tokens).await, expected);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn partial_capture_and_later_drain_rollback_the_entire_effect() {
    use super::super::effects::{fence_captured_tokens, CapturedFenceError};
    let store = fixture().await;
    let tokens = owners(&store).await;
    let mut session = store.client.start_session().await.unwrap();
    for scenario in ["stale", "duplicate", "drain"] {
        let mut captured = tokens.to_vec();
        match scenario {
            "stale" => captured[1].epoch += 1,
            "duplicate" => captured[1] = tokens[0].clone(),
            _ => {
                store.heartbeat(INSTANCE, true).await.unwrap();
            }
        }
        let before = snapshots(&store, &tokens).await;
        start_transaction(&mut session).await.unwrap();
        let result = fence_captured_tokens(&store, captured, &mut session).await;
        assert!(
            matches!(
                result,
                Err(CapturedFenceError::Fence(FenceError::Domain(
                    SandboxStoreError::Conflict
                )))
            ),
            "{scenario}"
        );
        session.abort_transaction().await.unwrap();
        assert_eq!(snapshots(&store, &tokens).await, before, "{scenario}");
    }
    store.database.drop().await.unwrap();
}

fn assert_owner_commands(commands: &Commands, size: usize, policy: &str, writes: bool) {
    let trace = std::mem::take(&mut *commands.lock().unwrap());
    let owner_commands: Vec<_> = trace
        .iter()
        .filter(|(_, collection, _)| collection == OWNERS)
        .map(|(command, _, multi)| (command.as_str(), *multi))
        .collect();
    eprintln!("policy={policy} owner_count={size} owner_commands={owner_commands:?}");
    let expected: &[(&str, bool)] = match (size, writes) {
        (0, _) => &[],
        (_, true) => &[("find", false), ("update", true)],
        (_, false) => &[("find", false)],
    };
    assert_eq!(owner_commands, expected, "{trace:?}");
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn one_owner_update_many_for_1_8_9_and_full_capacity() {
    let (store, commands) = monitored_fixture().await;
    let full = member(INSTANCE).max_owned_agents as usize;
    store.register(member(INSTANCE)).await.unwrap();
    let mut tokens = Vec::new();
    let tick =
        std::time::Duration::from_millis(layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS);
    let mut last_heartbeat = tokio::time::Instant::now();
    for size in [1, 8, 9, full] {
        for index in tokens.len()..size {
            if last_heartbeat.elapsed() >= tick {
                store.heartbeat(INSTANCE, false).await.unwrap();
                assert!(
                    matches!(store.renew_batch(&tokens).await.unwrap(), RenewalBatch::Committed(ref renewed) if renewed.len() == tokens.len())
                );
                last_heartbeat = tokio::time::Instant::now();
            }
            let id = AgentId(format!("batch-count-{index}"));
            seed_agent(&store, &id, &SandboxId("batch-count-parent".into())).await;
            tokens.push(store.acquire(&id, INSTANCE).await.unwrap().unwrap().token);
        }
        commands.lock().unwrap().clear();
        let RenewalBatch::Committed(leases) = store.renew_batch(&tokens).await.unwrap() else {
            panic!("all exact tokens should match");
        };
        assert_owner_commands(&commands, size, "store", true);
        assert_eq!(leases.len(), size);
        let now_ms = store.server_now().await.unwrap();
        for (lease, token) in leases.iter().zip(&tokens) {
            assert_eq!(&lease.token, token);
            assert!(lease.expires_at_ms > now_ms);
        }
    }
    let extra = AgentId("batch-count-overflow".into());
    seed_agent(&store, &extra, &SandboxId("batch-count-parent".into())).await;
    store.heartbeat(INSTANCE, false).await.unwrap();
    assert!(store.acquire(&extra, INSTANCE).await.unwrap().is_none());
    let membership = store.membership().await.unwrap();
    assert_eq!(membership.members[0].owned_agents as usize, full);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn fully_matched_startup_renewals_share_the_clock_read_and_majority_commit() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::{deserialize_from_document, serialize_to_document};

    let (store, commands) = monitored_fixture().await;
    store.register(member(INSTANCE)).await.unwrap();
    let agents = store.database.collection::<Document>("agents");
    let before = store.server_now().await.unwrap();
    let mut claims = Vec::new();
    for id in ["first", "second"] {
        let lease = ActiveOpLease::successor(
            None,
            format!("start-{id}"),
            MajorOpKind::StartAgent,
            INSTANCE.into(),
            before - 1000,
        )
        .unwrap();
        agents
            .insert_one(doc! {
                "_id": id, "status": "starting", "op_lease": serialize_to_document(&lease).unwrap(),
            })
            .await
            .unwrap();
        claims.push(LifecycleLeaseClaim {
            resource: LifecycleResource::Agent,
            resource_id: id.into(),
            status: "starting".into(),
            lease,
        });
    }
    commands.lock().unwrap().clear();
    let renewed = store
        .renew_lifecycle_leases(INSTANCE, &claims)
        .await
        .unwrap();
    let trace = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(
        trace,
        [
            ("find".into(), MEMBERS.into(), false),
            ("update".into(), MEMBERS.into(), false),
            ("update".into(), "agents".into(), true),
            ("commitTransaction".into(), "".into(), false),
        ]
    );
    assert_eq!(renewed.len(), claims.len());
    for (mut claim, confirmed) in claims.into_iter().zip(renewed) {
        let row = agents
            .find_one(doc! {"_id": &claim.resource_id})
            .await
            .unwrap()
            .unwrap();
        let durable: ActiveOpLease =
            deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap();
        assert!(durable.lease_until_ms > claim.lease.lease_until_ms);
        claim.lease.lease_until_ms = durable.lease_until_ms;
        assert_eq!(durable, claim.lease);
        assert_eq!(claim, confirmed);
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn numbered_lifecycle_renewal_reads_each_collection_after_its_commit_time() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::{
        bson::{serialize_to_document, Timestamp},
        event::{command::CommandEvent, EventHandler},
    };
    use std::sync::{Arc, Mutex};

    let name = format!("cma_lifecycle_renewal_readback_{}", uuid::Uuid::new_v4().simple());
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(name.clone());
    let commit_times = Arc::new(Mutex::new(Vec::<Timestamp>::new()));
    let reads = Arc::new(Mutex::new(Vec::<(String, Document, Document)>::new()));
    let (commits, readbacks) = (commit_times.clone(), reads.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Succeeded(event)
            if event.command_name == "commitTransaction"
                && event.reply.contains_key("writeConcernError") =>
        {
            commits.lock().unwrap().push(event.reply.get_timestamp("operationTime").unwrap());
        }
        CommandEvent::Started(event) if event.command_name == "find" => {
            let name = event.command.get_str("find").unwrap();
            if matches!(name, "agents" | "workspaces") {
                let concern = event.command.get_document("readConcern").cloned().unwrap_or_default();
                let session = event.command.get_document("lsid").unwrap().clone();
                readbacks.lock().unwrap().push((name.to_owned(), concern, session));
            }
        }
        _ => {}
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoAgentOwnership::open(&client, &name).await.unwrap();
    store.register(member(INSTANCE)).await.unwrap();

    let now = store.server_now().await.unwrap();
    let mut claims = Vec::new();
    for (resource, id, status, kind) in [
        (LifecycleResource::Agent, "agent-fixture", "starting", MajorOpKind::StartAgent),
        (LifecycleResource::Workspace, "workspace-fixture", "preparing", MajorOpKind::CreateWorkspace),
    ] {
        let lease = ActiveOpLease::successor(None, id.into(), kind, INSTANCE.into(), now - 1000)
            .unwrap();
        store
            .database
            .collection::<Document>(lifecycle_coll(resource))
            .insert_one(doc! {
                "_id": id, "status": status, "op_lease": serialize_to_document(&lease).unwrap(),
            })
            .await
            .unwrap();
        claims.push(LifecycleLeaseClaim { resource, resource_id: id.into(), status: status.into(), lease });
    }
    reads.lock().unwrap().clear();

    let admin = client.database("admin");
    admin.run_command(doc! {
        "configureFailPoint": "failCommand", "mode": {"times": 5_i32}, "data": {
            "appName": &name, "failCommands": ["commitTransaction"],
            "writeConcernError": {
                "code": 50_i32, "codeName": "MaxTimeMSExpired",
                "errmsg": "injected ambiguous numbered lifecycle renewal",
            },
        },
    }).await.unwrap();
    let renewed = store.renew_lifecycle_leases(INSTANCE, &claims).await;
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"}).await.unwrap();

    let commits = std::mem::take(&mut *commit_times.lock().unwrap());
    assert!(!commits.is_empty());
    let commit_time = commits.into_iter().max().unwrap();
    let mut readbacks = std::mem::take(&mut *reads.lock().unwrap());
    readbacks.sort_by(|left, right| left.0.cmp(&right.0));
    let [agent, workspace] = readbacks.as_slice() else {
        panic!("expected one exact readback per collection, got {readbacks:?}");
    };
    assert_eq!((agent.0.as_str(), workspace.0.as_str()), ("agents", "workspaces"));
    assert_eq!(agent.2, workspace.2);
    for (_, concern, _) in &readbacks {
        assert_eq!(concern.get_str("level").unwrap(), "majority");
        assert!(concern.get_timestamp("afterClusterTime").unwrap() >= commit_time);
    }
    let renewed = renewed.unwrap();
    assert_eq!(renewed.len(), claims.len());
    for original in &claims {
        let after = renewed.iter().find(|claim| claim.resource == original.resource).unwrap();
        assert!(after.lease.lease_until_ms > original.lease.lease_until_ms);
        let mut expected = original.clone();
        expected.lease.lease_until_ms = after.lease.lease_until_ms;
        assert_eq!(after, &expected);
        let row = store.database.collection::<Document>(lifecycle_coll(after.resource))
            .find_one(doc! {"_id": &after.resource_id})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await.unwrap().unwrap();
        assert_eq!(row.get_document("op_lease").unwrap(), &serialize_to_document(&after.lease).unwrap());
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn lifecycle_bulk_renewal_refreshes_only_exact_live_claims() {
    for (resource, active, terminal) in [
        (LifecycleResource::Agent, "stopping", "deleted"),
        (
            LifecycleResource::Outbox,
            layer2_core::OutboxStatus::Pending.as_str(),
            layer2_core::OutboxStatus::Settled.as_str(),
        ),
    ] {
        assert_lifecycle_bulk_renewal(resource, active, terminal).await;
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn near_deadline_takeover_does_not_block_peer_lifecycle_renewal() {
    use layer2_core::agent_ownership::OwnershipCoordinator;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::{deserialize_from_document, serialize_to_document};
    use std::sync::Arc;

    let store = Arc::new(fixture().await);
    let coordinator = OwnershipCoordinator::register(store.clone(), member(INSTANCE))
        .await
        .unwrap();
    let now = store.server_now().await.unwrap();
    let takeover = ActiveOpLease::successor(
        None,
        "takeover".into(),
        MajorOpKind::StopAgent,
        "previous-member".into(),
        now - 41_500,
    )
    .unwrap()
    .take_over(INSTANCE.into(), now - 250)
    .unwrap();
    assert!(takeover.lease_until_ms > takeover.deadline_at_ms);
    let peer = ActiveOpLease::successor(
        None,
        "peer-operation".into(),
        MajorOpKind::StopAgent,
        INSTANCE.into(),
        now - 1_000,
    )
    .unwrap();
    let collection = store
        .database
        .collection::<Document>(lifecycle_coll(LifecycleResource::Agent));
    let mut registrations = Vec::new();
    for (id, lease) in [("takeover-agent", &takeover), ("peer-agent", &peer)] {
        collection
            .insert_one(doc! {
                "_id": id,
                "status": "stopping",
                "op_lease": serialize_to_document(lease).unwrap(),
            })
            .await
            .unwrap();
        registrations.push(
            coordinator
                .track_lifecycle_lease(LifecycleLeaseClaim {
                    resource: LifecycleResource::Agent,
                    resource_id: id.into(),
                    status: "stopping".into(),
                    lease: lease.clone(),
                })
                .unwrap(),
        );
    }

    coordinator.renew_tracked_lifecycle_leases().await.unwrap();
    for (id, registration) in ["takeover-agent", "peer-agent"]
        .into_iter()
        .zip(&registrations)
    {
        let durable = collection
            .find_one(doc! {"_id": id})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .unwrap()
            .unwrap();
        let updated: ActiveOpLease =
            deserialize_from_document(durable.get_document("op_lease").unwrap().clone()).unwrap();
        let confirmed = registration.subscribe().borrow().clone().unwrap();
        assert_eq!(confirmed.lease, updated);
        if id == "takeover-agent" {
            assert!(updated.lease_until_ms >= takeover.lease_until_ms);
            assert!(
                updated.lease_until_ms
                    < takeover.deadline_at_ms
                        + i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap()
            );
            let mut expected = takeover.clone();
            expected.lease_until_ms = updated.lease_until_ms;
            assert_eq!(updated, expected);
        } else {
            assert!(updated.lease_until_ms > peer.lease_until_ms);
            assert!(updated.lease_until_ms <= peer.deadline_at_ms);
            let mut expected = peer.clone();
            expected.lease_until_ms = updated.lease_until_ms;
            assert_eq!(updated, expected);
        }
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn rollback_bulk_renewal_uses_live_custody_after_execution_deadline() {
    use layer2_core::agent_ownership::OwnershipCoordinator;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use mongodb::bson::{deserialize_from_document, serialize_to_document};
    use std::sync::Arc;

    let (store, commands) = monitored_fixture().await;
    let store = Arc::new(store);
    let coordinator = OwnershipCoordinator::register(store.clone(), member(INSTANCE))
        .await
        .unwrap();
    let agents = store.database.collection::<Document>("agents");
    let now = store.server_now().await.unwrap();
    let mut registrations = Vec::new();
    for (id, phase, takeover_at) in [
        ("rollback", OpExecPhase::FencingRollback, now - 1_000),
        ("executing", OpExecPhase::Executing, now - 1_000),
        ("expired", OpExecPhase::FencingRollback, now - 5_001),
    ] {
        let mut lease = ActiveOpLease::successor(
            None,
            format!("turn-{id}"),
            MajorOpKind::Turn,
            "former-member".into(),
            now - 6_000,
        )
        .unwrap()
        .take_over(INSTANCE.into(), takeover_at)
        .unwrap();
        lease.phase = phase;
        assert!(lease.deadline_at_ms < now);
        agents
            .insert_one(doc! {
                "_id": id,
                "status": "stopping",
                "op_lease": serialize_to_document(&lease).unwrap(),
            })
            .await
            .unwrap();
        let watch = coordinator
            .track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Agent,
                resource_id: id.into(),
                status: "stopping".into(),
                lease: lease.clone(),
            })
            .unwrap();
        registrations.push((id, lease, watch));
    }

    commands.lock().unwrap().clear();
    coordinator.renew_tracked_lifecycle_leases().await.unwrap();
    assert_eq!(
        commands
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, collection, multi)| name == "update"
                && collection == "agents"
                && *multi)
            .count(),
        1
    );
    for (id, mut before, registration) in registrations {
        let row = agents.find_one(doc! {"_id": id}).await.unwrap().unwrap();
        let after: ActiveOpLease =
            deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap();
        let confirmed = registration.subscribe().borrow().clone();
        if id == "rollback" {
            assert!(after.lease_until_ms > before.lease_until_ms);
            before.lease_until_ms = after.lease_until_ms;
            assert_eq!(confirmed.unwrap().lease, after);
        } else {
            assert!(confirmed.is_none());
        }
        assert_eq!(after, before);
    }
    store.database.drop().await.unwrap();
}

async fn assert_lifecycle_bulk_renewal(resource: LifecycleResource, active: &str, terminal: &str) {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::{serialize_to_document, Bson};

    let (store, commands) = monitored_fixture().await;
    store.register(member(INSTANCE)).await.unwrap();
    let collection_name = lifecycle_coll(resource);
    let collection = store.database.collection::<Document>(collection_name);
    let now = store.server_now().await.unwrap();
    let ids = ["incumbent", "successor", "malformed", "terminal", "expired"];
    let mut claims = Vec::new();
    let mut original = Vec::new();
    for id in ids {
        let admitted_at = if id == "expired" {
            now - 6_000
        } else {
            now - 1_000
        };
        let lease = ActiveOpLease::successor(
            None,
            format!("stop-{id}"),
            MajorOpKind::StopAgent,
            INSTANCE.into(),
            admitted_at,
        )
        .unwrap();
        let mut encoded = serialize_to_document(&lease).unwrap();
        let status = match id {
            "successor" => {
                encoded =
                    serialize_to_document(&lease.take_over("peer".into(), now).unwrap()).unwrap();
                active
            }
            "malformed" => {
                encoded.insert("op_fence", Bson::Double(lease.op_fence as f64));
                active
            }
            "terminal" => terminal,
            _ => active,
        };
        let row = doc! {"_id": id, "op_lease": encoded, "status": status};
        original.push(row.clone());
        collection.insert_one(row).await.unwrap();
        claims.push(LifecycleLeaseClaim {
            resource,
            resource_id: id.into(),
            status: status.into(),
            lease,
        });
    }

    commands.lock().unwrap().clear();
    let renewed = store
        .renew_lifecycle_leases(INSTANCE, &claims)
        .await
        .unwrap();
    let [renewed] = renewed.as_slice() else {
        panic!("expected exactly one renewed lease, got {renewed:?}");
    };
    let mut expected = claims[0].clone();
    assert!(renewed.lease.lease_until_ms > expected.lease.lease_until_ms);
    expected.lease.lease_until_ms = renewed.lease.lease_until_ms;
    assert_eq!(renewed, &expected);
    let trace = std::mem::take(&mut *commands.lock().unwrap());
    eprintln!("lifecycle_collections={collection_name} mongo_commands={trace:?}");
    assert!(
        trace
            .iter()
            .any(|(name, collection, _)| { name == "find" && collection == collection_name }),
        "partial renewal must identify the exact matching leases"
    );
    assert_eq!(
        trace
            .iter()
            .filter(|(name, collection, multi)| {
                name == "update" && collection == collection_name && *multi
            })
            .count(),
        1
    );
    for (id, original) in ids.into_iter().zip(original).skip(1) {
        assert_eq!(
            collection.find_one(doc! {"_id": id}).await.unwrap(),
            Some(original)
        );
    }
    commands.lock().unwrap().clear();
    let next = store
        .renew_lifecycle_leases(INSTANCE, std::slice::from_ref(renewed))
        .await
        .unwrap();
    let trace = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(next.len(), 1);
    assert!(next[0].lease.renews(&renewed.lease));
    assert!(
        !trace
            .iter()
            .any(|(name, collection, _)| { name == "find" && collection == collection_name }),
        "a majority commit for every exact lease is sufficient: {trace:?}"
    );
    let persisted = collection
        .find_one(doc! {"_id": &renewed.resource_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        persisted.get_document("op_lease").unwrap(),
        &serialize_to_document(&next[0].lease).unwrap()
    );
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn containment_and_default_both_use_bulk_renewal() {
    use crate::config::{AgentManagerReplicas, FeatureFlags};
    use layer2_core::agent_ownership::{MaintenanceStep, HEARTBEAT_INTERVAL_MS};
    use std::{sync::Arc, time::Duration};
    let tick = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    for contained in [false, true] {
        let (store, commands) = monitored_fixture().await;
        let peer = "batch-policy-peer";
        let future_membership = Membership {
            now_ms: 0,
            members: [INSTANCE, peer]
                .into_iter()
                .map(|id| Member {
                    expires_at_ms: 1,
                    ..member(id)
                })
                .collect(),
        };
        let parent = parent_assigned_to(peer, &future_membership);
        let settings = AgentManagerReplicas {
            relay_address: "http://fixture.invalid:8080".into(),
            max_owned_agents: 16,
            skip_ineligible_reconciliation: false,
            defer_foreign_reconciliation: false,
        };
        let mut features = FeatureFlags::from_lookup(&mut |_| Ok(None)).unwrap();
        features.am_failure_containment_enabled = contained;
        let sandbox = crate::store::MongoSandboxStore::open(&store.client, store.database.name())
            .await
            .unwrap()
            .enable_agent_ownership(INSTANCE.into())
            .await
            .unwrap();
        let manager = crate::agent_manager::AgentManager::register_configured(
            Arc::new(sandbox),
            Arc::new(Default::default()),
            &settings,
            &features,
        )
        .await
        .unwrap();
        let coordinator = &manager.coordinator;
        coordinator.activate().await.unwrap();
        let label = if contained { "contained" } else { "default" };
        let mut acquired = 0;
        for size in [0, 1, 8, 9, settings.max_owned_agents as usize] {
            if contained && size > 0 {
                tokio::time::sleep(tick).await;
            }
            for index in acquired..size {
                let id = AgentId(format!("batch-policy-{index}"));
                seed_agent(&store, &id, &parent).await;
                assert!(coordinator.acquire(&id).await.unwrap().is_some());
            }
            acquired = size;
            commands.lock().unwrap().clear();
            let MaintenanceStep::Confirmed { mut next_at, .. } =
                coordinator.maintain_step().await.unwrap()
            else {
                panic!("expected a confirmed {label} heartbeat for {size} owners");
            };
            assert_owner_commands(&commands, size, label, !contained);
            if contained && size > 0 {
                let owners = coordinator.owned().await;
                assert_eq!(owners.len(), size);
                let deadlines: Vec<_> = owners
                    .iter()
                    .map(|o| o.established_deadline().unwrap())
                    .collect();
                let due =
                    *deadlines.iter().min().unwrap() - Duration::from_millis(DEFAULT_LEASE_MS / 2);
                loop {
                    // Leave a full heartbeat interval between an observation and the
                    // due boundary, so Mongo command latency cannot race the assertion.
                    let due_now = next_at + tick >= due;
                    tokio::time::sleep_until(if due_now { next_at.max(due) } else { next_at })
                        .await;
                    let MaintenanceStep::Confirmed { next_at: next, .. } =
                        coordinator.maintain_step().await.unwrap()
                    else {
                        panic!("unconfirmed scheduled heartbeat for {size} owners");
                    };
                    assert_owner_commands(&commands, size, label, due_now);
                    if due_now {
                        assert!(owners
                            .iter()
                            .zip(&deadlines)
                            .all(|(owner, old)| owner.established_deadline().unwrap() > *old));
                        break;
                    }
                    assert!(owners
                        .iter()
                        .zip(&deadlines)
                        .all(|(owner, old)| owner.established_deadline() == Some(*old)));
                    next_at = next;
                }
            }
        }
        store.register(member(peer)).await.unwrap();
        if contained {
            tokio::time::sleep(tick).await;
        }
        let hints = coordinator.maintain().await.unwrap();
        assert_eq!(hints.len(), 4);
        let membership = store.membership().await.unwrap();
        // At least one handoff depends on the stored parent rather than the Agent ID.
        assert!(hints.iter().any(|authority| {
            let unrelated_parent = SandboxId(authority.token.agent_id.as_str().into());
            preferred_member(&unrelated_parent, &membership)
                .unwrap()
                .is_some_and(|preferred| preferred.instance_id == INSTANCE)
        }));
        for authority in &hints {
            assert!(authority.is_current());
            let target = authority
                .placement_target()
                .expect("handoff uses persisted lineage");
            assert_eq!(target.sandbox_id, parent);
            assert_eq!(target.agent_id, authority.token.agent_id);
            let preferred = preferred_member(&target.sandbox_id, &membership)
                .unwrap()
                .unwrap();
            assert_eq!(preferred.instance_id, peer);
        }
        if contained {
            // Transfer a live row to its preferred peer without notifying the old coordinator.
            let old = &hints[0];
            let id = &old.token.agent_id;
            store.release(&old.token).await.unwrap();
            let successor = store.acquire(id, peer).await.unwrap().unwrap();
            assert_eq!(successor.token.epoch, old.token.epoch + 1);
            assert_eq!(successor.token.instance_id, peer);
            tokio::time::sleep(tick).await;
            commands.lock().unwrap().clear();
            coordinator.maintain().await.unwrap();
            assert_owner_commands(&commands, acquired, "fresh after transfer", false);
            assert!(old.receiver_cancelled() && !old.is_current());
            let current = coordinator
                .owned()
                .await
                .into_iter()
                .filter(|owner| owner.is_current())
                .count();
            assert_eq!(current, acquired - 1);
            assert_eq!(store.renew(&old.token).await, Err(OwnershipError::Stale));
            assert_eq!(store.owner(id).await.unwrap(), Some(successor));
        }
        store.database.drop().await.unwrap();
    }
}

#[test]
fn lifecycle_batch_preserves_incumbent_fence_and_absolute_deadline() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let mut lease = ActiveOpLease::successor(
        None,
        "admission".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        0,
    )
    .unwrap();
    lease.deadline_at_ms = 5_300;
    let claim = LifecycleLeaseClaim {
        resource: LifecycleResource::Agent,
        resource_id: "agent".into(),
        status: "stopping".into(),
        lease,
    };
    let claims = [claim.clone()];
    let groups = lifecycle_renewal_sets("member", &claims, 2_000).unwrap();
    let renewed = &groups[&LifecycleResource::Agent][0].1.lease;
    let key = |lease: &ActiveOpLease| lease.effect_keys("agent").supervisor_operation_key("close");
    let mut expected = claim.lease.clone();
    expected.lease_until_ms = 7_000;
    assert_eq!(renewed, &expected);
    assert_eq!(key(renewed), key(&claim.lease));
    assert!(lifecycle_renewal_sets("other", &claims, 2_000).is_err());
    assert!(lifecycle_renewal_sets("member", &claims, 5_000)
        .unwrap()
        .is_empty());
    let past_deadline = [LifecycleLeaseClaim {
        lease: renewed.clone(),
        ..claim
    }];
    assert!(lifecycle_renewal_sets("member", &past_deadline, 5_300)
        .unwrap()
        .is_empty());
}

fn batch_confirmed_count(scrape: &str) -> u64 {
    let mut values = scrape.lines().filter_map(|line| {
        if line.starts_with('#') {
            return None;
        }
        line.strip_prefix("cma_agent_ownership_batch_confirmed_total")
            .map(|rest| {
                rest.strip_prefix(' ')
                    .unwrap_or_else(|| {
                        panic!("unexpected labels on batch confirmed metric: {line}")
                    })
                    .parse::<u64>()
                    .unwrap()
            })
    });
    let count = values.next().unwrap_or(0);
    assert!(
        values.next().is_none(),
        "duplicate metric series:\n{scrape}"
    );
    count
}

async fn measured_batch<F: std::future::Future>(future: F) -> (F::Output, String) {
    use std::future::poll_fn;

    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    tokio::pin!(future);
    let output =
        poll_fn(|cx| metrics::with_local_recorder(&recorder, || future.as_mut().poll(cx))).await;
    (output, handle.render())
}

#[derive(Clone, Copy)]
enum SyntheticCommit {
    Committed,
    Retry,
    UnknownConfirmed,
    UnknownUnconfirmed,
    UnknownReadbackError,
    UnknownStalled,
    Failed,
    PartialAbort,
}

async fn run_synthetic_batch(
    steps: &[SyntheticCommit],
    deadline: std::time::Duration,
) -> (Result<RenewalBatch, OwnershipError>, String) {
    use super::super::renewal_batch::{finalize_batch_renewal, resolve_batch_commit, BatchCommit};
    use super::super::renewal_diagnostics::RenewalDiagnostic;

    let tokens = [
        OwnershipToken {
            agent_id: AgentId("batch-metric-a".into()),
            instance_id: INSTANCE.into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        OwnershipToken {
            agent_id: AgentId("batch-metric-b".into()),
            instance_id: INSTANCE.into(),
            epoch: 2,
            protocol: PROTOCOL_VERSION,
        },
    ];
    let leases: Vec<OwnershipLease> = tokens
        .iter()
        .cloned()
        .map(|token| OwnershipLease {
            token,
            expires_at_ms: 10_000,
        })
        .collect();
    measured_batch(async {
        let mut diagnostic = RenewalDiagnostic::for_batch(&tokens);
        let result = tokio::time::timeout(deadline, async {
            for &step in steps {
                diagnostic.start_attempt();
                let outcome = match step {
                    SyntheticCommit::PartialAbort => return Ok(RenewalBatch::PartialMatchAborted),
                    SyntheticCommit::Committed => CommitOutcome::Committed,
                    SyntheticCommit::Retry => {
                        CommitOutcome::Retry(mongodb::error::Error::custom("synthetic conflict"))
                    }
                    SyntheticCommit::UnknownConfirmed
                    | SyntheticCommit::UnknownUnconfirmed
                    | SyntheticCommit::UnknownReadbackError
                    | SyntheticCommit::UnknownStalled => {
                        CommitOutcome::Unknown(mongodb::error::Error::custom("synthetic unknown"))
                    }
                    SyntheticCommit::Failed => {
                        CommitOutcome::Failed(mongodb::error::Error::custom("synthetic failed"))
                    }
                };
                diagnostic.phase("commit");
                let decision = resolve_batch_commit(outcome, &mut diagnostic, move || async move {
                    match step {
                        SyntheticCommit::UnknownConfirmed => Ok(true),
                        SyntheticCommit::UnknownUnconfirmed => Ok(false),
                        SyntheticCommit::UnknownReadbackError => {
                            Err(OwnershipError::Unavailable("readback failed".into()))
                        }
                        SyntheticCommit::UnknownStalled => {
                            std::future::pending::<Result<bool, OwnershipError>>().await
                        }
                        _ => unreachable!("confirm_unknown only runs on CommitOutcome::Unknown"),
                    }
                })
                .await?;
                if matches!(decision, BatchCommit::Committed) {
                    return Ok(RenewalBatch::Committed(leases.clone()));
                }
            }
            unreachable!("synthetic batch must finish or time out")
        })
        .await;
        finalize_batch_renewal(result, &mut diagnostic)
    })
    .await
}

#[tokio::test(start_paused = true)]
async fn batch_confirmed_metric_counts_one_on_direct_commit_and_after_retry() {
    let deadline = std::time::Duration::from_millis(50);
    let cases: &[&[SyntheticCommit]] = &[
        &[SyntheticCommit::Committed],
        &[SyntheticCommit::Retry, SyntheticCommit::Committed],
        &[
            SyntheticCommit::Retry,
            SyntheticCommit::Retry,
            SyntheticCommit::Committed,
        ],
    ];
    for &steps in cases {
        let (result, scrape) = run_synthetic_batch(steps, deadline).await;
        assert!(
            matches!(result, Ok(RenewalBatch::Committed(ref got)) if got.len() == 2),
            "{result:?}"
        );
        assert_eq!(batch_confirmed_count(&scrape), 1, "{scrape}");
    }
}

#[tokio::test(start_paused = true)]
async fn batch_confirmed_metric_counts_one_on_positive_unknown_reconciliation() {
    let deadline = std::time::Duration::from_millis(50);
    let cases: &[&[SyntheticCommit]] = &[
        &[SyntheticCommit::UnknownConfirmed],
        &[SyntheticCommit::Retry, SyntheticCommit::UnknownConfirmed],
    ];
    for &steps in cases {
        let (result, scrape) = run_synthetic_batch(steps, deadline).await;
        assert!(
            matches!(result, Ok(RenewalBatch::Committed(ref got)) if got.len() == 2),
            "{result:?}"
        );
        assert_eq!(batch_confirmed_count(&scrape), 1, "{scrape}");
    }
}

#[tokio::test(start_paused = true)]
async fn batch_confirmed_metric_is_zero_on_abort_timeout_failed_and_unconfirmed_unknown() {
    let deadline = std::time::Duration::from_millis(50);
    let unavailable_cases: &[&[SyntheticCommit]] = &[
        &[SyntheticCommit::UnknownUnconfirmed],
        &[SyntheticCommit::UnknownReadbackError],
        &[SyntheticCommit::Failed],
    ];
    for &steps in unavailable_cases {
        let (result, scrape) = run_synthetic_batch(steps, deadline).await;
        assert!(
            matches!(result, Err(OwnershipError::Unavailable(_))),
            "{result:?}"
        );
        assert_eq!(batch_confirmed_count(&scrape), 0, "{scrape}");
    }
    let timeout_cases: &[&[SyntheticCommit]] = &[
        &[SyntheticCommit::UnknownStalled],
        &[SyntheticCommit::Retry, SyntheticCommit::UnknownStalled],
    ];
    for &steps in timeout_cases {
        let (result, scrape) = run_synthetic_batch(steps, deadline).await;
        assert!(
            matches!(result, Err(OwnershipError::Unavailable(ref msg)) if msg.contains("deadline")),
            "{result:?}"
        );
        assert_eq!(batch_confirmed_count(&scrape), 0, "{scrape}");
    }
    let partial_cases: &[&[SyntheticCommit]] = &[
        &[SyntheticCommit::PartialAbort],
        &[SyntheticCommit::Retry, SyntheticCommit::PartialAbort],
    ];
    for &steps in partial_cases {
        let (result, scrape) = run_synthetic_batch(steps, deadline).await;
        assert_eq!(result, Ok(RenewalBatch::PartialMatchAborted));
        assert_eq!(batch_confirmed_count(&scrape), 0, "{scrape}");
    }
}

#[path = "mongo_member_overlap_tests.rs"]
mod member_overlap;
