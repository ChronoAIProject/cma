//! The peer continues fenced work while another manager retries a held member row.
use super::*;
use layer2_core::agent_ownership::{OwnershipCoordinator, ParentPlacement};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::sync::Notify;

#[path = "mongo_two_manager_retry_hint_tests.rs"]
mod retry_hint;

// The real heartbeat must finish before the effect takes the member lock;
// otherwise a nontransactional heartbeat can simply wait out the contention.
// All ownership behavior is delegated to the actual Mongo store.
struct AfterHeartbeat {
    store: Arc<MongoAgentOwnership>,
    armed: AtomicBool,
    heartbeat_done: Notify,
    effect_held: Notify,
    peer_start: Notify,
    holding: AtomicBool,
}

impl AfterHeartbeat {
    async fn after_heartbeat(&self, instance: &str) {
        if instance == "manager-a" && self.armed.swap(false, Ordering::SeqCst) {
            self.heartbeat_done.notify_one();
            self.effect_held.notified().await;
        }
    }
}

#[async_trait::async_trait]
impl OwnershipStore for AfterHeartbeat {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.store.register(member).await
    }
    async fn heartbeat(
        &self,
        instance: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError> {
        let membership = self.store.heartbeat(instance, draining).await?;
        self.after_heartbeat(instance).await;
        Ok(membership)
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        let membership = self.store.heartbeat_until(id, until).await?;
        tokio::time::timeout_at(until, self.after_heartbeat(id))
            .await
            .map_err(|_| HeartbeatError::Deadline)?;
        Ok(membership)
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.store.membership().await
    }
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.store.owner(id).await
    }
    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.store.has_owner_history(id).await
    }
    async fn acquire(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.store.acquire(id, instance).await
    }
    async fn placement_target(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        self.store.placement_target(id).await
    }
    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.store.acquire_target(target, instance).await
    }
    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        self.store.parent_placement()
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.store.renew(token).await
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.store.release(token).await
    }
    async fn record_receiver_failure(
        &self,
        token: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        self.store.record_receiver_failure(token, failure).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.store.check(token).await
    }
}

async fn scoped_fixture() -> MongoAgentOwnership {
    let database = match std::env::var("CHRONO_TEST_MONGODB_DATABASE") {
        Ok(name) => name,
        Err(std::env::VarError::NotPresent) => return fixture().await,
        Err(error) => panic!("invalid disposable Mongo database: {error}"),
    };
    assert!(database.starts_with("cma_"));
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("use disposable Mongo");
    let client = Client::with_uri_str(uri).await.unwrap();
    MongoAgentOwnership::open(&client, &database).await.unwrap()
}

