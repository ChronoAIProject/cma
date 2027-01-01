//! Unit and live-MongoDB 8.0.13 transactional test suites for `store::warm_pools_v2`.

mod claim_custody_tests;
mod claim_race_tests;
mod claim_txn_tests;
mod release_admin_txn_tests;

use cma_service_migrations::{atomic_lifecycle, operator_role, Release, Runner};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::lifecycle::{ActiveOpLease, MajorOpKind},
    warm_pool::{
        pool_shard_id, LaneRelease, PoolClaimLease, PoolOpKind, PoolOpLease, WarmPoolLane,
        WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    },
    SandboxId,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ClientOptions, Credential},
    Client, Database,
};

use super::{
    adapter_contract::DetachedHomeAuthority,
    documents::{
        decode_claim_lease, decode_lane_release, decode_target, encode_claim_lease,
        encode_lane_release, encode_target,
    },
    LaneReleaseDoc, MongoWarmPoolV2Store, WarmPoolTargetDoc,
};
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use crate::store::sandbox_admission::atomic_create::cold_allocation_dispatch;

pub(super) fn profile_sha256() -> String {
    "a".repeat(64)
}

pub(crate) fn synthetic_pool_target(
    lane: WarmPoolLane,
    pool_id: &str,
    image: &str,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    now: i64,
) -> WarmPoolTargetDoc {
    WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: pool_id.to_owned(),
            shard_id: pool_shard_id(pool_id),
            lane_machine: lane.is_machine(),
            mode,
            status,
            isolation_profile_sha256: profile_sha256(),
            target_replicas: if mode == WarmPoolMode::OnDemandCold {
                0
            } else {
                2
            },
            operator_replicas: None,
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: now,
            idle_ttl_ms: None,
            op_lease: Some(
                PoolOpLease::successor(
                    None,
                    format!("seed:{pool_id}"),
                    PoolOpKind::PrepareCandidate,
                    "member-a".into(),
                    now,
                )
                .unwrap(),
            ),
        },
        image: image.into(),
        configuration: None,
        binding: None,
        revision: 1,
        last_op_fence: 1,
        reconcile_requested: false,
        pending_admin_settlement: None,
        observed_ready_replicas: 2,
        observed_spec_replicas: 2,
        last_reconciled_at_ms: Some(now),
        last_error: None,
        created_at_ms: now,
        updated_at_ms: now,
    }
}

pub(super) fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

pub(super) fn fixture_release() -> Release<'static> {
    Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    }
}

pub(super) async fn open_migrated_test_db(prefix: &str) -> (Database, MongoWarmPoolV2Store) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI pointing at a disposable replica set is required");
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("{prefix}_{}", uuid::Uuid::new_v4().simple()));
    migrate_test_db(&db).await;
    let store = MongoWarmPoolV2Store::new(&db, "fixture-deploy");
    (db, store)
}

pub(crate) async fn migrate_test_db(db: &Database) {
    let fixture_password = "fixture-only";
    db.run_command(operator_role(db.name(), atomic_lifecycle::LEDGER))
        .await
        .unwrap();
    db.run_command(doc! {
        "createUser": "fixture-operator",
        "pwd": fixture_password,
        "roles": [
            {"role": format!("{}_operator", atomic_lifecycle::LEDGER), "db": db.name()},
            {"role": "dbOwner", "db": db.name()},
        ],
    })
    .await
    .unwrap();
    let mut options = ClientOptions::parse(
        std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI pointing at a disposable replica set is required"),
    )
    .await
    .unwrap();
    options.credential = Some(
        Credential::builder()
            .username("fixture-operator".to_owned())
            .password(fixture_password.to_owned())
            .source(db.name().to_owned())
            .build(),
    );
    let op_client = Client::with_options(options).unwrap();
    let op_db = op_client.database(db.name());
    let runner = atomic_lifecycle::runner(&op_db).await.unwrap();
    runner.activate("WP-2 store test").await.unwrap();
    let conv = runner
        .manifest(atomic_lifecycle::MIGRATION_ID)
        .unwrap()
        .checksum();
    atomic_lifecycle::apply(&runner, &conv, fixture_release())
        .await
        .unwrap();
    let owner_idx = runner
        .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
        .unwrap()
        .checksum();
    runner
        .apply_outbox_owner_index(&owner_idx, fixture_release())
        .await
        .unwrap();
    let wp = runner
        .manifest(Runner::WARM_POOL_V2_MIGRATION_ID)
        .unwrap()
        .checksum();
    runner
        .apply_warm_pool_v2(&wp, fixture_release())
        .await
        .unwrap();

    for collection in ["sandboxes", "operation_claims"] {
        let _ = db.create_collection(collection).await;
    }
}

