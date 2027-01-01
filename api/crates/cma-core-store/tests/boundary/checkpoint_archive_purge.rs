use cma_core_store::checkpoint_objects::{
    model::{object_key, ArchiveState, ManifestDoc, SnapshotExportOrigin},
    model_rules::*,
    purge::*,
    purge_rules::*,
};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxCheckpointCapture, SandboxRuntimeProvisionReservation,
    SandboxStatus,
};
use mongodb::{
    bson::{deserialize_from_document, doc, serialize_to_document, Bson, DateTime, Document},
    Client, Database,
};

use super::retained_decisions::sandbox;

#[test]
fn only_an_unfinished_retirement_archive_holds() {
    assert!(checkpoint_archive_held(Some(true)));
    assert!(!checkpoint_archive_held(Some(false)));
    assert!(!checkpoint_archive_held(None));
}

#[test]
fn a_cleanup_never_claims_a_published_or_held_archive() {
    for state in [CHECKPOINT_ARCHIVE_UPLOADING, CHECKPOINT_ARCHIVE_DELETING] {
        for pending in [None, Some(false)] {
            let claim = checkpoint_cleanup_start(pending, state, "cpa_fixture").unwrap();
            assert_eq!(claim.id, "cpa_fixture");
            assert_eq!(claim.from, ["uploading", "deleting"]);
            assert_eq!(claim.to, "deleting");
        }
        assert!(checkpoint_cleanup_start(Some(true), state, "cpa_fixture").is_none());
    }
    for pending in [None, Some(false), Some(true)] {
        let published = checkpoint_cleanup_start(pending, CHECKPOINT_ARCHIVE_PUBLISHED, "cpa");
        assert!(published.is_none());
    }
}

fn runtime() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(2),
        bound_at: "2026-09-05T00:00:00Z".into(),
    }
}

fn operated(kind: &str) -> Sandbox {
    let mut sandbox = sandbox();
    let lease = doc! {
        "op_id": "operation", "op_kind": kind, "op_fence": 2_i64, "owner_member": "member",
        "lease_until_ms": 100_i64, "deadline_at_ms": 200_i64, "phase": "executing",
    };
    sandbox.hydrate_operation_lease(Some(deserialize_from_document(lease).unwrap()));
    sandbox
}

fn archived(verified: bool) -> Sandbox {
    let digest = "a".repeat(64);
    let receipt = doc! {
        "manifest_sha256": &digest, "custody_sha256": &digest, "verification_sha256": &digest,
    };
    let gate = doc! {
        "format": 1, "operation_id": "operation", "plan_sha256": &digest,
        "source_sha256": &digest, "exclusion_sha256": &digest,
        "verified": verified.then_some(receipt),
    };
    let mut sandbox = sandbox();
    sandbox.lifecycle.retirement_archive = Some(deserialize_from_document(gate).unwrap());
    sandbox
}

#[test]
fn each_kind_of_open_work_keeps_the_archives() {
    let allowed =
        |sandbox: &Sandbox, id: &str| checkpoint_retirement_allowed(retired_sandbox(sandbox), id);
    for settled in [sandbox(), operated("retire_sandbox"), archived(true)] {
        assert!(allowed(&settled, "sbx_lifecycle"));
        assert!(!allowed(&settled, "sbx_another"));
    }

    let mut retiring = sandbox();
    retiring.status = SandboxStatus::Retiring;
    let mut running = sandbox();
    running.runtime = Some(runtime());
    let mut provisioning = sandbox();
    provisioning.lifecycle.runtime_provision = Some(SandboxRuntimeProvisionReservation {
        operation_id: "operation".into(),
        generation: 3,
    });
    let mut capturing = sandbox();
    let capture: SandboxCheckpointCapture = deserialize_from_document(doc! {
        "capture_id": "capture", "started_at": "2026-09-05T00:00:00Z",
        "runtime": serialize_to_document(&runtime()).unwrap(),
        "checkpoint_epoch": 1_i64, "phase": "capture",
        "work": { "ready_at": "2026-09-05T00:00:00Z", "next_fence": 1_i64, "attempts": 0 },
    })
    .unwrap();
    capturing.lifecycle.checkpoint_capture = Some(capture);
    for open in [
        retiring,
        running,
        provisioning,
        capturing,
        operated("provision_sandbox"),
        archived(false),
    ] {
        assert!(!allowed(&open, "sbx_lifecycle"));
    }
}

