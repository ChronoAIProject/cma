use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, OperationContext, Outcome, QuiescenceProof,
};
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use crate::store::MongoSandboxStore;
use crate::warm_pools::tests::runtime_pointer::released_source::{Call, ControlledSource};
use layer3_adapter::{ReleasedRuntime, ReleasedRuntimeSource};

#[path = "native_pool_release_admission/durable.rs"]
mod durable;

fn release(revision: u64, digest: char) -> ReleasedRuntime {
    ReleasedRuntime {
        lane_revisions: None,
        revision,
        agent: format!(
            "registry.example/runtime@sha256:{}",
            digest.to_string().repeat(64)
        ),
        machine: None,
    }
}

fn recording_numbered_pools(store: &MongoSandboxStore, failures: &[&'static str]) -> Arc<Pools> {
    let mut pools = pools_with_store(Arc::new(store.clone()), failures);
    Arc::get_mut(&mut pools).unwrap().released_selections = Some(Mutex::new(vec![]));
    pools
}

fn numbered_released_worker(
    harness: &Harness,
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    pools: Arc<Pools>,
    source: Arc<dyn ReleasedRuntimeSource>,
) -> Arc<SandboxWorker> {
    let config = SandboxWorkerConfig::new(
        &ctx.lease.owner_member,
        "test",
        runtime_image(),
        harness.policy.clone(),
    )
    .with_home_policy(Some(home_tests::home_policy()))
    .with_released_runtime(source);
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: harness.backend.clone(),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(pools),
    );
    SandboxWorker::new(
        harness.worker_dependencies(
            Arc::new(store.clone()),
            adapter,
            harness.credentials.clone(),
        ),
        config,
    )
}

async fn run_release_create(
    fixture: &ColdFixture,
    ctx: &OperationContext,
    pools: Arc<Pools>,
    source: Arc<dyn ReleasedRuntimeSource>,
) -> Outcome {
    let store = &fixture.mongo.store;
    let worker = numbered_released_worker(&fixture.harness, store, ctx, pools, source);
    let phases = store.sandbox_phases("provisioning");
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    FencedTimeoutGuard::new(&phases, &clock)
        .run(
            ctx,
            fixture.execute_claim(&worker, ctx),
            async |_| panic!("a retryable release decision must keep its admitted operation"),
            async |receipt| {
                store
                    .commit_cold_create(ctx, &fixture.custody, receipt, &layer2_core::now_rfc3339())
                    .await
            },
            async |_: QuiescenceProof, _| panic!("release retry cannot publish rollback"),
        )
        .await
        .unwrap()
}

async fn resume_release_create(fixture: &ColdFixture) -> OperationContext {
    let id = &fixture.context.sandbox_id;
    let store = &fixture.mongo.store;
    let phases = store.sandbox_phases("provisioning");
    let row = fixture
        .mongo
        .rows
        .find_one(mongodb::bson::doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let due_at = row.get_i64("op_retry_at_ms").unwrap();
    let delay = (due_at - phases.server_time_ms().await.unwrap()).max(0);
    tokio::time::sleep(Duration::from_millis(delay as u64 + 5)).await;
    let ctx = store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.attempt, fixture.context.attempt + 1);
    if ctx.lease.lease_until_ms > phases.server_time_ms().await.unwrap() {
        return ctx;
    }
    let Confirmed::Applied(reclaimed) = phases
        .claim_expired_operation(&ctx, "release-fixture-peer", ctx.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the due release attempt must reclaim its original operation");
    };
    assert_eq!(reclaimed.lease.op_id, ctx.lease.op_id);
    assert_eq!(
        reclaimed.lease.originating_fence(),
        ctx.lease.originating_fence()
    );
    reclaimed
}