fn assigned_agent(membership: &Membership, prefix: &str, manager: &str) -> AgentId {
    (0..100)
        .map(|index| AgentId(format!("{prefix}-{index}")))
        .find(|id| {
            preferred_member(&fixture_parent(id), membership)
                .unwrap()
                .is_some_and(|member| member.instance_id == manager)
        })
        .expect("fixture has an Agent assigned to each actual manager")
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn two_managers_keep_serving_through_one_members_bounded_effect_contention() {
    let store = Arc::new(scoped_fixture().await);
    let gated = Arc::new(AfterHeartbeat {
        store: store.clone(),
        armed: AtomicBool::new(false),
        heartbeat_done: Notify::new(),
        effect_held: Notify::new(),
        peer_start: Notify::new(),
        holding: AtomicBool::new(false),
    });
    let a = OwnershipCoordinator::register(gated.clone(), member("manager-a"))
        .await
        .unwrap();
    let b = OwnershipCoordinator::register(store.clone(), member("manager-b"))
        .await
        .unwrap();
    let membership = store.membership().await.unwrap();
    let effect = assigned_agent(&membership, "effect", "manager-a");
    let renewing = assigned_agent(&membership, "renew", "manager-a");
    let peer = assigned_agent(&membership, "peer", "manager-b");
    let effect = seed_fixture_agent(&store, &effect).await;
    let renewing = seed_fixture_agent(&store, &renewing).await;
    let peer = seed_fixture_agent(&store, &peer).await;
    let effect_owner = a.acquire(&effect.agent_id).await.unwrap().unwrap();
    let renewing_owner = a.acquire_target(&renewing).await.unwrap().unwrap();
    let peer_owner = b.acquire_target(&peer).await.unwrap().unwrap();
    assert_eq!(effect_owner.placement_target(), Some(&effect));
    assert_eq!(renewing_owner.placement_target(), Some(&renewing));
    assert_eq!(peer_owner.placement_target(), Some(&peer));
    let wrong_parent = AgentPlacementTarget {
        sandbox_id: peer.sandbox_id.clone(),
        ..effect.clone()
    };
    assert!(matches!(
        a.acquire_target(&wrong_parent).await,
        Err(OwnershipError::Stale)
    ));
    store
        .database
        .create_collection("test_fenced_effects")
        .await
        .unwrap();
    let effects = store.database.collection::<Document>("test_fenced_effects");
    gated.armed.store(true, Ordering::SeqCst);

    let (a_result, effect_commit, peer_result) = tokio::join!(
        a.maintain(),
        async {
            tokio::time::timeout(Duration::from_secs(2), gated.heartbeat_done.notified())
                .await
                .unwrap();
            let mut session = store.client.start_session().await.unwrap();
            start_transaction(&mut session).await.unwrap();
            store
                .fence_transaction(&effect_owner.token, &mut session)
                .await
                .unwrap();
            gated.holding.store(true, Ordering::SeqCst);
            gated.effect_held.notify_one();
            gated.peer_start.notify_one();
            tokio::time::sleep(Duration::from_millis(400)).await;
            let outcome = commit_transaction(&mut session).await;
            gated.holding.store(false, Ordering::SeqCst);
            outcome
        },
        async {
            tokio::time::timeout(Duration::from_secs(2), gated.peer_start.notified())
                .await
                .map_err(unavailable)?;
            b.maintain().await?;
            peer_owner
                .run(async {
                    let mut session = store.client.start_session().await.map_err(unavailable)?;
                    start_transaction(&mut session).await.map_err(unavailable)?;
                    store
                        .fence_transaction(&peer_owner.token, &mut session)
                        .await
                        .map_err(unavailable)?;
                    effects
                        .insert_one(doc! {"_id": "peer-kept-serving"})
                        .session(&mut session)
                        .await
                        .map_err(unavailable)?;
                    match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => Ok(()),
                        _ => Err(unavailable("peer fenced effect was not committed")),
                    }
                })
                .await??;
            Ok::<_, OwnershipError>(gated.holding.load(Ordering::SeqCst))
        }
    );

    let peer_effect = effects
        .find_one(doc! {"_id": "peer-kept-serving"})
        .await
        .unwrap();
    let mut stored_tokens = Vec::new();
    for authority in [&effect_owner, &renewing_owner, &peer_owner] {
        stored_tokens.push(
            store
                .owner(&authority.token.agent_id)
                .await
                .unwrap()
                .unwrap()
                .token,
        );
    }
    let live = store.membership().await.unwrap();
    store.database.drop().await.unwrap();
    eprintln!("two_manager_contention a_result={:?} a_failed={} a_ready={} b_ready={} peer_committed_while_held={peer_result:?}", a_result.as_ref().map(Vec::len), *a.failure_signal().borrow(), a.is_ready(), b.is_ready());
    // Prove the peer, fixture and durable identities before the expected RED.
    assert_eq!(
        peer_result,
        Ok(true),
        "peer must commit during A's held transaction"
    );
    assert!(peer_effect.is_some());
    assert!(b.is_ready() && peer_owner.is_current());
    assert!(matches!(effect_commit, CommitOutcome::Committed));
    assert_eq!(
        stored_tokens,
        vec![
            effect_owner.token.clone(),
            renewing_owner.token.clone(),
            peer_owner.token.clone()
        ]
    );
    for instance in ["manager-a", "manager-b"] {
        assert!(live
            .members
            .iter()
            .any(|member| member.instance_id == instance
                && !member.draining
                && member.protocol == PROTOCOL_VERSION
                && member.expires_at_ms > live.now_ms));
    }
    assert!(
        a_result.is_ok(),
        "two-manager bounded contention must not fail manager A: {:?}",
        a_result.as_ref().map(Vec::len)
    );
    assert!(a.is_ready() && effect_owner.is_current() && renewing_owner.is_current());
    assert!(!*a.failure_signal().borrow());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn acquisition_retry_rechecks_assignment_after_known_abort() {
    use layer2_core::sandbox_shard_id;
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name a disposable replica set");
    let admin_client = Client::with_uri_str(&uri).await.unwrap();
    let admin = admin_client.database("admin");
    let name = format!("cma_placement_retry_{}", uuid::Uuid::new_v4().simple());
    let database = admin_client.database(&name);
    let joiner = MongoAgentOwnership::open(&admin_client, &name)
        .await
        .unwrap();
    joiner.register(member("a")).await.unwrap();
    database.create_collection("agents").await.unwrap();
    let target = AgentPlacementTarget {
        agent_id: AgentId("agt_placement_retry".into()),
        sandbox_id: SandboxId("sbx-rebalance-0261".into()),
    };
    let shard = i32::from(sandbox_shard_id(target.sandbox_id.as_str()));
    assert_eq!(shard, 4);
    database
        .collection::<Document>("agents")
        .insert_one(doc! {
            "_id": target.agent_id.as_str(),
            "sandbox_id": target.sandbox_id.as_str(),
            "record": {"sandbox_id": target.sandbox_id.as_str()},
            "shard_id": shard,
        })
        .await
        .unwrap();

    let joined = Arc::new(AtomicBool::new(false));
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.command_event_handler = Some(EventHandler::callback({
        let joiner = joiner.clone();
        let joined = joined.clone();
        move |event| {
            if let CommandEvent::Failed(event) = event {
                if event.command_name == "findAndModify"
                    && event.failure.contains_label("TransientTransactionError")
                {
                    // The driver calls this synchronously before it returns the abort.
                    let registered = tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current().block_on(async {
                            tokio::time::timeout(
                                Duration::from_secs(1),
                                joiner.register(member("b")),
                            )
                            .await
                            .is_ok_and(|result| result.is_ok())
                        })
                    });
                    joined.store(registered, Ordering::Release);
                }
            }
        }
    }));
    let attempting_client = Client::with_options(options).unwrap();
    let store = MongoAgentOwnership::open(&attempting_client, &name)
        .await
        .unwrap();
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1},
            "data": {
                "failCommands": ["findAndModify"],
                "appName": &name,
                "errorCode": 112,
                "errorLabels": ["TransientTransactionError"],
            },
        })
        .await
        .unwrap();

    let result = store.acquire_target(&target, "a").await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(result, Ok(None));
    assert!(joined.load(Ordering::Acquire));
    assert!(store.owner(&target.agent_id).await.unwrap().is_none());
    let membership = store.membership().await.unwrap();
    assert_eq!(
        membership
            .members
            .iter()
            .find(|member| member.instance_id == "a")
            .unwrap()
            .owned_agents,
        0,
    );
    let retained = store.acquire_target(&target, "b").await.unwrap().unwrap();
    assert_eq!(retained.token.instance_id, "b");
    assert_eq!(retained.token.epoch, 1);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn same_parent_agents_use_one_placement_for_acquisition_and_retry() {
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::Bson;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
    let name = format!("cma_parent_placement_{}", uuid::Uuid::new_v4().simple());
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&name);
    database.create_collection("agents").await.unwrap();
    let store = MongoAgentOwnership::open(&client, &name).await.unwrap();
    store.register(member("a")).await.unwrap();
    let mut assigned = member("b");
    assigned.max_owned_agents = 2;
    store.register(assigned).await.unwrap();
    let parent = SandboxId("sbx-rebalance-0261".into());
    let shard = sandbox_shard_id(parent.as_str());
    assert_eq!(shard, 4);
    let agents = database.collection::<Document>("agents");
    let mut incumbents = Vec::new();
    for (id, bucket) in [
        ("agt_placement_first", Bson::Int32(i32::from(shard))),
        ("agt_placement_second", Bson::Int64(i64::from(shard))),
        ("agt_placement_waiting", Bson::Int32(i32::from(shard))),
    ] {
        let lineage = doc! {
            "sandbox_id": parent.as_str(),
            "record": {"sandbox_id": parent.as_str()},
            "shard_id": bucket,
        };
        let mut record = lineage.clone();
        record.insert("_id", id);
        agents.insert_one(record).await.unwrap();
        let target = AgentPlacementTarget {
            agent_id: AgentId(id.into()),
            sandbox_id: parent.clone(),
        };
        for malformed in [
            doc! {"sandbox_id": [parent.as_str()]},
            doc! {"record.sandbox_id": [parent.as_str()]},
            doc! {"shard_id": [i32::from(shard)]},
            doc! {"shard_id": f64::from(shard)},
        ] {
            agents
                .update_one(doc! {"_id": id}, doc! {"$set": malformed})
                .await
                .unwrap();
            assert_eq!(
                store.acquire_target(&target, "b").await,
                Err(OwnershipError::Stale)
            );
            assert!(store.owner(&target.agent_id).await.unwrap().is_none());
            agents
                .update_one(doc! {"_id": id}, doc! {"$set": &lineage})
                .await
                .unwrap();
        }
        assert!(store.acquire_target(&target, "a").await.unwrap().is_none());
        if id == "agt_placement_waiting" {
            assert!(store.acquire_target(&target, "b").await.unwrap().is_none());
            assert!(store.owner(&target.agent_id).await.unwrap().is_none());
            continue;
        }
        let first = store.acquire_target(&target, "b").await.unwrap().unwrap();
        assert_eq!(first.token.instance_id, "b");
        let repeated = store.acquire_target(&target, "b").await.unwrap().unwrap();
        assert_eq!(repeated.token, first.token);
        let wrong = AgentPlacementTarget {
            sandbox_id: SandboxId("sbx-other-parent-0000".into()),
            ..target.clone()
        };
        assert_ne!(sandbox_shard_id(wrong.sandbox_id.as_str()), shard);
        assert_eq!(
            store.acquire_target(&wrong, "b").await,
            Err(OwnershipError::Stale)
        );
        assert_eq!(
            store.owner(&target.agent_id).await.unwrap().unwrap().token,
            first.token
        );
        store.release(&first.token).await.unwrap();
        let next = store.acquire_target(&target, "b").await.unwrap().unwrap();
        assert_eq!(next.token.epoch, first.token.epoch + 1);
        assert_eq!(next.token.instance_id, "b");
        incumbents.push((target, next.token));
    }
    for (target, token) in incumbents {
        let at_capacity = store.acquire_target(&target, "b").await.unwrap().unwrap();
        assert_eq!(at_capacity.token, token);
    }
    let mut counts: Vec<_> = store
        .membership()
        .await
        .unwrap()
        .members
        .into_iter()
        .map(|member| (member.instance_id, member.owned_agents))
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [("a".into(), 0), ("b".into(), 2)]);
    database.drop().await.unwrap();
}