pub(crate) fn synthetic_op_ctx(
    sandbox_id: &str,
    op_id: &str,
    owner_member: &str,
    admitted_at_ms: i64,
    deadline_at_ms: i64,
) -> OperationContext {
    let mut lease = ActiveOpLease::successor(
        None,
        op_id.to_owned(),
        MajorOpKind::ProvisionSandbox,
        owner_member.to_owned(),
        admitted_at_ms,
    )
    .unwrap();
    lease.deadline_at_ms = deadline_at_ms;
    // Allocation requires a live operation lease. A heartbeat renews it in production.
    lease.lease_until_ms = deadline_at_ms;
    OperationContext {
        sandbox_id: SandboxId(sandbox_id.to_owned()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox_id),
            claim: None,
            controller: None,
        },
    }
}

/// Insert the executing cold Create row with its plain allocation dispatch marker.
pub(crate) async fn insert_provisioning_sandbox(
    db: &Database,
    ctx: &OperationContext,
    owner: &str,
) {
    let marker = cold_allocation_dispatch(ctx).unwrap();
    db.collection::<Document>("sandboxes")
        .insert_one(provisioning_row(ctx, owner, Some(marker)))
        .await
        .unwrap();
}

/// Fields checked by the cold Create allocation fence, including any dispatch marker.
pub(super) fn provisioning_row(
    ctx: &OperationContext,
    owner: &str,
    marker: Option<Document>,
) -> Document {
    let mut row = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "owner": owner,
        "status": "provisioning",
        "op_lease": mongodb::bson::serialize_to_document(&ctx.lease).unwrap(),
        "owner_epoch": i64::try_from(ctx.owner_epoch).unwrap(),
        "runtime_generation": i64::try_from(ctx.runtime_generation).unwrap(),
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).unwrap(),
    };
    if let Some(marker) = marker {
        row.insert("op_create_allocation_dispatch", marker);
    }
    row
}

pub(super) fn synthetic_detached_authority(
    sandbox_id: &str,
    pool_id: &str,
    claim_name: &str,
    image: &str,
) -> DetachedHomeAuthority {
    let home_req = HomeVolumeRequest {
        volume_id: format!("home-{sandbox_id}"),
        sandbox_id: sandbox_id.to_owned(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard-rwo".into(),
            capacity_gib: 10,
            template_name: "tpl-default".into(),
            template_generation: "gen-1".into(),
        },
        scope: None,
    };
    let receipt = HomeVolumeReceipt {
        native_authority: None,
        volume_id: home_req.volume_id.clone(),
        request_sha256: home_req.computed_sha256(),
        storage_reference: format!("pvc-{sandbox_id}"),
        storage_generation: "uid-pvc-1".into(),
    };
    DetachedHomeAuthority {
        claim_name: claim_name.to_owned(),
        claim_uid: "uid-claim-1".into(),
        sandbox_name: format!("asbx-{sandbox_id}"),
        sandbox_uid: "uid-asbx-1".into(),
        pvc_name: receipt.storage_reference.clone(),
        pvc_uid: receipt.storage_generation.clone(),
        pool_id: pool_id.to_owned(),
        image: image.to_owned(),
        home_attachment: HomeVolumeAttachment {
            request: home_req,
            receipt: receipt.clone(),
        },
        home_receipt: receipt,
    }
}