fn manifest(snapshot: bool, upload_confirmed: bool) -> ManifestDoc {
    ManifestDoc {
        id: "cpa_00000000000000000000000000000000".into(),
        document_schema_version: 1,
        sandbox_id: "sbx_lifecycle".into(),
        object_reference: format!("home-{}.cma", "a".repeat(64)),
        sha256: "a".repeat(64),
        size_bytes: 1,
        object_key: object_key("sbx_lifecycle", "cpa_00000000000000000000000000000000"),
        state: ArchiveState::Deleting,
        upload_confirmed,
        cleanup_after: DateTime::from_millis(1),
        snapshot_export: snapshot.then_some(SnapshotExportOrigin {
            capture_epoch: 1,
            claim_fence: 1,
        }),
    }
}

#[test]
fn a_key_that_can_be_written_again_keeps_its_fence() {
    use CheckpointCleanupEnd::{Fence, Remove};
    for (snapshot, confirmed, permanent, expected) in [
        (true, true, true, Fence),
        (true, true, false, Fence),
        (true, false, true, Fence),
        (true, false, false, Fence),
        (false, false, false, Fence),
        (false, false, true, Remove),
        (false, true, false, Remove),
        (false, true, true, Remove),
    ] {
        assert_eq!(
            checkpoint_cleanup_end(snapshot, confirmed, permanent),
            expected
        );
        assert_eq!(
            cleanup_end(&manifest(snapshot, confirmed), permanent),
            expected
        );
    }
}

#[test]
fn only_a_final_deletion_settles_a_kept_fence() {
    assert!(checkpoint_fence_settles(true, true));
    assert!(!checkpoint_fence_settles(true, false));
    assert!(!checkpoint_fence_settles(false, true));
    assert!(!checkpoint_fence_settles(false, false));
}

#[test]
fn retirement_and_cleanup_name_exact_states() {
    let change = checkpoint_sandbox_retirement();
    assert_eq!(
        (change.receipt, change.published, change.uploading),
        ("shared_receipt", "published", "uploading")
    );
    assert_eq!(change.to, "deleting");
    let page = checkpoint_archive_page();
    assert_eq!(page.order, [("cleanup_after", 1), ("_id", 1)]);
    assert_eq!(page.limit, 64);
    let due = due_checkpoint_cleanup(7);
    assert_eq!(due.states, ["uploading", "deleting"]);
    assert_eq!((due.comparison, due.through), ("$lte", 7));
}

#[test]
fn a_purge_refuses_the_archive_of_another_sandbox() {
    assert!(checkpoint_purge_owner_matches("sbx_a", "sbx_a"));
    assert!(!checkpoint_purge_owner_matches("sbx_a", "sbx_A"));
    let stored = manifest(false, true);
    let document = serialize_to_document(&stored).unwrap();
    assert_eq!(
        purged_manifest(document.clone(), "sbx_lifecycle").unwrap(),
        stored
    );
    let refused = purged_manifest(document, "sbx_another").unwrap_err();
    assert!(refused
        .to_string()
        .contains("checkpoint purge ownership is corrupt"));
}

#[test]
fn a_purge_ends_when_no_archive_is_left() {
    assert!(checkpoint_purge_complete(false));
    assert!(!checkpoint_purge_complete(true));
}

