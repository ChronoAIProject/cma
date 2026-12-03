use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    error::{ErrorKind, WriteFailure},
    Database,
};

use super::{convergence, debts::*, *};

#[path = "capture_hold_tests.rs"]
mod capture_holds;
#[path = "safety_tests.rs"]
mod safety;
#[path = "work_step_tests.rs"]
mod work_step_cleanup;

#[test]
fn deterministic_keys_and_crc_vectors() {
    for (kind, expected) in [
        (
            CREDENTIAL_REVOKE,
            "8e9fbd979a2f10250241ac1a4abe7eea1bd1b802537de361d7a4a3c4d157fac0",
        ),
        (
            "channel_unbind",
            "cbb4e814cfdead5b4c4d0339f7fe8fab9e6651e0d346a3c2c9d3dd8320e54550",
        ),
        (
            HOME_STORAGE_RELEASE,
            "349bcb0677c87a5d366cb5f4911e73bbae46c5ba0afd39ca2ccccc84b40579ff",
        ),
    ] {
        assert_eq!(debt_key("sandbox-a", kind, 7), expected);
        assert_ne!(debt_key("sandbox-a", kind, 8), expected);
    }
    assert_eq!(SHARD_BUCKET_COUNT, 1024);
    for (id, bucket) in [
        ("", 0),
        ("123456789", 294),
        ("sandbox-a", 222),
        ("sandbox-b", 356),
        ("☃", 852),
    ] {
        assert_eq!(sandbox_shard_id(id), bucket);
    }
}

fn sandbox(id: &str, status: &str, step: &str) -> Document {
    doc! {
        "_id": id, "status": status, "owner": "fixture-owner", "revision": 4_i64,
        "work_pending": step != "none", "retired_at": null,
        "record": {
            "id": id, "owner": "fixture-owner", "status": status, "revision": 4_i64,
            "work": {"step": {"kind": step}, "next_fence": 7_i64, "lease": {"fence": 6_i64}},
            "credential": {"revoke_debt": []}, "lifecycle": {},
        },
    }
}

/// The row the current strict reader accepts: no settled legacy work step.
fn without_step(row: &Document) -> Document {
    let mut row = row.clone();
    let work = row
        .get_document_mut("record")
        .and_then(|record| record.get_document_mut("work"))
        .unwrap();
    assert!(work.remove("step").is_some());
    row
}

fn has_step(row: &Document) -> bool {
    row.get_document("record")
        .and_then(|record| record.get_document("work"))
        .unwrap()
        .contains_key("step")
}

async fn runner(db: &Database) -> (Runner, Manifest) {
    let manifest = manifest(db).await.unwrap();
    let runner = Runner::new(
        db,
        crate::tests::LEDGER,
        SERVICE,
        &[
            manifest,
            revive_drain::bootstrap_manifest(db).await.unwrap(),
        ],
    );
    runner.activate("fixture cutover").await.unwrap();
    (runner, manifest)
}

async fn run(runner: &Runner, manifest: Manifest) -> crate::Result<serde_json::Value> {
    apply(
        runner,
        &manifest.checksum(),
        Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        },
    ).await
}

