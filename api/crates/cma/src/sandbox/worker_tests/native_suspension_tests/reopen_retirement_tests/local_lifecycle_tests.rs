use super::*;
use layer2_core::sandbox::store::SandboxStore;

mod dispatch;

#[test]
fn issue_1164_revive_reopen_cannot_renew_the_original_deadline() {
    let admitted = ActiveOpLease::successor(
        None,
        "fixture-revive".into(),
        MajorOpKind::ReviveSandbox,
        "first-member".into(),
        1_000,
    )
    .unwrap();
    let start = admitted.lease_until_ms - 1;
    let renewed = admitted.renew(start).unwrap();
    assert!(renewed.lease_until_ms > admitted.lease_until_ms);
    assert_eq!(renewed.op_id, admitted.op_id);
    assert_eq!(renewed.op_fence, admitted.op_fence);
    assert_eq!(renewed.deadline_at_ms, admitted.deadline_at_ms);

    let peer = renewed
        .take_over("peer-member".into(), renewed.lease_until_ms)
        .unwrap();
    assert!(peer.op_fence > renewed.op_fence);
    assert_eq!(peer.originating_fence(), admitted.op_fence);
    assert_eq!(peer.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(
        peer.effect_keys("fixture-sandbox"),
        admitted.effect_keys("fixture-sandbox")
    );

    // The replacement member can acquire cleanup custody after expiry, but it
    // cannot dispatch the original reopen batch past the immutable deadline.
    let expired = peer
        .take_over("rollback-member".into(), admitted.deadline_at_ms)
        .unwrap();
    assert_eq!(expired.op_id, admitted.op_id);
    assert_eq!(expired.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(expired.originating_fence(), admitted.op_fence);
    use crate::sandbox::worker::lifecycle::reopen_owned::{
        ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
    };
    use layer3_adapter::wire::v4::{CredentialPlan, RuntimeIdentity};
    let build = |lease: &ActiveOpLease, at| {
        RetainedReopenBatch::new(
            ReopenAuthority {
                lease,
                originating_fence: lease.originating_fence(),
                owner_epoch: 1,
                runtime: RuntimeIdentity {
                    sandbox_id: "fixture-sandbox".into(),
                    generation: 2,
                    home_identity: "a".repeat(43),
                    boot_id: "b".repeat(32),
                },
                attempt: ReopenAttempt::Revive,
                now_ms: at,
            },
            CredentialPlan {
                value: layer3_adapter::RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            Vec::new(),
            Vec::new(),
        )
    };
    assert!(build(&peer, renewed.lease_until_ms).is_ok());
    assert!(build(&expired, admitted.deadline_at_ms).is_err());
    let mut rollback = expired.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    assert!(build(&rollback, admitted.deadline_at_ms).is_err());
}

mod b5_reopen_mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_peer_reopen_stops_when_the_original_claim_expires() {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
        use crate::store::MongoSandboxStore;
        use layer2_core::sandbox::agent_io::AgentCommandStore;
        use layer3_adapter::wire::v4::RuntimeIdentity;
        use layer3_adapter::AdapterError;
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let name = format!("b5_reopen_expiry_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let readback = MongoSandboxStore::open(&peer, &name).await.unwrap();
        let db = peer.database(&name);
        let at = layer2_core::now_rfc3339();
        let (reviving, _, agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let ctx = readback
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let retained = reviving.retained_runtime_binding().unwrap();
        let home = reviving.retained_home_recovery().unwrap();
        let handle = RuntimeHandle::new(retained.runtime_id.clone());
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: home.home_identity.clone(),
            boot_id: "b".repeat(32),
        };
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime.clone(),
            false,
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let observed = adapter.status().unwrap();
        let phases = store.sandbox_phases("reviving");
        let now_ms = phases.server_time_ms().await.unwrap();
        let batch = || {
            SandboxWorker::retained_reopen_fixture_batch(
                &ctx.lease,
                runtime.clone(),
                &agent,
                tombstones.clone(),
                now_ms,
            )
        };
        let sandboxes = db.collection::<Document>("sandboxes");
        let filter = doc! {"_id": reviving.id.as_str()};
        let (dispatched, expired) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                worker.dispatch_retained_reopen(
                    &store,
                    &ctx,
                    &reviving,
                    &handle,
                    &observed,
                    batch()
                ),
                adapter.before_releasing_reply(async {
                    // Expire only the stored lease while the original receiver reply is in flight.
                    let expired = sandboxes
                        .update_one(
                            filter.clone(),
                            doc! {"$set": {"op_lease.lease_until_ms": now_ms - 1}},
                        )
                        .await
                        .unwrap();
                    assert_eq!(expired.modified_count, 1);
                    sandboxes.find_one(filter.clone()).await.unwrap().unwrap()
                })
            )
        })
        .await
        .expect("the peer must expire the lease while the admitted batch reply is held");
        assert_eq!(
            dispatched
                .unwrap()
                .publish(&store, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::Superseded
        );

        // The same operation, fence and batch payload must be refused before a second receiver call.
        let retry = worker.dispatch_retained_reopen(
            &readback,
            &ctx,
            &reviving,
            &handle,
            &observed,
            batch(),
        );
        let retry = tokio::time::timeout(Duration::from_secs(2), retry)
            .await
            .expect("expired custody must be refused before contacting the held receiver");
        assert!(
            matches!(retry, Err(AdapterError::Rejected(message)) if message == "Op 7 batch lost its admitted authority")
        );
        assert_eq!(adapter.executions(), 1);
        assert_eq!(sandboxes.find_one(filter).await.unwrap(), Some(expired));
        let attachment = doc! {"_id": agent.id.as_str(), "runtime_attachment": {"$exists": true}};
        let agents = db.collection::<Document>("agents");
        assert!(agents.find_one(attachment).await.unwrap().is_none());
        assert_eq!(readback.get_agent(&agent.id).await.unwrap(), Some(agent));
        let command_id = &command.receipt.envelope.command_id;
        let parked = readback.get_command(command_id).await.unwrap();
        assert_eq!(parked, Some(command));
        client.database(&name).drop().await.unwrap();
    }
}

mod k1_mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_idle_pause_failed_revive_and_public_retire() {
        for _ in 0..2 {
            fenced_refused_reopen_then_retire(true).await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_peer_and_local_reopen_follow_renewals_past_old_deadlines() {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::sandbox::worker_tests::lifecycle_queue_tests::{
            b3_mongo_contracts::retained_worker,
            retained_provider_fixture::retained_dispatch_fixture_scope,
        };
        use crate::store::MongoSandboxStore;
        use layer3_adapter::wire::v4::RuntimeIdentity;
        use mongodb::bson::{doc, Document};

        for peer in [false, true] {
            let (database, local) = MongoSandboxStore::open_routed_retirement_fixture().await;
            let local = Arc::new(local);
            let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
            let client = mongodb::Client::with_uri_str(uri).await.unwrap();
            let remote = Arc::new(
                MongoSandboxStore::open(&client, database.name())
                    .await
                    .unwrap(),
            );
            let dispatch_store = if peer { &remote } else { &local };
            let now = layer2_core::now_rfc3339();
            let (reviving, admitted, agent, _, tombstones) = local.admit_reopen_fixture(&now).await;
            let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
            let incumbent = local
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(incumbent.lease, admitted);
            let placed = if peer {
                claim_reopen_from_peer(&database, &remote, &incumbent).await
            } else {
                incumbent
            };
            let reviving = dispatch_store
                .get_sandbox(&reviving.id)
                .await
                .unwrap()
                .unwrap();
            let phases = local.sandbox_phases("reviving");
            let started_ms = phases.server_time_ms().await.unwrap();
            let original_expiry = started_ms + 3_000;
            let parent = database.collection::<Document>("sandboxes");
            assert_eq!(
                parent
                    .update_one(
                        doc! {
                            "_id": reviving.id.as_str(), "op_lease.op_id": &placed.lease.op_id,
                            "op_lease.op_fence": i64::try_from(placed.lease.op_fence).unwrap(),
                        },
                        doc! {"$set": {"op_lease.lease_until_ms": original_expiry}},
                    )
                    .await
                    .unwrap()
                    .modified_count,
                1,
            );
            let ctx = dispatch_store
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(ctx.lease.lease_until_ms, original_expiry);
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
            let handle =
                RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
            let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
                runtime.clone(),
                false,
            ));
            let worker = retained_worker(dispatch_store.clone(), adapter.clone()).await;
            let observed = adapter.status().unwrap();
            assert_eq!(ctx.lease.owner_member, placed.lease.owner_member);
            assert_eq!(ctx.owner_epoch, placed.owner_epoch);
            let batch = reopen_batch(&ctx, runtime, &agent, tombstones, started_ms);
            let dispatch = retained_dispatch_fixture_scope(
                dispatch_store,
                &ctx,
                worker.dispatch_retained_reopen(
                    dispatch_store,
                    &ctx,
                    &reviving,
                    &handle,
                    &observed,
                    batch,
                ),
            );
            let (reply, renewed) = tokio::time::timeout(Duration::from_secs(15), async {
                tokio::join!(
                    dispatch,
                    adapter.before_releasing_reply(async {
                        let renew_store = if peer { &local } else { dispatch_store };
                        let phases = renew_store.sandbox_phases("reviving");
                        let renewed_at = phases.server_time_ms().await.unwrap();
                        assert!(renewed_at < original_expiry);
                        let Confirmed::Applied(renewed) = phases
                            .renew_operation_lease(&ctx, renewed_at)
                            .await
                            .unwrap()
                        else {
                            panic!("the held receiver must renew the same claim");
                        };
                        assert_eq!(renewed.owner_member, ctx.lease.owner_member);
                        assert_eq!(renewed.op_fence, ctx.lease.op_fence);
                        assert_eq!(renewed.op_id, ctx.lease.op_id);
                        assert_eq!(renewed.deadline_at_ms, ctx.lease.deadline_at_ms);
                        assert!(renewed.lease_until_ms > original_expiry);
                        while phases.server_time_ms().await.unwrap() <= original_expiry {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        renewed
                    })
                )
            })
            .await
            .expect("the receiver must remain held across the original lease expiry");
            let publish_ms = phases.server_time_ms().await.unwrap();
            assert!(publish_ms > original_expiry && publish_ms < renewed.lease_until_ms);
            let current = dispatch_store
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(current.lease, renewed);
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                reply.unwrap().publish(
                    dispatch_store,
                    &current,
                    publish_ms,
                    &layer2_core::now_rfc3339(),
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(result, Confirmed::Applied(()));
            assert_eq!(adapter.executions(), 1);
            let resumed = remote.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(resumed.id, agent.id);
            assert_eq!(resumed.status, AgentStatus::Ready);
            assert_eq!(resumed.worktree_id, agent.worktree_id);
            assert_eq!(
                resumed.conversation.conversation_id,
                agent.conversation.conversation_id
            );
            let active = remote.get_sandbox(&reviving.id).await.unwrap().unwrap();
            assert_eq!(active.status, SandboxStatus::Active);
            assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
            database.drop().await.unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_owner_delete_fences_a_held_peer_reopen() {
        fenced_delete_during_reopen(true).await;
    }
}
