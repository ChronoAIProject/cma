//! Concurrent capacity-admission orderings across all 3 reconnect paths.
use super::ordinary::{loss_handler, loss_identity, real_router, runtime_target, segmented_agent};
use super::*;
use crate::store::agent_log_segments::{incarnation, publication};
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use mongodb::bson;
use tokio::sync::{oneshot, Mutex};

type HookFn = Box<dyn FnOnce() -> futures_util::future::BoxFuture<'static, ()> + Send>;

struct HookedReconnect {
    inner: Arc<dyn CapacityRecoveryReconnect>,
    before_route: Mutex<Option<HookFn>>,
    after_route: Mutex<Option<HookFn>>,
}

impl HookedReconnect {
    fn before(
        inner: Arc<dyn CapacityRecoveryReconnect>,
        hook: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner,
            before_route: Mutex::new(Some(Box::new(move || Box::pin(hook)))),
            after_route: Mutex::new(None),
        })
    }

    fn after(
        inner: Arc<dyn CapacityRecoveryReconnect>,
        hook: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner,
            before_route: Mutex::new(None),
            after_route: Mutex::new(Some(Box::new(move || Box::pin(hook)))),
        })
    }
}

#[async_trait::async_trait]
impl CapacityRecoveryReconnect for HookedReconnect {
    async fn route(&self, id: &AgentId) -> Result<ReconnectAction, RecoveryError> {
        if let Some(hook) = self.before_route.lock().await.take() {
            hook().await;
        }
        let action = self.inner.route(id).await;
        if let Some(hook) = self.after_route.lock().await.take() {
            hook().await;
        }
        action
    }
}

/// Commit a capacity-recovery admission artifact (carrier + capacity-recovery:
/// publication + Agent revision bump) atomically in a single Mongo snapshot.
/// When `keep_live` is true, the Agent stays Working so the revision CAS alone
/// (not status ineligibility) must defeat a stale Ordinary decision.
async fn commit_capacity_admission(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    keep_live: bool,
) -> Agent {
    let mut current = store.get_agent(agent_id).await.unwrap().unwrap();
    let expected_revision = current.revision;
    let inc = incarnation(&current);
    let now = layer2_core::now_rfc3339();
    let mut stored = records::test_support::stored();
    stored.work.request.agent_id = current.id.clone();
    stored.work.request.creation_key = current.creation_key.clone();
    stored.work.request.creation_fingerprint = current.creation_fingerprint.clone();
    stored.work.request.failure_seq = current.conversation.last_seq;
    stored.work.request.requested_at = now.clone();
    stored.work.target.agent_id = current.id.clone();
    stored.work.target.creation_key = current.creation_key.clone();
    stored.work.target.creation_fingerprint = current.creation_fingerprint.clone();
    stored.work.target.active_turn = None;
    stored.work.target.original_open.operation_id = format!("agent:{}:open:v1", current.id);
    stored.result.through_seq = stored.work.request.failure_seq;
    let key = stored.work.request.key().unwrap();
    let pub_id = publication::identity(current.id.as_str(), &inc, &key);
    let digest = mongodb::bson::Binary {
        subtype: mongodb::bson::spec::BinarySubtype::Generic,
        bytes: vec![5; 32],
    };

    current.revision += 1;
    current.updated_at = now.clone();
    if !keep_live {
        current.status = AgentStatus::Failed;
        current.conversation.active_turn = None;
        current.failure = Some(layer2_core::sandbox::TypedFailure {
            class: "agent_log_capacity_exceeded".into(),
            detail: "concurrent capacity admission".into(),
        });
    }
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    records::collection(store)
        .insert_one(doc! {
            "_id": &key,
            "format_version": 2_i64,
            "agent_id": current.id.as_str(),
            "work": bson::serialize_to_bson(&stored.work).unwrap(),
            "result": bson::serialize_to_bson(&stored.result).unwrap(),
        })
        .session(&mut session)
        .await
        .unwrap();
    store
        .segment_logs
        .publications
        .insert_one(doc! {
            "_id": &pub_id,
            "format_version": 2_i64,
            "agent_id": current.id.as_str(),
            "incarnation": &inc,
            "publication_key": &key,
            "fingerprint": &digest,
            "appended_at": &now,
            "expected_revision": expected_revision as i64,
            "expected_seq": current.conversation.last_seq as i64,
            "first_seq": (current.conversation.last_seq + 1) as i64,
            "last_seq": current.conversation.last_seq as i64,
            "result_revision": current.revision as i64,
            "head_revision": (current.revision + 50) as i64,
            "active_ordinal": 0_i64,
            "previous_seal": mongodb::bson::Bson::Null,
            "result_digest": &digest,
            "agent_digest": &digest,
        })
        .session(&mut session)
        .await
        .unwrap();
    let updated = store
        .agents
        .update_one(
            doc! {"_id": current.id.as_str(), "revision": expected_revision as i64},
            doc! {"$set": crate::store::agents::agent_replacement_fields(&current).unwrap()},
        )
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    session.commit_transaction().await.unwrap();
    store.get_agent(agent_id).await.unwrap().unwrap()
}