fn assert_pin(sandbox: &Sandbox, expected: &ReleasedRuntime) {
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let claim = home.native_pool.as_ref().unwrap();
    assert_eq!(claim.request.pool.spec.image.uri, expected.agent);
    assert_eq!(claim.claim.as_ref().unwrap().request, claim.request);
    assert_eq!(
        sandbox.runtime.as_ref().unwrap().runtime_version,
        expected.agent
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn managed_provisioning_keeps_the_image_admitted_at_home_reservation() {
    let fixture = ColdFixture::open(Vec::new(), None).await;
    let first = release(1, 'a');
    let current = release(2, 'b');
    let source = Arc::new(ControlledSource::new(first.clone()));
    source.advance_after_validation(current.clone());
    let pools = recording_numbered_pools(&fixture.mongo.store, &["claim"]);
    assert_eq!(
        run_release_create(&fixture, &fixture.context, pools.clone(), source.clone()).await,
        Outcome::RetryScheduled,
    );
    let reserved = fixture.read().await;
    let reservation = reserved
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap();
    assert_eq!(reservation.request.pool.spec.image.uri, first.agent);
    assert!(reserved.runtime.is_none());
    assert_eq!(
        source.take_calls(),
        [Call::Snapshot(1), Call::RequireCurrent(1, true)],
    );

    let resumed = resume_release_create(&fixture).await;
    assert_eq!(
        run_release_create(&fixture, &resumed, pools.clone(), source.clone()).await,
        Outcome::Published,
    );
    let recovered = fixture.read().await;
    assert_pin(&recovered, &first);
    assert_eq!(
        recovered
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .native_pool
            .as_ref()
            .unwrap()
            .request,
        reservation.request,
    );
    assert_eq!(source.take_calls(), [Call::Snapshot(2)]);
    assert_eq!(
        *pools.released_selections.as_ref().unwrap().lock().unwrap(),
        [first.agent],
    );

    let fresh = ColdFixture::open(Vec::new(), None).await;
    let fresh_pools = recording_numbered_pools(&fresh.mongo.store, &[]);
    assert_eq!(
        run_release_create(&fresh, &fresh.context, fresh_pools, source.clone()).await,
        Outcome::Published,
    );
    assert_pin(&fresh.read().await, &current);
    assert_eq!(
        source.take_calls(),
        [
            Call::Snapshot(2),
            Call::RequireCurrent(2, true),
            Call::Snapshot(2)
        ],
    );
    fresh.mongo.drop_database().await;
    fixture.mongo.drop_database().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missed_refresh_is_rejected_before_any_stale_allocation() {
    let fixture = ColdFixture::open(Vec::new(), None).await;
    let first = release(1, 'a');
    let latest = release(2, 'b');
    let source = Arc::new(ControlledSource::new(first.clone()));
    source.miss_refresh(latest.clone());
    let pools = recording_numbered_pools(&fixture.mongo.store, &[]);
    assert_eq!(
        run_release_create(&fixture, &fixture.context, pools.clone(), source.clone()).await,
        Outcome::RetryScheduled,
    );
    let refused = fixture.read().await;
    assert!(refused.lifecycle.home.is_none());
    assert!(refused.runtime.is_none());
    assert!(pools.claim.lock().unwrap().is_none());
    assert_eq!(*pools.calls.lock().unwrap(), ["select"]);
    assert_eq!(
        source.take_calls(),
        [Call::Snapshot(1), Call::RequireCurrent(1, false)],
    );

    let resumed = resume_release_create(&fixture).await;
    assert_eq!(
        run_release_create(&fixture, &resumed, pools.clone(), source.clone()).await,
        Outcome::Published,
    );
    assert_pin(&fixture.read().await, &latest);
    assert_eq!(
        source.take_calls(),
        [
            Call::Snapshot(2),
            Call::RequireCurrent(2, true),
            Call::Snapshot(2)
        ],
    );
    assert_eq!(
        *pools.released_selections.as_ref().unwrap().lock().unwrap(),
        [first.agent, latest.agent],
    );
    fixture.mongo.drop_database().await;
    durable::refuses_release_that_advances_after_cached_validation().await;
}

fn recording_pools(harness: &Harness, failures: &[&'static str]) -> Arc<Pools> {
    let mut pools = pools(harness, failures);
    Arc::get_mut(&mut pools).unwrap().released_selections = Some(Mutex::new(vec![]));
    pools
}

fn released_worker(
    harness: &Harness,
    holder: &str,
    pools: Arc<Pools>,
    source: Arc<ControlledSource>,
) -> Arc<SandboxWorker> {
    let config = SandboxWorkerConfig::new(holder, "test", runtime_image(), harness.policy.clone())
        .with_released_runtime(source);
    worker_with_config(harness, pools, config)
}

#[tokio::test]
async fn repository_qualified_default_agent_preserves_admitted_digest_through_first_allocation() {
    use layer2_core::released_runtime::ReleasedLane;

    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    assert_eq!(created.profile.content.runtime_image, None);
    assert_eq!(created.lifecycle.runtime_image_origin, None);

    let qualified = release(1, 'a');
    let advanced = release(2, 'b');
    // The active Agent release already moved to `advanced`, while repository
    // preflight qualified this operation against `qualified`.
    harness.store.set_admitted_runtime_release(
        created.id.clone(),
        ReleasedRuntime {
            revision: 0,
            lane_revisions: None,
            agent: qualified.agent.clone(),
            machine: None,
        },
    );
    let source = Arc::new(ControlledSource::new(advanced.clone()));
    let pools = recording_pools(&harness, &[]);
    let worker = released_worker(&harness, "worker-repo", pools.clone(), source.clone());

    assert!(worker
        .run_one(&created.id, start_time(&created))
        .await
        .unwrap());
    let provisioned = harness.stored(&created.id).await;
    assert_pin(&provisioned, &qualified);
    assert_eq!(provisioned.profile.content.runtime_image, None);
    assert_eq!(provisioned.lifecycle.runtime_image_origin, None);
    assert_eq!(
        provisioned.managed_runtime_lane(),
        Some(ReleasedLane::Agent)
    );
    assert!(provisioned.has_managed_runtime_image());
    assert!(!provisioned.has_managed_desktop_image());
    assert_eq!(
        *pools.released_selections.as_ref().unwrap().lock().unwrap(),
        [qualified.agent],
    );
    // Home reservation used the admitted release directly without fencing against `advanced`.
    assert!(!source
        .take_calls()
        .iter()
        .any(|call| matches!(call, Call::RequireCurrent(_, _))));
}
