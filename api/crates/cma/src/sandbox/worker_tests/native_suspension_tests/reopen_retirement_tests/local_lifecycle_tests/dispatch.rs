use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::store::MongoSandboxStore;
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn peer_reopen_observes_renewal_of_a_short_initial_lease() {
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("reopen_short_lease_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let readback = MongoSandboxStore::open(&peer, &name).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let phases = readback.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let expires = now_ms + 3_000;
    let sandboxes = peer.database(&name).collection::<Document>("sandboxes");
    assert_eq!(
        sandboxes
            .update_one(
                doc! {"_id": reviving.id.as_str()},
                doc! {"$set": {"op_lease.lease_until_ms": expires}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let ctx = readback
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    // Dispatch must use the same retained snapshot as the shortened lease.
    let reviving = readback.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(ctx.lease.lease_until_ms, expires);
    assert_eq!(reviving.operation_lease(), Some(&ctx.lease));
    let runtime = RuntimeIdentity {
        sandbox_id: reviving.id.to_string(),
        generation: ctx.runtime_generation,
        home_identity: reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let observed = adapter.status().unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &ctx.lease, runtime, &agent, tombstones, now_ms,
    );
    let (dispatched, published_at_ms) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(
            async {
                worker
                    .dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch)
                    .await
                    .expect("the fresh retained snapshot must admit the reopen")
            },
            adapter.before_releasing_reply(async {
                let renewed_at = phases.server_time_ms().await.unwrap();
                let Confirmed::Applied(renewed) = phases
                    .renew_operation_lease(&ctx, renewed_at)
                    .await
                    .unwrap()
                else {
                    panic!("the peer must renew the captured claim before it expires");
                };
                assert_eq!(renewed.op_fence, ctx.lease.op_fence);
                assert_eq!(renewed.owner_member, ctx.lease.owner_member);
                assert!(renewed.lease_until_ms > expires);
                // Let the original expiry pass before releasing the receiver response.
                while phases.server_time_ms().await.unwrap() <= expires {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                phases.server_time_ms().await.unwrap()
            }),
        )
    })
    .await
    .expect("the peer renewal must complete while the original receiver is held");

    assert!(matches!(
        dispatched
            .publish(&store, &ctx, published_at_ms, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(()) | Confirmed::Replayed(())
    ));
    assert_eq!(adapter.executions(), 1);
    let resumed = readback.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        resumed.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_peer_delete_fences_reconnect_and_settings_dispatch() {
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::seed_accepted_mint;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};
    use layer3_adapter::AdapterError;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for reply_in_flight in [false, true] {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store);
        let readback = Arc::new(
            MongoSandboxStore::open(&peer, database.name())
                .await
                .unwrap()
                .enable_agent_ownership("fixture-retirement-peer".into())
                .await
                .unwrap(),
        );
        let at = layer2_core::now_rfc3339();
        let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
        seed_accepted_mint(&database, &reviving, "fixture-reopen-mint").await;
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let ctx = readback
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            boot_id: "b".repeat(32),
        };
        let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime.clone(),
            false,
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let observed = adapter.status().unwrap();
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let batch = SandboxWorker::retained_reopen_fixture_batch(
            &ctx.lease, runtime, &agent, tombstones, now_ms,
        );
        let profiles = Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default());
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let service = layer2_core::sandbox::SandboxService::new(
            readback.clone(),
            profiles,
            harness.policy,
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        );
        let owner = caller(reviving.owner.as_str(), [Capability::DeleteOwnSandbox]);
        let retire = async {
            let retired = service.delete(&owner, &reviving.id).await.unwrap();
            assert_eq!(retired.status, SandboxStatus::Retiring);
            let agent = readback.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(agent.status, AgentStatus::Deleted);
            agent
        };
        let dispatch =
            worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch);
        let terminal = if reply_in_flight {
            let (result, terminal) = tokio::time::timeout(Duration::from_secs(10), async {
                tokio::join!(dispatch, adapter.before_releasing_reply(retire))
            })
            .await
            .expect("retirement must complete while the receiver reply is held");
            assert!(matches!(
                result
                    .unwrap()
                    .publish(&store, &ctx, now_ms, &at)
                    .await
                    .unwrap(),
                Confirmed::StaleFence | Confirmed::Superseded
            ));
            terminal
        } else {
            let terminal = retire.await;
            let result = tokio::time::timeout(Duration::from_secs(2), dispatch)
                .await
                .expect("retirement must refuse the dispatch before reaching the receiver");
            assert!(matches!(
                result,
                Err(AdapterError::Rejected(message)) if message == "Op 7 batch lost its admitted authority"
            ));
            terminal
        };
        assert_eq!(adapter.executions(), usize::from(reply_in_flight));
        let parent = readback.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(parent.status, SandboxStatus::Retiring);
        let retirement = parent.operation_lease().unwrap();
        assert_eq!(retirement.op_kind, MajorOpKind::RetireSandbox);
        assert_eq!(retirement.op_fence, ctx.lease.op_fence + 1);
        let current = readback.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(current, terminal);
        assert_eq!(
            current.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(current.conversation.settings, agent.conversation.settings);
        let agents = database.collection::<Document>("agents");
        assert!(agents
            .find_one(doc! {"_id": agent.id.as_str(), "runtime_attachment": {"$exists": true}})
            .await
            .unwrap()
            .is_none());
        database.drop().await.unwrap();
    }
}
