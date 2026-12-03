use super::harness::fenced_mongo::Fixture;
use super::*;
use layer2_core::agent_ownership::WorkScope;
use mongodb::bson::doc;

#[path = "base_credential_expiry_provider.rs"]
mod expiry_provider;

pub(super) async fn assert_rotation_due_uses_age_or_expiry(
    fixture: &Fixture,
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
) {
    let now = SystemTime::now();
    let slack = Duration::from_secs(30);
    let due_times = [
        (
            now - CREDENTIAL_ROTATION_AGE + slack,
            now + Duration::from_secs(86_400),
            false,
        ),
        (
            now - CREDENTIAL_ROTATION_AGE - slack,
            now + Duration::from_secs(86_400),
            true,
        ),
        (now, now + CREDENTIAL_EXPIRY_MARGIN + slack, false),
        (now, now + CREDENTIAL_EXPIRY_MARGIN - slack, true),
    ];
    for (issued, expires, expected) in due_times {
        let updated = fixture
            .rows
            .update_one(
                doc! { "_id": sandbox.id.as_str() },
                doc! { "$set": {
                    "record.credential.current.issued_at": rfc3339_at(issued),
                    "record.credential.current.expires_at": rfc3339_at(expires),
                } },
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        let due = fixture
            .store
            .due_credential_deliveries(scope, None, 50)
            .await
            .unwrap();
        assert_eq!(
            due.iter().any(|(candidate, _)| candidate.id == sandbox.id),
            expected
        );
    }
    let restored = fixture.rows.update_one(
        doc! { "_id": sandbox.id.as_str() },
        doc! { "$set": { "record.credential.current": mongodb::bson::serialize_to_document(sandbox.credential.current.as_ref().unwrap()).unwrap() } },
    ).await.unwrap();
    assert_eq!(restored.matched_count, 1);
}

pub(super) async fn open_numbered_create_fixture(
) -> (mongodb::Database, crate::store::MongoSandboxStore) {
    use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};
    use layer2_core::profiles::ThinkingEffort;

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap()
        .seed_default_profiles(
            &DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 1_024,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &[],
        )
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    (database, store)
}

