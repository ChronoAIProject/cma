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
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, DateTime};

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