#[test]
fn document_codecs_encode_strict_i64_and_active_lane_status() {
    let lane = LaneReleaseDoc {
        release: LaneRelease::bootstrap(WarmPoolLane::Agent),
        candidate_target_replicas: None,
        updated_at_ms: 1_000,
    };
    let lane_bson = encode_lane_release(&lane).unwrap();
    assert_eq!(lane_bson.get_str("status").unwrap(), "active");
    assert!(matches!(lane_bson.get("shard_id"), Some(Bson::Int64(_))));
    assert!(matches!(lane_bson.get("release_seq"), Some(Bson::Int64(0))));
    assert_eq!(decode_lane_release(&lane_bson).unwrap(), lane);

    let lease = PoolOpLease::successor(
        None,
        "op-init".into(),
        PoolOpKind::PrepareCandidate,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    let target = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: "pool-alpha".into(),
            shard_id: pool_shard_id("pool-alpha"),
            lane_machine: false,
            mode: WarmPoolMode::LaneDefault,
            status: WarmPoolStatus::Active,
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 3,
            operator_replicas: Some(3),
            active_claims: 2,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: 1_000,
            idle_ttl_ms: None,
            op_lease: Some(lease),
        },
        image: "example.invalid/runtime:v1".into(),
        configuration: None,
        binding: None,
        revision: 1,
        last_op_fence: 1,
        reconcile_requested: false,
        pending_admin_settlement: None,
        observed_ready_replicas: 3,
        observed_spec_replicas: 3,
        last_reconciled_at_ms: Some(1_000),
        last_error: None,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
    };
    let target_bson = encode_target(&target).unwrap();
    assert!(matches!(
        target_bson.get("active_claims"),
        Some(Bson::Int64(2))
    ));
    assert!(matches!(
        target_bson.get("target_replicas"),
        Some(Bson::Int64(3))
    ));
    assert_eq!(decode_target(&target_bson).unwrap(), target);

    let claim = PoolClaimLease {
        claim_key: "c".repeat(64),
        pool_id: "pool-alpha".into(),
        sandbox_id: "sbx-1".into(),
        owner_id: "user-1".into(),
        claim_name: "d".repeat(48),
        op_id: "op-1".into(),
        op_fence: 1,
        created_at_ms: 1_000,
    };
    let claim_bson = encode_claim_lease(&claim).unwrap();
    assert!(matches!(claim_bson.get("op_fence"), Some(Bson::Int64(1))));
    assert_eq!(decode_claim_lease(&claim_bson).unwrap(), claim);
    let expected = doc! {
        "_id": "c".repeat(64),
        "pool_id": "pool-alpha",
        "sandbox_id": "sbx-1",
        "owner_id": "user-1",
        "claim_name": "d".repeat(48),
        "op_id": "op-1",
        "op_fence": 1_i64,
        "created_at_ms": 1_000_i64,
    };
    assert_eq!(
        mongodb::bson::serialize_to_vec(&claim_bson).unwrap(),
        mongodb::bson::serialize_to_vec(&expected).unwrap(),
    );
    let mut historical = expected;
    historical.insert("op_fence", 1_i32);
    historical.insert("created_at_ms", 1_000_i32);
    assert_eq!(decode_claim_lease(&historical).unwrap(), claim);
    historical.insert("op_fence", -1_i64);
    historical.remove("created_at_ms");
    assert!(matches!(
        decode_claim_lease(&historical),
        Err(super::WarmPoolV2StoreError::Invalid("op_fence"))
    ));
}

impl super::MongoWarmPoolV2Store {
    pub(crate) fn outbox(&self) -> &crate::store::outbox_debts::OutboxDebtStore {
        &self.outbox
    }
}
