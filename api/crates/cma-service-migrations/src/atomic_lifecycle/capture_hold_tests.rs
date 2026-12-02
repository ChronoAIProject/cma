use mongodb::bson::Bson;
use sha2::{Digest, Sha256};

use super::*;

const AT: &str = "2026-09-05T00:31:00Z";

// F6's serialized 27ba534236 inputs at a7e6f5ac54. Complete only the
// Sandbox envelope and the derived identity so both rows can coexist.
fn predecessor_row(id: &str, mut record: Document) -> Document {
    let lifecycle = record.get_document_mut("lifecycle").unwrap();
    let hold = lifecycle.get_document_mut("checkpoint_capture").unwrap();
    let runtime = hold.get_document_mut("runtime").unwrap();
    // Use a valid persisted boot identity in the migration envelope.
    runtime.insert("boot_id", "c".repeat(32));
    let runtime = runtime.clone();
    let resume = hold.get_str("phase").unwrap() == "resume_writers";
    let authority = hold.get_document_mut("authority").unwrap();
    let generation = convergence::int(authority, "generation").unwrap();
    let resume_generation = convergence::int(authority, "writer_resume_generation").unwrap();
    let operation_id = format!("sandbox-lifecycle-v1:{id}:{generation}");
    let identity = if resume_generation == 0 {
        operation_id.clone()
    } else {
        format!("{operation_id}:writer-hold:{resume_generation}")
    };
    authority.insert("operation_id", operation_id);
    authority.insert(
        "writer_resume_token",
        format!("{:x}", Sha256::digest(identity)),
    );
    if resume {
        lifecycle.insert("checkpoint_epoch_high_water", 10_i64);
    }
    let archive = if resume {
        Bson::Document(doc! {
            "epoch": 9_i64, "object_reference": "checkpoints/fixture-9.tar.zst",
            "sha256": "d".repeat(64), "conversations": Bson::Array(vec![]), "sealed_at": AT,
            "manifest_sha256": "9a900fad1ebfd9ccceda69f751c4a050cc0ef4f0dbbf297079cf5e731a11f7fe",
        })
    } else {
        Bson::Null
    };
    lifecycle.insert(
        "checkpoints",
        doc! {"latest": archive, "previous": Bson::Null},
    );
    lifecycle.insert("runtime_generation_high_water", 1_i64);
    record.extend(doc! {
        "id": id, "owner": "fixture-owner", "status": "active", "revision": 4_i64,
        "runtime": &runtime, "updated_at": AT,
        "work": {"step": {"kind": "none"}, "ready_at": AT, "next_fence": 7_i64,
                 "attempts": 0_i64},
    });
    let mut row = sandbox(id, "active", "none");
    row.extend(doc! {
        "document_schema_version": 1_i64, "runtime_version": runtime.get_str("runtime_version").unwrap(),
        "updated_at": AT, "work_ready_at": AT, "work_lease_expires_at": Bson::Null,
        "shard_id": i32::from(sandbox_shard_id(id)), "last_seq": 3_i64, "record": record,
    });
    row
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn cutover_releases_locked_base_capture_holds_and_preserves_checkpoint_history() {
    let db = crate::atomic_lifecycle::migration_fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let [capture, resume]: [Document; 2] =
        serde_json::from_str(include_str!("capture_hold_legacy_fixtures.json")).unwrap();
    let capture = predecessor_row("capture-fixture", capture);
    let resume = predecessor_row("resume-fixture", resume);
    sandboxes.insert_many([&capture, &resume]).await.unwrap();

    let (runner, manifest) = runner(&db).await;
    assert!(!crate::inspect(convergence::inspect(&db, true))
        .await
        .unwrap());
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(
        rows(&db, convergence::SANDBOXES).await,
        vec![capture.clone(), resume.clone()]
    );
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    assert!(crate::inspect(convergence::inspect(&db, true))
        .await
        .unwrap());
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);

    let settled = rows(&db, convergence::SANDBOXES).await;
    assert_eq!(settled.len(), 2);
    for ((before, after), expected_epoch) in
        [&capture, &resume].into_iter().zip(&settled).zip([9, 10])
    {
        assert_eq!(after.get("_id"), before.get("_id"));
        assert_eq!(after.get_str("status").unwrap(), "active");
        let receipt = after.get_document("checkpoint_capture_outcome").unwrap();
        assert_eq!(receipt.get_str("outcome").unwrap(), "abandoned");
        assert!(receipt.get_datetime("abandoned_at").is_ok());
        let revision = before.get_i64("revision").unwrap() + 1;
        assert_eq!(after.get_i64("revision").unwrap(), revision);
        let before = before.get_document("record").unwrap();
        let after = after.get_document("record").unwrap();
        assert_eq!(after.get_i64("revision").unwrap(), revision);
        assert_eq!(after.get("runtime"), before.get("runtime"));
        let before = before.get_document("lifecycle").unwrap();
        let after = after.get_document("lifecycle").unwrap();
        assert!(matches!(
            after.get("checkpoint_capture"),
            None | Some(Bson::Null)
        ));
        assert_eq!(after.get("checkpoints"), before.get("checkpoints"));
        assert_eq!(
            after.get_i64("checkpoint_epoch_high_water").unwrap(),
            expected_epoch
        );
        let hold = before.get_document("checkpoint_capture").unwrap();
        assert_eq!(receipt.get_document("predecessor").unwrap(), hold);
        let authority = hold.get_document("authority").unwrap();
        assert_eq!(
            receipt.get_str("capture_id").unwrap(),
            authority.get_str("writer_resume_token").unwrap()
        );
    }

    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, settled);
    db.drop().await.unwrap();
}
