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

#[test]
fn retirement_recovery_checks_original_grant_and_recovery_fields() {
    let mut admitted = doc! {
        "grant": vec![1_i32; 16],
        "scope": vec![2_i32; 32],
        "granted_at_ms": 5_i64,
        "token_generation": 0_i64,
    };
    let mut recovery = doc! {
        "expected_scope": vec![2_i32; 32],
        "newer_than_ms": 4_i64,
        "admitted": admitted.clone(),
    };
    assert!(valid_retirement_recovery(&recovery));
    recovery.insert("foreign", Bson::Null);
    assert!(!valid_retirement_recovery(&recovery));
    recovery.remove("foreign");
    admitted.insert("foreign", Bson::Null);
    recovery.insert("admitted", admitted.clone());
    assert!(!valid_retirement_recovery(&recovery));
    admitted.remove("foreign");
    admitted.insert("grant", vec![1_i32; 15]);
    recovery.insert("admitted", admitted);
    assert!(!valid_retirement_recovery(&recovery));
}

#[test]
fn capture_runtime_and_release_token_keep_original_bson_guards() {
    let id = "runtime-release-guard";
    let row = predecessor(id, "resume_writers", 2);
    let record = row.get_document("record").unwrap();
    let lifecycle = record.get_document("lifecycle").unwrap();
    let hold = lifecycle.get_document("checkpoint_capture").unwrap();
    let runtime = hold.get_document("runtime").unwrap();
    assert_eq!(validate_runtime(runtime), Ok(()));
    let mut malformed_runtime = runtime.clone();
    malformed_runtime.insert("boot_id", "A".repeat(32));
    assert_eq!(validate_runtime(&malformed_runtime), Err(INVALID_HOLD));
    malformed_runtime = runtime.clone();
    malformed_runtime.insert("foreign", Bson::Null);
    assert_eq!(validate_runtime(&malformed_runtime), Err(INVALID_HOLD));

    let authority = hold.get_document("authority").unwrap();
    assert_eq!(
        release_token(id, lifecycle, hold),
        authority
            .get_str("writer_resume_token")
            .map_err(|_| INVALID_HOLD)
    );
    assert_eq!(
        release_token("different", lifecycle, hold),
        Err(INVALID_HOLD)
    );
    let mut malformed_hold = hold.clone();
    let malformed_authority = malformed_hold.get_document_mut("authority").unwrap();
    malformed_authority.insert("requested_at", "2026-02-30T00:00:00Z");
    assert_eq!(
        release_token(id, lifecycle, &malformed_hold),
        Err(INVALID_HOLD)
    );
    malformed_hold = hold.clone();
    malformed_hold
        .get_document_mut("authority")
        .unwrap()
        .insert("foreign", Bson::Null);
    assert_eq!(
        release_token(id, lifecycle, &malformed_hold),
        Err(INVALID_HOLD)
    );
}

#[test]
fn release_token_refuses_each_original_guard() {
    let id = "release-token-guards";
    let row = predecessor(id, "resume_writers", 2);
    let lifecycle = row
        .get_document("record")
        .unwrap()
        .get_document("lifecycle")
        .unwrap();
    let hold = lifecycle.get_document("checkpoint_capture").unwrap();
    let authority = hold.get_document("authority").unwrap();
    let expected = authority.get_str("writer_resume_token").unwrap();
    assert!(std::ptr::eq(release_token(id, lifecycle, hold).unwrap(), expected));

    for (field, invalid) in [
        ("generation", Bson::String("3".into())),
        ("generation", Bson::Int64(4)),
        ("operation_id", Bson::String(String::new())),
        ("operation_id", Bson::String("sandbox-lifecycle-v1:other:3".into())),
        ("requested_at", Bson::String("2026-02-30T00:00:00Z".into())),
        ("foreign", Bson::Null),
        ("writer_resume_generation", Bson::Null),
        ("writer_resume_generation", Bson::Int64(-1)),
        ("writer_resume_token", Bson::String(String::new())),
        ("writer_resume_token", Bson::String("different".into())),
    ] {
        let mut changed_hold = hold.clone();
        changed_hold.get_document_mut("authority").unwrap().insert(field, invalid);
        assert_eq!(release_token(id, lifecycle, &changed_hold), Err(INVALID_HOLD), "{field}");
    }
    let mut changed_hold = hold.clone();
    changed_hold.insert("foreign", Bson::Null);
    assert_eq!(release_token(id, lifecycle, &changed_hold), Err(INVALID_HOLD));
    changed_hold.remove("foreign");
    changed_hold.insert("authority", Bson::Null);
    assert_eq!(release_token(id, lifecycle, &changed_hold), Err(INVALID_HOLD));

    let mut changed_lifecycle = lifecycle.clone();
    changed_lifecycle.remove("next_authority");
    assert_eq!(release_token(id, &changed_lifecycle, hold), Err(INVALID_HOLD));

    let mut initial_hold = hold.clone();
    let initial = initial_hold.get_document_mut("authority").unwrap();
    initial.remove("writer_resume_generation");
    let operation = initial.get_str("operation_id").unwrap();
    let initial_token = format!("{:x}", Sha256::digest(operation.as_bytes()));
    initial.insert("writer_resume_token", initial_token.clone());
    assert_eq!(release_token(id, lifecycle, &initial_hold), Ok(initial_token.as_str()));
}
