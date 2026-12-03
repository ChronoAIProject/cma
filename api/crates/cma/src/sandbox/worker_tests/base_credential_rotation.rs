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

include!("base_credential_expiry_cases.rs");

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
