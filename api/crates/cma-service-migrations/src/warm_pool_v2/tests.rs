use std::collections::BTreeSet;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    error::{ErrorKind, WriteFailure},
    options::{ClientOptions, Credential},
    Client, Database,
};

use super::*;
use crate::atomic_lifecycle;

fn assert_write_error_code(error: &mongodb::error::Error, expected_code: i32) {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write_error)) => {
            assert_eq!(
                write_error.code, expected_code,
                "unexpected write error: {error}"
            );
        }
        ErrorKind::Command(command_error) => {
            assert_eq!(
                command_error.code, expected_code,
                "unexpected command error: {error}"
            );
        }
        other => panic!("expected MongoDB error code {expected_code}, got {other:?}: {error}"),
    }
}

async fn restricted_user(
    admin_db: &Database,
    uri: &str,
    user: &str,
    mut role: Document,
    role_name_override: Option<&str>,
) -> Database {
    if let Some(name) = role_name_override {
        role.insert("createRole", name);
    }
    let role_name = role.get_str("createRole").unwrap().to_owned();
    admin_db.run_command(role).await.unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    admin_db
        .run_command(doc! {"createUser": user, "pwd": &password, "roles": [role_name]})
        .await
        .unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.credential = Some(
        Credential::builder()
            .username(user.to_owned())
            .password(password)
            .source(admin_db.name().to_owned())
            .build(),
    );
    Client::with_options(options)
        .unwrap()
        .database(admin_db.name())
}

fn fixture_release() -> Release<'static> {
    Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    }
}

fn outbox_row(kind: &str, id: &str, debt_key: &str) -> Document {
    doc! {
        "_id": id,
        "debt_key": debt_key,
        "sandbox_id": "sandbox-a",
        "owner_id": "owner-a",
        "kind": kind,
        "status": "guard_pending",
        "shard_id": i32::from(pool_shard_id("sandbox-a")),
        "payload": {"pool_id": "pool-alpha", "claim_key": "0".repeat(64)},
        "attempts": 0_i32,
        "next_attempt_at_ms": 1_000_i64,
        "created_at_ms": 1_000_i64,
    }
}

fn pool_target_doc(pool_id: &str, status: &str, active_claims: i64) -> Document {
    doc! {
        "_id": pool_id,
        "shard_id": i32::from(pool_shard_id(pool_id)),
        "lane_machine": false,
        "mode": "lane_default",
        "status": status,
        "isolation_profile_sha256": "a".repeat(64),
        "active_claims": active_claims,
        "target_replicas": 2_i32,
        "operator_replicas": Bson::Null,
        "release_seq": 1_i64,
        "last_detached_at_ms": 1_000_i64,
    }
}

#[test]
fn pool_shard_id_and_pool_claim_cleanup_key_match_layer2_vectors() {
    assert_eq!(SHARD_BUCKET_COUNT, 1024);
    for (id, bucket) in [
        ("", 0),
        ("123456789", 294),
        ("sandbox-a", 222),
        ("sandbox-b", 356),
        ("☃", 852),
        ("agent", 157),
        ("machine", 900),
        ("pool-alpha", 898),
    ] {
        assert_eq!(pool_shard_id(id), bucket, "{id:?}");
        assert_eq!(atomic_lifecycle::sandbox_shard_id(id), bucket, "{id:?}");
    }
    assert_eq!(
        atomic_lifecycle::debt_key("sandbox-a", POOL_CLAIM_CLEANUP, 7),
        "c7dc5c07898e8e41fb7e3ad7916e037b0ee64eb40c3cf7261be408a6e9c9ebb5"
    );
}

