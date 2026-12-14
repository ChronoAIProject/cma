use super::*;
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;

#[tokio::test(start_paused = true)]
async fn native_create_retry_observation_failure_keeps_ordinary_delay_even_after_pending() {
    use crate::sandbox::home_native::{next, INITIAL_CREATE_ASSIGNMENT};

    for prior_pending in [false, true] {
        for stalled in [false, true] {
            let h = Harness::new(vec![], 0, Duration::from_secs(60)).await;
            let created = h.create().await;
            let pools = pools(&h, &[]);
            let (adapter, mut parent) = pending_assignment(&h, &created, pools.clone()).await;
            pools.observation.set_delay(Duration::from_millis(100));
            let fail_read = || {
                if stalled {
                    pools.stall_observe.store(true, Ordering::SeqCst);
                } else {
                    *pools.observe_error.lock().unwrap() =
                        Some(AdapterError::Unavailable("transport".into()));
                }
            };
            if !prior_pending {
                fail_read();
            }
            let worker = cold_worker(&h, pools.clone(), true);
            let now = start_time(&created);
            let original = h.stored(&created.id).await.lifecycle.home;
            assert!(original
                .as_ref()
                .unwrap()
                .native_pool
                .as_ref()
                .unwrap()
                .claim
                .is_some());
            let observe = INITIAL_CREATE_ASSIGNMENT.scope(
                true,
                next(&adapter, parent.lifecycle.home.as_deref().unwrap()),
            );
            let inject = async {
                if prior_pending {
                    tokio::time::timeout(Duration::from_secs(1), pools.observed.notified())
                        .await
                        .expect("the first observation must return Pending");
                    fail_read();
                }
            };
            let (result, ()) = tokio::join!(observe, inject);
            let delay = worker.native_retry_delay_for_test(&parent, result.unwrap_err());
            assert_eq!(delay, Duration::from_secs(30));
            let lease = parent.work.lease.clone().unwrap();
            parent
                .work
                .retry(&lease.holder, lease.fence, rfc3339_at(now + delay))
                .unwrap();
            parent.revision += 1;
            h.store
                .save_sandbox(parent.revision - 1, parent)
                .await
                .unwrap();
            let stored = h.stored(&created.id).await;
            assert_eq!(
                stored.work.ready_at,
                rfc3339_at(now + Duration::from_secs(30))
            );
            assert_eq!(stored.lifecycle.home, original);
            assert_eq!(stored.work.attempts, 1);
            assert_eq!(call_count(&pools, "claim"), 1);
            assert_eq!(call_count(&pools, "adopt"), 0);
            assert_eq!(call_count(&pools, "reclaim"), 0);
            pools.stall_observe.store(false, Ordering::SeqCst);
            pools.pending_claim.store(false, Ordering::SeqCst);
            let retry = now + delay;
            let mut parent = h
                .store
                .claim_sandbox_work(
                    &created.id,
                    "successor",
                    rfc3339_at(retry),
                    rfc3339_at(retry + Duration::from_secs(60)),
                )
                .await
                .unwrap()
                .unwrap();
            // Persist the assigned Claim before adopting its Home.
            for _ in 0..2 {
                let home = next(&adapter, parent.lifecycle.home.as_deref().unwrap())
                    .await
                    .unwrap()
                    .unwrap();
                parent.lifecycle.home = Some(Box::new(home));
                parent.revision += 1;
                h.store
                    .save_sandbox(parent.revision - 1, parent.clone())
                    .await
                    .unwrap();
            }
            let material = h.credentials.issue(&parent, 1, retry).await.unwrap();
            parent.credential.current = Some(material.authority.clone());
            parent.runtime = Some(
                SandboxWorker::bootstrap_fixture_runtime(
                    &adapter,
                    &mut parent,
                    material,
                    Default::default(),
                    rfc3339_at(retry),
                )
                .await,
            );
            parent.credential.key_generation = 1;
            parent.credential.delivered = true;
            parent.lifecycle.runtime_generation_high_water = 1;
            parent.revision += 1;
            h.store
                .save_sandbox(parent.revision - 1, parent)
                .await
                .unwrap();
            let recovered = h.stored(&created.id).await;
            let claim = &recovered
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .native_pool
                .as_ref()
                .unwrap()
                .claim;
            assert_eq!(
                claim.as_ref().unwrap().uid,
                original.unwrap().native_pool.unwrap().claim.unwrap().uid
            );
            assert!(recovered.runtime.is_some());
            assert_eq!(call_count(&pools, "claim"), 1);
            assert_eq!(call_count(&pools, "adopt"), 1);
        }
    }
}