async fn mongo_fixture() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_checkpoint_purge_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable MongoDB"]
async fn retirement_writes_preserve_damaged_checkpoint_rows() {
    let database = mongo_fixture().await;
    let manifests = database.collection("manifests");
    let gates = database.collection("gates");
    let tombstones = database.collection("tombstones");
    let sandboxes = database.collection("sandboxes");
    let owner = "sbx_lifecycle";
    let rows = CheckpointArchiveRows {
        database: database.clone(),
        manifests: &manifests,
        gates: &gates,
        tombstones: &tombstones,
        sandboxes: &sandboxes,
        read_sandbox: |_| panic!("no Sandbox was stored"),
    };
    let due = DateTime::from_millis(1);
    let cases = ["shared_receipt", "published", "uploading"];
    for state in cases {
        manifests.insert_many([
            doc! {"_id": state, "sandbox_id": owner, "state": state, "cleanup_after": due},
            doc! {"_id": format!("owner-{state}"), "sandbox_id": [owner, "sbx_other"], "state": state},
            doc! {"_id": format!("state-{state}"), "sandbox_id": owner, "state": [state]},
        ]).await.unwrap();
    }
    gates
        .insert_one(doc! {"_id": owner, "document_schema_version": [1_i64]})
        .await
        .unwrap();
    assert!(rows.begin_purge(owner).await.is_err());
    assert_eq!(manifests.count_documents(doc! {}).await.unwrap(), 9);
    assert_eq!(
        gates
            .delete_one(doc! {"_id": owner})
            .await
            .unwrap()
            .deleted_count,
        1
    );

    rows.begin_purge(owner).await.unwrap();
    let gate = gates.find_one(doc! {"_id": owner}).await.unwrap().unwrap();
    assert_eq!(gate.get_i64("document_schema_version").unwrap(), 1);
    assert!(gate.get_bool("retired").unwrap());
    assert!(manifests
        .find_one(doc! {"_id": "shared_receipt"})
        .await
        .unwrap()
        .is_none());
    for state in ["published", "uploading"] {
        let row = manifests
            .find_one(doc! {"_id": state})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("state").unwrap(), "deleting");
        assert_eq!(
            row.get_datetime("cleanup_after").unwrap() == &due,
            state == "uploading"
        );
    }
    for state in cases {
        let wrong_owner = manifests
            .find_one(doc! {"_id": format!("owner-{state}")})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(wrong_owner.get_str("state").unwrap(), state);
        let wrong_state = manifests
            .find_one(doc! {"_id": format!("state-{state}")})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            wrong_state.get_array("state").unwrap(),
            &[Bson::from(state)]
        );
    }
    manifests.delete_many(doc! {"_id": {"$in": ["published", "uploading", "state-shared_receipt", "state-published", "state-uploading"]}}).await.unwrap();
    assert!(rows.finish_purge(owner).await.is_err());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable MongoDB replica set"]