async fn rows(db: &Database, name: &str) -> Vec<Document> {
    db.collection::<Document>(name)
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn migrates_exact_legacy_states_once_and_backfills_shards() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let mut installing = sandbox("sandbox-a", "installing", "deliver_initial_credential");
    let record = installing.get_document_mut("record").unwrap();
    record.insert(
        "credential",
        doc! {"current": {"provider_key_id": "fixture-key"}},
    );
    record.insert(
        "lifecycle",
        doc! {"home": {
            "request": {"sandbox_id": "sandbox-a", "volume_id": "fixture-volume"},
            "receipt": {"storage_reference": "fixture-home"}
        }},
    );
    let mut revive = sandbox("revive", "reviving", "run_lifecycle_operation");
    revive.get_document_mut("record").unwrap().insert(
        "lifecycle",
        doc! {
            "operation": {"purpose": "revive"},
            "checkpoints": {"latest": {"epoch": 1}},
        },
    );
    let mut rotation = revive.clone();
    rotation.insert("_id", "other-lifecycle");
    rotation.get_document_mut("record").unwrap().insert(
        "lifecycle",
        doc! {"operation": {"purpose": "image_rotation"}},
    );
    let mut assigned = sandbox("assigned", "active", "none");
    assigned.insert("shard_id", 91_i32);
    let initial_terminal = sandbox("retired", "retired", "none");
    let initial_failed = sandbox("already-failed", "failed", "none");
    sandboxes
        .insert_many([
            installing,
            revive,
            rotation,
            assigned.clone(),
            initial_terminal.clone(),
            initial_failed.clone(),
            sandbox("provision", "provisioning", "provision_runtime"),
            sandbox("active", "active", "activate"),
            sandbox("retiring", "retiring", "stop_agents"),
            sandbox("idle-creation", "installing", "none"),
            sandbox("idle-revive", "reviving", "none"),
        ])
        .await
        .unwrap();
    db.collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {"_id": "sandbox-a", "record": {
            "sandbox_id": "sandbox-a", "owner": "fixture-owner", "operation_id": "fixture-mint",
            "identity": {"kind": "prepared", "request_digest": "fixture-digest",
                         "provider_identity": "fixture-provider"},
        }})
        .await
        .unwrap();
    db.collection::<Document>("sandbox_credentials")
        .insert_one(doc! {
            "_id": "fixture-custody", "sandbox_id": "sandbox-a", "owner": "fixture-owner",
            "provider_key_id": "fixture-unpublished",
        })
        .await
        .unwrap();
    for name in ["workspaces", "agents"] {
        db.collection::<Document>(name)
            .insert_one(doc! {"_id": "fixture-child", "sandbox_id": "sandbox-a"})
            .await
            .unwrap();
    }
    db.collection::<Document>("agent_commands")
        .insert_many([
            doc! {"_id": "fixture-command", "agent_id": "fixture-child", "status": "queued"},
            doc! {"_id": "historical-command", "agent_id": "missing-agent", "status": "completed"},
        ])
        .await
        .unwrap();

    let (runner, manifest) = runner(&db).await;
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    let snapshot = rows(&db, convergence::SANDBOXES).await;
    let find = |id| {
        snapshot
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap()
    };
    for id in ["provision", "sandbox-a", "idle-creation"] {
        let row = find(id);
        assert_eq!(row.get_str("status").unwrap(), "failed");
        assert!(row.get_bool("owner_slot_released").unwrap());
        assert!(!row.get_bool("work_pending").unwrap());
        assert_eq!(row.get_i64("revision").unwrap(), 5);
        let saved = row.get_document("record").unwrap();
        assert_eq!(saved.get_str("status").unwrap(), "failed");
        assert!(!saved.get_document("work").unwrap().contains_key("lease"));
        assert!(!has_step(row));
    }
    let paused = find("revive");
    assert_eq!(paused.get_str("status").unwrap(), "paused");
    assert!(!paused.get_bool("work_pending").unwrap());
    assert!(!has_step(paused));
    let paused_lifecycle = paused
        .get_document("record")
        .unwrap()
        .get_document("lifecycle")
        .unwrap();
    assert!(paused_lifecycle.contains_key("checkpoints"));
    assert!(!paused_lifecycle.contains_key("operation"));
    for (id, status) in [
        ("active", "active"),
        ("retiring", "retiring"),
        ("idle-revive", "reviving"),
        ("other-lifecycle", "reviving"),
    ] {
        assert_eq!(find(id).get_str("status").unwrap(), status);
        assert_eq!(
            find(id).get_i32("shard_id").unwrap(),
            i32::from(sandbox_shard_id(id))
        );
    }
    assert_eq!(*find("assigned"), without_step(&assigned));
    assert_eq!(*find("retired"), without_step(&initial_terminal));
    let failed_shard = i32::from(sandbox_shard_id("already-failed"));
    let mut expected_failed = without_step(&initial_failed);
    expected_failed.insert("shard_id", failed_shard);
    assert_eq!(*find("already-failed"), expected_failed);
    // Only pending legacy steps remain, held for reconciliation.
    let pending: Vec<_> = snapshot
        .iter()
        .filter(|row| has_step(row))
        .map(|row| row.get_str("_id").unwrap())
        .collect();
    assert_eq!(pending, ["active", "other-lifecycle", "retiring"]);

    let debts = rows(&db, OUTBOX_DEBTS).await;
    assert_eq!(debts.len(), 2);
    for (debt, kind) in debts.iter().zip([HOME_STORAGE_RELEASE, CREDENTIAL_REVOKE]) {
        assert_eq!(debt.get_str("_id").unwrap(), debt_key("sandbox-a", kind, 7));
        assert_eq!(
            debt.get_str("debt_key").unwrap(),
            debt.get_str("_id").unwrap()
        );
        assert_eq!(debt.get_str("status").unwrap(), PENDING);
        assert_eq!(debt.get_i32("shard_id").unwrap(), 222);
        assert_eq!(debt.get_str("owner_id").unwrap(), "fixture-owner");
    }
    assert_eq!(
        debts[0]
            .get_document("payload")
            .unwrap()
            .get_str("home_pvc")
            .unwrap(),
        "fixture-home"
    );
    let credential = debts[1].get_document("payload").unwrap();
    assert_eq!(credential.get_str("mint_op_id").unwrap(), "fixture-mint");
    assert_eq!(
        credential.get_array("legacy_provider_key_ids").unwrap(),
        &vec![
            mongodb::bson::Bson::String("fixture-key".into()),
            mongodb::bson::Bson::String("fixture-unpublished".into()),
        ]
    );
    for name in ["workspaces", "agents", "agent_commands"] {
        let documents = rows(&db, name).await;
        assert_eq!(documents[0].get_i32("shard_id").unwrap(), 222);
        if name == "agent_commands" {
            assert!(!documents[1].contains_key("shard_id"));
        }
    }

    let ledger = rows(&db, crate::tests::LEDGER).await;
    assert!(ledger
        .iter()
        .any(|row| row.get_str("kind").ok() == Some("completion")));
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, snapshot);
    assert_eq!(rows(&db, OUTBOX_DEBTS).await, debts);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger);

    let retired = sandboxes
        .update_one(
            doc! {"_id": "already-failed", "status": "failed", "revision": 4_i64},
            doc! {"$set": {"status": "retiring", "record.status": "retiring"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(retired.modified_count, 1);
    assert!(sandboxes
        .find_one(doc! {"_id": "already-failed", "status": "retiring", "shard_id": failed_shard})
        .await
        .unwrap()
        .is_some());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn stream_index_allows_legacy_rows_and_rejects_duplicate_sequence() {
    let db = crate::tests::fixture().await;
    let logs = db.collection::<Document>(schema::AGENT_LOG);
    logs.insert_many([
        doc! {"_id": "legacy-1", "agent_id": "fixture-agent", "seq": 1},
        doc! {"_id": "legacy-2", "agent_id": "fixture-agent", "seq": 2},
        doc! {"_id": "legacy-null-1", "agent_id": "fixture-agent", "turn_id": "turn-a", "seq_no": null},
        doc! {"_id": "legacy-null-2", "agent_id": "fixture-agent", "turn_id": "turn-a", "seq_no": null},
    ]).await.unwrap();

    let (runner, manifest) = runner(&db).await;
    run(&runner, manifest).await.unwrap();
    logs.insert_many([
        doc! {"_id": "legacy-3", "agent_id": "fixture-agent", "seq": 3},
        doc! {"_id": "same-turn", "agent_id": "fixture-agent", "turn_id": "turn-a", "seq_no": 1_i64},
        doc! {"_id": "other-turn", "agent_id": "fixture-agent", "turn_id": "turn-b", "seq_no": 1_i64},
        doc! {"_id": "other-agent", "agent_id": "another-agent", "turn_id": "turn-a", "seq_no": 1_i64},
    ]).await.unwrap();
    let error = logs.insert_one(
        doc! {"_id": "duplicate", "agent_id": "fixture-agent", "turn_id": "turn-a", "seq_no": 1_i32}
    ).await.unwrap_err();
    assert!(
        matches!(error.kind.as_ref(), ErrorKind::Write(WriteFailure::WriteError(error)) if error.code == 11000)
    );
    assert_eq!(logs.count_documents(doc! {}).await.unwrap(), 8);
    let outbox_indexes: Vec<mongodb::IndexModel> = db
        .collection::<Document>(OUTBOX_DEBTS)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(outbox_indexes.len(), 4);
    for index in outbox_debt_indexes() {
        assert!(outbox_indexes
            .iter()
            .any(|actual| actual.keys.iter().eq(index.keys.iter())));
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn a_debt_write_failure_rolls_back_the_slot_release_and_other_debt() {
    let db = crate::tests::fixture().await;
    schema::register(&db).await.unwrap();
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let mut original = sandbox("sandbox-a", "installing", "deliver_initial_credential");
    let record = original.get_document_mut("record").unwrap();
    record.insert(
        "credential",
        doc! {"current": {"provider_key_id": "fixture-key"}},
    );
    record.insert(
        "lifecycle",
        doc! {"home": {"request": {"sandbox_id": "different-owner-sandbox"}}},
    );
    sandboxes.insert_one(original.clone()).await.unwrap();

    let (runner, manifest) = runner(&db).await;
    assert_eq!(
        run(&runner, manifest).await.unwrap_err(),
        "legacy home belongs to a different sandbox"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, vec![original]);
    assert!(rows(&db, OUTBOX_DEBTS).await.is_empty());
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], false);
    db.drop().await.unwrap();
}

#[test]
fn wave_one_manifest_preserves_the_shipped_checksum() {
    assert_eq!(wave_one::MANIFEST.id, "atomic-lifecycle-v2-convergence");
    assert_eq!(
        wave_one::MANIFEST.checksum(),
        "103140978fcffd13c96fd0dfe6ae1192573d7c9d921e1668cb8d54af27cd2095"
    );
}