struct RetryTiming {
    started_at_ms: i64,
    observed_at_ms: i64,
    due_at_ms: i64,
    projected_due_at_ms: i64,
}

struct NumberedRetry {
    cold: ColdFixture,
    pools: Arc<Pools>,
}

impl NumberedRetry {
    async fn open() -> Self {
        let cold = ColdFixture::open(Vec::new(), None).await;
        let pools = pools_with_store(Arc::new(cold.mongo.store.clone()), &[]);
        Self { cold, pools }
    }

    fn worker(&self) -> Arc<SandboxWorker> {
        let image = Pools::binding(&layer3_adapter::HomeVolumeRequest {
            volume_id: "test-home".into(),
            sandbox_id: self.cold.context.sandbox_id.to_string(),
            policy: crate::sandbox::worker_tests::home_tests::home_policy(),
            scope: None,
        })
        .spec
        .image
        .uri;
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri.clone_from(&image);
        let adapter = Arc::new(
            CodexAdapter::with_backend(
                Backend {
                    pools: self.pools.clone(),
                    backend: self.cold.harness.backend.clone(),
                },
                spec,
            )
            .with_home_volumes(self.pools.clone()),
        );
        let policy = layer3_adapter::HomeVolumePolicy {
            mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: String::new(),
            template_generation: String::new(),
        };
        let config = SandboxWorkerConfig::new(
            &self.cold.context.lease.owner_member,
            "test",
            image,
            self.cold.harness.policy.clone(),
        )
        .with_home_policy(Some(policy))
        .with_native_create_retry(true);
        SandboxWorker::new(
            self.cold.harness.worker_dependencies(
                Arc::new(self.cold.mongo.store.clone()),
                adapter,
                self.cold.harness.credentials.clone(),
            ),
            config,
        )
    }

    async fn stored(&self) -> Sandbox {
        self.cold.read().await
    }

