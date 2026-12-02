use mongodb::bson::Bson;
use sha2::{Digest, Sha256};

use super::*;

const AT: &str = "2026-09-05T00:30:00Z";
const EXPIRES: &str = "2026-09-05T00:36:00Z";

// The captured subtree uses the BSON representation written at 27ba534236.
// That predecessor stored authority and its release token inside the hold.
fn predecessor_row(id: &str, phase: &str, writer_resume_generation: i64) -> Document {
    let operation_id = format!("sandbox-lifecycle-v1:{id}:3");
    let identity = if writer_resume_generation == 0 {
        operation_id.clone()
    } else {
        format!("{operation_id}:writer-hold:{writer_resume_generation}")
    };
    let token = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let runtime = doc! {
        "boot_id": "c".repeat(32),
        "runtime_id": "fixture-runtime",
        "runtime_version": "fixture-image",
        "provision_generation": 5_i64,
        "bound_at": AT,
    };
    let archived = (phase == "resume_writers").then(|| {
        let reference = "checkpoints/fixture-2.tar.zst";
        let archive_sha256 = "d".repeat(64);
        let mut digest = Sha256::new();
        digest.update(b"cma-sandbox-checkpoint-v1\0");
        digest.update(2_u64.to_be_bytes());
        for value in [reference, &archive_sha256] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(0_u64.to_be_bytes());
        digest.update((AT.len() as u64).to_be_bytes());
        digest.update(AT.as_bytes());
        doc! {
            "epoch": 2_i64, "object_reference": reference, "sha256": archive_sha256,
            "conversations": Bson::Array(vec![]), "sealed_at": AT,
            "manifest_sha256": format!("{:x}", digest.finalize()),
        }
    });
    let mut row = sandbox(id, "active", "none");
    row.extend(doc! {
        "document_schema_version": 1_i64, "runtime_version": "fixture-image",
        "updated_at": AT, "work_ready_at": AT, "work_lease_expires_at": Bson::Null,
        "shard_id": i32::from(sandbox_shard_id(id)), "last_seq": 3_i64,
    });
    row.get_document_mut("record").unwrap().extend(doc! {
        "runtime": &runtime, "updated_at": AT,
        "work": {"step": {"kind": "none"}, "ready_at": AT, "next_fence": 7_i64,
                 "attempts": 0_i64},
        "lifecycle": {
            "next_authority": 4_i64, "runtime_generation_high_water": 5_i64,
            "checkpoints": {"latest": archived.map_or(Bson::Null, Bson::Document),
                            "previous": Bson::Null},
            "checkpoint_capture": {
                "authority": {"operation_id": operation_id, "generation": 3_i64,
                              "requested_at": AT, "writer_resume_token": token,
                              "writer_resume_generation": writer_resume_generation},
                "runtime": runtime, "checkpoint_epoch": 2_i64, "phase": phase,
                "work": {"step": {"kind": "run_lifecycle_operation"}, "ready_at": AT,
                         "next_fence": 9_i64, "attempts": 0_i64,
                         "lease": {"holder": "fixture-writer", "fence": 8_i64,
                                   "expires_at": EXPIRES}},
            },
        },
    });
    row
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn cutover_releases_locked_base_capture_holds_and_preserves_checkpoint_history() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let capture = predecessor_row("capture-fixture", "capture", 0);
    let resume = predecessor_row("resume-fixture", "resume_writers", 3);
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
    for (before, after) in [&capture, &resume].into_iter().zip(&settled) {
        assert_eq!(after.get("_id"), before.get("_id"));
        assert_eq!(after.get_str("status").unwrap(), "active");
        let receipt = after.get_document("checkpoint_capture_outcome").unwrap();
        assert_eq!(receipt.get_str("outcome").unwrap(), "abandoned");
        assert!(receipt.contains_key("abandoned_at"));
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
