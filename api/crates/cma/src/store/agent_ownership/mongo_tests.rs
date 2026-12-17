use super::*;
use crate::agent_manager::shard_router::preferred_member;
// The batch-renewal fixture still consumes the transitional export through this module.
use layer2_core::{
    agent_ownership::{AgentPlacementTarget, DEFAULT_MAX_OWNED_AGENTS},
    SandboxId,
};

#[path = "mongo_batch_renewal_tests.rs"]
mod batch_renewal;
#[path = "mongo_containment_tests.rs"]
mod containment;
#[path = "mongo_effect_tests.rs"]
mod effects;
#[path = "mongo_failure_tests.rs"]
mod failure;
#[path = "mongo_heartbeat_tests.rs"]
mod heartbeat;
#[path = "membership_heartbeat_tests.rs"]
mod heartbeat_deadline;
#[path = "mongo_renewal_tests.rs"]
mod renewal;
#[path = "mongo_two_manager_tests.rs"]
mod two_manager;

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn live_owner_observation_does_not_queue_behind_unrelated_member_writes() {
    use std::{sync::Arc, time::Duration};
    use tokio::time::{timeout, Instant};

    let mut store = fixture().await;
    let local = "owner";
    store.admission = Some(Arc::new(admission::MemberAdmission::new(local.into())));
    store.register(member(local)).await.unwrap();
    let agent = AgentId("existing".into());
    let target = seed_fixture_agent(&store, &agent).await;
    let lease = store.acquire_target(&target, local).await.unwrap().unwrap();
    let permit = store
        .admit_member_write(
            local,
            Instant::now() + Duration::from_secs(2),
            "agent_checkpoint",
        )
        .await
        .unwrap()
        .unwrap();
    let wrong = AgentPlacementTarget {
        agent_id: agent.clone(),
        sandbox_id: SandboxId("wrong-parent".into()),
    };
    let (same, other, stale) = timeout(Duration::from_secs(1), async {
        tokio::join!(
            store.acquire_target(&target, local),
            store.acquire_target(&target, "peer"),
            store.acquire_target(&wrong, local),
        )
    })
    .await
    .expect("read-only placement checks waited for a writer");
    assert_eq!(same, Ok(Some(lease.clone())));
    assert_eq!(other, Ok(None));
    assert_eq!(stale, Err(OwnershipError::Stale));

    expire(&store, &lease.token).await;
    let reclaim = store.acquire_target(&target, local);
    tokio::pin!(reclaim);
    assert!(timeout(Duration::from_millis(100), &mut reclaim)
        .await
        .is_err());
    drop(permit);
    assert!(reclaim.await.unwrap().unwrap().token.epoch > lease.token.epoch);
    store.database.drop().await.unwrap();
}

async fn fixture() -> MongoAgentOwnership {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("use the disposable Mongo integration harness");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_ownership_test_{}", uuid::Uuid::new_v4().simple());
    MongoAgentOwnership::open(&client, &name).await.unwrap()
}

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: format!("http://{id}:8080"),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
async fn expired_membership_proof_requires_exact_authority() {
    let store = fixture().await;
    // Keep the expired row available until the deletion case.
    store
        .members
        .drop_index("agent_manager_members_expiry")
        .await
        .unwrap();
    store.register(member("original")).await.unwrap();
    store.register(member("peer")).await.unwrap();
    assert!(!store.member_expiry_confirmed("original").await.unwrap());

    store
        .members
        .update_one(
            doc! {"_id": "original"},
            vec![doc! {"$set": {"expires_at": "$$NOW"}}],
        )
        .await
        .unwrap();
    assert!(store.member_expiry_confirmed("original").await.unwrap());

    store
        .members
        .update_one(
            doc! {"_id": "original"},
            doc! {"$set": {"expires_at": "invalid"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.member_expiry_confirmed("original").await,
        Err(OwnershipError::Invalid(_))
    ));

    store
        .members
        .delete_one(doc! {"_id": "original"})
        .await
        .unwrap();
    assert!(store.member_expiry_confirmed("original").await.unwrap());
    assert!(!store.member_expiry_confirmed("peer").await.unwrap());

    store
        .members
        .update_one(
            doc! {"_id": "peer"},
            doc! {"$set": {"protocol": i64::from(PROTOCOL_VERSION) + 1}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.member_expiry_confirmed("original").await,
        Err(OwnershipError::IncompatibleProtocol)
    ));

    let admin = store.client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1},
            "data": {
                "failCommands": ["find"],
                "namespace": format!("{}.{MEMBERS}", store.database.name()),
                "errorCode": 50i32,
            },
        })
        .await
        .unwrap();
    assert!(matches!(
        store.member_expiry_confirmed("original").await,
        Err(OwnershipError::Unavailable(_))
    ));
    store.database.drop().await.unwrap();
}

