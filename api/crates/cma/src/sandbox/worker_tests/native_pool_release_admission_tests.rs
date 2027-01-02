use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, OperationContext, Outcome, QuiescenceProof,
};
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use crate::store::released_runtimes::test_support::{Call, ControlledSource};
use crate::store::MongoSandboxStore;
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

#[derive(Debug)]
struct ObserveReleaseRefresh {
    release: ControlledSource,
    refreshed: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl ReleasedRuntimeSource for ObserveReleaseRefresh {
    fn snapshot(&self) -> ReleasedRuntime {
        self.release.snapshot()
    }

    fn require_current(
        &self,
        captured: &ReleasedRuntime,
    ) -> Result<(), layer3_adapter::StaleReleasedRuntime> {
        self.release.require_current(captured)
    }

    async fn refresh_after_stale(&self) {
        self.refreshed
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missed_refresh_is_rejected_before_any_stale_allocation() {
    let fixture = ColdFixture::open(Vec::new(), None).await;
    let first = release(1, 'a');
    let latest = release(2, 'b');
    let controlled = ControlledSource::new(first.clone());
    controlled.miss_refresh(latest.clone());
    let source = Arc::new(ObserveReleaseRefresh {
        release: controlled,
        refreshed: std::sync::atomic::AtomicUsize::new(0),
    });
    let pools = recording_numbered_pools(&fixture.mongo.store, &[]);
    assert_eq!(
        run_release_create(&fixture, &fixture.context, pools.clone(), source.clone()).await,
        Outcome::RetryScheduled,
    );
    assert_eq!(
        source.refreshed.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    let refused = fixture.read().await;
    assert!(refused.lifecycle.home.is_none());
    assert!(refused.runtime.is_none());
    assert!(pools.claim.lock().unwrap().is_none());
    assert_eq!(*pools.calls.lock().unwrap(), ["select"]);
    assert_eq!(
        source.release.take_calls(),
        [Call::Snapshot(1), Call::RequireCurrent(1, false)],
    );

    let resumed = resume_release_create(&fixture).await;
    assert_eq!(
        run_release_create(&fixture, &resumed, pools.clone(), source.clone()).await,
        Outcome::Published,
    );
    assert_pin(&fixture.read().await, &latest);
    assert_eq!(
        source.refreshed.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(
        source.release.take_calls(),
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repository_qualified_default_agent_preserves_admitted_digest_through_first_allocation() {
    use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
    use crate::sandbox::worker_tests::base_credential_rotation::open_numbered_create_fixture;
    use crate::store::{
        CreateResult, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore,
        PublicRepositoryPin,
    };
    use layer2_core::profiles::private_sandbox_profile_id;
    use layer2_core::profiles::store::SandboxProfileStore;
    use layer2_core::released_runtime::ReleasedLane;
    use layer2_core::sandbox::binding::ProvidedCredential;
    use layer2_core::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
    };
    use layer2_core::sandbox::SandboxCredentialSource;

    let key = "fixture-repository-default-agent";
    let url = "https://github.com/fixture-owner-38a7c31e/fixture-repository-38a7c31e";
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (database, store) = open_numbered_create_fixture().await;
    let store = Arc::new(store);
    let mut candidate = harness.create().await;
    let qualified = release(1, 'a');
    let advanced = release(2, 'b');
    let operations = MongoAgentLifecycleStore::open(&database).await.unwrap();
    let CreateResult::Created(operation_id) = operations
        .create(
            &candidate.owner,
            key,
            LifecycleInput {
                behavior: LifecycleBehavior::RepositoryChoice,
                managed_agent_instructions: None,
                setup_message: None,
                request: serde_json::from_value(serde_json::json!({
                    "name": "fixture repository",
                    "initial_message": "inspect the fixture",
                    "repository": {"url": url},
                }))
                .unwrap(),
                resolved_image: Some(qualified.agent.clone()),
                capacity: Some(layer3_adapter::SandboxCapacity {
                    cpu_millis: candidate.profile.content.cpu_millis,
                    memory_mib: candidate.profile.content.memory_mib,
                }),
                sandbox_availability: Default::default(),
                capabilities: Vec::new(),
                actor: None,
            },
        )
        .await
        .unwrap()
    else {
        panic!("expected a new repository operation");
    };
    let operation = operations.claim(&operation_id).await.unwrap().unwrap();
    let lease = operation.lease().unwrap();
    operations
        .pin_public_repository(
            &lease,
            &PublicRepositoryPin {
                url: url.into(),
                commit: "a".repeat(40),
            },
        )
        .await
        .unwrap();
    candidate.origin = SandboxOrigin::Lifecycle { operation_id };
    candidate.profile.id =
        private_sandbox_profile_id(&candidate.owner, &format!("agent-manager:{key}:sandbox"))
            .unwrap();
    let profiles = crate::store::MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap();
    let policy = crate::profile_policy::profile_route_policy();
    let published_at = layer2_core::now_rfc3339();
    let draft = SandboxProfile {
        internal: true,
        availability: Default::default(),
        id: candidate.profile.id.clone(),
        owner: candidate.owner.clone(),
        name: "fixture repository profile".into(),
        description: String::new(),
        visibility: ProfileVisibility::Private,
        forked_from: None,
        uses_count: 0,
        draft: candidate.profile.content.clone(),
        draft_version: 1,
        created_at: published_at.clone(),
        updated_at: published_at.clone(),
        retired_at: None,
    };
    profiles
        .create_sandbox_profile(draft.clone())
        .await
        .unwrap();
    let profile = profiles
        .ensure_initial_sandbox_profile(
            &draft,
            published_at,
            policy.capacity_bounds,
            policy.public_value_scanner.as_ref(),
        )
        .await
        .unwrap();
    candidate.profile = (&profile).into();
    candidate
        .work
        .execution
        .get_or_insert_with(Default::default);
    assert_eq!(candidate.profile.content.runtime_image, None);
    assert_eq!(candidate.lifecycle.runtime_image_origin, None);

    let credential =
        ProvidedCredential::new("nyx_fixture_repository_release_custody".into()).unwrap();
    candidate.credential.source = SandboxCredentialSource::Provided {
        key_sha256: credential.sha256(),
    };
    let material = ManagedSandboxCredentials::provided_material(
        &candidate.id,
        &candidate.owner,
        &[],
        &credential,
    )
    .unwrap();
    let custody = store.create_credential_custody_fixture().await;
    let id = candidate.id.clone();
    let name = candidate.name.clone();
    let at = layer2_core::now_rfc3339();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                candidate,
                SandboxAdmissionName::Allocate(name),
                1,
                at.clone(),
            )
            .unwrap()
            .with_lifecycle_lease(&lease.token),
        )
        .await
        .unwrap();
    custody.insert(material).await.unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let source = Arc::new(ControlledSource::new(advanced.clone()));
    let pools = recording_numbered_pools(&store, &[]);
    let worker = numbered_released_worker(&harness, &store, &ctx, pools.clone(), source.clone());
    let phases = store.sandbox_phases("provisioning");
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    assert_eq!(
        FencedTimeoutGuard::new(&phases, &clock)
            .run(
                &ctx,
                worker.execute_cold_create_in_fixture_scope(&store, None, &custody, &ctx),
                async |_| panic!("the original Agent release is qualified"),
                async |receipt| store.commit_cold_create(&ctx, &custody, receipt, &at).await,
                async |_: QuiescenceProof, _| panic!("Create should settle"),
            )
            .await
            .unwrap(),
        Outcome::Published,
    );
    let provisioned = store.get_sandbox(&id).await.unwrap().unwrap();
    assert_eq!(provisioned.status, SandboxStatus::Active);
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
    assert!(!source
        .take_calls()
        .iter()
        .any(|call| matches!(call, Call::RequireCurrent(_, _))));
    database.drop().await.unwrap();
}
