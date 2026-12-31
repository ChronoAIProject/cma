use super::*;

const AT: &str = "2026-09-05T00:30:00Z";

fn predecessor(id: &str, phase: &str, resume_generation: i64) -> Document {
    let operation_id = format!("sandbox-lifecycle-v1:{id}:3");
    let token = if resume_generation == 0 {
        Sha256::digest(operation_id.as_bytes())
    } else {
        Sha256::digest(format!("{operation_id}:writer-hold:{resume_generation}"))
    };
    let mut runtime = doc! {
        "runtime_id": "fixture-runtime", "runtime_version": "fixture-image", "bound_at": AT,
    };
    if resume_generation > 0 {
        runtime.extend(doc! {"boot_id": "a".repeat(32), "provision_generation": 1_i64});
    }
    doc! {
        "_id": id, "status": "active", "revision": 4_i64,
        "record": {
            "id": id, "status": "active", "revision": 4_i64, "runtime": &runtime,
            "lifecycle": {
                "next_authority": 4_i64,
                "checkpoints": {"latest": {"epoch": 6_i64}},
                "checkpoint_capture": {
                    "authority": {
                        "operation_id": operation_id, "generation": 3_i64, "requested_at": AT,
                        "writer_resume_token": format!("{token:x}"),
                        "writer_resume_generation": resume_generation,
                    },
                    "runtime": &runtime, "checkpoint_epoch": 7_i64, "phase": phase,
                    "work": {
                        "step": {"kind": "run_lifecycle_operation"}, "ready_at": AT,
                        "attempts": 0_i64, "next_fence": 5_i64,
                        "lease": {"holder": "fixture-writer", "fence": 4_i64, "expires_at": AT},
                    },
                },
            },
        },
    }
}

#[test]
fn runtime_custody() {
    let held = doc! {
        "runtime_id": "fixture-runtime", "runtime_version": "fixture-image", "bound_at": AT,
        "provision_generation": 7_i32, "boot_id": "a".repeat(32),
    };
    validate_runtime(&held).unwrap();
    let mut recorded = doc! {
        "boot_id": "a".repeat(32), "bound_at": AT, "provision_generation": 7_i32,
        "runtime_version": "fixture-image", "runtime_id": "fixture-runtime",
    };
    assert_eq!(held, recorded);
    assert!(capture_runtime_matches(
        Some(&capture_runtime(&recorded)),
        capture_runtime(&held)
    ));

    for (key, value) in [
        ("provision_generation", Bson::Int64(7)),
        ("runtime_id", Bson::String("different-runtime".into())),
        ("unexpected", Bson::Null),
    ] {
        let mut changed = recorded.clone();
        changed.insert(key, value);
        assert_ne!(held, changed);
        assert!(!capture_runtime_matches(
            Some(&capture_runtime(&changed)),
            capture_runtime(&held)
        ));
    }
    recorded.remove("provision_generation");
    let mut explicit_null = recorded.clone();
    explicit_null.insert("provision_generation", Bson::Null);
    assert_ne!(recorded, explicit_null);
    assert!(!capture_runtime_matches(
        Some(&capture_runtime(&recorded)),
        capture_runtime(&explicit_null)
    ));
    assert!(!capture_runtime_matches(None, capture_runtime(&held)));
}

#[test]
fn authority_custody() {
    for continuation in [0, 2] {
        let row = predecessor("fixture-capture", "resume_writers", continuation);
        let lifecycle = row
            .get_document("record")
            .unwrap()
            .get_document("lifecycle")
            .unwrap();
        let hold = lifecycle.get_document("checkpoint_capture").unwrap();
        let expected = hold
            .get_document("authority")
            .unwrap()
            .get_str("writer_resume_token")
            .unwrap();
        assert_eq!(
            release_token("fixture-capture", lifecycle, hold),
            Ok(expected)
        );
        assert_eq!(
            release_token("other-capture", lifecycle, hold),
            Err(INVALID_HOLD)
        );

        let mut changed = hold.clone();
        changed
            .get_document_mut("authority")
            .unwrap()
            .insert("writer_resume_generation", Bson::Null);
        assert_eq!(
            release_token("fixture-capture", lifecycle, &changed),
            Err(INVALID_HOLD)
        );
        changed
            .get_document_mut("authority")
            .unwrap()
            .remove("writer_resume_generation");
        let expected = if continuation == 0 {
            Ok(expected)
        } else {
            Err(INVALID_HOLD)
        };
        assert_eq!(
            release_token("fixture-capture", lifecycle, &changed),
            expected
        );
    }
}