    async fn schedule_retry(&self, pending: bool) -> RetryTiming {
        use crate::sandbox::worker::fenced_timeout::{
            FencedTimeoutGuard, Outcome, PhaseBError, QuiescenceProof,
        };
        use std::sync::atomic::AtomicI64;

        let store = &self.cold.mongo.store;
        let phases = store.sandbox_phases("provisioning");
        let worker = self.worker();
        let started_at = phases.server_time_ms().await.unwrap();
        let started = Instant::now();
        let last_clock_read = AtomicI64::new(started_at);
        let projected_target = AtomicI64::new(0);
        let clock = || {
            let now = started_at + i64::try_from(started.elapsed().as_millis()).unwrap();
            last_clock_read.store(now, Ordering::SeqCst);
            now
        };
        assert_eq!(
            FencedTimeoutGuard::new(&phases, &clock)
                .run(
                    &self.cold.context,
                    async {
                        let result = self.cold.execute(&worker).await;
                        let Err(PhaseBError::RetryNativeHomeAt { ready_at, class }) = &result
                        else {
                            panic!("expected a typed native Home observation deadline");
                        };
                        assert_eq!(class.is_some(), pending);
                        let projected =
                            started_at + i64::try_from((*ready_at - started).as_millis()).unwrap();
                        projected_target.store(projected, Ordering::SeqCst);
                        result
                    },
                    async |_| panic!("provider observation must leave Create executing"),
                    async |_| panic!("an unresolved Claim cannot publish Active"),
                    async |_: QuiescenceProof, _| panic!("provider retry cannot publish rollback"),
                )
                .await
                .unwrap(),
            Outcome::RetryScheduled,
        );
        let row = self
            .cold
            .mongo
            .rows
            .find_one(mongodb::bson::doc! {"_id": self.cold.context.sandbox_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        // The scheduler's admitted-operation read only returns due work.
        let confirmed: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(confirmed.op_id, self.cold.context.lease.op_id);
        assert_eq!(confirmed.op_fence, self.cold.context.lease.op_fence);
        assert_eq!(confirmed.phase, self.cold.context.lease.phase);
        assert_eq!(
            u64::try_from(row.get_i64("owner_epoch").unwrap()).unwrap(),
            self.cold.context.owner_epoch
        );
        assert_eq!(row.get_i64("op_attempt").unwrap(), 1);
        assert_eq!(
            u64::try_from(row.get_i64("runtime_generation").unwrap()).unwrap(),
            self.cold.context.runtime_generation
        );
        RetryTiming {
            started_at_ms: started_at,
            observed_at_ms: last_clock_read.load(Ordering::SeqCst),
            due_at_ms: row.get_i64("op_retry_at_ms").unwrap(),
            projected_due_at_ms: projected_target.load(Ordering::SeqCst),
        }
    }

    async fn read_claim(&self) -> crate::sandbox::worker::fenced_timeout::OperationContext {
        self.cold
            .mongo
            .store
            .read_admitted_sandbox_operation(
                &self.cold.context.sandbox_id,
                layer2_core::sandbox_shard_id(self.cold.context.sandbox_id.as_str()),
            )
            .await
            .unwrap()
            .unwrap()
    }

    async fn recover(&mut self, due_at: i64) -> Sandbox {
        use crate::sandbox::worker::fenced_timeout::Confirmed;

        let store = &self.cold.mongo.store;
        let phases = store.sandbox_phases("provisioning");
        let delay = (due_at - phases.server_time_ms().await.unwrap()).max(0);
        tokio::time::sleep(Duration::from_millis(delay as u64 + 5)).await;
        let mut claim = self.read_claim().await;
        assert_eq!(claim.attempt, self.cold.context.attempt + 1);
        if claim.lease.lease_until_ms <= phases.server_time_ms().await.unwrap() {
            let original = claim.clone();
            let Confirmed::Applied(successor) = phases
                .claim_expired_operation(&claim, "retry-successor", claim.owner_epoch + 1)
                .await
                .unwrap()
            else {
                panic!("due native Create must reacquire the expired lease");
            };
            assert_eq!(successor.lease.op_id, original.lease.op_id);
            assert_eq!(
                successor.lease.originating_fence(),
                original.lease.originating_fence(),
            );
            assert!(successor.lease.op_fence > original.lease.op_fence);
            assert_eq!(successor.attempt, original.attempt);
            claim = successor;
        }
        self.cold.context = self.cold.stage_execution_lease(&claim).await;
        let worker = self.worker();
        let receipt = self.cold.execute(&worker).await.unwrap();
        assert_eq!(
            store
                .commit_cold_create(
                    &self.cold.context,
                    &self.cold.custody,
                    receipt,
                    &layer2_core::now_rfc3339(),
                )
                .await
                .unwrap(),
            Confirmed::Applied(()),
        );
        self.stored().await
    }
}

fn assert_retry_window(timing: &RetryTiming, pending: bool) {
    let RetryTiming {
        started_at_ms,
        observed_at_ms,
        due_at_ms,
        projected_due_at_ms,
    } = *timing;
    assert!(due_at_ms.abs_diff(projected_due_at_ms) <= 1);
    if pending {
        // A verified Pending observation chooses a one-second deadline before
        // the concurrent mint finishes. Mongo keeps that original deadline.
        assert!((started_at_ms + 1_000..=observed_at_ms + 1_000).contains(&due_at_ms));
    } else {
        // The provider cadence starts inside the DB-backed dispatch scope.
        // Subtract the observation time and allow one scheduler tick for entry.
        assert!(
            (started_at_ms + 30_000..started_at_ms + 30_250).contains(&due_at_ms),
            "ordinary retry due={due_at_ms}, start={started_at_ms}, observation={observed_at_ms}"
        );
    }
}

fn assert_original_claim(parent: &Sandbox, pools: &Pools) -> NativePoolClaim {
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    assert!(parent.runtime.is_none());
    let home = parent.lifecycle.home.as_ref().unwrap();
    let native = home.native_pool.as_ref().unwrap();
    let original = native.claim.as_ref().unwrap();
    assert_eq!(Some(original), pools.claim.lock().unwrap().as_ref());
    assert_eq!(original.request.home, home.request);
    assert!(home.receipt.is_none() && !home.released);
    assert!(native.cleanup.is_none() && !native.cleaned);
    assert_eq!(call_count(pools, "claim"), 1);
    assert_eq!(call_count(pools, "adopt"), 0);
    assert_eq!(call_count(pools, "reclaim"), 0);
    original.clone()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_publishes_due_time_from_typed_observation_result() {
    for (error, pending) in [
        (pending_deadline(), true),
        (
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut),
            false,
        ),
        (AdapterError::Unavailable("transport".into()), false),
    ] {
        let fixture = NumberedRetry::open().await;
        fixture.pools.pending_claim.store(true, Ordering::SeqCst);
        *fixture.pools.observe_error.lock().unwrap() = Some(error);
        assert_retry_window(&fixture.schedule_retry(pending).await, pending);
        assert_original_claim(&fixture.stored().await, &fixture.pools);
        fixture.cold.mongo.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_home_observation_outcomes_publish_due_time_without_changing_authority()
{
    for (error, pending) in [
        (pending_deadline(), true),
        (
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut),
            false,
        ),
        (
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Inactive),
            false,
        ),
        (AdapterError::Unavailable("transport".into()), false),
    ] {
        let mut fixture = NumberedRetry::open().await;
        *fixture.pools.adopt_error.lock().unwrap() = Some(error);
        let timing = fixture.schedule_retry(pending).await;
        assert_retry_window(&timing, pending);
        let original = assert_original_claim(&fixture.stored().await, &fixture.pools);
        assert_eq!(original.sandbox_name.as_deref(), Some("warm-member"));

        let recovered = fixture.recover(timing.due_at_ms).await;
        assert_eq!(recovered.status, SandboxStatus::Active);
        let authority = recovered
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_ref()
            .unwrap();
        assert_eq!(authority.claim, original);
        assert_eq!(authority.sandbox_uid, "member-uid");
        assert_eq!(authority.pvc_uid, "pvc-uid");
        assert_eq!(call_count(&fixture.pools, "claim"), 1);
        assert_eq!(call_count(&fixture.pools, "adopt"), 1);
        fixture.cold.mongo.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_delayed_assignment_keeps_deadline_provenance() {
    for pending in [true, false] {
        let fixture = NumberedRetry::open().await;
        fixture.pools.pending_claim.store(true, Ordering::SeqCst);
        let drive_cutoff = async {
            fixture.pools.observed.notified().await;
            let trace = &fixture.pools.observation;
            assert_eq!(trace.started_reads(), 1);
            assert_eq!(trace.active_reads(), 0);

            tokio::time::pause();
            let advance_from = Instant::now();
            if !pending {
                fixture.pools.stall_observe.store(true, Ordering::SeqCst);
                // Let the next scheduled poll enter the provider with time
                // frozen well before the assignment timeout.
                let cadence_step = Duration::from_millis(300);
                tokio::time::advance(cadence_step).await;
                trace.wait_until_started(2).await;
                assert_eq!(Instant::now(), advance_from + cadence_step);
                assert_eq!(trace.active_reads(), 1);
                assert_eq!(call_count(&fixture.pools, "observe"), 1);
            }

            // Cross the deadline after proving which read, if any, is in flight.
            let cutoff_passed = advance_from + Duration::from_secs(5);
            tokio::time::advance(cutoff_passed.duration_since(Instant::now())).await;
            tokio::time::resume();
        };
        let timing = {
            let mut retry = std::pin::pin!(fixture.schedule_retry(pending));
            tokio::select! {
                biased;
                () = drive_cutoff => {}
                _ = &mut retry => panic!("the retry resolved before the test advanced the cutoff"),
            }
            retry.await
        };
        assert_eq!(
            fixture.pools.observation.started_reads(),
            if pending { 1 } else { 2 }
        );
        assert_eq!(fixture.pools.observation.active_reads(), 0);
        assert_eq!(call_count(&fixture.pools, "observe"), 1);
        let observation_ms = timing.observed_at_ms - timing.started_at_ms;
        assert!((5_000..6_000).contains(&observation_ms));
        let due_after_seconds = (timing.due_at_ms - timing.started_at_ms) / 1_000;
        assert_eq!(due_after_seconds, if pending { 6 } else { 30 });
        assert_retry_window(&timing, pending);
        assert_original_claim(&fixture.stored().await, &fixture.pools);
        fixture.cold.mongo.drop_database().await;
    }
}
