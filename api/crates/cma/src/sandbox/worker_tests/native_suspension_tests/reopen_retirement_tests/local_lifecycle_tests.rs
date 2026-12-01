use super::*;
use layer2_core::sandbox::store::SandboxStore;

mod dispatch;

mod b5_reopen_mongo {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, TimeoutPersistence};
    use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::{
        complete_c1b_retained_revive, retained_worker,
    };
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::seed_accepted_mint;
    use crate::store::MongoSandboxStore;
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Document};

    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::sandbox::worker::fenced_timeout::RollbackCause;

    #[derive(Clone, Copy, Debug)]
    enum HeldOutcome {
        RenewLocal,
        RenewPeer,
        RetirePeer,
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_peer_and_local_reopen_follow_renewals_past_old_deadlines() {
        for outcome in [HeldOutcome::RenewLocal, HeldOutcome::RenewPeer] {
            held_reopen(outcome).await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_owner_delete_fences_a_held_peer_reopen() {
        held_reopen(HeldOutcome::RetirePeer).await;
    }

    async fn held_reopen(outcome: HeldOutcome) {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let reader = MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap();
        let store = Arc::new(store);
        let at = layer2_core::now_rfc3339();
        let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
        if matches!(outcome, HeldOutcome::RetirePeer) {
            seed_accepted_mint(&database, &reviving, "fixture-reopen-mint").await;
        }
        let selected = doc! {"_id": reviving.id.as_str()};
        let parents = database.collection::<Document>("sandboxes");
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let phases = reader.sandbox_phases("reviving");
        let now_ms = phases.server_time_ms().await.unwrap();
        let old_expiry = now_ms + 3_000;
        let short = parents
            .update_one(
                selected.clone(),
                doc! {"$set": {"op_lease.lease_until_ms": old_expiry}},
            )
            .await
            .unwrap();
        assert_eq!(short.modified_count, 1);
        let ctx = reader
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
        let batch = SandboxWorker::retained_reopen_fixture_batch(
            &ctx.lease, runtime, &agent, tombstones, now_ms,
        );
        let during_reply = async {
            if matches!(outcome, HeldOutcome::RetirePeer) {
                let accepted = reader
                    .seal_retirement(&RetireRequest {
                        sandbox_id: &reviving.id,
                        owner: &reviving.owner,
                        op_id: "fixture-owner-retire",
                        member: "fixture-peer",
                        now_ms: phases.server_time_ms().await.unwrap(),
                    })
                    .await
                    .unwrap();
                assert!(matches!(accepted, RetirementOutcome::Sealed(_)));
                assert_eq!(accepted.receipt().op_fence, ctx.lease.op_fence + 1);
            } else {
                let owner = if matches!(outcome, HeldOutcome::RenewLocal) {
                    &*store
                } else {
                    &reader
                };
                let Confirmed::Applied(renewed) = owner
                    .sandbox_phases("reviving")
                    .renew_operation_lease(&ctx, phases.server_time_ms().await.unwrap())
                    .await
                    .unwrap()
                else {
                    panic!("current authority must renew");
                };
                assert_eq!(renewed.op_id, ctx.lease.op_id);
                assert_eq!(renewed.op_fence, ctx.lease.op_fence);
                assert_eq!(renewed.owner_member, ctx.lease.owner_member);
                assert_eq!(renewed.deadline_at_ms, ctx.lease.deadline_at_ms);
                assert!(renewed.lease_until_ms > old_expiry);
                let remaining = old_expiry.saturating_sub(phases.server_time_ms().await.unwrap());
                tokio::time::sleep(Duration::from_millis(
                    u64::try_from(remaining.max(0)).unwrap() + 10,
                ))
                .await;
            }
            phases.server_time_ms().await.unwrap()
        };
        let (result, finished_at) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch),
                adapter.before_releasing_reply(during_reply),
            )
        })
        .await
        .unwrap();
        assert_eq!(adapter.executions(), 1);
        let dispatch = result.unwrap();
        let published = dispatch
            .publish(&store, &ctx, finished_at, &layer2_core::now_rfc3339())
            .await
            .unwrap();
        let current = reader.get_sandbox(&reviving.id).await.unwrap().unwrap();
        let child = reader.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(child.worktree_id, agent.worktree_id);
        assert_eq!(
            child.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(current.lifecycle.home, reviving.lifecycle.home);
        if matches!(outcome, HeldOutcome::RetirePeer) {
            assert!(matches!(
                published,
                Confirmed::StaleFence | Confirmed::Superseded
            ));
            assert_eq!(current.status, SandboxStatus::Retiring);
            assert_eq!(child.status, AgentStatus::Deleted);
            let agents = database.collection::<Document>("agents");
            assert!(agents
                .find_one(doc! {"_id": agent.id.as_str(), "runtime_attachment": {"$exists": true}})
                .await
                .unwrap()
                .is_none());
        } else {
            assert!(finished_at > old_expiry);
            assert_eq!(published, Confirmed::Applied(()));
            assert_eq!(current.status, SandboxStatus::Active);
            assert_eq!(child.status, AgentStatus::Ready);
        }
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_failed_reopen_can_be_preempted_by_public_retirement() {
        use layer2_core::sandbox::lifecycle::OpExecPhase;

        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let (reviving, _, agent, _, _) = store
            .admit_reopen_fixture(&layer2_core::now_rfc3339())
            .await;
        seed_accepted_mint(&database, &reviving, "fixture-reopen-mint").await;
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let phases = store.sandbox_phases("reviving");
        let ctx = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            phases
                .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::EffectRefused)
        );
        let blocked = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(blocked.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(blocked.lease.deadline_at_ms, ctx.lease.deadline_at_ms);
        let now_ms = phases.server_time_ms().await.unwrap();
        let foreign = layer2_core::SubjectId::new("fixture-foreign-owner");
        let request = RetireRequest {
            sandbox_id: &reviving.id,
            owner: &reviving.owner,
            op_id: "fixture-owner-retire",
            member: "fixture-manager",
            now_ms,
        };
        assert_eq!(
            store
                .seal_retirement(&RetireRequest {
                    owner: &foreign,
                    ..request
                })
                .await
                .unwrap_err(),
            SandboxStoreError::NotFound
        );
        let accepted = store.seal_retirement(&request).await.unwrap();
        assert!(matches!(accepted, RetirementOutcome::Sealed(_)));
        assert_eq!(accepted.receipt().op_fence, blocked.lease.op_fence + 1);
        let parent = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(parent.status, SandboxStatus::Retiring);
        assert_eq!(parent.lifecycle.home, reviving.lifecycle.home);
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().unwrap().status,
            AgentStatus::Deleted
        );
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_old_revive_admission_does_not_expire_a_fresh_reopen_phase() {
        for with_conversation in [true, false] {
            let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
            let store = Arc::new(store);
            let at = layer2_core::now_rfc3339();
            let (mut reviving, child) = if with_conversation {
                let (sandbox, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
                (sandbox, Some((agent, tombstones)))
            } else {
                let paused = store
                    .seed_retained_paused_sandbox("fixture-empty-reopen")
                    .await;
                let reviving = store
                    .admit_provided_credential_revive_fixture(&paused, &at)
                    .await;
                (reviving, None)
            };
            let phases = store.sandbox_phases("reviving");
            let now_ms = phases.server_time_ms().await.unwrap();
            let deadline = now_ms + 30_000;
            let rows = database.collection::<Document>("sandboxes");
            let shortened = rows
                .update_one(
                    doc! { "_id": reviving.id.as_str() },
                    doc! { "$set": { "op_lease.deadline_at_ms": deadline } },
                )
                .await
                .unwrap();
            assert_eq!(shortened.modified_count, 1);
            let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
            let ctx = store
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(ctx.lease.deadline_at_ms, deadline);
            assert!(ctx.lease.lease_until_ms > now_ms);
            reviving.hydrate_operation_lease(Some(ctx.lease.clone()));
            let active = if let Some((agent, tombstones)) = child {
                let home = reviving.retained_home_recovery().unwrap();
                let binding = reviving.retained_runtime_binding().unwrap();
                let handle = RuntimeHandle::new(binding.runtime_id.clone());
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
                let batch = SandboxWorker::retained_reopen_fixture_batch(
                    &ctx.lease, runtime, &agent, tombstones, now_ms,
                );
                let observed = adapter.status().unwrap();
                let (reply, ()) = tokio::time::timeout(Duration::from_secs(10), async {
                    tokio::join!(
                        worker.dispatch_retained_reopen(
                            &store, &ctx, &reviving, &handle, &observed, batch
                        ),
                        adapter.before_releasing_reply(async {}),
                    )
                })
                .await
                .unwrap();
                assert_eq!(
                    reply
                        .unwrap()
                        .publish(&store, &ctx, now_ms, &at)
                        .await
                        .unwrap(),
                    Confirmed::Applied(()),
                );
                let reopened = store.get_agent(&agent.id).await.unwrap().unwrap();
                assert_eq!(reopened.status, AgentStatus::Ready);
                assert_eq!(
                    reopened.conversation.conversation_id,
                    agent.conversation.conversation_id
                );
                store.get_sandbox(&reviving.id).await.unwrap().unwrap()
            } else {
                complete_c1b_retained_revive(store.clone(), &ctx, &reviving).await
            };
            assert_eq!(active.status, SandboxStatus::Active);
            assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
            database.drop().await.unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_reopen_retries_keep_the_first_attempts_deadline() {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let (reviving, _, _, _, _) = store
            .admit_reopen_fixture(&layer2_core::now_rfc3339())
            .await;
        let phases = store.sandbox_phases("reviving");
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let original = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let now_ms = phases.server_time_ms().await.unwrap();
        let deadline = original.lease.deadline_at_ms;
        let mut current = original.clone();
        for expected_attempt in 1..=2 {
            assert_eq!(
                phases.schedule_retry(&current, now_ms).await.unwrap(),
                Confirmed::Applied(())
            );
            let retried = store
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(retried.attempt, expected_attempt);
            assert_eq!(retried.lease, original.lease);
            assert_eq!(retried.keys(), original.keys());
            current = retried;
        }
        assert_eq!(
            phases
                .schedule_retry(&current, deadline + 1)
                .await
                .unwrap_err(),
            SandboxStoreError::InvalidTransaction("retry exceeds the hard deadline")
        );
        assert_eq!(
            store
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap(),
            Some(current)
        );
        assert_eq!(
            store
                .get_sandbox(&reviving.id)
                .await
                .unwrap()
                .unwrap()
                .lifecycle
                .home,
            reviving.lifecycle.home
        );
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_peer_reopen_stops_when_the_original_claim_expires() {
        use layer2_core::sandbox::agent_io::AgentCommandStore;
        use layer3_adapter::AdapterError;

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