#[test]
fn fence_custody() {
    let values = doc! { "revision": 4_i64, "inner": 5_i32, "lease": Bson::Null };
    let fields = capture_fence_fields(CaptureFenceFields {
        revision: values.get("revision"),
        record_revision: values.get("inner"),
        operation_fence: None,
        operation_lease: values.get("lease"),
        next_work_fence: None,
        work_lease: None,
    });
    let fenced: Vec<_> = fields.into_iter().map(fence_expression).collect();
    assert_eq!(
        fenced[0],
        doc! {"$and": [
            {"$eq": [{"$type": "$revision"}, {"$type": {"$literal": 4_i64}}]},
            {"$eq": ["$revision", {"$literal": 4_i64}]},
        ]}
    );
    assert_eq!(
        fenced[1],
        doc! {"$and": [
            {"$eq": [{"$type": "$record.revision"}, {"$type": {"$literal": 5_i32}}]},
            {"$eq": ["$record.revision", {"$literal": 5_i32}]},
        ]}
    );
    assert_eq!(fenced[2], doc! {"$eq": [{"$type": "$op_fence"}, "missing"]});
    assert_eq!(
        fenced[3],
        doc! {"$and": [
            {"$eq": [{"$type": "$op_lease"}, {"$type": {"$literal": Bson::Null}}]},
            {"$eq": ["$op_lease", {"$literal": Bson::Null}]},
        ]}
    );
}