#[derive(Clone, Copy)]
enum ReconnectPath {
    MissingAttachment,
    ReconcileSweep,
    ConnectionLost,
}

async fn run_path(
    store: &MongoSandboxStore,
    agent: &Agent,
    router: Arc<dyn CapacityRecoveryReconnect>,
    path: ReconnectPath,
) {
    match path {
        ReconnectPath::MissingAttachment => {
            let registry = LiveAgentRegistry::default();
            loss_handler(store, router)
                .missing_attachment(&runtime_target(agent), &registry)
                .await;
        }
        ReconnectPath::ReconcileSweep => {
            let worker = later::support::worker(store, router);
            let connections = worker.scoped_connections(Arc::new(store.clone()));
            let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
            let scope = WorkScope {
                member_instance_id: "current-restart",
                protocol: PROTOCOL_VERSION,
                buckets: &buckets,
                placement_revision: 1,
            };
            assert_eq!(
                connections
                    .reconcile_in(&scope, SystemTime::now())
                    .await
                    .unwrap(),
                0
            );
        }
        ReconnectPath::ConnectionLost => {
            loss_handler(store, router)
                .connection_lost(loss_identity(agent))
                .await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn concurrent_capacity_admission_both_orderings_across_all_three_paths() {
    for path in [
        ReconnectPath::MissingAttachment,
        ReconnectPath::ReconcileSweep,
        ReconnectPath::ConnectionLost,
    ] {
        // Ordering A: capacity admission commits BEFORE restart_decision snapshot.
        // Caller already captured the pre-admission live Agent; restart_decision
        // observes the committed recovery work + publication and fails closed.
        let (client, name) = database("capacity_race_ordering_a").await;
        let store = MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_segment_adoption_enabled(true);
        let agent = segmented_agent(&store, "race-a", AgentStatus::Working).await;
        let (_, base_router, native) = real_router(&store);
        let store_for_hook = store.clone();
        let id_for_hook = agent.id.clone();
        let (admitted, observed) = oneshot::channel();
        let router = HookedReconnect::before(base_router, async move {
            let winner = commit_capacity_admission(&store_for_hook, &id_for_hook, false).await;
            admitted.send(winner).unwrap();
        });
        run_path(&store, &agent, router, path).await;
        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        let after = peer.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(after, observed.await.unwrap());
        assert_eq!(after.status, AgentStatus::Failed);
        assert!(after.work.is_settled());
        assert_eq!(after.conversation.last_seq, agent.conversation.last_seq);
        assert_eq!(after.revision, agent.revision + 1);
        assert_eq!(native.attaches.load(Ordering::SeqCst), 0);
        client.database(&name).drop().await.unwrap();

        // Ordering B: restart_decision returns Ordinary { expected_revision: R }
        // BEFORE concurrent capacity admission commits (bumping revision to R + 1).
        // Tested with BOTH `keep_live = true` (proving revision CAS defeats the
        // stale Ordinary decision even while Working) and `keep_live = false`.
        for keep_live in [true, false] {
            let (client, name) = database("capacity_race_ordering_b").await;
            let store = MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .with_segment_adoption_enabled(true);
            let agent = segmented_agent(&store, "race-b", AgentStatus::Working).await;
            let (_, base_router, native) = real_router(&store);
            let store_for_hook = store.clone();
            let id_for_hook = agent.id.clone();
            let (admitted, observed) = oneshot::channel();
            let router = HookedReconnect::after(base_router, async move {
                let winner =
                    commit_capacity_admission(&store_for_hook, &id_for_hook, keep_live).await;
                admitted.send(winner).unwrap();
            });
            run_path(&store, &agent, router, path).await;
            let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
            let after = peer.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(after, observed.await.unwrap());
            assert!(after.work.is_settled());
            assert_eq!(after.conversation.last_seq, agent.conversation.last_seq);
            assert_eq!(after.revision, agent.revision + 1);
            assert_eq!(
                after.status,
                if keep_live {
                    AgentStatus::Working
                } else {
                    AgentStatus::Failed
                }
            );
            assert_eq!(native.attaches.load(Ordering::SeqCst), 0);
            client.database(&name).drop().await.unwrap();
        }
    }
}