pub(super) async fn admit_numbered_create(
    store: &crate::store::MongoSandboxStore,
    mut parent: Sandbox,
) -> crate::sandbox::worker::fenced_timeout::OperationContext {
    use layer2_core::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
    };

    parent.work.execution.get_or_insert_with(Default::default);
    let id = parent.id.clone();
    let name = parent.name.clone();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                parent,
                SandboxAdmissionName::Allocate(name),
                1,
                layer2_core::now_rfc3339(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
    ctx
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn initial_delivery_refuses_a_managed_key_inside_the_expiry_margin() {
    assert_expiring_create_rolls_back(false).await;
    assert_expiring_create_rolls_back(true).await;
}

async fn assert_expiring_create_rolls_back(hold_claim: bool) {
    use crate::sandbox::credential::SandboxCredentialCustody;
    use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
    use crate::sandbox::worker::fenced_timeout::{
        FencedTimeoutGuard, Outcome, PhaseBError, QuiescenceProof,
    };
    use crate::sandbox::worker::native_create::ColdWorkspaceSeed;
    use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::{lifecycle::OpExecPhase, RuntimeBinding, SandboxHome};
    use layer3_adapter::{HomeVolumeReceipt, HomeVolumeScope};

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (database, store) = open_numbered_create_fixture().await;
    let ctx = admit_numbered_create(&store, harness.create().await).await;
    let id = ctx.sandbox_id.clone();
    use layer3_adapter::hosted::RuntimeRoutingStore as _;
    let routing = crate::store::runtime_routing::MongoRuntimeRouting::open(&database, "test", true)
        .await
        .unwrap();
    let route_rows = database.collection::<mongodb::bson::Document>("runtime_backend_routes");
    let sandbox_rows = database.collection::<mongodb::bson::Document>("sandboxes");
    let filter = doc! { "_id": id.as_str() };
    let before = sandbox_rows
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let route_count = route_rows.count_documents(doc! {}).await.unwrap();
    assert_eq!(
        routing
            .preview(id.as_str(), ctx.runtime_generation, true)
            .await
            .unwrap(),
        Some(true),
    );
    assert_eq!(
        route_rows.count_documents(doc! {}).await.unwrap(),
        route_count
    );
    assert_eq!(
        sandbox_rows.find_one(filter).await.unwrap().unwrap(),
        before
    );
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        store
            .begin_journaled_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let mut home = SandboxHome::reserve(&id, home_tests::home_policy()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["fixture", "cma-test", "test"])
            .unwrap(),
    );
    if !hold_claim {
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-generation".into(),
            native_authority: None,
        })
        .unwrap();
    }
    let attachment = home.attachment();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .save_cold_create_progress(&ctx, revision, &parent)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let provider = expiry_provider::Provider::new(&store, &ctx, &parent, attachment).await;
    let claim_request = if hold_claim {
        let home = parent.lifecycle.home.as_mut().unwrap();
        let request = provider
            .native_claim_request(&home.request, ctx.runtime_generation)
            .await;
        home.native_pool = Some(Box::new(layer2_core::sandbox::SandboxNativePool {
            request: request.clone(),
            claim: None,
            cleanup: None,
            cleaned: false,
        }));
        Some(request)
    } else {
        None
    };
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: provider.handle.0.clone(),
        runtime_version: provider.image.clone(),
        provision_generation: Some(ctx.runtime_generation),
        bound_at: at.clone(),
    });
    parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .save_cold_create_progress(&ctx, revision, &parent)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    harness.credentials.expire_after(CREDENTIAL_EXPIRY_MARGIN);
    let mut material = harness
        .credentials
        .issue(&parent, 1, SystemTime::now())
        .await
        .unwrap();
    material.authority.grant_fingerprint =
        layer2_core::profiles::content_digest(&parent.credential.effective_reaches()).unwrap();
    let custody = store.create_credential_custody_fixture().await;
    let intent = CredentialIssuance {
        operation_id: ctx.keys().credential_issuance_key().to_string(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: ctx.lease.owner_member.clone(),
        original_fence: ctx.lease.originating_fence(),
        created_at: at.clone(),
        next_check_at: at.clone(),
        state: IssuanceState::Unknown,
    };
    assert!(custody
        .reserve_issued_credential(&parent, CredentialIssuanceFence::Create(&ctx), &intent)
        .await
        .unwrap());
    custody
        .accept_issued_credential(
            &parent,
            CredentialIssuanceFence::Create(&ctx),
            &intent,
            &material,
        )
        .await
        .unwrap();
    let material = custody.get(&id, 1).await.unwrap().unwrap();
    assert!(material.authority.expires_at > material.authority.issued_at);
    assert_eq!(
        seconds_from_rfc3339(&material.authority.expires_at).unwrap()
            - seconds_from_rfc3339(&material.authority.issued_at).unwrap(),
        CREDENTIAL_EXPIRY_MARGIN.as_secs(),
    );
    let (parent, workspace, profile) = store
        .read_cold_create_workspace(&ctx)
        .await
        .unwrap()
        .unwrap();
    let workspace = ColdWorkspaceSeed {
        id: workspace,
        profile,
    }
    .plan(parent.work.execution.unwrap().clone_depth)
    .unwrap();
    let store = Arc::new(store);
    let worker = SandboxWorker::new(
        harness.worker_dependencies(
            store.clone(),
            provider.adapter.clone(),
            harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            &ctx.lease.owner_member,
            "test",
            provider.image.clone(),
            harness.policy.clone(),
        ),
    );
    let held_claim = if let Some(request) = claim_request {
        Some(provider.start_held_claim(&store, &ctx, request).await)
    } else {
        None
    };
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    let outcome = FencedTimeoutGuard::new(&store.sandbox_phases("provisioning"), &clock)
        .run(
            &ctx,
            async {
                let result = worker
                    .execute_cold_bootstrap(&store, &ctx, workspace, material)
                    .await;
                assert!(matches!(result, Err(PhaseBError::CreateCredentialExpiry)));
                result.map(|_| ())
            },
            async |fenced| {
                assert!(worker
                    .fence_create_allocation(&store, fenced)
                    .await?
                    .is_none());
                Ok(None::<QuiescenceProof>)
            },
            async |()| panic!("an expiring managed credential must not publish Create"),
            async |_, _| panic!("rollback requires conclusive allocation finality"),
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::AwaitingQuiescence);
    provider.assert_no_bootstrap_or_credential_delivery();
    assert_eq!(
        store.get_sandbox(&id).await.unwrap().unwrap().status,
        SandboxStatus::Provisioning,
    );

    let store = crate::store::MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let rollback = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.lease.op_id, ctx.lease.op_id);
    let store = Arc::new(store);
    let row = database.collection::<mongodb::bson::Document>("sandboxes");
    let filter = doc! { "_id": id.as_str() };
    assert_eq!(
        row.find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
            .get_str("op_rollback_cause")
            .unwrap(),
        "create_credential_expiry"
    );
    provider.assert_late_create_closed(&ctx, &store).await;
    let (worker, routing) = provider
        .restart_worker(&harness, &database, store.clone(), rollback)
        .await;

    // The first sweep issues the UID-fenced foreground DELETE. The next sweep
    // observes the controller gone but must still wait for its label-less Pod.
    for _ in 0..2 {
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.get_sandbox(&id).await.unwrap().unwrap().status,
            SandboxStatus::Provisioning
        );
    }
    provider.assert_surviving_pod_and_one_delete();
    provider.remove_owned_pod();
    if let Some(held_claim) = held_claim {
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.get_sandbox(&id).await.unwrap().unwrap().status,
            SandboxStatus::Provisioning
        );
        let pending = row.find_one(filter.clone()).await.unwrap().unwrap();
        assert!(!pending.contains_key("op_terminal_result"));
        let posts = pending.get_document("op_create_provider_posts").unwrap();
        assert!(posts
            .get_document("sandbox")
            .unwrap()
            .contains_key("object"));
        let claim = posts.get_document("claim").unwrap();
        assert!(!claim.contains_key("object"));
        assert!(!claim.contains_key("refused"));

        held_claim.finish().await;
        let settled = row.find_one(filter.clone()).await.unwrap().unwrap();
        assert!(settled
            .get_document("op_create_provider_posts")
            .unwrap()
            .get_document("claim")
            .unwrap()
            .get_bool("refused")
            .unwrap());
        provider.assert_one_claim_post();
    }
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    let failed = store.get_sandbox(&id).await.unwrap().unwrap();
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "terminal_security");
    assert!(failed.runtime.is_none());
    let raw = row.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        raw.get_str("op_committed_phase").unwrap(),
        "fencing_rollback"
    );
    assert!(raw.get_bool("owner_slot_released").unwrap());
    assert!(raw.contains_key("op_terminal_result"));
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    assert_eq!(row.find_one(filter).await.unwrap().unwrap(), raw);
    provider.assert_absent_and_one_delete();
    provider.assert_no_bootstrap_or_credential_delivery();
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn create_allocation_journal_closes_late_provider_posts_across_mongo_reopen() {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::create_allocation::{
        AllocationObject, AllocationPost, AllocationResource, AllocationSend,
        CreateAllocationRollback,
    };
    use layer3_adapter::HomeVolumeScope;

    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let (database, store) = open_numbered_create_fixture().await;
    let store = Arc::new(store);
    let ctx = admit_numbered_create(&store, harness.create().await).await;
    assert_eq!(
        store
            .begin_journaled_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
    );
    assert_ne!(
        store.begin_cold_create_allocation(&ctx).await.unwrap(),
        cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
    );
    let (allocation, original) = store.create_allocation_journal(&ctx).unwrap();
    let post = AllocationPost {
        allocation: allocation.clone(),
        scope: HomeVolumeScope::from_authority("fixture-provider", &["synthetic-scope"]).unwrap(),
        namespace: "synthetic-tests".into(),
        resource: AllocationResource::Sandbox,
        name: "original-controller".into(),
        request_digest: "a".repeat(64),
    };
    let outcomes = tokio::join!(original.begin_post(&post), original.begin_post(&post));
    let outcomes = [outcomes.0.unwrap(), outcomes.1.unwrap()];
    assert!(outcomes.contains(&AllocationSend::Send));
    assert!(outcomes.contains(&AllocationSend::Observe(None)));

    let mut late_claim = post.clone();
    late_claim.resource = AllocationResource::Claim;
    assert_eq!(
        original.begin_post(&late_claim).await.unwrap(),
        AllocationSend::Send
    );

    let phases = store.sandbox_phases("provisioning");
    assert_eq!(
        phases
            .mark_fencing_rollback(&ctx, Some(RollbackCause::CreateCredentialExpiry))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::CreateCredentialExpiry)
    );
    assert_eq!(
        original.begin_post(&post).await.unwrap(),
        AllocationSend::Closed
    );
    assert_eq!(
        original.begin_post(&late_claim).await.unwrap(),
        AllocationSend::Closed
    );
    original.refuse_post(&late_claim).await.unwrap();

    let store = Arc::new(
        crate::store::MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    let ctx = store
        .read_admitted_sandbox_operation(
            &ctx.sandbox_id,
            layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
    let (_, successor) = store.create_allocation_journal(&ctx).unwrap();
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
        write_fence: ctx.lease.op_fence,
        action_key: ctx.quiescence_key().to_string(),
        original_runtime: None,
        native_claim: None,
    };
    let pending = successor
        .fenced_post(&rollback, AllocationResource::Sandbox)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.post, post);
    assert!(pending.object.is_none());
    assert!(!pending.refused);
    let refused = successor
        .fenced_post(&rollback, AllocationResource::Claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refused.post, late_claim);
    assert!(refused.refused);
    assert!(refused.object.is_none());
    let mut stale = rollback.clone();
    stale.write_fence -= 1;
    assert!(successor
        .fenced_post(&stale, AllocationResource::Sandbox)
        .await
        .unwrap()
        .is_none());
    let observed = AllocationObject {
        uid: "original-controller-uid".into(),
        resource_version: "7".into(),
    };
    successor.observe_post(&post, &observed).await.unwrap();
    let mut replacement = observed.clone();
    replacement.uid.push_str("-replacement");
    assert!(successor.observe_post(&post, &replacement).await.is_err());
    assert_eq!(
        successor
            .fenced_post(&rollback, AllocationResource::Sandbox)
            .await
            .unwrap()
            .unwrap()
            .object,
        Some(observed)
    );
    database.drop().await.unwrap();
}