async fn preferred(store: &MongoAgentOwnership, id: &AgentId) -> String {
    let sandbox = store
        .database
        .collection::<Document>("agents")
        .find_one(doc! {"_id": id.as_str()})
        .projection(doc! {"sandbox_id": 1})
        .await
        .unwrap()
        .map_or_else(
            || fixture_parent(id),
            |agent| SandboxId(agent.get_str("sandbox_id").unwrap().to_owned()),
        );
    preferred_member(&sandbox, &store.membership().await.unwrap())
        .unwrap()
        .unwrap()
        .instance_id
        .clone()
}

pub(super) fn fixture_parent(id: &AgentId) -> SandboxId {
    SandboxId(format!("sbx-ownership-{}", id.as_str()))
}

impl crate::store::MongoSandboxStore {
    pub(crate) async fn fixture_agent_placement(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> AgentPlacementTarget {
        let shard_id = i32::from(layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()));
        let updated = self
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "sandbox_id": agent.sandbox_id.as_str(),
                "record.sandbox_id": agent.sandbox_id.as_str()},
                doc! {"$set": {"shard_id": shard_id}},
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        }
    }
}

pub(super) async fn seed_fixture_agent(
    store: &MongoAgentOwnership,
    id: &AgentId,
) -> AgentPlacementTarget {
    let sandbox = fixture_parent(id);
    store
        .database
        .collection::<Document>("agents")
        .insert_one(doc! {
            "_id": id.as_str(),
            "sandbox_id": sandbox.as_str(),
            "record": {"sandbox_id": sandbox.as_str()},
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.as_str())),
        })
        .await
        .unwrap();
    AgentPlacementTarget {
        agent_id: id.clone(),
        sandbox_id: sandbox,
    }
}

