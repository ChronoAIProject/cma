use super::*;
use crate::agent_manager::relay::tests::{acquire, cluster};
use crate::sandbox::worker_tests::owned_reopen_tests::workers_with_renewal;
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

async fn ready_on_wall_clock(fixture: &Fixture, mut reopening: Sandbox) -> (Sandbox, SystemTime) {
    // The lifecycle fixture advances a logical worker clock in six-second
    // steps. Start this claim on wall time so a 15-second lease is really short.
    let now = SystemTime::now();
    let before = reopening.revision;
    reopening.work.ready_at = rfc3339_at(now);
    reopening.revision += 1;
    fixture
        .harness
        .store
        .save_sandbox(before, reopening.clone())
        .await
        .unwrap();
    (reopening, now)
}

#[tokio::test]
async fn issue_1164_idle_pause_failed_revive_and_public_retire() {
    for _ in 0..2 {
        let (fixture, reopening, agent, mut now) =
            retained_reopen_tests::restored_reopen_after_pause(true).await;
        let app = router(&fixture);
        fixture.backend.reject_reopen.store(true, Ordering::SeqCst);
        let started = std::time::Instant::now();
        now += Duration::from_secs(6);
        fixture.step(&reopening.id, now, &runtime_image()).await;
        let failed = fixture.harness.stored(&reopening.id).await;
        let result = public_call(&app, &failed.id, Method::GET, "owner", StatusCode::OK).await;
        assert_eq!(failed.status, SandboxStatus::Failed);
        assert_eq!(failed.lifecycle.home, reopening.lifecycle.home);
        assert_eq!(result["lifecycle"]["result"]["code"], "lifecycle_failed");
        assert_eq!(
            result["lifecycle"]["result"]["actions"],
            serde_json::json!(["observe", "retire"])
        );
        eprintln!(
            "ConversationReopen -> Failed (lifecycle_failed) logical=6s wall={}ms",
            started.elapsed().as_millis()
        );
        let started = std::time::Instant::now();
        public_call(
            &app,
            &failed.id,
            Method::DELETE,
            "other",
            StatusCode::NOT_FOUND,
        )
        .await;
        let receipt = tokio::time::timeout(
            Duration::from_secs(3),
            public_call(
                &app,
                &failed.id,
                Method::DELETE,
                "owner",
                StatusCode::ACCEPTED,
            ),
        )
        .await
        .unwrap();
        assert_eq!(receipt["status"], "retiring");
        eprintln!(
            "owner DELETE 202 Retiring wall={}ms",
            started.elapsed().as_millis()
        );
        retire_and_prove(&fixture, &failed, &agent, now).await;
        let retired = fixture.harness.stored(&failed.id).await;
        eprintln!("Retired, Agent Stopped, claim and runtime inventory empty, one effective delete, wall={}ms", started.elapsed().as_millis());
        assert_eq!(retired.status, SandboxStatus::Retired);
    }
}

#[tokio::test]
async fn issue_1164_owner_delete_fences_a_held_peer_reopen() {
    let (fixture, reopening, agent, retirement_clock) =
        retained_reopen_tests::restored_reopen().await;
    let (reopening, now) = ready_on_wall_clock(&fixture, reopening).await;
    let (ownership, replicas) = cluster(2).await;
    let (owner, _) = acquire(&ownership, &replicas, &agent.id).await;
    let workers = workers_with_renewal(&fixture.harness, &replicas, true);
    let caller = workers[(owner + 1) % replicas.len()].0.clone();
    fixture.backend.hold_reopen.store(true, Ordering::SeqCst);
    let id = reopening.id.clone();
    let running = tokio::spawn(async move { caller.run_one(&id, now).await });
    tokio::time::timeout(
        Duration::from_secs(3),
        fixture.backend.reopen_entered.notified(),
    )
    .await
    .unwrap();
    let app = router(&fixture);
    let reply = tokio::time::timeout(
        Duration::from_secs(3),
        public_call(
            &app,
            &reopening.id,
            Method::DELETE,
            "owner",
            StatusCode::ACCEPTED,
        ),
    )
    .await
    .unwrap();
    assert_eq!(reply["status"], "retiring");
    fixture.backend.reopen_release.notify_one();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .unwrap()
            .unwrap(),
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        fixture
            .harness
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );
    // The peer claim uses wall time. Resume the fixture clock for retirement
    // so Stop cannot publish before the durable Open receipt.
    retire_and_prove(&fixture, &reopening, &agent, retirement_clock.max(now)).await;
}