#[test]
fn migrator_role_merges_privileges_without_duplicate_resources() {
    for apply_mode in [false, true] {
        let role = atomic_lifecycle::role("fixture_am_db", apply_mode);
        assert_eq!(
            role.get_str("createRole").unwrap(),
            "cma_am_lifecycle_migrator"
        );
        let privileges = role.get_array("privileges").unwrap();
        let mut seen = BTreeSet::new();
        for entry in privileges {
            let entry = entry.as_document().unwrap();
            let resource = entry.get_document("resource").unwrap();
            let key = (
                resource.get_str("db").unwrap().to_owned(),
                resource.get_str("collection").unwrap().to_owned(),
            );
            assert!(
                seen.insert(key.clone()),
                "duplicate privilege resource {key:?} in cma_am_lifecycle_migrator"
            );
        }

        let actions_for = |collection: &str| -> Vec<String> {
            privileges
                .iter()
                .map(|entry| entry.as_document().unwrap())
                .find(|entry| {
                    entry
                        .get_document("resource")
                        .unwrap()
                        .get_str("collection")
                        .ok()
                        == Some(collection)
                })
                .expect("expected collection privilege")
                .get_array("actions")
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_owned())
                .collect()
        };

        let outbox_actions = actions_for(OUTBOX_DEBTS);
        assert_eq!(outbox_actions.contains(&"collMod".to_owned()), apply_mode);

        for collection in [LANE_RELEASES, WARM_POOL_TARGETS_V2, POOL_CLAIM_LEASES] {
            let actions = actions_for(collection);
            assert!(actions.contains(&"listIndexes".to_owned()));
            assert_eq!(actions.contains(&"createCollection".to_owned()), apply_mode);
            assert_eq!(actions.contains(&"createIndex".to_owned()), apply_mode);
        }

        let legacy_actions = actions_for(LEGACY_WARM_SANDBOXES);
        assert!(legacy_actions.contains(&"find".to_owned()));
        assert_eq!(legacy_actions.contains(&"update".to_owned()), apply_mode);
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn forward_migration_restricted_role_schema_invariants_and_idempotency() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let admin_client = Client::with_uri_str(&uri).await.unwrap();
    let db_name = format!("warm_pool_v2_mig_{}", uuid::Uuid::new_v4().simple());
    let admin_db = admin_client.database(&db_name);

    // 1. Restricted operator activates the ledger; restricted plan/apply users hold ONLY cma_am_lifecycle_migrator.
    let operator_db = restricted_user(
        &admin_db,
        &uri,
        "wpv2-operator",
        crate::operator_role(&db_name, atomic_lifecycle::LEDGER),
        None,
    )
    .await;
    atomic_lifecycle::runner(&operator_db)
        .await
        .unwrap()
        .activate("Drained fixture writers for WP-0 test")
        .await
        .unwrap();

    let planner_db = restricted_user(
        &admin_db,
        &uri,
        "wpv2-planner",
        atomic_lifecycle::role(&db_name, false),
        Some("cma_am_lifecycle_migrator_plan"),
    )
    .await;
    let migrator_db = restricted_user(
        &admin_db,
        &uri,
        "wpv2-migrator",
        atomic_lifecycle::role(&db_name, true),
        None,
    )
    .await;

    let planner = atomic_lifecycle::runner(&planner_db).await.unwrap();
    let migrator = atomic_lifecycle::runner(&migrator_db).await.unwrap();

    let wp_manifest = migrator
        .manifest(Runner::WARM_POOL_V2_MIGRATION_ID)
        .unwrap();
    assert_eq!(wp_manifest.id, MIGRATION_ID);
    assert_eq!(
        wp_manifest.prerequisites,
        &[Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID]
    );
    let wp_checksum = wp_manifest.checksum();

    // Prerequisite check must reject running WP-0 before alv2 migrations complete.
    assert_eq!(
        migrator
            .apply_warm_pool_v2(&wp_checksum, fixture_release())
            .await
            .unwrap_err(),
        "migration prerequisite is incomplete"
    );

    // 2. Apply locked alv2 prerequisites (convergence-safety + outbox-owner-index) under restricted migrator role.
    let conv_manifest = migrator.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
    let conv_checksum_before = conv_manifest.checksum();
    assert_eq!(
        atomic_lifecycle::apply(&migrator, &conv_checksum_before, fixture_release())
            .await
            .unwrap()["outcome"],
        "completed"
    );
    let owner_idx_manifest = migrator
        .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
        .unwrap();
    let owner_idx_checksum_before = owner_idx_manifest.checksum();
    assert_eq!(
        migrator
            .apply_outbox_owner_index(&owner_idx_checksum_before, fixture_release())
            .await
            .unwrap()["outcome"],
        "completed"
    );

    // Snapshot predecessor completion receipts before applying the 4th successor migration.
    let ledger = admin_db.collection::<Document>(atomic_lifecycle::LEDGER);
    let conv_receipt = ledger
        .find_one(doc! {"_id": format!("completed:{}", atomic_lifecycle::MIGRATION_ID)})
        .await
        .unwrap()
        .unwrap();
    let owner_idx_receipt = ledger
        .find_one(doc! {"_id": format!("completed:{}", Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)})
        .await
        .unwrap()
        .unwrap();

    // Before WP-0 collMod, outbox_debts must reject `pool_claim_cleanup`.
    let outbox = admin_db.collection::<Document>(OUTBOX_DEBTS);
    let pre_err = outbox
        .insert_one(outbox_row(POOL_CLAIM_CLEANUP, "debt-pre", "debt-pre"))
        .await
        .unwrap_err();
    assert_write_error_code(&pre_err, 121);

    // Read-only planner verifies postcondition_ready == false and writes == false.
    let pre_plan = planner.plan_warm_pool_v2().await.unwrap();
    assert_eq!(pre_plan["migration"], MIGRATION_ID);
    assert_eq!(pre_plan["checksum"], wp_checksum);
    assert_eq!(pre_plan["postcondition_ready"], false);
    assert_eq!(pre_plan["writes"], false);
    assert_eq!(
        planner.status(wp_manifest).await.unwrap()["completed"],
        false
    );

    // 3. Apply 4th successor migration under restricted `cma_am_lifecycle_migrator` role.
    let applied = migrator
        .apply_warm_pool_v2(&wp_checksum, fixture_release())
        .await
        .unwrap();
    assert_eq!(applied["migration"], MIGRATION_ID);
    assert_eq!(applied["outcome"], "completed");

    // Verify status, plan, and idempotent re-apply.
    assert_eq!(
        planner.status(wp_manifest).await.unwrap()["completed"],
        true
    );
    assert_eq!(
        planner.plan_warm_pool_v2().await.unwrap()["postcondition_ready"],
        true
    );
    let reapplied = migrator
        .apply_warm_pool_v2(&wp_checksum, fixture_release())
        .await
        .unwrap();
    assert_eq!(reapplied["outcome"], "already_completed");

    // Predecessor receipts and checksums remain 100% untouched.
    assert_eq!(
        ledger
            .find_one(doc! {"_id": format!("completed:{}", atomic_lifecycle::MIGRATION_ID)})
            .await
            .unwrap(),
        Some(conv_receipt)
    );
    assert_eq!(
        ledger
            .find_one(
                doc! {"_id": format!("completed:{}", Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)}
            )
            .await
            .unwrap(),
        Some(owner_idx_receipt)
    );
    assert_eq!(
        atomic_lifecycle::manifest(&admin_db)
            .await
            .unwrap()
            .checksum(),
        conv_checksum_before
    );
    assert_eq!(
        migrator
            .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
            .unwrap()
            .checksum(),
        owner_idx_checksum_before
    );

    // 4. Verify `outbox_debts` collMod accepts `pool_claim_cleanup` and preserves prior rules.
    outbox
        .insert_one(outbox_row(POOL_CLAIM_CLEANUP, "debt-pool-1", "debt-pool-1"))
        .await
        .unwrap();
    for existing_kind in [
        "credential_revoke",
        "channel_unbind",
        "home_storage_release",
    ] {
        let id = format!("debt-{existing_kind}");
        outbox
            .insert_one(outbox_row(existing_kind, &id, &id))
            .await
            .unwrap();
    }
    let bad_kind = outbox
        .insert_one(outbox_row("unknown_kind", "debt-bad", "debt-bad"))
        .await
        .unwrap_err();
    assert_write_error_code(&bad_kind, 121);
    let bad_key_mismatch = outbox
        .insert_one(outbox_row(POOL_CLAIM_CLEANUP, "debt-a", "debt-b"))
        .await
        .unwrap_err();
    assert_write_error_code(&bad_key_mismatch, 121);

    // 5. Verify `warm_pool_targets_v2` $jsonSchema invariants (I1 non-negative long, I2 zero-claims removal gate, bounds).
    let targets = admin_db.collection::<Document>(WARM_POOL_TARGETS_V2);
    targets
        .insert_one(pool_target_doc("pool-alpha", "active", 0_i64))
        .await
        .unwrap();

    // Reject negative active_claims on insert and on $inc underflow.
    let neg_insert = targets
        .insert_one(pool_target_doc("pool-neg", "active", -1_i64))
        .await
        .unwrap_err();
    assert_write_error_code(&neg_insert, 121);
    let underflow = targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$inc": {"active_claims": -1_i64}},
        )
        .await
        .unwrap_err();
    assert_write_error_code(&underflow, 121);

    // Reject Int32 active_claims (must be BSON Int64 / long).
    let mut wrong_int_type = pool_target_doc("pool-int32", "active", 0_i64);
    wrong_int_type.insert("active_claims", 0_i32);
    assert_write_error_code(&targets.insert_one(wrong_int_type).await.unwrap_err(), 121);

    // Reject shard_id outside 0..=1023 and invalid status.
    let mut bad_shard = pool_target_doc("pool-bad-shard", "active", 0_i64);
    bad_shard.insert("shard_id", 1024_i32);
    assert_write_error_code(&targets.insert_one(bad_shard).await.unwrap_err(), 121);
    assert_write_error_code(
        &targets
            .insert_one(pool_target_doc("pool-bad-status", "zombie", 0_i64))
            .await
            .unwrap_err(),
        121,
    );

    // Increment active_claims to 1, drain, and prove Invariant I2 blocks removing & retired!
    targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$inc": {"active_claims": 1_i64}},
        )
        .await
        .unwrap();
    targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$set": {"status": "draining"}},
        )
        .await
        .unwrap();
    let removing_with_claim = targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$set": {"status": "removing"}},
        )
        .await
        .unwrap_err();
    assert_write_error_code(&removing_with_claim, 121);
    let retired_with_claim = targets
        .insert_one(pool_target_doc("pool-retired-claim", "retired", 1_i64))
        .await
        .unwrap_err();
    assert_write_error_code(&retired_with_claim, 121);
    let removing_insert_with_claim = targets
        .insert_one(pool_target_doc("pool-removing-claim", "removing", 1_i64))
        .await
        .unwrap_err();
    assert_write_error_code(&removing_insert_with_claim, 121);

    // Once active_claims returns to 0, draining -> removing -> retired succeeds cleanly.
    targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$inc": {"active_claims": -1_i64}},
        )
        .await
        .unwrap();
    targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$set": {"status": "removing"}},
        )
        .await
        .unwrap();
    targets
        .update_one(
            doc! {"_id": "pool-alpha"},
            doc! {"$set": {"status": "retired"}},
        )
        .await
        .unwrap();

    // 6. Verify `lane_releases` and `pool_claim_leases` schemas and indexes.
    let lanes = admin_db.collection::<Document>(LANE_RELEASES);
    lanes
        .insert_one(doc! {
            "_id": "agent",
            "status": "active",
            "shard_id": i32::from(pool_shard_id("agent")),
            "release_seq": 1_i64,
            "active_image": "registry.example/runtime@sha256:1111",
            "active_default_pool_id": "pool-alpha",
            "candidate": Bson::Null,
        })
        .await
        .unwrap();
    lanes
        .insert_one(doc! {
            "_id": "machine",
            "status": "active",
            "shard_id": i32::from(pool_shard_id("machine")),
            "release_seq": 1_i64,
            "candidate": {
                "pool_id": "pool-machine-2",
                "target_image": "registry.example/runtime@sha256:2222",
                "release_seq": 2_i64,
                "registered_at_ms": 1_000_i64,
                "deadline_at_ms": 901_000_i64,
            },
        })
        .await
        .unwrap();
    let bad_lane = lanes
        .insert_one(doc! {
            "_id": "invalid_lane",
            "status": "active",
            "shard_id": 0_i32,
            "release_seq": 0_i64,
        })
        .await
        .unwrap_err();
    assert_write_error_code(&bad_lane, 121);
    let bad_lane_status = lanes
        .update_one(
            doc! {"_id": "agent"},
            doc! {"$set": {"status": "retired"}},
        )
        .await
        .unwrap_err();
    assert_write_error_code(&bad_lane_status, 121);

    let leases = admin_db.collection::<Document>(POOL_CLAIM_LEASES);
    let lease_doc = doc! {
        "_id": "a".repeat(64),
        "pool_id": "pool-alpha",
        "sandbox_id": "sandbox-a",
        "owner_id": "owner-a",
        "claim_name": "b".repeat(48),
        "op_id": "op-1",
        "op_fence": 1_i64,
        "created_at_ms": 1_000_i64,
    };
    leases.insert_one(lease_doc.clone()).await.unwrap();
    let dup_lease = leases.insert_one(lease_doc).await.unwrap_err();
    assert_write_error_code(&dup_lease, 11000);
    let zero_fence_lease = leases
        .insert_one(doc! {
            "_id": "c".repeat(64),
            "pool_id": "pool-alpha",
            "sandbox_id": "sandbox-b",
            "owner_id": "owner-a",
            "claim_name": "d".repeat(48),
            "op_id": "op-2",
            "op_fence": 0_i64,
            "created_at_ms": 1_000_i64,
        })
        .await
        .unwrap_err();
    assert_write_error_code(&zero_fence_lease, 121);

    // Verify expected indexes were created on all three new collections.
    let target_indexes: Vec<mongodb::IndexModel> = targets
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(target_indexes.len(), 4);
    assert!(target_indexes.iter().any(|idx| {
        idx.options.as_ref().and_then(|o| o.name.as_deref())
            == Some("warm_pool_targets_v2_non_retired_shard")
            && idx
                .options
                .as_ref()
                .and_then(|o| o.partial_filter_expression.as_ref())
                == Some(&doc! {"status": {"$in": ["preparing", "active", "draining", "removing"]}})
    }));

    let lease_indexes: Vec<mongodb::IndexModel> = leases
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(lease_indexes.len(), 3);
    assert!(lease_indexes
        .iter()
        .any(|idx| idx.keys == doc! {"pool_id": 1, "_id": 1}));

    let lane_indexes: Vec<mongodb::IndexModel> = lanes
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(lane_indexes.len(), 2);
    assert!(lane_indexes
        .iter()
        .any(|idx| idx.keys == doc! {"shard_id": 1, "_id": 1}));

    admin_db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn legacy_warm_sandboxes_residue_converges_idempotently_and_protects_unreleased_homes() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let admin_client = Client::with_uri_str(&uri).await.unwrap();
    let db_name = format!("warm_pool_v2_legacy_{}", uuid::Uuid::new_v4().simple());
    let admin_db = admin_client.database(&db_name);

    let operator_db = restricted_user(
        &admin_db,
        &uri,
        "wpv2-legacy-op",
        crate::operator_role(&db_name, atomic_lifecycle::LEDGER),
        None,
    )
    .await;
    atomic_lifecycle::runner(&operator_db)
        .await
        .unwrap()
        .activate("Drained legacy writers")
        .await
        .unwrap();

    let migrator_db = restricted_user(
        &admin_db,
        &uri,
        "wpv2-legacy-mig",
        atomic_lifecycle::role(&db_name, true),
        None,
    )
    .await;
    let migrator = atomic_lifecycle::runner(&migrator_db).await.unwrap();

    let conv = migrator.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
    atomic_lifecycle::apply(&migrator, &conv.checksum(), fixture_release())
        .await
        .unwrap();
    let owner_idx = migrator
        .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
        .unwrap();
    migrator
        .apply_outbox_owner_index(&owner_idx.checksum(), fixture_release())
        .await
        .unwrap();

    // Seed legacy warm_sandboxes rows: claimed, already-retired, clean residue, and unreleased residue.
    let legacy = admin_db.collection::<Document>(LEGACY_WARM_SANDBOXES);
    let claimed = doc! {
        "_id": "warm-claimed",
        "state": "claimed",
        "revision": 5_i64,
        "retirement_settled": 1_i32,
        "record": {"id": "warm-claimed", "state": "claimed", "revision": 5_i64},
    };
    let already_retired = doc! {
        "_id": "warm-retired",
        "state": "retired",
        "revision": 2_i64,
        "retirement_settled": 1_i32,
        "record": {"id": "warm-retired", "state": "retired", "revision": 2_i64},
    };
    let clean_residue = doc! {
        "_id": "warm-ready-clean",
        "state": "ready",
        "revision": 3_i64,
        "lease_holder": "stale-worker",
        "lease_until": "2026-01-01T00:00:00Z",
        "check_after": "2026-01-01T00:00:00Z",
        "record": {
            "id": "warm-ready-clean",
            "state": "ready",
            "revision": 3_i64,
            "home": {"released": true, "receipt": {"storage_reference": "released-disk"}},
            "lease": {"holder": "stale-worker"},
        },
    };
    let unreleased_residue = doc! {
        "_id": "warm-unreleased",
        "state": "preparing",
        "revision": 1_i64,
        "record": {
            "id": "warm-unreleased",
            "state": "preparing",
            "revision": 1_i64,
            "runtime": {"runtime_id": "live-runtime"},
        },
    };
    legacy
        .insert_many([
            claimed.clone(),
            already_retired.clone(),
            clean_residue,
            unreleased_residue,
        ])
        .await
        .unwrap();

    let wp = migrator
        .manifest(Runner::WARM_POOL_V2_MIGRATION_ID)
        .unwrap();
    let wp_checksum = wp.checksum();

    // Must refuse to silently drop an unreleased runtime allocation.
    assert_eq!(
        migrator
            .apply_warm_pool_v2(&wp_checksum, fixture_release())
            .await
            .unwrap_err(),
        "legacy warm sandbox residue holds unreleased runtime or home"
    );
    assert_eq!(migrator.status(wp).await.unwrap()["completed"], false);

    // Once the live runtime is cleared, convergence succeeds cleanly and preserves terminal rows.
    legacy
        .update_one(
            doc! {"_id": "warm-unreleased"},
            doc! {"$unset": {"record.runtime": ""}},
        )
        .await
        .unwrap();
    assert_eq!(
        migrator
            .apply_warm_pool_v2(&wp_checksum, fixture_release())
            .await
            .unwrap()["outcome"],
        "completed"
    );

    assert_eq!(
        legacy.find_one(doc! {"_id": "warm-claimed"}).await.unwrap(),
        Some(claimed)
    );
    assert_eq!(
        legacy.find_one(doc! {"_id": "warm-retired"}).await.unwrap(),
        Some(already_retired)
    );

    let converged_clean = legacy
        .find_one(doc! {"_id": "warm-ready-clean"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(converged_clean.get_str("state").unwrap(), "retired");
    assert_eq!(converged_clean.get_i64("revision").unwrap(), 4);
    assert_eq!(converged_clean.get_i32("retirement_settled").unwrap(), 1);
    assert!(!converged_clean.contains_key("lease_holder"));
    assert!(!converged_clean.contains_key("lease_until"));
    assert!(!converged_clean.contains_key("check_after"));
    let converged_record = converged_clean.get_document("record").unwrap();
    assert_eq!(converged_record.get_str("state").unwrap(), "retired");
    assert_eq!(converged_record.get_i64("revision").unwrap(), 4);
    assert!(!converged_record.contains_key("lease"));

    let converged_unreleased = legacy
        .find_one(doc! {"_id": "warm-unreleased"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(converged_unreleased.get_str("state").unwrap(), "retired");
    assert_eq!(
        converged_unreleased.get_i32("retirement_settled").unwrap(),
        1
    );

    // Re-apply is idempotent.
    assert_eq!(
        migrator
            .apply_warm_pool_v2(&wp_checksum, fixture_release())
            .await
            .unwrap()["outcome"],
        "already_completed"
    );

    admin_db.drop().await.unwrap();
}