async fn expire(store: &MongoAgentOwnership, token: &OwnershipToken) {
    store
        .owners
        .update_one(
            doc! {"_id": token.agent_id.as_str()},
            doc! {
                "$set": {"expires_at": mongodb::bson::DateTime::from_millis(0)},
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn two_and_three_instances_share_one_owner_and_keep_epoch_after_release() {
    for count in [2, 3] {
        let store = fixture().await;
        let instances: Vec<_> = (0..count)
            .map(|index| format!("instance-{index}"))
            .collect();
        for instance in &instances {
            store.register(member(instance)).await.unwrap();
        }
        let agent = AgentId("agent".into());
        let placement = seed_fixture_agent(&store, &agent).await;
        assert!(!store.has_owner_history(&agent).await.unwrap());
        let winner = preferred(&store, &agent).await;
        let mut tasks = tokio::task::JoinSet::new();
        for instance in &instances {
            let (store, instance, placement) = (store.clone(), instance.clone(), placement.clone());
            tasks.spawn(async move { store.acquire_target(&placement, &instance).await.unwrap() });
        }
        let mut acquired = Vec::new();
        while let Some(task) = tasks.join_next().await {
            if let Some(lease) = task.unwrap() {
                acquired.push(lease);
            }
        }
        assert_eq!(acquired.len(), 1);
        let first = &acquired[0];
        assert_eq!(first.token.instance_id, winner);
        assert_eq!(first.token.epoch, 1);
        // Another invocation on the owner does not allocate another slot or epoch.
        assert_eq!(
            store.acquire_target(&placement, &winner).await.unwrap(),
            Some(first.clone())
        );
        for instance in instances.iter().filter(|instance| **instance != winner) {
            assert!(store
                .acquire_target(&placement, instance)
                .await
                .unwrap()
                .is_none());
        }
        store.release(&first.token).await.unwrap();
        store.release(&first.token).await.unwrap();
        assert!(store.owner(&agent).await.unwrap().is_none());
        assert!(store.has_owner_history(&agent).await.unwrap());
        let second = store
            .acquire_target(&placement, &winner)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.token.epoch, 2);
        assert_eq!(store.check(&first.token).await, Err(OwnershipError::Stale));
        assert_eq!(store.renew(&first.token).await, Err(OwnershipError::Stale));
        store.release(&first.token).await.unwrap();
        assert_eq!(store.owner(&agent).await.unwrap(), Some(second));
        store.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn expiry_and_drain_reject_stale_effects_and_allow_takeover() {
    let store = fixture().await;
    for instance in ["a", "b", "c"] {
        store.register(member(instance)).await.unwrap();
    }
    let agent = AgentId("agent".into());
    let placement = seed_fixture_agent(&store, &agent).await;
    let first = store
        .acquire_target(&placement, &preferred(&store, &agent).await)
        .await
        .unwrap()
        .unwrap();
    let lifetime = store.live_lease_remaining_ms(&first.token).await.unwrap();
    assert!((1..=DEFAULT_LEASE_MS).contains(&lifetime));
    store
        .heartbeat(&first.token.instance_id, true)
        .await
        .unwrap();
    // Draining does not let a peer steal a live transport before release.
    let next = preferred(&store, &agent).await;
    assert_ne!(next, first.token.instance_id);
    assert!(store
        .acquire_target(&placement, &next)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.renew(&first.token).await, Err(OwnershipError::Stale));
    assert_eq!(store.check(&first.token).await, Err(OwnershipError::Stale));
    assert_eq!(
        store.live_lease_remaining_ms(&first.token).await,
        Err(OwnershipError::Stale)
    );
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert_eq!(
        store.fence_transaction(&first.token, &mut session).await,
        Err(SandboxStoreError::Conflict)
    );
    session.abort_transaction().await.unwrap();
    expire(&store, &first.token).await;
    let second = store
        .acquire_target(&placement, &next)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.token.epoch, first.token.epoch + 1);
    let mut stale_epoch = second.token.clone();
    stale_epoch.epoch = first.token.epoch;
    assert_eq!(
        store.live_lease_remaining_ms(&stale_epoch).await,
        Err(OwnershipError::Stale)
    );
    start_transaction(&mut session).await.unwrap();
    assert_eq!(
        store.fence_transaction(&first.token, &mut session).await,
        Err(SandboxStoreError::Conflict)
    );
    session.abort_transaction().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .fence_transaction(&second.token, &mut session)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn capacity_is_bounded_and_expired_members_cannot_resurrect() {
    let store = fixture().await;
    let mut one = member("one");
    one.max_owned_agents = 1;
    store.register(one).await.unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..12 {
        let id = AgentId(format!("agent-{index}"));
        let placement = seed_fixture_agent(&store, &id).await;
        let store = store.clone();
        tasks.spawn(async move { store.acquire_target(&placement, "one").await });
    }
    let mut owned = Vec::new();
    while let Some(task) = tasks.join_next().await {
        if let Some(lease) = task.unwrap().unwrap() {
            owned.push(lease);
        }
    }
    assert_eq!(owned.len(), 1);
    assert_eq!(store.membership().await.unwrap().members[0].owned_agents, 1);
    expire(&store, &owned[0].token).await;
    let placement = store
        .placement_target(&owned[0].token.agent_id)
        .await
        .unwrap()
        .unwrap();
    let reclaimed = store
        .acquire_target(&placement, "one")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.token.epoch, owned[0].token.epoch + 1);
    assert_eq!(store.membership().await.unwrap().members[0].owned_agents, 1);
    store
        .members
        .update_one(
            doc! {"_id": "one"},
            doc! {
                "$set": {"expires_at": mongodb::bson::DateTime::from_millis(0)},
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.heartbeat("one", false).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(
        store.renew(&owned[0].token).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(
        store.check(&reclaimed.token).await,
        Err(OwnershipError::Stale)
    );
    store.database.drop().await.unwrap();
}

#[path = "fence_mongo_tests.rs"]
mod transaction_fence;

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_keeps_healthy_members_and_the_protocol_fence() {
    let mut store = fixture().await;
    store.register(member("healthy")).await.unwrap();
    store.register(member("corrupt")).await.unwrap();
    let key = doc! {"_id":"corrupt"};
    store
        .members
        .update_one(key.clone(), doc! {"$set":{"relay_address":false}})
        .await
        .unwrap();
    assert!(matches!(
        store.membership().await,
        Err(OwnershipError::Invalid(_))
    ));
    store.startup_document_containment = true;
    let members = store.membership().await.unwrap().members;
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].instance_id, "healthy");
    assert!(!store
        .members
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap()
        .get_bool("relay_address")
        .unwrap());
    store
        .members
        .update_one(
            key,
            doc! {"$set":{"protocol":i64::from(PROTOCOL_VERSION) + 1}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.membership().await,
        Err(OwnershipError::IncompatibleProtocol)
    );
    store.database.drop().await.unwrap();
}