mod k1_mongo {
    mod renewal;
    use super::super::k1_mongo::{fenced_delete_during_reopen, fenced_refused_reopen_then_retire};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_idle_pause_failed_revive_and_public_retire() {
        for _ in 0..2 {
            fenced_refused_reopen_then_retire(true).await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_owner_delete_fences_a_held_peer_reopen() {
        fenced_delete_during_reopen(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn issue_1164_peer_and_local_reopen_follow_renewals_past_old_deadlines() {
        renewal::reopen_with_renewal(false).await;
        renewal::reopen_with_renewal(true).await;
    }
}

mod b5_reopen_mongo {
    use super::*;

    /// Build an operand in this short-lived frame and pin it, so the scenario's
    /// poll frame keeps only the pointer. Boxing inside an async caller would
    /// still reserve the construction temporary on that caller's stack.
    fn boxed<'a, F>(
        construct: impl FnOnce() -> F,
    ) -> futures_util::future::LocalBoxFuture<'a, F::Output>
    where
        F: std::future::Future + 'a,
    {
        Box::pin(construct())
    }

    /// Place an already pinned dispatch in the receiver scope after its
    /// synthetic provider Resume.
    fn dispatch_placed<'a, T: 'a>(
        store: &'a crate::store::MongoSandboxStore,
        claim: &'a crate::sandbox::worker::fenced_timeout::OperationContext,
        effect: futures_util::future::LocalBoxFuture<'a, T>,
    ) -> futures_util::future::LocalBoxFuture<'a, T> {
        use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_dispatch_fixture_scope;

        Box::pin(retained_dispatch_fixture_scope(store, claim, effect))
    }

    /// Join two pinned operands in a pinned phase of their own.
    fn joined<'a, A: 'a, B: 'a>(
        left: futures_util::future::LocalBoxFuture<'a, A>,
        right: futures_util::future::LocalBoxFuture<'a, B>,
    ) -> futures_util::future::LocalBoxFuture<'a, (A, B)> {
        Box::pin(async move { tokio::join!(left, right) })
    }

    /// Bound a pinned phase without inlining the timer into the scenario.
    fn bounded<'a, T: 'a>(
        limit: std::time::Duration,
        effect: futures_util::future::LocalBoxFuture<'a, T>,
    ) -> futures_util::future::LocalBoxFuture<'a, std::result::Result<T, tokio::time::error::Elapsed>>
    {
        Box::pin(tokio::time::timeout(limit, effect))
    }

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
        let expected_agent = readback.get_agent(&agent.id).await.unwrap().unwrap();
        let admitted_child_lease = expected_agent
            .operation_lease()
            .expect("admit_reopen_fixture must hydrate the child ReviveSandbox lease");
        assert_eq!(admitted_child_lease.op_id, ctx.lease.op_id);
        assert_eq!(
            admitted_child_lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::ReviveSandbox
        );
        assert_eq!(admitted_child_lease.op_fence, 1);
        assert_eq!(admitted_child_lease.op_fence, ctx.lease.op_fence);
        assert_eq!(admitted_child_lease.owner_member, ctx.lease.owner_member);
        assert_eq!(expected_agent.operation_fence(), 1);
        assert_eq!(expected_agent.operation_fence(), ctx.lease.op_fence);
        let mut hydrated_agent = agent.clone();
        hydrated_agent.hydrate_operation_lease(expected_agent.operation_lease().cloned());
        assert_eq!(expected_agent, hydrated_agent);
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
        // Pin the dispatch before the receiver scope takes it, and both race
        // operands before the bounded join, so this frame keeps only pointers.
        let dispatch = boxed(|| {
            worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch())
        });
        let dispatch = dispatch_placed(&store, &ctx, dispatch);
        let expiry = boxed(|| {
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
        });
        let (dispatched, expired) = bounded(Duration::from_secs(10), joined(dispatch, expiry))
            .await
            .expect("the peer must expire the lease while the admitted batch reply is held");
        assert_eq!(
            boxed(|| dispatched.unwrap().publish(&store, &ctx, now_ms, &at))
                .await
                .unwrap(),
            Confirmed::Superseded
        );

        // The same operation, fence and batch payload must be refused before a second receiver call.
        let retry = boxed(|| {
            worker.dispatch_retained_reopen(&readback, &ctx, &reviving, &handle, &observed, batch())
        });
        let retry = bounded(Duration::from_secs(2), retry)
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
        assert_eq!(
            readback.get_agent(&agent.id).await.unwrap(),
            Some(expected_agent)
        );
        let command_id = &command.receipt.envelope.command_id;
        let parked = readback.get_command(command_id).await.unwrap();
        assert_eq!(parked, Some(command));
        client.database(&name).drop().await.unwrap();
    }
}