async fn assert_refused(db: &Database, snapshot: &Document, current: &Document, error: &str) {
    let key = doc! {"_id": current.get_str("_id").unwrap()};
    let mut transaction = crate::transaction::start(db).await.unwrap();
    assert_eq!(
        release(db, &mut transaction, snapshot).await,
        Err(error),
        "{key}"
    );
    crate::transaction::commit(transaction).await.unwrap();
    let stored = db
        .collection::<Document>(SANDBOXES)
        .find_one(key.clone())
        .await
        .unwrap();
    assert_eq!(stored.as_ref(), Some(current), "{key}");
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn releases_predecessor_capture_holds_and_preserves_abandonment_evidence() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    for (id, status, phase, generation, high_water) in [
        ("sbx_capture", "active", "capture", 0, 7_i64),
        ("sbx_retiring", "retiring", "resume_writers", 2, 9_i64),
        ("sbx_failed", "failed", "resume_writers", 2, 7_i64),
    ] {
        let mut row = predecessor(id, phase, generation);
        row.insert("status", status);
        if status == "retiring" {
            row.insert("op_fence", 12_i64);
            row.insert("op_lease", Bson::Null);
        }
        let record = row.get_document_mut("record").unwrap();
        record.insert("status", status);
        let lifecycle = record.get_document_mut("lifecycle").unwrap();
        if status == "retiring" {
            lifecycle.insert("checkpoint_epoch_high_water", high_water);
            lifecycle.insert("operation", Bson::Null);
        }
        if status == "failed" {
            let work = lifecycle
                .get_document_mut("checkpoint_capture")
                .unwrap()
                .get_document_mut("work")
                .unwrap();
            work.extend(doc! {
                "authority_protocol": "renewed_v1",
                "execution": {"command_timeout_seconds": 600_i64, "total_timeout_seconds": 1_800_i64, "clone_depth": 50_i32},
                "prepared_installation_digest": "a".repeat(64),
                "retirement_credential_recovery": {"newer_than_ms": 42_i64, "expected_scope": vec![1_i32; 32]},
            });
        }
        sandboxes.insert_one(row.clone()).await.unwrap();
        let mut transaction = crate::transaction::start(&db).await.unwrap();
        release(&db, &mut transaction, &row).await.unwrap();
        crate::transaction::commit(transaction).await.unwrap();

        let mut after = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
        let outcome = after
            .remove(OUTCOME)
            .unwrap()
            .as_document()
            .unwrap()
            .clone();
        let mut expected = row;
        expected.insert("revision", 5_i64);
        let record = expected.get_document_mut("record").unwrap();
        record.insert("revision", 5_i64);
        let lifecycle = record.get_document_mut("lifecycle").unwrap();
        let hold = lifecycle.remove("checkpoint_capture").unwrap();
        lifecycle.insert("checkpoint_epoch_high_water", high_water);
        assert_eq!(after, expected);
        assert_eq!(outcome.get_str("outcome").unwrap(), "abandoned");
        assert!(outcome.get_datetime("abandoned_at").is_ok());
        assert_eq!(outcome.get("predecessor"), Some(&hold));
        assert_eq!(
            outcome.get_str("capture_id").unwrap(),
            hold.as_document()
                .unwrap()
                .get_document("authority")
                .unwrap()
                .get_str("writer_resume_token")
                .unwrap(),
        );
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn refuses_a_stale_capture_fence_before_inspecting_the_predecessor_token() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let id = "sbx_stale_capture";
    let mut predecessor = predecessor(id, "resume_writers", 0);
    sandboxes.insert_one(predecessor.clone()).await.unwrap();
    let key = doc! {"_id": id};
    sandboxes
        .update_one(
            key.clone(),
            doc! {"$set": {
                "record.lifecycle.checkpoint_capture.work.next_fence": 6_i64,
                "record.lifecycle.checkpoint_capture.work.lease.fence": 5_i64,
            }},
        )
        .await
        .unwrap();
    let current = sandboxes.find_one(key.clone()).await.unwrap().unwrap();
    predecessor
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap()
        .get_document_mut("checkpoint_capture")
        .unwrap()
        .get_document_mut("authority")
        .unwrap()
        .insert("writer_resume_token", "forged");

    assert_refused(&db, &predecessor, &current, STALE_HOLD).await;
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn compares_whole_fence_fields_before_inspecting_the_predecessor_token() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let lease = doc! {"op_id": "$fixture-op", "op_fence": 7_i64, "admitted_fence": 6_i64};
    for (name, original, change) in [
        (
            "outer_revision_array",
            doc! {},
            doc! {"$set": {"revision": [4_i64]}},
        ),
        (
            "inner_revision_array",
            doc! {},
            doc! {"$set": {"record.revision": [4_i64]}},
        ),
        (
            "revision_numeric_type",
            doc! {},
            doc! {"$set": {"revision": 4.0}},
        ),
        (
            "fence_array",
            doc! {"op_fence": 7_i64},
            doc! {"$set": {"op_fence": [7_i64]}},
        ),
        (
            "null_fence_array",
            doc! {"op_fence": Bson::Null},
            doc! {"$set": {"op_fence": [Bson::Null]}},
        ),
        (
            "null_fence_added",
            doc! {},
            doc! {"$set": {"op_fence": Bson::Null}},
        ),
        (
            "null_fence_removed",
            doc! {"op_fence": Bson::Null},
            doc! {"$unset": {"op_fence": ""}},
        ),
        (
            "lease_array",
            doc! {"op_lease": &lease},
            doc! {"$set": {"op_lease": [&lease]}},
        ),
        (
            "lease_fence_numeric_type",
            doc! {"op_lease": &lease},
            doc! {"$set": {"op_lease.op_fence": 7.0}},
        ),
        (
            "admitted_fence_numeric_type",
            doc! {"op_lease": &lease},
            doc! {"$set": {"op_lease.admitted_fence": 6.0}},
        ),
        (
            "work_lease_fence_numeric_type",
            doc! {},
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.lease.fence": 4.0}},
        ),
        (
            "null_lease_array",
            doc! {"op_lease": Bson::Null},
            doc! {"$set": {"op_lease": [Bson::Null]}},
        ),
        (
            "null_lease_added",
            doc! {},
            doc! {"$set": {"op_lease": Bson::Null}},
        ),
        (
            "null_lease_removed",
            doc! {"op_lease": Bson::Null},
            doc! {"$unset": {"op_lease": ""}},
        ),
    ] {
        let mut snapshot = predecessor(name, "resume_writers", 2);
        snapshot.extend(original);
        let key = doc! {"_id": name};
        sandboxes.insert_one(&snapshot).await.unwrap();
        sandboxes.update_one(key.clone(), change).await.unwrap();
        let current = sandboxes.find_one(key).await.unwrap().unwrap();
        snapshot
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("lifecycle")
            .unwrap()
            .get_document_mut("checkpoint_capture")
            .unwrap()
            .get_document_mut("authority")
            .unwrap()
            .insert("writer_resume_token", "forged");
        assert_refused(&db, &snapshot, &current, STALE_HOLD).await;
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn guards_parent_status_and_lifecycle_operation_in_the_release_write() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    for (id, change) in [
        ("stored_status_changed", doc! {"status": "paused"}),
        ("record_status_changed", doc! {"record.status": "failed"}),
        (
            "operation_admitted",
            doc! {"record.lifecycle.operation": {"purpose": "pause"}},
        ),
    ] {
        let snapshot = predecessor(id, "capture", 0);
        let key = doc! {"_id": id};
        sandboxes.insert_one(&snapshot).await.unwrap();
        sandboxes
            .update_one(key.clone(), doc! {"$set": change})
            .await
            .unwrap();
        let current = sandboxes.find_one(key).await.unwrap().unwrap();
        assert_refused(&db, &snapshot, &current, STALE_HOLD).await;
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn refuses_malformed_capture_holds_without_changing_checkpoint_history() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    for (name, change) in [
        (
            "paused_parent",
            doc! {"$set": {"status": "paused", "record.status": "paused"}},
        ),
        (
            "conflicting_status",
            doc! {"$set": {"record.status": "failed"}},
        ),
        (
            "competing_lifecycle_operation",
            doc! {"$set": {"record.lifecycle.operation": {"purpose": "pause"}}},
        ),
        (
            "empty_runtimes",
            doc! {"$set": {"record.runtime": {}, "record.lifecycle.checkpoint_capture.runtime": {}}},
        ),
        (
            "missing_runtime_version",
            doc! {"$unset": {
                "record.runtime.runtime_version": "", "record.lifecycle.checkpoint_capture.runtime.runtime_version": "",
            }},
        ),
        (
            "invalid_bound_at",
            doc! {"$set": {
                "record.runtime.bound_at": "invalid", "record.lifecycle.checkpoint_capture.runtime.bound_at": "invalid",
            }},
        ),
        (
            "space_bound_at",
            doc! {"$set": {
                "record.runtime.bound_at": "2026-09-05 00:30:00Z",
                "record.lifecycle.checkpoint_capture.runtime.bound_at": "2026-09-05 00:30:00Z",
            }},
        ),
        (
            "invalid_provision_generation",
            doc! {"$set": {
                "record.runtime.provision_generation": -1_i64, "record.lifecycle.checkpoint_capture.runtime.provision_generation": -1_i64,
            }},
        ),
        (
            "invalid_boot_id",
            doc! {"$set": {
                "record.runtime.boot_id": "invalid", "record.lifecycle.checkpoint_capture.runtime.boot_id": "invalid",
            }},
        ),
        (
            "missing_step",
            doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.step": ""}},
        ),
        (
            "wrong_step",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.step": {"kind": "none"}}},
        ),
        (
            "missing_ready_at",
            doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.ready_at": ""}},
        ),
        (
            "invalid_ready_at",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-02-30T00:30:00Z"}},
        ),
        (
            "space_ready_at",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-09-05 00:30:00Z"}},
        ),
        (
            "leap_second_ready_at",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-09-05T00:30:60Z"}},
        ),
        (
            "missing_attempts",
            doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.attempts": ""}},
        ),
        (
            "negative_attempts",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.attempts": -1_i64}},
        ),
        (
            "out_of_range_attempts",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.attempts": i64::from(u32::MAX) + 1}},
        ),
        (
            "unknown_work_field",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.unknown": Bson::Null}},
        ),
        (
            "wrong_authority_protocol",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.authority_protocol": "unknown"}},
        ),
        (
            "non_document_execution",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.execution": "invalid"}},
        ),
        (
            "invalid_nested_execution",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.execution": {
                "command_timeout_seconds": 600_i64, "total_timeout_seconds": 1_800_i64, "clone_depth": 50.0,
            }}},
        ),
        (
            "non_string_installation_digest",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.prepared_installation_digest": 1_i64}},
        ),
        (
            "invalid_retirement_recovery",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.work.retirement_credential_recovery": {
                "newer_than_ms": 42_i64, "expected_scope": vec![1_i32; 31],
            }}},
        ),
        (
            "mixed_capture_id",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.capture_id": "contradictory"}},
        ),
        (
            "mixed_started_at",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.started_at": AT}},
        ),
        (
            "forged_token",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.authority.writer_resume_token": "forged"}},
        ),
        (
            "space_requested_at",
            doc! {"$set": {"record.lifecycle.checkpoint_capture.authority.requested_at": "2026-09-05 00:30:00Z"}},
        ),
        ("malformed_fence", doc! {"$set": {"op_fence": [7_i64]}}),
        ("malformed_lease", doc! {"$set": {"op_lease": [Bson::Null]}}),
        (
            "malformed_op_lease_fence",
            doc! {"$set": {"op_lease": {"op_fence": 7.0}}},
        ),
        (
            "malformed_outer_revision",
            doc! {"$set": {"revision": [4_i64]}},
        ),
        (
            "malformed_inner_revision",
            doc! {"$set": {"record.revision": [4_i64]}},
        ),
    ] {
        let key = doc! {"_id": name};
        sandboxes
            .insert_one(predecessor(name, "capture", 0))
            .await
            .unwrap();
        sandboxes.update_one(key.clone(), change).await.unwrap();
        let current = sandboxes.find_one(key).await.unwrap().unwrap();
        assert_refused(&db, &current, &current, INVALID_HOLD).await;
    }
    db.drop().await.unwrap();
}