async fn checkpoint_cleanup_writes_require_the_exact_archive_and_key() {
    use cma_core_store::{checkpoint_objects::tombstones::CheckpointTombstoneIdentity, CoreStore};

    let database = mongo_fixture().await;
    let manifests = database.collection("manifests");
    let gates = database.collection("gates");
    let tombstones = database.collection("tombstones");
    let sandboxes = database.collection("sandboxes");
    let rows = CheckpointArchiveRows {
        database: database.clone(),
        manifests: &manifests,
        gates: &gates,
        tombstones: &tombstones,
        sandboxes: &sandboxes,
        read_sandbox: |_| panic!("no Sandbox was stored"),
    };
    let manifest = manifest(false, true);
    let exact = serialize_to_document(&manifest).unwrap();
    let key = manifest.object_key.as_str();
    let owner = manifest.sandbox_id.as_str();
    let identity = || CheckpointTombstoneIdentity {
        id: &manifest.id,
        object_key: key,
        sandbox_id: owner,
    };
    let core = CoreStore::new(database.clone());
    let now = DateTime::from_millis(42);
    for (field, wrong) in [
        ("sandbox_id", Bson::from("sbx_other")),
        ("sandbox_id", Bson::from(vec![owner])),
        ("object_key", Bson::from("another-key")),
        ("object_key", Bson::from(vec![key])),
        ("state", Bson::from(vec!["deleting"])),
    ] {
        let mut row = exact.clone();
        row.insert(field, wrong);
        manifests.insert_one(row.clone()).await.unwrap();
        assert!(!rows.claim_cleanup(&manifest).await.unwrap(), "{row}");
        assert!(!rows.remove_manifest(&manifest).await.unwrap(), "{row}");
        let mut session = database.client().start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        assert!(
            !core
                .stage_checkpoint_tombstone(&manifests, &tombstones, identity(), now, &mut session)
                .await
                .unwrap(),
            "{row}"
        );
        session.commit_transaction().await.unwrap();
        assert_eq!(tombstones.count_documents(doc! {}).await.unwrap(), 0);
        assert_eq!(manifests.find_one(doc! {}).await.unwrap(), Some(row));
        manifests.delete_many(doc! {}).await.unwrap();
    }
    let mut uploading = manifest.clone();
    uploading.state = ArchiveState::Uploading;
    manifests
        .insert_one(serialize_to_document(&uploading).unwrap())
        .await
        .unwrap();
    assert!(rows.claim_cleanup(&uploading).await.unwrap());
    assert!(rows.claim_cleanup(&manifest).await.unwrap());
    assert!(rows.remove_manifest(&manifest).await.unwrap());
    manifests.insert_one(exact).await.unwrap();
    let mut session = database.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    assert!(core
        .stage_checkpoint_tombstone(&manifests, &tombstones, identity(), now, &mut session)
        .await
        .unwrap());
    session.commit_transaction().await.unwrap();

    let retry =
        |object_key| doc! {"_id": &manifest.id, "object_key": object_key, "next_attempt_at": now};
    let condition = doc! {"_id": &manifest.id};
    let damaged = retry(Bson::from(vec![key]));
    tombstones
        .replace_one(condition.clone(), damaged.clone())
        .await
        .unwrap();
    assert!(rows.settle_fence(&manifest, true, true, now).await.unwrap());
    assert_eq!(
        tombstones.find_one(condition.clone()).await.unwrap(),
        Some(damaged)
    );
    tombstones
        .replace_one(condition.clone(), retry(Bson::from(key)))
        .await
        .unwrap();
    assert!(rows.settle_fence(&manifest, true, true, now).await.unwrap());
    let settled: Document = tombstones.find_one(condition).await.unwrap().unwrap();
    assert!(!settled.contains_key("next_attempt_at"));
    assert_eq!(settled.get_datetime("deletion_fenced_at").unwrap(), &now);
    database.drop().await.unwrap();
}

#[test]
fn the_scan_leaves_out_channel_roots_before_its_page() {
    let absent = doc! { "$exists": false };
    let one = doc! { "$limit": 1 };
    let id = doc! { "$project": { "_id": 1 } };
    assert_eq!(
        retired_candidates(),
        [
            doc! { "$match": { "state": { "$in": ["published", "uploading", "shared_receipt"] } } },
            doc! { "$group": { "_id": "$sandbox_id" } },
            doc! { "$lookup": {
                "from": "sandboxes", "localField": "_id", "foreignField": "_id", "as": "sandbox",
            } },
            doc! { "$match": { "sandbox.status": "retired" } },
            doc! { "$match": {
                "sandbox.channel_creation": &absent,
                "sandbox.channel_provisioning": &absent,
                "sandbox.channel_home_provenance": &absent,
                "sandbox.channel_home_prepare_evidence": &absent,
                "sandbox.channel_retirement": &absent,
                "sandbox.channel_storage_retention": &absent,
            } },
            doc! { "$lookup": {
                "from": "bridge_allocations", "localField": "_id",
                "foreignField": "sandbox_admission.sandbox_id",
                "pipeline": [&one, &id], "as": "channel_admission",
            } },
            doc! { "$match": { "channel_admission": { "$size": 0 } } },
            doc! { "$lookup": {
                "from": "bridge_allocations", "localField": "_id",
                "foreignField": "record.placement.target.sandbox_id",
                "pipeline": [
                    { "$match": { "$or": [
                        { "creates_sandbox": true },
                        { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
                        { "sandbox_admission": { "$exists": true } },
                    ] } },
                    &one,
                    &id,
                ],
                "as": "channel_allocation",
            } },
            doc! { "$match": { "channel_allocation": { "$size": 0 } } },
            doc! { "$sort": { "_id": 1 } },
            doc! { "$limit": 64_i64 },
            doc! { "$project": { "_id": 1 } },
        ]
    );
}
