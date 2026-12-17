use super::*;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, Page};

mod measurement;

async fn page(store: &MongoSandboxStore, limit: u16) -> Page<AgentConnectionRecoveryCandidate> {
    store
        .live_agent_connections(&PageRequest::new(limit, None).unwrap())
        .await
        .unwrap()
}
fn counts(store: &MongoSandboxStore) -> (u64, u64) {
    let cache = store.agent_connection_observations.as_ref().unwrap();
    (
        cache.validations.load(Ordering::Relaxed),
        cache.hits.load(Ordering::Relaxed),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fresh_bytes_preserve_mutation_errors_lookahead_and_consumed_accounting() {
    let (client, name) = database("validation_reuse").await;
    let baseline = MongoSandboxStore::open(&client, &name).await.unwrap();
    let cached = baseline.clone().with_agent_connection_observations(true);
    let first = retained_connection_agent(&baseline, "row_a", AgentStatus::Ready).await;
    let second = retained_connection_agent(&baseline, "row_b", AgentStatus::Ready).await;
    let expected = page(&baseline, 1).await;
    crate::store::mongo_read_telemetry::isolated_test(async {
        let before = crate::store::mongo_read_telemetry::snapshot(AGENTS);
        let left = page(&baseline, 1).await;
        let middle = crate::store::mongo_read_telemetry::snapshot(AGENTS);
        let right = page(&cached, 1).await;
        let after = crate::store::mongo_read_telemetry::snapshot(AGENTS);
        assert_eq!(left.items, right.items);
        assert_eq!(left.next, right.next);
        for n in 0..4 {
            assert_eq!(middle[n] - before[n], after[n] - middle[n]);
        }
    })
    .await;
    assert_eq!(counts(&cached), (2, 0), "hidden limit+1 row is validated");
    assert_eq!(page(&cached, 1).await.items, expected.items);
    assert_eq!(counts(&cached), (2, 2));
    let hidden = if expected.items[0].agent_id == first.id {
        &second
    } else {
        &first
    };
    let filter = doc! {"_id":hidden.id.as_str()};
    // Admission can write this hydration input without advancing Agent revision.
    // A malformed sidecar on the hidden row must still fail the entire page.
    baseline
        .agents
        .update_one(
            filter.clone(),
            doc! {"$set":{"trigger_first_message_binding":{"invalid":true}}},
        )
        .await
        .unwrap();
    let request = PageRequest::new(1, None).unwrap();
    assert!(baseline.live_agent_connections(&request).await.is_err());
    assert!(cached.live_agent_connections(&request).await.is_err());
    assert!(
        cached.live_agent_connections(&request).await.is_err(),
        "errors are never reused"
    );
    baseline
        .agents
        .update_one(
            filter.clone(),
            doc! {"$unset":{"trigger_first_message_binding":""}},
        )
        .await
        .unwrap();
    assert_eq!(page(&cached, 1).await.items, expected.items);
    baseline
        .agents
        .update_one(
            filter.clone(),
            doc! {"$set":{"record.conversation.runtime_generation":9_i64}},
        )
        .await
        .unwrap();
    // An unchanged revision cannot hide a stale query projection. Reuse
    // becomes safe only after the projected generation agrees as well.
    assert!(baseline.live_agent_connections(&request).await.is_err());
    assert!(cached.live_agent_connections(&request).await.is_err());
    baseline
        .agents
        .update_one(filter.clone(), doc! {"$set":{"runtime_generation":9_i64}})
        .await
        .unwrap();
    let current = page(&cached, 10).await;
    assert_eq!(
        current
            .items
            .iter()
            .find(|c| c.agent_id == hidden.id)
            .unwrap()
            .runtime_generation,
        9
    );
    baseline
        .agents
        .update_one(filter.clone(), doc! {"$set":{"revision":999_i64}})
        .await
        .unwrap();
    assert!(
        cached.live_agent_connections(&request).await.is_err(),
        "same-row invalid envelope cannot enter cache"
    );
    baseline.agents.delete_one(filter).await.unwrap();
    assert_eq!(page(&cached, 10).await.items.len(), 1);
    baseline
        .agents
        .insert_one(crate::store::agents::agent_document(hidden).unwrap())
        .await
        .unwrap();
    assert_eq!(
        page(&cached, 10).await.items,
        page(&baseline, 10).await.items
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cached_candidates_keep_attachment_checks_and_two_replica_recovery_cas() {
    let (client, name) = database("validation_recovery").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = retained_connection_agent(&fixture, "attachment", AgentStatus::Ready).await;
    let worker = |store, registry, owner| {
        ownership_skip_tests::configured_worker(
            store,
            registry,
            AgentWorkerConfig::new("validation-reuse", "validation-reuse")
                .with_ownership(Some(owner)),
        )
    };
    let (store, left) = manager(
        &fixture.clone().with_agent_connection_observations(true),
        "left",
    )
    .await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let attached = worker(store.clone(), registry.clone(), left.clone());
    let sender = ownership_skip_tests::attach_owned(
        &registry,
        &left,
        &agent,
        ConversationInputSender::spawn(1, |_| async { Ok(()) }),
    )
    .await;
    let attached_connections = attached.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "left",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    for _ in 0..2 {
        assert_eq!(
            attached_connections
                .reconcile_in(&scope, SystemTime::now())
                .await
                .unwrap(),
            0
        );
    }
    assert_eq!(counts(&store), (1, 1));
    // Recorder EOF leaves the retained target eligible for same-fence recovery.
    drop(sender);
    tokio::time::timeout(Duration::from_secs(5), async {
        while registry.has_published_entry(&agent.id) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the original receiver must observe EOF");
    assert_eq!(
        attached_connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        counts(&store),
        (1, 2),
        "attachment loss is checked on the identical cached observation"
    );
    assert_recording(&registry, &agent);
    let raced = retained_connection_agent(&fixture, "second_replica", AgentStatus::Ready).await;
    let other = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_agent_connection_observations(true);
    let (other, right) = manager(&other, "right").await;
    let right_registry = Arc::new(LiveAgentRegistry::default());
    let other_worker = worker(other.clone(), right_registry.clone(), right);
    let other_connections = other_worker.scoped_connections(other.clone());
    let other_scope = WorkScope {
        member_instance_id: "right",
        ..scope
    };
    let (a, b) = tokio::join!(
        attached_connections.reconcile_in(&scope, SystemTime::now()),
        other_connections.reconcile_in(&other_scope, SystemTime::now())
    );
    assert_eq!(
        a.unwrap() + b.unwrap(),
        1,
        "each replica still uses the durable CAS"
    );
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current, agent);
    let recovered = store.get_agent(&raced.id).await.unwrap().unwrap();
    assert_eq!(recovered, raced);
    assert_eq!(
        counts(&other).0,
        2,
        "new replica fully validates its first observation"
    );
    let owner = left.store.owner(&raced.id).await.unwrap().unwrap();
    assert_ne!(
        records_under(&registry, &raced, &owner.token),
        records_under(&right_registry, &raced, &owner.token)
    );
    client.database(&name).drop().await.unwrap();
}
